"""NVIDIA GPU collector backed by ``nvidia-smi``."""

from __future__ import annotations

import csv

from ..models import DeviceInfo, DeviceSample
from ..transports import CommandResult, Transport
from .base import (
    Collection,
    Collector,
    CollectorError,
    ratio_percent,
    round_metric,
    to_float,
)

_FIELDS = (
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
)
# Older drivers do not know every query field; keep a conservative fallback.
_LEGACY_FIELDS = (
    "index",
    "name",
    "uuid",
    "utilization.gpu",
    "memory.used",
    "memory.total",
    "temperature.gpu",
    "power.draw",
    "clocks.sm",
)

_QUERY = [
    "nvidia-smi",
    f"--query-gpu={','.join(_FIELDS)}",
    "--format=csv,noheader,nounits",
]
_LEGACY_QUERY = [
    "nvidia-smi",
    f"--query-gpu={','.join(_LEGACY_FIELDS)}",
    "--format=csv,noheader,nounits",
]


class NvidiaCollector(Collector):
    vendor = "nvidia"
    vendor_label = "NVIDIA GPU"
    name = "nvidia-smi"
    metric_ids = (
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
    )

    @classmethod
    async def detect(cls, transport: Transport) -> "NvidiaCollector | None":
        result = await transport.run("nvidia-smi -L", timeout=8)
        if result.ok and result.stdout.strip():
            return cls()
        return None

    async def collect(self, transport: Transport) -> Collection:
        fields = _FIELDS
        result = await transport.run(" ".join(_QUERY))
        if not result.ok:
            result = await transport.run(" ".join(_LEGACY_QUERY))
            fields = _LEGACY_FIELDS
        if not result.ok:
            raise CollectorError(_failure("nvidia-smi", result))
        return parse_nvidia_csv(result.stdout, fields)


def _failure(tool: str, result: CommandResult) -> str:
    stderr = result.stderr.strip()
    if stderr:
        return f"{tool} failed (exit {result.code}): {stderr[:400]}"
    return f"{tool} failed with exit code {result.code}"


def parse_nvidia_csv(output: str, fields: tuple[str, ...] = _FIELDS) -> Collection:
    devices: list[DeviceInfo] = []
    samples: list[DeviceSample] = []
    driver = ""
    for row in csv.reader(output.splitlines()):
        if not row or not any(cell.strip() for cell in row):
            continue
        row = [cell.strip() for cell in row]
        if len(row) < len(fields):
            continue
        values = dict(zip(fields, row))
        index = int(to_float(values.get("index")) or len(devices))
        uuid = values.get("uuid") or None
        name = values.get("name") or f"GPU {index}"
        driver = values.get("driver_version") or driver
        used = to_float(values.get("memory.used"))
        total = to_float(values.get("memory.total"))
        metrics = {
            "gpu.util": round_metric(to_float(values.get("utilization.gpu"))),
            "gpu.bandwidth.util": round_metric(to_float(values.get("utilization.memory"))),
            "gpu.memory.used": round_metric(used),
            "gpu.memory.total": round_metric(total),
            "gpu.memory.util": ratio_percent(used, total),
            "gpu.temperature": round_metric(to_float(values.get("temperature.gpu"))),
            "gpu.power": round_metric(to_float(values.get("power.draw")), 2),
            "gpu.power.limit": round_metric(to_float(values.get("power.limit")), 2),
            "gpu.clock.sm": round_metric(to_float(values.get("clocks.sm")), 0),
            "gpu.clock.mem": round_metric(to_float(values.get("clocks.mem")), 0),
            "gpu.fan": round_metric(to_float(values.get("fan.speed"))),
        }
        devices.append(DeviceInfo(index=index, name=name, uuid=uuid))
        samples.append(DeviceSample(index=index, name=name, metrics=metrics))
    if not devices:
        raise CollectorError("nvidia-smi returned no readable GPU rows")
    meta = {"tool": "nvidia-smi"}
    if driver:
        meta["driver"] = driver
    return Collection(devices=devices, samples=samples, meta=meta)
