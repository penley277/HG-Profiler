"""ncu/nsys parsers and profiling job lifecycle tests (no GPU required)."""

from __future__ import annotations

import asyncio
import os
import tempfile
import unittest
from pathlib import Path

from hg_profiler.models import (
    LocalTarget,
    ProfilingPreset,
    ProfilingRequest,
    ProfilingResult,
    ProfilingSummaryItem,
    ProfilingTable,
    ToolInfo,
)
from hg_profiler.profilers.base import BaseProfilingTool, RunOutcome, ToolUnavailableError
from hg_profiler.profilers.jobs import ProfilingJobManager
from hg_profiler.profilers.ncu import NcuTool, parse_ncu_csv
from hg_profiler.profilers.nsys import NsysTool, parse_nsys_stats
from hg_profiler.transports import CommandResult

NCU_RAW = """"ID","Process ID","Process Name","Host Name","Kernel Name","Context","Stream","Block Size","Grid Size","Device","CC","gpu__time_duration.sum","sm__throughput.avg.pct_of_peak_sustained_elapsed"
"","","","","","","","","","","","msecond","%"
"0","3662198","sharedBankConflicts","127.0.0.1","transposeCoalesced(float *, float *, int, int)","1","7","(32, 8, 1)","(256, 256, 1)","0","8.6","1.420832","22.600872"
"""

NSYS_STATS = """Generating SQLite file /tmp/x.sqlite from /tmp/x.nsys-rep
Processing [/tmp/x.sqlite] with [cuda_api_sum.py]...
Time (%),Total Time (ns),Num Calls,Avg (ns),Med (ns),Min (ns),Max (ns),StdDev (ns),Name
100.0,100120519,1,100120519.0,100120519.0,100120519,100120519,0.0,nanosleep

Processing [/tmp/x.sqlite] with [cuda_gpu_kern_sum.py]...
Time (%),Total Time (ns),Instances,Avg (ns),Med (ns),Min (ns),Max (ns),StdDev (ns),Name
35.2,363913212,16302,22323.2,30032.5,8736,492261,26695.2,"void mul_mat_vec_q(float const *)"
12.0,120000000,20,6000000.0,6000000.0,1,2,3.0,"void other_kernel()"
"""


class NcuParserTest(unittest.TestCase):
    def test_raw_page_units_and_summary(self):
        parsed = parse_ncu_csv(NCU_RAW)
        self.assertEqual(parsed.row_count, 1)
        table = parsed.table
        self.assertEqual(
            table.columns, ["Kernel", "Grid", "Block", "耗时 (ms)", "SM 吞吐 (%)"]
        )
        self.assertEqual(
            table.rows[0],
            ["transposeCoalesced(float *, float *, int, int)", "(256, 256, 1)", "(32, 8, 1)", "1.421", "22.6"],
        )
        summary = {item.label: item.value for item in parsed.summary}
        self.assertEqual(summary["Kernel 数"], "1")
        self.assertEqual(summary["GPU 总耗时"], "1.421 ms")
        self.assertEqual(summary["SM 吞吐峰值"], "22.6%")

    def test_command_builds_kernel_filter_and_metrics(self):
        request = ProfilingRequest(
            target=LocalTarget(),
            tool="ncu",
            command="python train.py --steps 2",
            kernel_name=".*gemm.*",
            launch_count=3,
        )
        tool = NcuTool()
        command = tool.build_command(request, ["gpu__time_duration.sum"])
        self.assertIn("--page raw", command)
        self.assertIn("--launch-count 3", command)
        self.assertIn("--kernel-name 'regex:.*gemm.*'", command)
        self.assertTrue(command.endswith("python train.py --steps 2"))

    def test_preset_metrics(self):
        tool = NcuTool()
        request = ProfilingRequest(
            target=LocalTarget(), tool="ncu", command="/bin/true", preset="memory"
        )
        metrics = tool.metrics_for(request)
        self.assertIn("dram__bytes.sum", metrics)
        with self.assertRaises(ValueError):
            tool.metrics_for(
                ProfilingRequest(
                    target=LocalTarget(), tool="ncu", command="/bin/true", preset="missing"
                )
            )


class NsysParserTest(unittest.TestCase):
    def test_multiple_report_blocks(self):
        tables, summary = parse_nsys_stats(NSYS_STATS)
        self.assertEqual([table.title for table in tables], ["CUDA API 汇总", "GPU Kernel 汇总"])
        self.assertEqual(len(tables[1].rows), 2)
        values = {item.label: item.value for item in summary}
        self.assertEqual(values["Kernel 种类"], "2")
        self.assertEqual(values["Kernel 调用"], "16,322")
        self.assertEqual(values["GPU 总耗时"], "483.913 ms")
        self.assertEqual(values["CUDA API 调用"], "1")

    def test_skipped_report_has_no_tables(self):
        tables, summary = parse_nsys_stats(
            "Generating SQLite file /tmp/x.sqlite\nSKIPPED: no CUDA kernel data.\n"
        )
        self.assertEqual(tables, [])
        self.assertEqual(summary, [])


