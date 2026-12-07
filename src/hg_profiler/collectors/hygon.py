"""Hygon DCU collector backed by ``rocm-smi`` / ``hy-smi`` JSON output."""

from __future__ import annotations

import json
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

_SHOW_FLAGS = (
    "--showproductname --showuse --showmemuse --showtemp --showpower "
    "--showclocks --showmeminfo vram --showfan"
)
_COMMANDS = ("rocm-smi", "hy-smi")
_MIB = 1024.0 * 1024.0
_PAREN_RE = re.compile(r"\([^)]*\)")


class HygonCollector(Collector):
    vendor = "hygon"
    vendor_label = "Hygon DCU"
    name = "rocm-smi"
    metric_ids = (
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
    )

    def __init__(self, command: str, flags: str) -> None:
        self.command = command
        self.flags = flags
        self.name = command

    @classmethod
    async def detect(cls, transport: Transport) -> "HygonCollector | None":
        for command in _COMMANDS:
            for flags in (_SHOW_FLAGS, "--showproductname --showuse --showmemuse --showtemp --showpower --showclocks --json", ""):
                argv = f"{command} {flags} --json".replace("  ", " ").strip()
                result = await transport.run(argv, timeout=10)
                if result.ok and _load_cards(result.stdout):
                    return cls(command, flags)
        return None

    async def collect(self, transport: Transport) -> Collection:
        argv = f"{self.command} {self.flags} --json".replace("  ", " ").strip()
        result = await transport.run(argv)
        if not result.ok:
            raise CollectorError(_failure(self.command, result))
        cards = _load_cards(result.stdout)
        if not cards:
            raise CollectorError(f"{self.command} returned no readable DCU cards")
        collection = parse_rocm_json(result.stdout)
        collection.meta = {"tool": self.command}
        return collection


def _failure(tool: str, result: CommandResult) -> str:
    stderr = result.stderr.strip()
    if stderr:
        return f"{tool} failed (exit {result.code}): {stderr[:400]}"
    return f"{tool} failed with exit code {result.code}"


def _load_cards(output: str) -> dict[str, dict]:
    start, end = output.find("{"), output.rfind("}")
    if start < 0 or end <= start:
        return {}
    try:
        payload = json.loads(output[start : end + 1])
    except json.JSONDecodeError:
        return {}
    if not isinstance(payload, dict):
        return {}
    return {
        key: value
        for key, value in payload.items()
        if key.startswith("card") and isinstance(value, dict)
    }


def _pick(card: dict, *needles: str) -> str | None:
    """Return the first value whose key contains every needle (case-insensitive)."""
    for key, value in card.items():
        lowered = key.lower()
        if all(needle.lower() in lowered for needle in needles):
            return str(value)
    return None


def _vram_bytes(card: dict, used: bool) -> str | None:
    needle = "used memory" if used else "total memory"
    for key, value in card.items():
        lowered = key.lower()
        if "vram" in lowered and needle in lowered:
            return str(value)
    return None


def _pick_temperature(card: dict) -> str | None:
    for needle in ("temperature", "edge"):
        value = _pick(card, "temperature", needle)
        if value is not None:
            return value
    return _pick(card, "temperature")


def _pick_power(card: dict) -> str | None:
    value = _pick(card, "average", "power")
    if value is None:
        value = _pick(card, "graphics", "power")
    if value is None:
        value = _pick(card, "power")
    return value


def _clock(value: str | None) -> float | None:
    if value is None:
        return None
    return round_metric(to_float(_PAREN_RE.sub("", value)), 0)


def _card_sort_key(key: str) -> tuple[int, str]:
    match = re.search(r"(\d+)", key)
    return (int(match.group(1)) if match else 0, key)


def parse_rocm_json(output: str) -> Collection:
    cards = _load_cards(output)
    devices: list[DeviceInfo] = []
    samples: list[DeviceSample] = []

    for index, key in enumerate(sorted(cards, key=_card_sort_key)):
        card = cards[key]
        name = (
            _pick(card, "card", "series")
            or _pick(card, "card", "model")
            or _pick(card, "device", "name")
            or f"DCU {index}"
        )
        used_b = to_float(_vram_bytes(card, used=True))
        total_b = to_float(_vram_bytes(card, used=False))
        if used_b is None:
            used_b = to_float(_pick(card, "vram", "used"))
        used = round_metric(used_b / _MIB) if used_b is not None else None
        total = round_metric(total_b / _MIB) if total_b is not None else None

        metrics = {
            "gpu.util": round_metric(to_float(_pick(card, "gpu", "use"))),
            "gpu.bandwidth.util": round_metric(
                to_float(_pick(card, "gpu", "memory", "use"))
            ),
            "gpu.memory.used": used,
            "gpu.memory.total": total,
            "gpu.memory.util": ratio_percent(used, total),
            "gpu.temperature": round_metric(to_float(_pick_temperature(card))),
            "gpu.power": round_metric(to_float(_pick_power(card)), 2),
            "gpu.clock.sm": _clock(_pick(card, "sclk")),
            "gpu.clock.mem": _clock(_pick(card, "mclk")),
            "gpu.fan": round_metric(to_float(_pick(card, "fan"))),
        }
        devices.append(
            DeviceInfo(
                index=index,
                name=name,
                uuid=_pick(card, "unique", "id"),
                detail=_pick(card, "pci", "bus") or key,
            )
        )
        samples.append(DeviceSample(index=index, name=name, metrics=metrics))

    return Collection(devices=devices, samples=samples)
