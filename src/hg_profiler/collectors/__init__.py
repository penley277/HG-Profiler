"""Collector registry and vendor detection."""

from __future__ import annotations

import asyncio

from ..transports import Transport, TransportError
from .ascend import AscendCollector
from .base import Collector, Collection, CollectorError, NoCollectorError
from .hygon import HygonCollector
from .nvidia import NvidiaCollector

COLLECTORS: tuple[type[Collector], ...] = (
    NvidiaCollector,
    AscendCollector,
    HygonCollector,
)

_DETECT_COMMANDS = ("nvidia-smi", "npu-smi", "rocm-smi/hy-smi")
_SUPPORTED_VENDORS = ", ".join(collector.vendor_label for collector in COLLECTORS)


async def detect_collector(transport: Transport) -> Collector:
    """Probe every registered backend in order and return the first match."""
    attempts = await asyncio.gather(
        *(collector.detect(transport) for collector in COLLECTORS),
        return_exceptions=True,
    )
    for attempt in attempts:
        if isinstance(attempt, Collector):
            return attempt
    transport_errors = [attempt for attempt in attempts if isinstance(attempt, TransportError)]
    if transport_errors:
        # The vendor probes never ran; report the connection/auth failure instead
        # of misleading the user with "no supported GPU".
        raise transport_errors[0]
    hints: list[str] = []
    for attempt in attempts:
        if isinstance(attempt, BaseException):
            message = str(attempt).strip()
            if message and message not in hints:
                hints.append(message)
    raise NoCollectorError(
        "未检测到受支持的 GPU/NPU。请在目标环境安装并验证 "
        + " / ".join(_DETECT_COMMANDS)
        + f"（支持：{_SUPPORTED_VENDORS}）。",
        hints=hints,
    )


__all__ = [
    "COLLECTORS",
    "AscendCollector",
    "Collection",
    "Collector",
    "CollectorError",
    "HygonCollector",
    "NoCollectorError",
    "NvidiaCollector",
    "detect_collector",
]
