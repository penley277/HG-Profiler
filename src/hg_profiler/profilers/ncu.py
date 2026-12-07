"""NVIDIA Nsight Compute (ncu) runner and raw CSV parser."""

from __future__ import annotations

import csv
import shlex

from ..models import (
    ProfilingPreset,
    ProfilingResult,
    ProfilingSummaryItem,
    ProfilingTable,
)
from ..transports import Transport
from .base import BaseProfilingTool, RunOutcome, combine_log, diagnostic_line

_META_COLUMNS = {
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
}

METRIC_LABELS = {
    "gpu__time_duration.sum": "耗时",
    "gpu__time_duration.avg": "平均耗时",
    "sm__throughput.avg.pct_of_peak_sustained_elapsed": "SM 吞吐",
    "dram__throughput.avg.pct_of_peak_sustained_elapsed": "DRAM 吞吐",
    "lts__throughput.avg.pct_of_peak_sustained_elapsed": "L2 吞吐",
    "l1tex__throughput.avg.pct_of_peak_sustained_elapsed": "L1 吞吐",
    "sm__warps_active.avg.pct_of_peak_sustained_active": "活跃 Warp 占用率",
    "launch__occupancy_limit_registers": "寄存器限制",
    "launch__occupancy_limit_shared_mem": "共享内存限制",
    "launch__occupancy_limit_warps": "Warp 数限制",
    "launch__occupancy_limit_blocks": "Block 数限制",
    "dram__bytes.sum": "DRAM 读写量",
    "lts__t_bytes.sum": "L2 读写量",
    "l1tex__t_bytes.sum": "L1 读写量",
    "sm__cycles_elapsed.avg": "SM 周期",
    "sm__cycles_active.avg": "SM 活跃周期",
}

_UNIT_DISPLAY = {
    "msecond": "ms",
    "usecond": "µs",
    "nsecond": "ns",
    "second": "s",
    "byte": "B",
    "Kbyte": "KiB",
    "Mbyte": "MiB",
    "Gbyte": "GiB",
}

_DURATION_FACTOR_MS = {"ns": 1e-6, "µs": 1e-3, "ms": 1.0, "s": 1000.0}

_PRESETS = {
    "speed-of-light": ProfilingPreset(
        id="speed-of-light",
        label="Speed of Light（推荐）",
        description="耗时与 SM / DRAM / L2 / L1 吞吐占比",
        metrics=[
            "gpu__time_duration.sum",
            "sm__throughput.avg.pct_of_peak_sustained_elapsed",
            "dram__throughput.avg.pct_of_peak_sustained_elapsed",
            "lts__throughput.avg.pct_of_peak_sustained_elapsed",
            "l1tex__throughput.avg.pct_of_peak_sustained_elapsed",
        ],
    ),
    "occupancy": ProfilingPreset(
        id="occupancy",
        label="Occupancy 分析",
        description="活跃 warp 占比与占用率限制因素",
        metrics=[
            "gpu__time_duration.sum",
            "sm__warps_active.avg.pct_of_peak_sustained_active",
            "launch__occupancy_limit_registers",
            "launch__occupancy_limit_shared_mem",
            "launch__occupancy_limit_warps",
            "launch__occupancy_limit_blocks",
        ],
    ),
    "memory": ProfilingPreset(
        id="memory",
        label="访存分析",
        description="DRAM / L2 / L1 访问量与吞吐",
        metrics=[
            "gpu__time_duration.sum",
            "dram__bytes.sum",
            "lts__t_bytes.sum",
            "l1tex__t_bytes.sum",
            "dram__throughput.avg.pct_of_peak_sustained_elapsed",
            "lts__throughput.avg.pct_of_peak_sustained_elapsed",
        ],
    ),
}


class NcuTool(BaseProfilingTool):
    id = "ncu"
    label = "NVIDIA Nsight Compute"
    description = "逐 kernel 采集硬件计数器：吞吐、耗时、占用率与访存，定位算力瓶颈。"
    presets = _PRESETS

    def metrics_for(self, request) -> list[str]:
        if request.metrics:
            return list(request.metrics)
        preset_id = request.preset or "speed-of-light"
        preset = self.presets.get(preset_id)
        if preset is None:
            raise ValueError(f"unknown ncu preset: {preset_id}")
        return list(preset.metrics)

    def build_command(self, request, metrics: list[str]) -> str:
        parts = [
            "ncu",
            "--csv",
            "--page",
            "raw",
            "--target-processes",
            "all",
            "--metrics",
            ",".join(metrics),
            "--launch-count",
            str(request.launch_count),
        ]
        if request.kernel_name:
            parts += ["--kernel-name", f"regex:{request.kernel_name}"]
        prefix = " ".join(shlex.quote(part) for part in parts)
        return f"{prefix} {request.command}"

    async def run(self, transport: Transport, request, job_id: str, emit) -> RunOutcome:
        metrics = self.metrics_for(request)
        command = self.build_command(request, metrics)
        await emit("正在启动 NCU 逐 kernel 计数器采集…")
        result = await transport.run(command, timeout=request.timeout_s)
        await emit("正在解析 NCU CSV 输出…")
        log = combine_log(result)
        parsed = parse_ncu_csv(result.stdout)
        if not parsed.row_count:
            detail = (
                diagnostic_line(result.stderr)
                or diagnostic_line(result.stdout)
                or f"ncu 退出码 {result.code}"
            )
            return RunOutcome(
                result=ProfilingResult(tool=self.id),
                return_code=result.code,
                log=log,
                error=f"NCU 未返回 kernel 数据：{detail}",
            )
        warning = None
        if not result.ok:
            warning = f"ncu 退出码 {result.code}，已展示成功采集到的部分结果。"
        return RunOutcome(
            result=ProfilingResult(
                tool=self.id,
                summary=parsed.summary,
                tables=[parsed.table],
                report_path=None,
            ),
            return_code=result.code,
            log=log,
            error=warning,
        )


