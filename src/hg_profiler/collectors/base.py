"""Collector contract shared by all hardware backends."""

from __future__ import annotations

import re
from abc import ABC, abstractmethod
from dataclasses import dataclass, field

from ..metrics import metric_defs
from ..models import DeviceInfo, DeviceSample, MetricDef
from ..transports import Transport


class CollectorError(RuntimeError):
    pass


class NoCollectorError(RuntimeError):
    def __init__(self, message: str, hints: list[str] | None = None) -> None:
        super().__init__(message)
        self.hints = hints or []


@dataclass
class Collection:
    devices: list[DeviceInfo]
    samples: list[DeviceSample]
    meta: dict[str, str] = field(default_factory=dict)


class Collector(ABC):
    """A vendor-specific collector that has already passed detection."""

    vendor: str
    vendor_label: str
    name: str
    metric_ids: tuple[str, ...]

    @property
    def metrics(self) -> list[MetricDef]:
        return metric_defs(self.metric_ids)

    @classmethod
    @abstractmethod
    async def detect(cls, transport: Transport) -> "Collector | None":
        """Return an instance when the vendor tooling is reachable, else None."""

    @abstractmethod
    async def collect(self, transport: Transport) -> Collection:
        """Sample every visible device once."""


_NUMBER_RE = re.compile(r"-?\d+(?:\.\d+)?")


def to_float(value: object) -> float | None:
    """Best-effort numeric conversion for vendor text such as '42.5C' or 'N/A'."""
    if value is None:
        return None
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return float(value)
    text = str(value).strip()
    if not text or text.upper() in {"N/A", "NA", "[N/A]", "UNKNOWN", "-", "--"}:
        return None
    match = _NUMBER_RE.search(text)
    if match is None:
        return None
    return float(match.group(0))


def round_metric(value: float | None, digits: int = 1) -> float | None:
    return None if value is None else round(value, digits)


def ratio_percent(used: float | None, total: float | None) -> float | None:
    if used is None or total is None or total <= 0:
        return None
    return round(used / total * 100.0, 1)
