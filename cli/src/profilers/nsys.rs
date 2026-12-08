use crate::error::Error;
use crate::models::{ProfilingPreset, ProfilingResult, ProfilingSummaryItem, ProfilingTable};
use crate::profilers::{combine_log, diagnostic_line, RecordRequest, RunOutcome};
use crate::transport::Transport;
use crate::util::{grouped_integer, parse_csv, sh_quote, to_float, truncate_chars};

const MAX_TABLE_ROWS: usize = 200;
const REPORT_PATH_TEMPLATE: &str = "/tmp/hg-profiler-";

pub fn presets() -> Vec<ProfilingPreset> {
    vec![ProfilingPreset {
        id: "default",
        label: "Kernel + CUDA API 汇总",
        description: "trace cuda,nvtx,osrt 并生成两张汇总表",
        metrics: Vec::new(),
    }]
}

fn is_header(row: &[String]) -> bool {
    !row.is_empty()
        && row[0].trim() == "Time (%)"
        && row.iter().any(|cell| cell == "Total Time (ns)")
        && row.iter().any(|cell| cell == "Name")
}

fn title_for(header: &[String]) -> &'static str {
    if header.iter().any(|cell| cell == "Instances") {
        "GPU Kernel 汇总"
    } else if header.iter().any(|cell| cell == "Num Calls") {
        "CUDA API 汇总"
    } else {
        "统计汇总"
    }
}

pub fn parse_nsys_stats(output: &str) -> (Vec<ProfilingTable>, Vec<ProfilingSummaryItem>) {
    let rows = parse_csv(output);
    let mut tables = Vec::new();
    let mut summary = Vec::new();
    let mut total_rows = 0usize;
    let mut kernel_kinds = 0usize;
    let mut kernel_instances: i64 = 0;
    let mut kernel_time_ns = 0.0f64;
    let mut api_calls: i64 = 0;

    let mut index = 0;
    while index < rows.len() {
        let row = &rows[index];
        if !is_header(row) {
            index += 1;
            continue;
        }
        let header = row.clone();
        index += 1;
        let mut data: Vec<Vec<String>> = Vec::new();
        while index < rows.len() {
            let candidate = &rows[index];
            if candidate.is_empty()
                || candidate.len() != header.len()
                || is_header(candidate)
                || candidate[0].trim().is_empty()
            {
                break;
            }
            data.push(candidate.clone());
            index += 1;
        }
        if data.is_empty() {
            continue;
        }
        total_rows += data.len();
        tables.push(ProfilingTable {
            title: title_for(&header).to_string(),
            columns: header.clone(),
            rows: data.iter().take(MAX_TABLE_ROWS).cloned().collect(),
        });

        if let Some(instances_index) = header.iter().position(|cell| cell == "Instances") {
            kernel_kinds += data.len();
            let time_index = header.iter().position(|cell| cell == "Total Time (ns)");
            for item in &data {
                kernel_instances += item
                    .get(instances_index)
                    .filter(|value| !value.is_empty())
                    .and_then(|value| to_float(value))
                    .map(|value| value as i64)
                    .unwrap_or(0);
                if let Some(time_index) = time_index {
                    if let Some(value) = item.get(time_index).filter(|value| !value.is_empty()) {
                        kernel_time_ns += to_float(value).unwrap_or(0.0);
                    }
                }
            }
        } else if let Some(calls_index) = header.iter().position(|cell| cell == "Num Calls") {
            for item in &data {
                api_calls += item
                    .get(calls_index)
                    .filter(|value| !value.is_empty())
                    .and_then(|value| to_float(value))
                    .map(|value| value as i64)
                    .unwrap_or(0);
            }
        }
    }

    if kernel_kinds > 0 {
        summary.push(ProfilingSummaryItem {
            label: "Kernel 种类".to_string(),
            value: kernel_kinds.to_string(),
        });
        summary.push(ProfilingSummaryItem {
            label: "Kernel 调用".to_string(),
            value: grouped_integer(kernel_instances),
        });
        summary.push(ProfilingSummaryItem {
            label: "GPU 总耗时".to_string(),
            value: format!("{:.3} ms", kernel_time_ns / 1e6),
        });
    }
    if api_calls > 0 {
        summary.push(ProfilingSummaryItem {
            label: "CUDA API 调用".to_string(),
            value: grouped_integer(api_calls),
        });
    }
    let displayed: usize = tables.iter().map(|table| table.rows.len()).sum();
    if total_rows > displayed {
        summary.push(ProfilingSummaryItem {
            label: "表格行".to_string(),
            value: format!("每张表仅显示前 {MAX_TABLE_ROWS} 行"),
        });
    }
    (tables, summary)
}

