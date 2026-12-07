"""Canonical metric catalog.

Vendor collectors translate their native counters into this shared vocabulary so
the API and the web dashboard stay backend-agnostic.
"""

from __future__ import annotations

from .models import MetricDef

_CATALOG: dict[str, MetricDef] = {
    m.id: m
    for m in (
        MetricDef(
            id="gpu.util",
            label="设备利用率",
            unit="%",
            category="utilization",
            description="计算单元活跃时间占比",
        ),
        MetricDef(
            id="gpu.memory.used",
            label="显存已用",
            unit="MiB",
            category="memory",
            description="设备显存/内存占用",
            higher_is_better=False,
        ),
        MetricDef(
            id="gpu.memory.total",
            label="显存总量",
            unit="MiB",
            category="memory",
            description="设备显存/内存容量",
        ),
        MetricDef(
            id="gpu.memory.util",
            label="显存利用率",
            unit="%",
            category="memory",
            description="显存容量使用百分比",
            higher_is_better=False,
        ),
        MetricDef(
            id="gpu.hbm.used",
            label="HBM 已用",
            unit="MiB",
            category="memory",
            description="高带宽显存占用",
            higher_is_better=False,
        ),
        MetricDef(
            id="gpu.hbm.total",
            label="HBM 总量",
            unit="MiB",
            category="memory",
            description="高带宽显存容量",
        ),
        MetricDef(
            id="gpu.temperature",
            label="温度",
            unit="°C",
            category="thermal",
            description="设备核心温度",
            higher_is_better=False,
        ),
        MetricDef(
            id="gpu.power",
            label="功耗",
            unit="W",
            category="power",
            description="设备实时功耗",
            higher_is_better=False,
        ),
        MetricDef(
            id="gpu.power.limit",
            label="功耗上限",
            unit="W",
            category="power",
            description="设备功耗墙",
        ),
        MetricDef(
            id="gpu.clock.sm",
            label="核心频率",
            unit="MHz",
            category="clock",
            description="计算核心当前频率",
        ),
        MetricDef(
            id="gpu.clock.mem",
            label="显存频率",
            unit="MHz",
            category="clock",
            description="显存/HBM 当前频率",
        ),
        MetricDef(
            id="gpu.bandwidth.util",
            label="带宽利用率",
            unit="%",
            category="bandwidth",
            description="显存控制器/带宽活跃占比",
        ),
        MetricDef(
            id="gpu.fan",
            label="风扇转速",
            unit="%",
            category="thermal",
            description="风扇转速百分比",
            higher_is_better=False,
        ),
    )
}


def get_metric(metric_id: str) -> MetricDef:
    try:
        return _CATALOG[metric_id]
    except KeyError:  # pragma: no cover - programmer error guard
        raise KeyError(f"unknown metric id: {metric_id}") from None


def metric_defs(metric_ids: list[str] | tuple[str, ...]) -> list[MetricDef]:
    return [get_metric(metric_id) for metric_id in metric_ids]


def catalog() -> list[MetricDef]:
    return list(_CATALOG.values())
