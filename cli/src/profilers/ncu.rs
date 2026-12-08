use std::collections::BTreeMap;

use crate::error::Error;
use crate::models::{ProfilingPreset, ProfilingResult, ProfilingSummaryItem, ProfilingTable};
use crate::profilers::{combine_log, diagnostic_line, RecordRequest, RunOutcome};
use crate::transport::Transport;
use crate::util::{format_value, parse_csv, sh_quote, to_float};

const META_COLUMNS: &[&str] = &[
    "ID",
    "Process ID",
    "Process Name",
    "Host Name",
    "Kernel Name",
    "Kernel Time",
    "Context",
    "Stream",
    "Block Size",
    "Grid Size",
    "Device",
    "CC",
];

fn metric_label(metric: &str) -> &str {
    match metric {
        "gpu__time_duration.sum" => "耗时",
        "gpu__time_duration.avg" => "平均耗时",
        "sm__throughput.avg.pct_of_peak_sustained_elapsed" => "SM 吞吐",
        "dram__throughput.avg.pct_of_peak_sustained_elapsed" => "DRAM 吞吐",
        "lts__throughput.avg.pct_of_peak_sustained_elapsed" => "L2 吞吐",
        "l1tex__throughput.avg.pct_of_peak_sustained_elapsed" => "L1 吞吐",
        "sm__warps_active.avg.pct_of_peak_sustained_active" => "活跃 Warp 占用率",
        "launch__occupancy_limit_registers" => "寄存器限制",
        "launch__occupancy_limit_shared_mem" => "共享内存限制",
        "launch__occupancy_limit_warps" => "Warp 数限制",
        "launch__occupancy_limit_blocks" => "Block 数限制",
        "dram__bytes.sum" => "DRAM 读写量",
        "lts__t_bytes.sum" => "L2 读写量",
        "l1tex__t_bytes.sum" => "L1 读写量",
        "sm__cycles_elapsed.avg" => "SM 周期",
        "sm__cycles_active.avg" => "SM 活跃周期",
        _ => metric,
    }
}

fn unit_display(unit: &str) -> &str {
    match unit {
        "msecond" => "ms",
        "usecond" => "µs",
        "nsecond" => "ns",
        "second" => "s",
        "byte" => "B",
        "Kbyte" => "KiB",
        "Mbyte" => "MiB",
        "Gbyte" => "GiB",
        _ => unit,
    }
}

fn duration_factor(unit: &str) -> Option<f64> {
    match unit {
        "ns" => Some(1e-6),
        "µs" => Some(1e-3),
        "ms" => Some(1.0),
        "s" => Some(1000.0),
        _ => None,
    }
}

const SOL_METRICS: &[&str] = &[
    "gpu__time_duration.sum",
    "sm__throughput.avg.pct_of_peak_sustained_elapsed",
    "dram__throughput.avg.pct_of_peak_sustained_elapsed",
    "lts__throughput.avg.pct_of_peak_sustained_elapsed",
    "l1tex__throughput.avg.pct_of_peak_sustained_elapsed",
];

const OCCUPANCY_METRICS: &[&str] = &[
    "gpu__time_duration.sum",
    "sm__warps_active.avg.pct_of_peak_sustained_active",
    "launch__occupancy_limit_registers",
    "launch__occupancy_limit_shared_mem",
    "launch__occupancy_limit_warps",
    "launch__occupancy_limit_blocks",
];

const MEMORY_METRICS: &[&str] = &[
    "gpu__time_duration.sum",
    "dram__bytes.sum",
    "lts__t_bytes.sum",
    "l1tex__t_bytes.sum",
    "dram__throughput.avg.pct_of_peak_sustained_elapsed",
    "lts__throughput.avg.pct_of_peak_sustained_elapsed",
];

pub fn presets() -> Vec<ProfilingPreset> {
    vec![
        ProfilingPreset {
            id: "speed-of-light",
            label: "Speed of Light（推荐）",
            description: "耗时与 SM / DRAM / L2 / L1 吞吐占比",
            metrics: SOL_METRICS.to_vec(),
        },
        ProfilingPreset {
            id: "occupancy",
            label: "Occupancy 分析",
            description: "活跃 warp 占比与占用率限制因素",
            metrics: OCCUPANCY_METRICS.to_vec(),
        },
        ProfilingPreset {
            id: "memory",
            label: "访存分析",
            description: "DRAM / L2 / L1 访问量与吞吐",
            metrics: MEMORY_METRICS.to_vec(),
        },
    ]
}

