use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::collectors::{Collection, Collector};
use crate::error::Error;
use crate::models::{DeviceInfo, DeviceSample};
use crate::transport::{CommandResult, Transport};
use crate::util::{first_integer, ratio_percent, round_metric, strip_parens, to_float};

const METRIC_IDS: &[&str] = &[
    "gpu.util",
    "gpu.bandwidth.util",
    "gpu.memory.used",
    "gpu.memory.total",
    "gpu.memory.util",
    "gpu.temperature",
    "gpu.power",
    "gpu.clock.sm",
    "gpu.clock.mem",
    "gpu.fan",
];

const COMMANDS: &[&str] = &["rocm-smi", "hy-smi"];

const SHOW_FLAGS: &str = "--showproductname --showuse --showmemuse --showtemp --showpower \
                         --showclocks --showmeminfo vram --showfan";
const SHOW_FLAGS_SHORT: &str =
    "--showproductname --showuse --showmemuse --showtemp --showpower --showclocks";
const FLAG_SETS: &[&str] = &[SHOW_FLAGS, SHOW_FLAGS_SHORT, ""];

const MIB: f64 = 1024.0 * 1024.0;

pub struct HygonCollector {
    pub command: String,
    pub flags: String,
}

impl HygonCollector {
    fn argv(&self) -> String {
        if self.flags.is_empty() {
            format!("{} --json", self.command)
        } else {
            format!("{} {} --json", self.command, self.flags)
        }
    }
}

impl Collector for HygonCollector {
    fn vendor(&self) -> &'static str {
        "hygon"
    }

    fn vendor_label(&self) -> &'static str {
        "Hygon DCU"
    }

    fn name(&self) -> &'static str {
        "rocm-smi"
    }

    fn metric_ids(&self) -> &'static [&'static str] {
        METRIC_IDS
    }

    fn collect(&self, transport: &dyn Transport) -> Result<Collection, Error> {
        let result = transport.run(&self.argv(), Duration::from_secs(15))?;
        if !result.ok() {
            return Err(Error::Collector(failure(&self.command, &result)));
        }
        if load_cards(&result.stdout).is_empty() {
            return Err(Error::Collector(format!(
                "{} returned no readable DCU cards",
                self.command
            )));
        }
        let mut collection = parse_rocm_json(&result.stdout);
        collection
            .meta
            .insert("tool".to_string(), self.command.clone());
        Ok(collection)
    }
}

pub fn detect(transport: &dyn Transport) -> Result<Option<HygonCollector>, Error> {
    for command in COMMANDS {
        for flags in FLAG_SETS {
            let candidate = HygonCollector {
                command: command.to_string(),
                flags: flags.to_string(),
            };
            let result = transport.run(&candidate.argv(), Duration::from_secs(10))?;
            if result.ok() && !load_cards(&result.stdout).is_empty() {
                return Ok(Some(candidate));
            }
        }
    }
    Ok(None)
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

fn load_cards(output: &str) -> Vec<(String, Map<String, Value>)> {
    let Some(start) = output.find('{') else {
        return Vec::new();
    };
    let Some(end) = output.rfind('}') else {
        return Vec::new();
    };
    if end <= start {
        return Vec::new();
    }
    let Ok(Value::Object(payload)) = serde_json::from_str::<Value>(&output[start..=end]) else {
        return Vec::new();
    };
    payload
        .into_iter()
        .filter(|(key, value)| key.starts_with("card") && value.is_object())
        .filter_map(|(key, value)| match value {
            Value::Object(card) => Some((key, card)),
            _ => None,
        })
        .collect()
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => "None".to_string(),
        other => other.to_string(),
    }
}

/// First value whose key contains every needle (case-insensitive).
fn pick(card: &Map<String, Value>, needles: &[&str]) -> Option<String> {
    let needles: Vec<String> = needles.iter().map(|item| item.to_lowercase()).collect();
    for (key, value) in card {
        let key = key.to_lowercase();
        if needles.iter().all(|needle| key.contains(needle)) {
            return Some(scalar(value));
        }
    }
    None
}

