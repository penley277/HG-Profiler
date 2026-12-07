"""Huawei Ascend NPU collector backed by ``npu-smi``."""

from __future__ import annotations

import re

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

_BUS_ID_RE = re.compile(r"^[0-9A-Fa-f]{4}:[0-9A-Fa-f]{2}:[0-9A-Fa-f]{2}\.[0-7]$")
_NUMBER_RE = re.compile(r"-?\d+(?:\.\d+)?")


class AscendCollector(Collector):
    vendor = "ascend"
    vendor_label = "Huawei Ascend NPU"
    name = "npu-smi"
    metric_ids = (
        "gpu.util",
        "gpu.memory.used",
        "gpu.memory.total",
        "gpu.memory.util",
        "gpu.hbm.used",
        "gpu.hbm.total",
        "gpu.temperature",
        "gpu.power",
    )

    @classmethod
    async def detect(cls, transport: Transport) -> "AscendCollector | None":
        result = await transport.run("npu-smi info", timeout=10)
        if result.ok and parse_npu_smi(result.stdout).devices:
            return cls()
        return None

    async def collect(self, transport: Transport) -> Collection:
        result = await transport.run("npu-smi info")
        if not result.ok:
            raise CollectorError(_failure(result))
        collection = parse_npu_smi(result.stdout)
        if not collection.devices:
            raise CollectorError("npu-smi info returned no readable NPU rows")
        collection.meta = {"tool": "npu-smi"}
        return collection


def _failure(result: CommandResult) -> str:
    stderr = result.stderr.strip()
    if stderr:
        return f"npu-smi failed (exit {result.code}): {stderr[:400]}"
    return f"npu-smi failed with exit code {result.code}"


def _numbers(text: str) -> list[float]:
    return [float(match.group(0)) for match in _NUMBER_RE.finditer(text)]


def parse_npu_smi(output: str) -> Collection:
    """Parse the ``npu-smi info`` table.

    Layout (abridged)::

        | 0     910B3      | OK           | 93.2  39   0 / 0          |
        | 0                | 0000:C1:00.0 | 0     0 / 0  3115 / 65536 |

    The first row is card level (power/temperature), the second row is a chip
    with utilization and memory. Cards can expose several chips.
    """
    devices: list[DeviceInfo] = []
    samples: list[DeviceSample] = []
    card_rows: dict[str, dict] = {}
    current_npu: str | None = None

    for raw_line in output.splitlines():
        line = raw_line.strip()
        if not line.startswith("|"):
            continue
        cells = [cell.strip() for cell in line.strip("|").split("|")]
        if len(cells) < 3:
            continue
        head = cells[0].split()
        if not head or not head[0].isdigit():
            continue
        npu_id = head[0]

        if _BUS_ID_RE.match(cells[1]):
            chip_id = npu_id
            npu_id = current_npu or npu_id
            card = card_rows.get(npu_id, {})
            chip_numbers = _numbers(cells[2])
            sample_metrics: dict[str, float | None] = {
                "gpu.util": round_metric(chip_numbers[0]) if chip_numbers else None,
            }
            if len(chip_numbers) >= 3:
                memory_used, memory_total = chip_numbers[1], chip_numbers[2]
                sample_metrics["gpu.memory.used"] = round_metric(memory_used)
                sample_metrics["gpu.memory.total"] = round_metric(memory_total)
                sample_metrics["gpu.memory.util"] = ratio_percent(memory_used, memory_total)
            if len(chip_numbers) >= 5:
                hbm_used, hbm_total = chip_numbers[3], chip_numbers[4]
                sample_metrics["gpu.hbm.used"] = round_metric(hbm_used)
                sample_metrics["gpu.hbm.total"] = round_metric(hbm_total)
            sample_metrics["gpu.temperature"] = card.get("temperature")
            sample_metrics["gpu.power"] = card.get("power")

            product = card.get("product") or "NPU"
            index = len(devices)
            name = f"{product} · NPU {npu_id} Chip {chip_id}"
            devices.append(
                DeviceInfo(
                    index=index,
                    name=name,
                    uuid=f"npu{npu_id}-chip{chip_id}",
                    detail=f"{cells[1]}",
                )
            )
            samples.append(DeviceSample(index=index, name=name, metrics=sample_metrics))
        else:
            # Card level row: name in the first cell, power/temp in the third.
            current_npu = npu_id
            product = " ".join(head[1:]) if len(head) > 1 else ""
            card_numbers = _numbers(cells[2])
            card_rows[npu_id] = {
                "product": product.strip("- ") or "NPU",
                "power": round_metric(card_numbers[0], 2) if card_numbers else None,
                "temperature": round_metric(card_numbers[1]) if len(card_numbers) > 1 else None,
            }

    return Collection(devices=devices, samples=samples)
