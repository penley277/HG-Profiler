use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "hg-profiler/v1";

/// Wire-level metric definition shared by collectors and JSON output.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct MetricDef {
    pub id: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub higher_is_better: Option<bool>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeviceInfo {
    pub index: i64,
    pub name: String,
    pub uuid: Option<String>,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeviceSample {
    pub index: i64,
    pub name: String,
    pub metrics: BTreeMap<String, Option<f64>>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Sample {
    pub ts: f64,
    pub devices: Vec<DeviceSample>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ToolInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub available: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct ProbeResult {
    pub schema: &'static str,
    pub vendor: String,
    pub vendor_label: String,
    pub collector: String,
    pub target_label: String,
    pub devices: Vec<DeviceInfo>,
    pub metrics: Vec<MetricDef>,
    pub meta: BTreeMap<String, String>,
    pub sample: Option<Sample>,
    pub tools: Vec<ToolInfo>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ProfilingPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub metrics: Vec<&'static str>,
}

#[derive(Serialize, Clone)]
pub struct ProfilingToolSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub presets: Vec<ProfilingPreset>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProfilingSummaryItem {
    pub label: String,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProfilingTable {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProfilingResult {
    pub tool: String,
    pub summary: Vec<ProfilingSummaryItem>,
    pub tables: Vec<ProfilingTable>,
    pub raw_output: String,
    pub report_path: Option<String>,
}

impl ProfilingResult {
    pub fn empty(tool: &str) -> Self {
        Self {
            tool: tool.to_string(),
            summary: Vec::new(),
            tables: Vec::new(),
            raw_output: String::new(),
            report_path: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct JobInfo {
    pub id: String,
    pub tool: String,
    pub tool_label: String,
    pub target_label: String,
    pub command: String,
    pub preset: String,
    pub status: String,
    pub stage: String,
    pub created_at: f64,
    pub started_at: Option<f64>,
    pub finished_at: Option<f64>,
    pub elapsed_s: f64,
    pub return_code: Option<i32>,
    pub error: Option<String>,
    pub result: Option<ProfilingResult>,
    pub log: String,
    pub report_path: Option<String>,
}

/// `record` output keeps the job fields at the top level while pinning the schema.
#[derive(Serialize)]
pub struct JobOutput {
    pub schema: &'static str,
    #[serde(flatten)]
    pub job: JobInfo,
}

#[derive(Serialize)]
pub struct JobsOutput {
    pub schema: &'static str,
    pub jobs: Vec<serde_json::Value>,
}

#[derive(Serialize)]
pub struct ErrorOutput {
    pub schema: &'static str,
    pub error: String,
}

#[derive(Serialize)]
pub struct ToolsOutput {
    pub schema: &'static str,
    pub tools: Vec<ProfilingToolSpec>,
}

#[derive(Serialize)]
pub struct MetricsOutput {
    pub schema: &'static str,
    pub metrics: Vec<MetricDef>,
}
