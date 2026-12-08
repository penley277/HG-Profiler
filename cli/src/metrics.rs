use crate::models::MetricDef;

/// Canonical metric catalog, mirroring `hg_profiler/metrics.py`.
pub const CATALOG: &[MetricDef] = &[
    MetricDef {
        id: "gpu.util",
        label: "设备利用率",
        unit: "%",
        category: "utilization",
        description: "计算单元活跃时间占比",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.memory.used",
        label: "显存已用",
        unit: "MiB",
        category: "memory",
        description: "设备显存/内存占用",
        higher_is_better: Some(false),
    },
    MetricDef {
        id: "gpu.memory.total",
        label: "显存总量",
        unit: "MiB",
        category: "memory",
        description: "设备显存/内存容量",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.memory.util",
        label: "显存利用率",
        unit: "%",
        category: "memory",
        description: "显存容量使用百分比",
        higher_is_better: Some(false),
    },
    MetricDef {
        id: "gpu.hbm.used",
        label: "HBM 已用",
        unit: "MiB",
        category: "memory",
        description: "高带宽显存占用",
        higher_is_better: Some(false),
    },
    MetricDef {
        id: "gpu.hbm.total",
        label: "HBM 总量",
        unit: "MiB",
        category: "memory",
        description: "高带宽显存容量",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.temperature",
        label: "温度",
        unit: "°C",
        category: "thermal",
        description: "设备核心温度",
        higher_is_better: Some(false),
    },
    MetricDef {
        id: "gpu.power",
        label: "功耗",
        unit: "W",
        category: "power",
        description: "设备实时功耗",
        higher_is_better: Some(false),
    },
    MetricDef {
        id: "gpu.power.limit",
        label: "功耗上限",
        unit: "W",
        category: "power",
        description: "设备功耗墙",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.clock.sm",
        label: "核心频率",
        unit: "MHz",
        category: "clock",
        description: "计算核心当前频率",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.clock.mem",
        label: "显存频率",
        unit: "MHz",
        category: "clock",
        description: "显存/HBM 当前频率",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.bandwidth.util",
        label: "带宽利用率",
        unit: "%",
        category: "bandwidth",
        description: "显存控制器/带宽活跃占比",
        higher_is_better: None,
    },
    MetricDef {
        id: "gpu.fan",
        label: "风扇转速",
        unit: "%",
        category: "thermal",
        description: "风扇转速百分比",
        higher_is_better: Some(false),
    },
];

pub fn get(metric_id: &str) -> Option<&'static MetricDef> {
    CATALOG.iter().find(|metric| metric.id == metric_id)
}

pub fn metric_defs(metric_ids: &[&str]) -> Vec<MetricDef> {
    metric_ids
        .iter()
        .filter_map(|metric_id| get(metric_id).copied())
        .collect()
}
