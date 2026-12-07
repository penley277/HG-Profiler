"""Registered deep-profiling tools."""

from __future__ import annotations

import asyncio

from ..models import ProfilingToolSpec, ToolInfo
from ..transports import Transport
from .base import BaseProfilingTool, ToolUnavailableError
from .ncu import NcuTool
from .nsys import NsysTool

TOOLS: dict[str, BaseProfilingTool] = {
    "ncu": NcuTool(),
    "nsys": NsysTool(),
}


def get_tool(tool_id: str) -> BaseProfilingTool:
    try:
        return TOOLS[tool_id]
    except KeyError:
        raise ToolUnavailableError(f"unknown profiling tool: {tool_id}") from None


def catalog() -> list[ProfilingToolSpec]:
    return [tool.spec() for tool in TOOLS.values()]


async def detect_tools(transport: Transport) -> list[ToolInfo]:
    results = await asyncio.gather(
        *(tool.probe(transport) for tool in TOOLS.values()),
        return_exceptions=True,
    )
    tools: list[ToolInfo] = []
    for tool, result in zip(TOOLS.values(), results):
        if isinstance(result, ToolInfo):
            tools.append(result)
        else:
            tools.append(
                ToolInfo(
                    id=tool.id,
                    label=tool.label,
                    available=False,
                    error=str(result)[:300],
                )
            )
    return tools


__all__ = [
    "TOOLS",
    "BaseProfilingTool",
    "NcuTool",
    "NsysTool",
    "ToolUnavailableError",
    "catalog",
    "detect_tools",
    "get_tool",
]