pub fn metrics_for(request: &RecordRequest) -> Result<Vec<String>, Error> {
    if !request.metrics.is_empty() {
        return Ok(request.metrics.clone());
    }
    let preset_id = request.preset.as_deref().unwrap_or("speed-of-light");
    let preset = presets()
        .into_iter()
        .find(|preset| preset.id == preset_id)
        .ok_or_else(|| Error::Usage(format!("unknown ncu preset: {preset_id}")))?;
    Ok(preset.metrics.iter().map(|item| item.to_string()).collect())
}

pub fn build_command(request: &RecordRequest, metrics: &[String]) -> String {
    let mut parts = vec![
        "ncu".to_string(),
        "--csv".to_string(),
        "--page".to_string(),
        "raw".to_string(),
        "--target-processes".to_string(),
        "all".to_string(),
        "--metrics".to_string(),
        metrics.join(","),
        "--launch-count".to_string(),
        request.launch_count.to_string(),
    ];
    if let Some(kernel_name) = &request.kernel_name {
        parts.push("--kernel-name".to_string());
        parts.push(format!("regex:{kernel_name}"));
    }
    let prefix = parts
        .iter()
        .map(|part| sh_quote(part))
        .collect::<Vec<_>>()
        .join(" ");
    format!("{prefix} {}", request.command)
}

pub struct ParsedNcu {
    pub summary: Vec<ProfilingSummaryItem>,
    pub table: ProfilingTable,
    pub row_count: usize,
}

pub fn parse_ncu_csv(output: &str) -> ParsedNcu {
    let mut header: Option<Vec<String>> = None;
    let mut units: Vec<String> = Vec::new();
    let mut records: Vec<BTreeMap<String, String>> = Vec::new();
    type Block = (Vec<String>, Vec<String>, Vec<BTreeMap<String, String>>);
    let mut blocks: Vec<Block> = Vec::new();

    for row in parse_csv(output) {
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        if row.iter().any(|cell| cell == "Kernel Name") {
            if let Some(current_header) = &header {
                if !records.is_empty() {
                    blocks.push((
                        current_header.clone(),
                        std::mem::take(&mut units),
                        std::mem::take(&mut records),
                    ));
                }
            }
            header = Some(row);
            units = Vec::new();
            records = Vec::new();
            continue;
        }
        let Some(current_header) = &header else {
            continue;
        };
        if row.len() != current_header.len() {
            continue;
        }
        if row[0].trim().is_empty() && row.iter().skip(1).any(|cell| !cell.trim().is_empty()) {
            units = row;
            continue;
        }
        if row[0].trim().is_empty() || !row[0].trim().chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let record: BTreeMap<String, String> = current_header.iter().cloned().zip(row).collect();
        records.push(record);
    }
    if let Some(current_header) = header {
        if !records.is_empty() {
            blocks.push((current_header, units, records));
        }
    }

    let all_records: Vec<&BTreeMap<String, String>> = blocks
        .iter()
        .flat_map(|(_, _, records)| records.iter())
        .collect();
    if all_records.is_empty() {
        return ParsedNcu {
            summary: Vec::new(),
            table: ProfilingTable {
                title: "Kernel 指标".to_string(),
                columns: Vec::new(),
                rows: Vec::new(),
            },
            row_count: 0,
        };
    }

    let (first_header, first_units, _) = &blocks[0];
    let metric_columns: Vec<String> = first_header
        .iter()
        .filter(|name| !META_COLUMNS.contains(&name.as_str()))
        .cloned()
        .collect();
    let mut unit_by_metric: BTreeMap<String, String> = BTreeMap::new();
    for name in &metric_columns {
        let position = first_header
            .iter()
            .position(|item| item == name)
            .unwrap_or(0);
        let unit = first_units
            .get(position)
            .map(|value| value.trim())
            .unwrap_or("");
        unit_by_metric.insert(name.clone(), unit_display(unit).to_string());
    }

    let mut columns = vec![
        "Kernel".to_string(),
        "Grid".to_string(),
        "Block".to_string(),
    ];
    for name in &metric_columns {
        let label = metric_label(name);
        let unit = unit_by_metric.get(name).map(String::as_str).unwrap_or("");
        columns.push(if unit.is_empty() {
            label.to_string()
        } else {
            format!("{label} ({unit})")
        });
    }

    let mut rows = Vec::new();
    for record in all_records.iter().take(300) {
        let mut row = vec![
            record.get("Kernel Name").cloned().unwrap_or_default(),
            record.get("Grid Size").cloned().unwrap_or_default(),
            record.get("Block Size").cloned().unwrap_or_default(),
        ];
        for name in &metric_columns {
            let unit = unit_by_metric.get(name).map(String::as_str).unwrap_or("");
            row.push(format_value(
                record.get(name).map(String::as_str).unwrap_or(""),
                unit,
            ));
        }
        rows.push(row);
    }

    let mut summary = summary(&all_records, &metric_columns, &unit_by_metric);
    if all_records.len() > rows.len() {
        summary.push(ProfilingSummaryItem {
            label: "表格行".to_string(),
            value: format!("仅显示前 {} 行", rows.len()),
        });
    }

    ParsedNcu {
        summary,
        table: ProfilingTable {
            title: "逐 Kernel 指标".to_string(),
            columns,
            rows,
        },
        row_count: all_records.len(),
    }
}

