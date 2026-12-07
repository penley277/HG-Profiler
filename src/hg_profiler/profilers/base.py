"""Profiling tool abstraction for deep per-kernel / trace capture.

Unlike the periodic collectors in ``hg_profiler.collectors`` (which sample hardware
counters through vendor SMI tools), a profiling tool wraps a user command with a
profiler and produces a structured report. Tools only depend on ``Transport``,
so ncu/nsys work locally, over SSH and inside containers.
"""

from __future__ import annotations

import re
from abc import ABC, abstractmethod
from collections.abc import Awaitable, Callable
from dataclasses import dataclass

from ..models import ProfilingPreset, ProfilingResult, ProfilingToolSpec, ToolInfo
from ..transports import CommandResult, Transport

Emit = Callable[[str], Awaitable[None]]
_VERSION_RE = re.compile(r"\bversion\b[:\s]+([^\s]+)", re.IGNORECASE)


class ToolUnavailableError(RuntimeError):
    pass


@dataclass
class RunOutcome:
    result: ProfilingResult
    return_code: int
    log: str
    error: str | None = None


class BaseProfilingTool(ABC):
    id: str
    label: str
    description: str
    presets: dict[str, ProfilingPreset]

    @property
    def command(self) -> str:
        return self.id

    def spec(self) -> ProfilingToolSpec:
        return ProfilingToolSpec(
            id=self.id,
            label=self.label,
            description=self.description,
            presets=list(self.presets.values()),
        )

    async def probe(self, transport: Transport) -> ToolInfo:
        result = await transport.run(f"{self.command} --version", timeout=10)
        text = "\n".join(part for part in (result.stdout, result.stderr) if part.strip()).strip()
        if not result.ok or not text:
            detail = text or f"exit code {result.code}"
            return ToolInfo(
                id=self.id,
                label=self.label,
                available=False,
                error=detail[:300],
            )
        match = _VERSION_RE.search(text)
        return ToolInfo(
            id=self.id,
            label=self.label,
            available=True,
            version=(match.group(1) if match else text.splitlines()[0])[:120],
        )

    @abstractmethod
    async def run(
        self, transport: Transport, request, job_id: str, emit: Emit
    ) -> RunOutcome:
        """Execute the profiling workflow and return a normalized result."""


def tail(text: str, max_lines: int = 120, max_chars: int = 12_000) -> str:
    lines = text.strip().splitlines()
    if len(lines) > max_lines:
        omitted = len(lines) - max_lines
        lines = [f"... ({omitted} lines omitted) ...", *lines[-max_lines:]]
    joined = "\n".join(lines)
    if len(joined) > max_chars:
        joined = "..." + joined[-max_chars:]
    return joined


def combine_log(result: CommandResult, max_chars: int = 100_000) -> str:
    parts = []
    if result.stdout.strip():
        parts.append(result.stdout.rstrip())
    if result.stderr.strip():
        parts.append("[stderr]\n" + result.stderr.rstrip())
    text = "\n".join(parts)
    if len(text) > max_chars:
        text = "... (truncated) ...\n" + text[-max_chars:]
    return text


def diagnostic_line(text: str) -> str:
    """Pick the most actionable line for an error banner; full output stays in the log."""
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    for marker in ("==ERROR==", "ERROR", "error:", "not supported", "SKIPPED", "failed"):
        for line in lines:
            if marker in line:
                return line[:400]
    return lines[-1][:400] if lines else ""