pub fn run(
    transport: &dyn Transport,
    request: &RecordRequest,
    job_id: &str,
    emit: &mut dyn FnMut(&str),
) -> Result<RunOutcome, Error> {
    let base = format!("{REPORT_PATH_TEMPLATE}{job_id}");
    let trace = request.trace.as_deref().unwrap_or("cuda,nvtx,osrt");
    let profile_command = format!(
        "nsys profile --force-overwrite=true --trace={} --sample=none --cpuctxsw=none -o {} {}",
        sh_quote(trace),
        sh_quote(&base),
        request.command
    );
    emit("正在采集 CUDA / NVTX / OS runtime trace…");
    let profile = transport.run(&profile_command, request.timeout())?;
    let profile_log = combine_log(&profile, 100_000);

    if profile.code == 124 {
        return Ok(RunOutcome {
            result: ProfilingResult::empty("nsys"),
            return_code: profile.code,
            log: profile_log,
            error: Some("nsys 采集超时，请缩短 workload 或增大超时时间。".to_string()),
        });
    }

    let report_path = format!("{base}.nsys-rep");
    emit("正在生成 nsys 统计报告…");
    let stats_command = format!(
        "nsys stats --report cuda_gpu_kern_sum --report cuda_api_sum --format csv {}",
        sh_quote(&report_path)
    );
    let stats_timeout = std::time::Duration::from_secs_f64(request.timeout_s.min(600.0));
    let stats = transport.run(&stats_command, stats_timeout)?;
    let stats_log = combine_log(&stats, 100_000);
    let log = truncate_chars(
        &[
            if profile_log.is_empty() {
                String::new()
            } else {
                format!("== nsys profile ==\n{profile_log}")
            },
            if stats_log.is_empty() {
                String::new()
            } else {
                format!("== nsys stats ==\n{stats_log}")
            },
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n"),
        100_000,
    );

    let (tables, summary) = parse_nsys_stats(&stats.stdout);
    if tables.is_empty() {
        let detail = diagnostic_line(&stats.stderr)
            .or_else(|| diagnostic_line(&stats.stdout))
            .or_else(|| diagnostic_line(&profile.stderr));
        return Ok(RunOutcome {
            result: ProfilingResult {
                tool: "nsys".to_string(),
                summary: Vec::new(),
                tables: Vec::new(),
                raw_output: String::new(),
                report_path: Some(report_path),
            },
            return_code: if stats.code != 0 {
                stats.code
            } else {
                profile.code
            },
            log,
            error: Some(format!(
                "nsys 未生成可解析的统计表。应用可能没有执行 CUDA kernel，\
                 或 Nsight Systems 版本不支持当前 GPU。{}",
                detail
                    .map(|detail| format!(" 详情：{detail}"))
                    .unwrap_or_default()
            )),
        });
    }

    let warning = if profile.code != 0 {
        Some(format!(
            "被采集进程退出码 {}，统计结果仍可用。",
            profile.code
        ))
    } else {
        None
    };
    Ok(RunOutcome {
        result: ProfilingResult {
            tool: "nsys".to_string(),
            summary,
            tables,
            raw_output: String::new(),
            report_path: Some(report_path),
        },
        return_code: stats.code,
        log,
        error: warning,
    })
}
