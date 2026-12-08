pub mod ascend;
pub mod hygon;
pub mod nvidia;

use std::collections::BTreeMap;

use crate::error::Error;
use crate::metrics;
use crate::models::{DeviceInfo, DeviceSample, MetricDef};
use crate::transport::Transport;

pub struct Collection {
    pub devices: Vec<DeviceInfo>,
    pub samples: Vec<DeviceSample>,
    pub meta: BTreeMap<String, String>,
}

pub trait Collector {
    fn vendor(&self) -> &'static str;
    fn vendor_label(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn metric_ids(&self) -> &'static [&'static str];

    fn metrics(&self) -> Vec<MetricDef> {
        metrics::metric_defs(self.metric_ids())
    }

    fn collect(&self, transport: &dyn Transport) -> Result<Collection, Error>;
}

/// Probe every backend in order and return the first match.
pub fn detect_collector(transport: &dyn Transport) -> Result<Box<dyn Collector>, Error> {
    if nvidia::probe(transport)? {
        return Ok(Box::new(nvidia::NvidiaCollector));
    }
    if ascend::probe(transport)? {
        return Ok(Box::new(ascend::AscendCollector));
    }
    if let Some(collector) = hygon::detect(transport)? {
        return Ok(Box::new(collector));
    }
    Err(Error::Collector(format!(
        "未检测到受支持的 GPU/NPU。请在目标环境安装并验证 nvidia-smi / npu-smi / rocm-smi \
         （支持：{} / {} / Hygon DCU）。",
        nvidia::NvidiaCollector.vendor_label(),
        ascend::AscendCollector.vendor_label(),
    )))
}
