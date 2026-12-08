use std::collections::BTreeMap;
use std::time::Duration;

use crate::collectors::{Collection, Collector};
use crate::error::Error;
use crate::models::{DeviceInfo, DeviceSample};
use crate::transport::{CommandResult, Transport};
use crate::util::{find_numbers, is_bus_id, ratio_percent, round_metric};

const METRIC_IDS: &[&str] = &[
    "gpu.util",
    "gpu.memory.used",
    "gpu.memory.total",
    "gpu.memory.util",
    "gpu.hbm.used",
    "gpu.hbm.total",
    "gpu.temperature",
    "gpu.power",
];

pub struct AscendCollector;

impl Collector for AscendCollector {
    fn vendor(&self) -> &'static str {
        "ascend"
    }

    fn vendor_label(&self) -> &'static str {
        "Huawei Ascend NPU"
    }

    fn name(&self) -> &'static str {
        "npu-smi"
    }

    fn metric_ids(&self) -> &'static [&'static str] {
        METRIC_IDS
    }

    fn collect(&self, transport: &dyn Transport) -> Result<Collection, Error> {
        let result = transport.run("npu-smi info", Duration::from_secs(15))?;
        if !result.ok() {
            return Err(Error::Collector(failure(&result)));
        }
        let mut collection = parse_npu_smi(&result.stdout);
        if collection.devices.is_empty() {
            return Err(Error::Collector(
                "npu-smi info returned no readable NPU rows".to_string(),
            ));
        }
        collection
            .meta
            .insert("tool".to_string(), "npu-smi".to_string());
        Ok(collection)
    }
}

pub fn probe(transport: &dyn Transport) -> Result<bool, Error> {
    let result = transport.run("npu-smi info", Duration::from_secs(10))?;
    Ok(result.ok() && !parse_npu_smi(&result.stdout).devices.is_empty())
}

fn failure(result: &CommandResult) -> String {
    let stderr = result.stderr.trim();
    if !stderr.is_empty() {
        format!(
            "npu-smi failed (exit {}): {}",
            result.code,
            crate::util::truncate_chars(stderr, 400)
        )
    } else {
        format!("npu-smi failed with exit code {}", result.code)
    }
}

#[derive(Default)]
struct Card {
    product: String,
    power: Option<f64>,
    temperature: Option<f64>,
}

pub fn parse_npu_smi(output: &str) -> Collection {
    let mut devices = Vec::new();
    let mut samples = Vec::new();
    let mut cards: BTreeMap<String, Card> = BTreeMap::new();
    let mut current_npu: Option<String> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 3 {
            continue;
        }
        let head: Vec<&str> = cells[0].split_whitespace().collect();
        let Some(first) = head.first() else {
            continue;
        };
        if first.is_empty() || !first.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let mut npu_id = first.to_string();

        if is_bus_id(cells[1]) {
            let chip_id = npu_id.clone();
            if let Some(current) = &current_npu {
                npu_id = current.clone();
            }
            let card = cards.get(&npu_id);
            let numbers = find_numbers(cells[2]);

            let mut metrics: BTreeMap<String, Option<f64>> = BTreeMap::new();
            metrics.insert(
                "gpu.util".to_string(),
                round_metric(numbers.first().copied(), 1),
            );
            if numbers.len() >= 3 {
                let used = numbers[1];
                let total = numbers[2];
                metrics.insert("gpu.memory.used".to_string(), round_metric(Some(used), 1));
                metrics.insert("gpu.memory.total".to_string(), round_metric(Some(total), 1));
                metrics.insert(
                    "gpu.memory.util".to_string(),
                    ratio_percent(Some(used), Some(total)),
                );
            }
            if numbers.len() >= 5 {
                metrics.insert(
                    "gpu.hbm.used".to_string(),
                    round_metric(Some(numbers[3]), 1),
                );
                metrics.insert(
                    "gpu.hbm.total".to_string(),
                    round_metric(Some(numbers[4]), 1),
                );
            }
            metrics.insert(
                "gpu.temperature".to_string(),
                card.and_then(|card| card.temperature),
            );
            metrics.insert("gpu.power".to_string(), card.and_then(|card| card.power));

            let product = card
                .map(|card| card.product.as_str())
                .filter(|product| !product.is_empty())
                .unwrap_or("NPU");
            let name = format!("{product} · NPU {npu_id} Chip {chip_id}");
            let index = devices.len() as i64;
            devices.push(DeviceInfo {
                index,
                name: name.clone(),
                uuid: Some(format!("npu{npu_id}-chip{chip_id}")),
                detail: cells[1].to_string(),
            });
            samples.push(DeviceSample {
                index,
                name,
                metrics,
            });
        } else {
            current_npu = Some(npu_id.clone());
            let product = head[1..].join(" ");
            let product = product
                .trim_matches(|ch: char| ch == '-' || ch == ' ')
                .to_string();
            let numbers = find_numbers(cells[2]);
            cards.insert(
                npu_id,
                Card {
                    product: if product.is_empty() {
                        "NPU".to_string()
                    } else {
                        product
                    },
                    power: round_metric(numbers.first().copied(), 2),
                    temperature: round_metric(numbers.get(1).copied(), 1),
                },
            );
        }
    }

    Collection {
        devices,
        samples,
        meta: BTreeMap::new(),
    }
}