fn summary(
    records: &[&BTreeMap<String, String>],
    metric_columns: &[String],
    unit_by_metric: &BTreeMap<String, String>,
) -> Vec<ProfilingSummaryItem> {
    let mut summary = vec![ProfilingSummaryItem {
        label: "Kernel 数".to_string(),
        value: records.len().to_string(),
    }];

    let duration_metric = metric_columns
        .iter()
        .find(|name| name.contains("duration") && name.ends_with(".sum"));
    if let Some(metric) = duration_metric {
        let unit = unit_by_metric.get(metric).map(String::as_str).unwrap_or("");
        let factor = duration_factor(unit);
        let mut total = 0.0;
        let mut comparable = factor.is_some();
        if comparable {
            for record in records {
                match (factor, record.get(metric).and_then(|value| to_float(value))) {
                    (Some(factor), Some(value)) => total += value * factor,
                    _ => {
                        comparable = false;
                        break;
                    }
                }
            }
        }
        if comparable {
            summary.push(ProfilingSummaryItem {
                label: "GPU 总耗时".to_string(),
                value: format!("{total:.3} ms"),
            });
        }
    }

    for (needle, label) in [
        ("sm__throughput", "SM 吞吐峰值"),
        ("dram__throughput", "DRAM 吞吐峰值"),
    ] {
        if let Some(metric) = metric_columns.iter().find(|name| name.starts_with(needle)) {
            let values: Vec<f64> = records
                .iter()
                .filter_map(|record| record.get(metric).and_then(|value| to_float(value)))
                .collect();
            if let Some(max) = values.iter().cloned().reduce(f64::max) {
                summary.push(ProfilingSummaryItem {
                    label: label.to_string(),
                    value: format!("{max:.1}%"),
                });
            }
        }
    }
    summary
}

pub fn run(
    transport: &dyn Transport,
    request: &RecordRequest,
    emit: &mut dyn FnMut(&str),
) -> Result<RunOutcome, Error> {
    let metrics = metrics_for(request)?;
    let command = build_command(request, &metrics);
    emit("正在启动 NCU 逐 kernel 计数器采集…");
    let result = transport.run(&command, request.timeout())?;
    emit("正在解析 NCU CSV 输出…");
    let log = combine_log(&result, 100_000);
    let parsed = parse_ncu_csv(&result.stdout);

    if parsed.row_count == 0 {
        let detail = diagnostic_line(&result.stderr)
            .or_else(|| diagnostic_line(&result.stdout))
            .unwrap_or_else(|| format!("ncu 退出码 {}", result.code));
        return Ok(RunOutcome {
            result: ProfilingResult::empty("ncu"),
            return_code: result.code,
            log,
            error: Some(format!("NCU 未返回 kernel 数据：{detail}")),
        });
    }

    let warning = if !result.ok() {
        Some(format!(
            "ncu 退出码 {}，已展示成功采集到的部分结果。",
            result.code
        ))
    } else {
        None
    };
    Ok(RunOutcome {
        result: ProfilingResult {
            tool: "ncu".to_string(),
            summary: parsed.summary,
            tables: vec![parsed.table],
            raw_output: String::new(),
            report_path: None,
        },
        return_code: result.code,
        log,
        error: warning,
    })
}
