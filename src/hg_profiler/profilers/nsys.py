"""NVIDIA Nsight Systems (nsys) runner and stats CSV parser."""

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

_MAX_TABLE_ROWS = 200
_REPORT_PATH_TEMPLATE = "/tmp/hg-profiler-{job_id}"


class NsysTool(BaseProfilingTool):
    id = "nsys"
    label = "NVIDIA Nsight Systems"
    description = "采集 CUDA / NVTX / OS runtime 时间线，输出 kernel 与 CUDA API 汇总。"
    presets = {
        "default": ProfilingPreset(
            id="default",
            label="Kernel + CUDA API 汇总",
            description="trace cuda,nvtx,osrt 并生成两张汇总表",
        )
    }

    async def run(self, transport: Transport, request, job_id: str, emit) -> RunOutcome:
        base = _REPORT_PATH_TEMPLATE.format(job_id=job_id)
        profile_command = " ".join(
            [
                "nsys",
                "profile",
                "--force-overwrite=true",
                "--trace=cuda,nvtx,osrt",
                "--sample=none",
                "--cpuctxsw=none",
                "-o",
                shlex.quote(base),
                request.command,
            ]
        )
        await emit("正在采集 CUDA / NVTX / OS runtime trace…")
        profile = await transport.run(profile_command, timeout=request.timeout_s)
        profile_log = combine_log(profile)

        if profile.code == 124:
            return RunOutcome(
                result=ProfilingResult(tool=self.id),
                return_code=profile.code,
                log=profile_log,
                error="nsys 采集超时，请缩短 workload 或增大超时时间。",
            )

        report_path = f"{base}.nsys-rep"
        await emit("正在生成 nsys 统计报告…")
        stats_command = " ".join(
            [
                "nsys",
                "stats",
                "--report",
                "cuda_gpu_kern_sum",
                "--report",
                "cuda_api_sum",
                "--format",
                "csv",
                shlex.quote(report_path),
            ]
        )
        stats = await transport.run(stats_command, timeout=min(request.timeout_s, 600))
        stats_log = combine_log(stats)
        log = "\n".join(
            part
            for part in (
                "== nsys profile ==\n" + profile_log if profile_log else "",
                "== nsys stats ==\n" + stats_log if stats_log else "",
            )
            if part
        )[:100_000]

        tables, summary = parse_nsys_stats(stats.stdout)
        if not tables:
            detail = (
                diagnostic_line(stats.stderr)
                or diagnostic_line(stats.stdout)
                or diagnostic_line(profile.stderr)
            )
            return RunOutcome(
                result=ProfilingResult(tool=self.id, report_path=report_path),
                return_code=stats.code or profile.code,
                log=log,
                error=(
                    "nsys 未生成可解析的统计表。应用可能没有执行 CUDA kernel，"
                    "或 Nsight Systems 版本不支持当前 GPU。"
                    + (f" 详情：{detail}" if detail else "")
                ),
            )

        warning = None
        if profile.code != 0:
            warning = f"被采集进程退出码 {profile.code}，统计结果仍可用。"
        return RunOutcome(
            result=ProfilingResult(
                tool=self.id,
                summary=summary,
                tables=tables,
                report_path=report_path,
            ),
            return_code=stats.code,
            log=log,
            error=warning,
        )


def parse_nsys_stats(output: str) -> tuple[list[ProfilingTable], list[ProfilingSummaryItem]]:
    rows = list(csv.reader(output.splitlines()))
    tables: list[ProfilingTable] = []
    summary: list[ProfilingSummaryItem] = []
    total_rows = 0
    kernel_kinds = 0
    kernel_instances = 0
    kernel_time_ns = 0.0
    api_calls = 0

    index = 0
    while index < len(rows):
        row = rows[index]
        if not _is_header(row):
            index += 1
            continue
        header = row
        index += 1
        data: list[list[str]] = []
        while index < len(rows):
            candidate = rows[index]
            if (
                not candidate
                or len(candidate) != len(header)
                or _is_header(candidate)
                or not candidate[0].strip()
            ):
                break
            data.append(candidate)
            index += 1

        if not data:
            continue
        total_rows += len(data)
        title = _title_for(header)
        tables.append(
            ProfilingTable(
                title=title,
                columns=header,
                rows=data[:_MAX_TABLE_ROWS],
            )
        )
        if "Instances" in header:
            kernel_kinds += len(data)
            instances_index = header.index("Instances")
            time_index = header.index("Total Time (ns)") if "Total Time (ns)" in header else None
            for item in data:
                kernel_instances += int(float(item[instances_index])) if item[instances_index] else 0
                if time_index is not None and item[time_index]:
                    kernel_time_ns += float(item[time_index])
        elif "Num Calls" in header:
            calls_index = header.index("Num Calls")
            for item in data:
                api_calls += int(float(item[calls_index])) if item[calls_index] else 0

    if kernel_kinds:
        summary.append(ProfilingSummaryItem(label="Kernel 种类", value=str(kernel_kinds)))
        summary.append(ProfilingSummaryItem(label="Kernel 调用", value=f"{kernel_instances:,}"))
        summary.append(
            ProfilingSummaryItem(label="GPU 总耗时", value=f"{kernel_time_ns / 1e6:.3f} ms")
        )
    if api_calls:
        summary.append(ProfilingSummaryItem(label="CUDA API 调用", value=f"{api_calls:,}"))
    if total_rows > sum(len(table.rows) for table in tables):
        summary.append(
            ProfilingSummaryItem(
                label="表格行",
                value=f"每张表仅显示前 {_MAX_TABLE_ROWS} 行",
            )
        )
    return tables, summary


def _is_header(row: list[str]) -> bool:
    return bool(row) and row[0].strip() == "Time (%)" and "Total Time (ns)" in row and "Name" in row


def _title_for(header: list[str]) -> str:
    if "Instances" in header:
        return "GPU Kernel 汇总"
    if "Num Calls" in header:
        return "CUDA API 汇总"
    return "统计汇总"