fn vram_bytes(card: &Map<String, Value>, used: bool) -> Option<String> {
    let needle = if used { "used memory" } else { "total memory" };
    for (key, value) in card {
        let key = key.to_lowercase();
        if key.contains("vram") && key.contains(needle) {
            return Some(scalar(value));
        }
    }
    None
}

fn pick_temperature(card: &Map<String, Value>) -> Option<String> {
    pick(card, &["temperature", "edge"]).or_else(|| pick(card, &["temperature"]))
}

fn pick_power(card: &Map<String, Value>) -> Option<String> {
    pick(card, &["average", "power"])
        .or_else(|| pick(card, &["graphics", "power"]))
        .or_else(|| pick(card, &["power"]))
}

fn clock(value: Option<String>) -> Option<f64> {
    value
        .as_deref()
        .and_then(|text| to_float(&strip_parens(text)))
        .map(|number| round_metric(Some(number), 0).unwrap_or(number))
}

pub fn parse_rocm_json(output: &str) -> Collection {
    let cards = load_cards(output);
    let mut ordered = cards;
    ordered.sort_by_key(|(key, _)| (first_integer(key), key.clone()));

    let mut devices = Vec::new();
    let mut samples = Vec::new();

    for (index, (key, card)) in ordered.iter().enumerate() {
        let name = pick(card, &["card", "series"])
            .or_else(|| pick(card, &["card", "model"]))
            .or_else(|| pick(card, &["device", "name"]))
            .unwrap_or_else(|| format!("DCU {index}"));

        let mut used_bytes = vram_bytes(card, true).and_then(|value| to_float(&value));
        if used_bytes.is_none() {
            used_bytes = pick(card, &["vram", "used"]).and_then(|value| to_float(&value));
        }
        let total_bytes = vram_bytes(card, false).and_then(|value| to_float(&value));
        let used = used_bytes.map(|value| round_metric(Some(value / MIB), 1).unwrap());
        let total = total_bytes.map(|value| round_metric(Some(value / MIB), 1).unwrap());

        let mut metrics: BTreeMap<String, Option<f64>> = BTreeMap::new();
        metrics.insert(
            "gpu.util".to_string(),
            round_metric(pick(card, &["gpu", "use"]).as_deref().and_then(to_float), 1),
        );
        metrics.insert(
            "gpu.bandwidth.util".to_string(),
            round_metric(
                pick(card, &["gpu", "memory", "use"])
                    .as_deref()
                    .and_then(to_float),
                1,
            ),
        );
        metrics.insert("gpu.memory.used".to_string(), used);
        metrics.insert("gpu.memory.total".to_string(), total);
        metrics.insert("gpu.memory.util".to_string(), ratio_percent(used, total));
        metrics.insert(
            "gpu.temperature".to_string(),
            round_metric(pick_temperature(card).as_deref().and_then(to_float), 1),
        );
        metrics.insert(
            "gpu.power".to_string(),
            round_metric(pick_power(card).as_deref().and_then(to_float), 2),
        );
        metrics.insert("gpu.clock.sm".to_string(), clock(pick(card, &["sclk"])));
        metrics.insert("gpu.clock.mem".to_string(), clock(pick(card, &["mclk"])));
        metrics.insert(
            "gpu.fan".to_string(),
            round_metric(pick(card, &["fan"]).as_deref().and_then(to_float), 1),
        );

        let index = index as i64;
        devices.push(DeviceInfo {
            index,
            name: name.clone(),
            uuid: pick(card, &["unique", "id"]),
            detail: pick(card, &["pci", "bus"]).unwrap_or_else(|| key.clone()),
        });
        samples.push(DeviceSample {
            index,
            name,
            metrics,
        });
    }

    Collection {
        devices,
        samples,
        meta: BTreeMap::new(),
    }
}
