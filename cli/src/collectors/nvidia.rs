use std::collections::BTreeMap;
use std::time::Duration;

use crate::collectors::{Collection, Collector};
use crate::error::Error;
use crate::models::{DeviceInfo, DeviceSample};
use crate::transport::{CommandResult, Transport};
use crate::util::{parse_int, ratio_percent, round_metric, to_float};

pub const FIELDS: &[&str] = &[
    "index",
    "uuid",
    "name",
    "driver_version",
    "utilization.gpu",
    "utilization.memory",
    "memory.used",
    "memory.total",
    "temperature.gpu",
    "power.draw",
    "power.limit",
    "clocks.sm",
    "clocks.mem",
    "fan.speed",
];

pub const LEGACY_FIELDS: &[&str] = &[
    "index",
    "name",
    "uuid",
    "utilization.gpu",
    "memory.used",
    "memory.total",
    "temperature.gpu",
    "power.draw",
    "clocks.sm",
];

const METRIC_IDS: &[&str] = &[
    "gpu.util",
    "gpu.bandwidth.util",
    "gpu.memory.used",
    "gpu.memory.total",
    "gpu.memory.util",
    "gpu.temperature",
    "gpu.power",
    "gpu.power.limit",
    "gpu.clock.sm",
    "gpu.clock.mem",
    "gpu.fan",
];

pub struct NvidiaCollector;

impl Collector for NvidiaCollector {
    fn vendor(&self) -> &'static str {
        "nvidia"
    }

    fn vendor_label(&self) -> &'static str {
        "NVIDIA GPU"
    }

    fn name(&self) -> &'static str {
        "nvidia-smi"
    }

    fn metric_ids(&self) -> &'static [&'static str] {
        METRIC_IDS
    }

    fn collect(&self, transport: &dyn Transport) -> Result<Collection, Error> {
        let query = format!(
            "nvidia-smi --query-gpu={} --format=csv,noheader,nounits",
            FIELDS.join(",")
        );
        let mut result = transport.run(&query, Duration::from_secs(15))?;
        let mut fields = FIELDS;
        if !result.ok() {
            let legacy = format!(
                "nvidia-smi --query-gpu={} --format=csv,noheader,nounits",
                LEGACY_FIELDS.join(",")
            );
            result = transport.run(&legacy, Duration::from_secs(15))?;
            fields = LEGACY_FIELDS;
        }
        if !result.ok() {
            return Err(Error::Collector(failure("nvidia-smi", &result)));
        }
        parse_nvidia_csv(&result.stdout, fields)
    }
}

pub fn probe(transport: &dyn Transport) -> Result<bool, Error> {
    let result = transport.run("nvidia-smi -L", Duration::from_secs(8))?;
    Ok(result.ok() && !result.stdout.trim().is_empty())
}

fn failure(tool: &str, result: &CommandResult) -> String {
    let stderr = result.stderr.trim();
    if !stderr.is_empty() {
        format!(
            "{tool} failed (exit {}): {}",
            result.code,
            crate::util::truncate_chars(stderr, 400)
        )
    } else {
        format!("{tool} failed with exit code {}", result.code)
    }
}

pub fn parse_nvidia_csv(output: &str, fields: &[&str]) -> Result<Collection, Error> {
    let mut devices = Vec::new();
    let mut samples = Vec::new();
    let mut driver = String::new();

    for row in crate::util::parse_csv(output) {
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let row: Vec<&str> = row.iter().map(|cell| cell.trim()).collect();
        if row.len() < fields.len() {
            continue;
        }
        let values: BTreeMap<&str, &str> =
            fields.iter().copied().zip(row.iter().copied()).collect();

        let index =
            parse_int(values.get("index").copied().unwrap_or("")).unwrap_or(devices.len() as i64);
        let uuid = values
            .get("uuid")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let name = values
            .get("name")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("GPU {index}"));
        if let Some(value) = values.get("driver_version") {
            if !value.trim().is_empty() {
                driver = value.trim().to_string();
            }
        }

        let used = to_float(values.get("memory.used").copied().unwrap_or(""));
        let total = to_float(values.get("memory.total").copied().unwrap_or(""));

        let mut metrics: BTreeMap<String, Option<f64>> = BTreeMap::new();
        metrics.insert(
            "gpu.util".to_string(),
            round_metric(
                to_float(values.get("utilization.gpu").copied().unwrap_or("")),
                1,
            ),
        );
        metrics.insert(
            "gpu.bandwidth.util".to_string(),
            round_metric(
                to_float(values.get("utilization.memory").copied().unwrap_or("")),
                1,
            ),
        );
        metrics.insert("gpu.memory.used".to_string(), round_metric(used, 1));
        metrics.insert("gpu.memory.total".to_string(), round_metric(total, 1));
        metrics.insert("gpu.memory.util".to_string(), ratio_percent(used, total));
        metrics.insert(
            "gpu.temperature".to_string(),
            round_metric(
                to_float(values.get("temperature.gpu").copied().unwrap_or("")),
                1,
            ),
        );
        metrics.insert(
            "gpu.power".to_string(),
            round_metric(to_float(values.get("power.draw").copied().unwrap_or("")), 2),
        );
        metrics.insert(
            "gpu.power.limit".to_string(),
            round_metric(
                to_float(values.get("power.limit").copied().unwrap_or("")),
                2,
            ),
        );
        metrics.insert(
            "gpu.clock.sm".to_string(),
            round_metric(to_float(values.get("clocks.sm").copied().unwrap_or("")), 0),
        );
        metrics.insert(
            "gpu.clock.mem".to_string(),
            round_metric(to_float(values.get("clocks.mem").copied().unwrap_or("")), 0),
        );
        metrics.insert(
            "gpu.fan".to_string(),
            round_metric(to_float(values.get("fan.speed").copied().unwrap_or("")), 1),
        );

        devices.push(DeviceInfo {
            index,
            name: name.clone(),
            uuid,
            detail: String::new(),
        });
        samples.push(DeviceSample {
            index,
            name,
            metrics,
        });
    }

    if devices.is_empty() {
        return Err(Error::Collector(
            "nvidia-smi returned no readable GPU rows".to_string(),
        ));
    }
    let mut meta = BTreeMap::new();
    meta.insert("tool".to_string(), "nvidia-smi".to_string());
    if !driver.is_empty() {
        meta.insert("driver".to_string(), driver);
    }
    Ok(Collection {
        devices,
        samples,
        meta,
    })
}
