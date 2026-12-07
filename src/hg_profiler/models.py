"""Wire-level models shared by the API, collectors and the web client."""

from __future__ import annotations

import re
import time
from typing import Annotated, Literal, Union

from pydantic import BaseModel, Field, SecretStr, field_validator

CONTAINER_RE = r"^[A-Za-z0-9][A-Za-z0-9_.-]*$"


class LocalTarget(BaseModel):
    """Run collector commands on the API server itself."""

    kind: Literal["local"] = "local"


class SSHTarget(BaseModel):
    """Run collector commands on a remote host over SSH."""

    kind: Literal["ssh"] = "ssh"
    host: str = Field(min_length=1, max_length=255)
    port: int = Field(default=22, ge=1, le=65535)
    user: str = Field(min_length=1, max_length=64)
    password: SecretStr | None = None
    key_path: str | None = Field(default=None, max_length=1024)
    key_passphrase: SecretStr | None = None
    strict_host_key: bool = False

    @field_validator("host", "user")
    @classmethod
    def _no_whitespace(cls, value: str) -> str:
        if any(ch.isspace() for ch in value):
            raise ValueError("must not contain whitespace")
        return value


class ContainerTarget(BaseModel):
    """Run collector commands inside a container, optionally on a remote host."""

    kind: Literal["container"] = "container"
    runtime: Literal["docker", "podman"] = "docker"
    container: str = Field(pattern=CONTAINER_RE, max_length=128)
    host: SSHTarget | None = None


Target = Annotated[
    Union[LocalTarget, SSHTarget, ContainerTarget], Field(discriminator="kind")
]


class SessionConfig(BaseModel):
    target: Target
    interval_s: float = Field(default=1.0, ge=0.2, le=60.0)
    label: str = Field(default="", max_length=80)


class MetricDef(BaseModel):
    """A normalized hardware metric exposed by a collector."""

    id: str
    label: str
    unit: str
    category: Literal[
        "utilization", "memory", "thermal", "power", "clock", "bandwidth", "other"
    ]
    description: str = ""
    higher_is_better: bool | None = None


class DeviceInfo(BaseModel):
    index: int
    name: str
    uuid: str | None = None
    detail: str = ""


class DeviceSample(BaseModel):
    index: int
    name: str
    metrics: dict[str, float | None] = Field(default_factory=dict)


class Sample(BaseModel):
    ts: float = Field(default_factory=lambda: time.time())
    devices: list[DeviceSample] = Field(default_factory=list)


class ToolInfo(BaseModel):
    id: str
    label: str
    available: bool
    version: str | None = None
    error: str | None = None


class ProbeResult(BaseModel):
    vendor: str
    vendor_label: str
    collector: str
    target_label: str
    devices: list[DeviceInfo]
    metrics: list[MetricDef]
    meta: dict[str, str] = Field(default_factory=dict)
    sample: Sample | None = None
    tools: list[ToolInfo] = Field(default_factory=list)


class ProfilingPreset(BaseModel):
    id: str
    label: str
    description: str = ""
    metrics: list[str] = Field(default_factory=list)


class ProfilingToolSpec(BaseModel):
    id: str
    label: str
    description: str = ""
    presets: list[ProfilingPreset] = Field(default_factory=list)


class ProfilingRequest(BaseModel):
    target: Target
    tool: Literal["ncu", "nsys"]
    command: str = Field(min_length=1, max_length=4096)
    preset: str | None = Field(default=None, max_length=64)
    metrics: list[str] = Field(default_factory=list, max_length=32)
    kernel_name: str | None = Field(default=None, max_length=256)
    launch_count: int = Field(default=1, ge=1, le=100)
    timeout_s: int = Field(default=600, ge=10, le=3600)

    @field_validator("command", "kernel_name")
    @classmethod
    def _single_line(cls, value: str | None) -> str | None:
        if value is None:
            return None
        if "\x00" in value or "\n" in value or "\r" in value:
            raise ValueError("must be a single line without NUL bytes")
        value = value.strip()
        if not value:
            raise ValueError("must not be empty")
        return value

    @field_validator("metrics")
    @classmethod
    def _metric_names(cls, values: list[str]) -> list[str]:
        for value in values:
            if not re.fullmatch(r"[A-Za-z0-9_.]+", value):
                raise ValueError(f"invalid NCU metric name: {value!r}")
        return values


class ProfilingSummaryItem(BaseModel):
    label: str
    value: str


class ProfilingTable(BaseModel):
    title: str
    columns: list[str]
    rows: list[list[str]] = Field(default_factory=list)


class ProfilingResult(BaseModel):
    tool: str
    summary: list[ProfilingSummaryItem] = Field(default_factory=list)
    tables: list[ProfilingTable] = Field(default_factory=list)
    raw_output: str = ""
    report_path: str | None = None


class ProfilingJobInfo(BaseModel):
    id: str
    tool: str
    tool_label: str
    target_label: str
    command: str
    preset: str
    status: Literal["running", "succeeded", "failed", "cancelled"]
    stage: str = ""
    created_at: float
    started_at: float | None = None
    finished_at: float | None = None
    elapsed_s: float = 0.0
    return_code: int | None = None
    error: str | None = None
    result: ProfilingResult | None = None
    log: str = ""
    report_path: str | None = None


class SessionInfo(BaseModel):
    id: str
    status: Literal["running", "degraded", "stopped", "error"]
    interval_s: float
    created_at: float
    vendor: str
    vendor_label: str
    collector: str
    target_label: str
    label: str = ""
    devices: list[DeviceInfo]
    metrics: list[MetricDef]
    meta: dict[str, str] = Field(default_factory=dict)
    latest: Sample | None = None
    last_error: str | None = None
    sample_count: int = 0


class SessionCreated(BaseModel):
    session: SessionInfo
    stream_url: str
