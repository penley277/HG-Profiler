pub mod ncu;
pub mod nsys;

use std::time::Duration;

use crate::error::Error;
use crate::models::{ProfilingToolSpec, ToolInfo};
use crate::transport::{CommandResult, Transport};
use crate::util::{extract_version, truncate_chars, truncate_tail};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolId {
    Ncu,
    Nsys,
}

impl ToolId {
    pub fn id(self) -> &'static str {
        match self {
            ToolId::Ncu => "ncu",
            ToolId::Nsys => "nsys",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolId::Ncu => "NVIDIA Nsight Compute",
            ToolId::Nsys => "NVIDIA Nsight Systems",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ToolId::Ncu => "逐 kernel 采集硬件计数器：吞吐、耗时、占用率与访存，定位算力瓶颈。",
            ToolId::Nsys => "采集 CUDA / NVTX / OS runtime 时间线，输出 kernel 与 CUDA API 汇总。",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "ncu" => Ok(ToolId::Ncu),
            "nsys" => Ok(ToolId::Nsys),
            other => Err(Error::Usage(format!(
                "unknown profiling tool: {other} (expected ncu or nsys)"
            ))),
        }
    }

    fn presets(self) -> Vec<crate::models::ProfilingPreset> {
        match self {
            ToolId::Ncu => ncu::presets(),
            ToolId::Nsys => nsys::presets(),
        }
    }
}

pub struct RecordRequest {
    pub tool: ToolId,
    pub command: String,
    pub preset: Option<String>,
    pub metrics: Vec<String>,
    pub kernel_name: Option<String>,
    pub launch_count: u32,
    pub timeout_s: f64,
    pub trace: Option<String>,
}

impl RecordRequest {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs_f64(self.timeout_s)
    }

    pub fn effective_preset(&self) -> String {
        self.preset.clone().unwrap_or_else(|| match self.tool {
            ToolId::Ncu => "speed-of-light".to_string(),
            ToolId::Nsys => "default".to_string(),
        })
    }
}

pub struct RunOutcome {
    pub result: crate::models::ProfilingResult,
    pub return_code: i32,
    pub log: String,
    pub error: Option<String>,
}

pub fn catalog() -> Vec<ProfilingToolSpec> {
    [ToolId::Ncu, ToolId::Nsys]
        .into_iter()
        .map(|tool| ProfilingToolSpec {
            id: tool.id(),
            label: tool.label(),
            description: tool.description(),
            presets: tool.presets(),
        })
        .collect()
}

pub fn probe(
    tool: ToolId,
    transport: &dyn Transport,
) -> Result<ToolInfo, crate::transport::TransportError> {
    let result = transport.run(&format!("{} --version", tool.id()), Duration::from_secs(10))?;
    let text = [result.stdout.as_str(), result.stderr.as_str()]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    Ok(if !result.ok() || text.is_empty() {
        ToolInfo {
            id: tool.id(),
            label: tool.label(),
            available: false,
            version: None,
            error: Some(if text.is_empty() {
                format!("exit code {}", result.code)
            } else {
                truncate_chars(text, 300)
            }),
        }
    } else {
        ToolInfo {
            id: tool.id(),
            label: tool.label(),
            available: true,
            version: extract_version(text),
            error: None,
        }
    })
}

pub fn detect_tools(transport: &dyn Transport) -> Vec<ToolInfo> {
    [ToolId::Ncu, ToolId::Nsys]
        .into_iter()
        .map(|tool| match probe(tool, transport) {
            Ok(info) => info,
            Err(error) => ToolInfo {
                id: tool.id(),
                label: tool.label(),
                available: false,
                version: None,
                error: Some(truncate_chars(&error.message, 300)),
            },
        })
        .collect()
}

pub fn run(
    tool: ToolId,
    transport: &dyn Transport,
    request: &RecordRequest,
    job_id: &str,
    emit: &mut dyn FnMut(&str),
) -> Result<RunOutcome, Error> {
    match tool {
        ToolId::Ncu => ncu::run(transport, request, emit),
        ToolId::Nsys => nsys::run(transport, request, job_id, emit),
    }
}

pub fn combine_log(result: &CommandResult, max_chars: usize) -> String {
    let mut parts = Vec::new();
    if !result.stdout.trim().is_empty() {
        parts.push(result.stdout.trim_end().to_string());
    }
    if !result.stderr.trim().is_empty() {
        parts.push(format!("[stderr]\n{}", result.stderr.trim_end()));
    }
    let text = parts.join("\n");
    if text.chars().count() > max_chars {
        format!("... (truncated) ...\n{}", truncate_tail(&text, max_chars))
    } else {
        text
    }
}

/// Pick the most actionable line for an error banner.
pub fn diagnostic_line(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    for marker in [
        "==ERROR==",
        "ERROR",
        "error:",
        "not supported",
        "SKIPPED",
        "failed",
    ] {
        for line in &lines {
            if line.contains(marker) {
                return Some(truncate_chars(line, 400));
            }
        }
    }
    lines.last().map(|line| truncate_chars(line, 400))
}
