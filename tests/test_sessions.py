"""Session lifecycle tests with an injected fake collector (no GPU needed)."""

from __future__ import annotations

import asyncio
import json
import os
import tempfile
import unittest
from pathlib import Path

from hg_profiler.collectors.base import Collection, Collector
from hg_profiler.models import DeviceInfo, DeviceSample, LocalTarget, SessionConfig
from hg_profiler.sessions import SessionManager
from hg_profiler.transports import CommandResult


class FakeTransport:
    description = "fake"

    def __init__(self) -> None:
        self.closed = False
        self.calls = 0

    async def run(self, command: str, timeout: float = 15.0) -> CommandResult:
        self.calls += 1
        return CommandResult("", "", 0)

    async def close(self) -> None:
        self.closed = True


class FakeCollector(Collector):
    vendor = "nvidia"
    vendor_label = "NVIDIA GPU"
    name = "fake-smi"
    metric_ids = ("gpu.util", "gpu.temperature", "gpu.memory.used", "gpu.power", "gpu.clock.sm")

    def __init__(self) -> None:
        self.tick = 0

    @classmethod
    async def detect(cls, transport):
        return cls()

    async def collect(self, transport):
        self.tick += 1
        name = "Fake GPU 0"
        device = DeviceInfo(index=0, name=name, uuid="GPU-fake")
        sample = DeviceSample(
            index=0,
            name=name,
            metrics={
                "gpu.util": float(self.tick),
                "gpu.temperature": 40.0,
                "gpu.memory.used": 100.0,
                "gpu.power": 50.0,
                "gpu.clock.sm": 1200.0,
            },
        )
        return Collection(devices=[device], samples=[sample], meta={"tool": "fake-smi"})


class SessionLifecycleTest(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.previous = os.environ.get("HG_PROFILER_DATA_DIR")
        os.environ["HG_PROFILER_DATA_DIR"] = self.tempdir.name
        self.manager = SessionManager()
        self.transport = FakeTransport()

    async def asyncTearDown(self):
        await self.manager.shutdown()
        if self.previous is None:
            os.environ.pop("HG_PROFILER_DATA_DIR", None)
        else:
            os.environ["HG_PROFILER_DATA_DIR"] = self.previous
        self.tempdir.cleanup()

    async def test_samples_stream_and_stop(self):
        session = await self.manager.start(
            SessionConfig(target=LocalTarget(), interval_s=0.2, label="test"),
            transport=self.transport,
            collector=FakeCollector(),
        )
        backlog, queue = session.subscribe()
        self.assertEqual(backlog, [])
        await asyncio.sleep(0.55)
        info = session.info()
        self.assertGreaterEqual(info.sample_count, 2)
        self.assertEqual(info.status, "running")
        self.assertEqual(info.metrics[0].id, "gpu.util")
        self.assertEqual(info.devices[0].name, "Fake GPU 0")

        event = await asyncio.wait_for(queue.get(), timeout=2)
        self.assertEqual(event["type"], "sample")
        self.assertIn("gpu.util", event["sample"]["devices"][0]["metrics"])

        stopped = await self.manager.stop(session.id)
        self.assertEqual(stopped.info().status, "stopped")
        self.assertTrue(self.transport.closed)

    async def test_archive_contains_metadata_without_credentials(self):
        session = await self.manager.start(
            SessionConfig(target=LocalTarget(), interval_s=0.2),
            transport=self.transport,
            collector=FakeCollector(),
        )
        await asyncio.sleep(0.3)
        await self.manager.stop(session.id)
        archives = list(Path(self.tempdir.name, "sessions").glob("*.jsonl"))
        self.assertEqual(len(archives), 1)
        lines = archives[0].read_text(encoding="utf-8").splitlines()
        meta = json.loads(lines[0])
        self.assertEqual(meta["type"], "meta")
        self.assertNotIn("target", meta["config"])
        self.assertEqual(meta["vendor"], "nvidia")
        self.assertGreaterEqual(len(lines), 2)
        self.assertEqual(json.loads(lines[1])["type"], "sample")

    async def test_unknown_session_raises(self):
        with self.assertRaises(KeyError):
            self.manager.get("missing")

    async def test_subscribed_queue_receives_stop_sentinel(self):
        session = await self.manager.start(
            SessionConfig(target=LocalTarget(), interval_s=0.2),
            transport=self.transport,
            collector=FakeCollector(),
        )
        _, queue = session.subscribe()
        await asyncio.sleep(0.25)
        await self.manager.stop(session.id)
        saw_sentinel = False
        while not queue.empty():
            if queue.get_nowait() is None:
                saw_sentinel = True
        self.assertTrue(saw_sentinel)


if __name__ == "__main__":
    unittest.main()