class FakeTransport:
    description = "fake"

    def __init__(self) -> None:
        self.closed = False
        self.commands: list[str] = []

    async def run(self, command: str, timeout: float = 15.0) -> CommandResult:
        self.commands.append(command)
        return CommandResult("", "", 0)

    async def close(self) -> None:
        self.closed = True


class FakeTool(BaseProfilingTool):
    id = "ncu"
    label = "Fake Compute"
    description = "fake"
    presets = {
        "speed-of-light": ProfilingPreset(
            id="speed-of-light", label="SOL", metrics=["gpu__time_duration.sum"]
        )
    }

    def __init__(self, *, available: bool = True, delay: float = 0.0) -> None:
        self.available = available
        self.delay = delay

    async def probe(self, transport) -> ToolInfo:
        return ToolInfo(
            id=self.id,
            label=self.label,
            available=self.available,
            version="2024.1" if self.available else None,
            error=None if self.available else "not installed",
        )

    async def run(self, transport, request, job_id, emit) -> RunOutcome:
        await emit("fake stage")
        if self.delay:
            await asyncio.sleep(self.delay)
        return RunOutcome(
            result=ProfilingResult(
                tool=self.id,
                summary=[ProfilingSummaryItem(label="Kernel 数", value="1")],
                tables=[
                    ProfilingTable(
                        title="逐 Kernel 指标",
                        columns=["Kernel", "耗时 (ms)"],
                        rows=[["fake_kernel", "1.000"]],
                    )
                ],
                report_path="/tmp/fake.nsys-rep",
            ),
            return_code=0,
            log="fake log",
        )


class JobManagerTest(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.previous = os.environ.get("HG_PROFILER_DATA_DIR")
        os.environ["HG_PROFILER_DATA_DIR"] = self.tempdir.name
        self.manager = ProfilingJobManager()

    async def asyncTearDown(self):
        await self.manager.shutdown()
        if self.previous is None:
            os.environ.pop("HG_PROFILER_DATA_DIR", None)
        else:
            os.environ["HG_PROFILER_DATA_DIR"] = self.previous
        self.tempdir.cleanup()

    def request(self, **overrides) -> ProfilingRequest:
        payload = dict(
            target=LocalTarget(),
            tool="ncu",
            command="python bench.py",
            timeout_s=30,
        )
        payload.update(overrides)
        return ProfilingRequest(**payload)

    async def test_job_completes_and_persists(self):
        transport = FakeTransport()
        job = await self.manager.start(
            self.request(), transport=transport, tool=FakeTool()
        )
        await asyncio.wait_for(job._task, timeout=2)
        info = job.info()
        self.assertEqual(info.status, "succeeded")
        self.assertEqual(info.return_code, 0)
        self.assertEqual(info.result.tables[0].rows[0][0], "fake_kernel")
        self.assertTrue(transport.closed)
        archives = list(Path(self.tempdir.name, "profiling").glob("*.json"))
        self.assertEqual(len(archives), 1)
        self.assertIn('"status": "succeeded"', archives[0].read_text(encoding="utf-8"))

    async def test_cancel_running_job(self):
        transport = FakeTransport()
        job = await self.manager.start(
            self.request(), transport=transport, tool=FakeTool(delay=30)
        )
        await asyncio.sleep(0.05)
        await job.cancel()
        info = job.info()
        self.assertEqual(info.status, "cancelled")
        self.assertTrue(transport.closed)

    async def test_unavailable_tool_closes_transport(self):
        transport = FakeTransport()
        with self.assertRaises(ToolUnavailableError):
            await self.manager.start(
                self.request(), transport=transport, tool=FakeTool(available=False)
            )
        self.assertTrue(transport.closed)
        self.assertEqual(self.manager.list(), [])

    async def test_nsys_outcome_uses_real_parser(self):
        """End-to-end runner plumbing with a transport replaying real tool output."""
        class ReplayTransport(FakeTransport):
            async def run(self, command: str, timeout: float = 15.0):
                self.commands.append(command)
                if " stats " in command:
                    return CommandResult(NSYS_STATS, "", 0)
                return CommandResult("Generated report", "", 0)

        transport = ReplayTransport()
        job = await self.manager.start(
            self.request(tool="nsys", command="python bench.py"),
            transport=transport,
            tool=NsysTool(),
        )
        await asyncio.wait_for(job._task, timeout=2)
        info = job.info()
        self.assertEqual(info.status, "succeeded")
        self.assertEqual(len(transport.commands), 3)
        self.assertEqual(transport.commands[0], "nsys --version")
        self.assertIn("nsys profile", transport.commands[1])
        self.assertIn("nsys stats --report cuda_gpu_kern_sum", transport.commands[2])
        self.assertEqual([table.title for table in info.result.tables][0], "CUDA API 汇总")
        self.assertTrue(info.report_path.endswith(".nsys-rep"))


if __name__ == "__main__":
    unittest.main()