class _ParsedNcu:
    def __init__(self, summary, table: ProfilingTable, row_count: int) -> None:
        self.summary = summary
        self.table = table
        self.row_count = row_count


def parse_ncu_csv(output: str) -> _ParsedNcu:
    header: list[str] | None = None
    units: list[str] = []
    records: list[dict[str, str]] = []
    blocks: list[tuple[list[str], list[str], list[dict[str, str]]]] = []

    for row in csv.reader(output.splitlines()):
        if not row or not any(cell.strip() for cell in row):
            continue
        if "Kernel Name" in row:
            if header and records:
                blocks.append((header, units, records))
            header, units, records = row, [], []
            continue
        if header is None or len(row) != len(header):
            continue
        if not row[0].strip() and any(cell.strip() for cell in row[1:]):
            units = row
            continue
        if not row[0].strip().isdigit():
            continue
        records.append(dict(zip(header, row)))
    if header and records:
        blocks.append((header, units, records))

    all_records = [record for _, _, block in blocks for record in block]
    if not all_records:
        return _ParsedNcu([], ProfilingTable(title="Kernel 指标", columns=[], rows=[]), 0)

    header, units, _ = blocks[0]
    metric_columns = [name for name in header if name not in _META_COLUMNS]
    unit_by_metric = {
        name: _UNIT_DISPLAY.get(units[header.index(name)], units[header.index(name)])
        if header.index(name) < len(units)
        else ""
        for name in metric_columns
    }
    columns = ["Kernel", "Grid", "Block"] + [
        _column_label(name, unit_by_metric.get(name, "")) for name in metric_columns
    ]
    rows: list[list[str]] = []
    for record in all_records[:300]:
        row = [
            record.get("Kernel Name", ""),
            record.get("Grid Size", ""),
            record.get("Block Size", ""),
        ]
        for name in metric_columns:
            row.append(_format_value(record.get(name, ""), unit_by_metric.get(name, "")))
        rows.append(row)

    summary = _summary(all_records, metric_columns, unit_by_metric)
    if len(all_records) > len(rows):
        summary.append(ProfilingSummaryItem(label="表格行", value=f"仅显示前 {len(rows)} 行"))
    return _ParsedNcu(
        summary,
        ProfilingTable(title="逐 Kernel 指标", columns=columns, rows=rows),
        len(all_records),
    )


def _column_label(metric: str, unit: str) -> str:
    label = METRIC_LABELS.get(metric, metric)
    return f"{label} ({unit})" if unit else label


def _format_value(value: str, unit: str) -> str:
    raw = (value or "").strip()
    if not raw or raw.upper() in {"N/A", "NA"}:
        return "—"
    try:
        number = float(raw)
    except ValueError:
        return raw
    if unit == "%":
        return f"{number:.1f}"
    if unit in {"ms", "µs", "ns", "s"}:
        return f"{number:,.3f}"
    if unit in {"B", "KiB", "MiB", "GiB"}:
        return f"{number:,.0f}"
    return f"{number:,.3f}".rstrip("0").rstrip(".")


def _summary(
    records: list[dict[str, str]],
    metric_columns: list[str],
    unit_by_metric: dict[str, str],
) -> list[ProfilingSummaryItem]:
    summary = [ProfilingSummaryItem(label="Kernel 数", value=str(len(records)))]
    duration_metric = next(
        (name for name in metric_columns if "duration" in name and name.endswith(".sum")),
        None,
    )
    if duration_metric:
        total_ms = 0.0
        comparable = True
        for record in records:
            unit = unit_by_metric.get(duration_metric, "")
            factor = _DURATION_FACTOR_MS.get(unit)
            value = _to_float(record.get(duration_metric))
            if factor is None or value is None:
                comparable = False
                break
            total_ms += value * factor
        if comparable:
            summary.append(ProfilingSummaryItem(label="GPU 总耗时", value=f"{total_ms:.3f} ms"))

    for needle, label in (
        ("sm__throughput", "SM 吞吐峰值"),
        ("dram__throughput", "DRAM 吞吐峰值"),
    ):
        metric = next((name for name in metric_columns if name.startswith(needle)), None)
        if metric:
            values = [
                value
                for record in records
                if (value := _to_float(record.get(metric))) is not None
            ]
            if values:
                summary.append(
                    ProfilingSummaryItem(label=label, value=f"{max(values):.1f}%")
                )
    return summary


def _to_float(value: str | None) -> float | None:
    if value is None:
        return None
    try:
        return float(value)
    except (TypeError, ValueError):
        return None
