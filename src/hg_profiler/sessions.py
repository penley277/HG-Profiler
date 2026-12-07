"""Sampling sessions: lifecycle, ring buffer, fan-out and on-disk archive."""

from __future__ import annotations

import asyncio
import contextlib
import json
import time
import uuid
from collections import deque
from pathlib import Path
from typing import Any

from .collectors import Collector, NoCollectorError, detect_collector
from .models import (
    DeviceInfo,
    ProbeResult,
    Sample,
    SessionConfig,
    SessionInfo,
)
from .profilers import detect_tools
from .transports import Transport, build_transport, target_label

BUFFER_SIZE = 1200
SUBSCRIBER_QUEUE_SIZE = 256


class SessionNotFound(KeyError):
    pass


class Session:
    def __init__(
        self,
        config: SessionConfig,
        transport: Transport,
        collector: Collector,
        devices: list[DeviceInfo],
        meta: dict[str, str],
        archive: Path,
    ) -> None:
        self.id = uuid.uuid4().hex[:12]
        self.config = config
        self.transport = transport
        self.collector = collector
        self.devices = devices
        self.meta = meta
        self.created_at = time.time()
        self.status = "running"
        self.last_error: str | None = None
        self._samples: deque[Sample] = deque(maxlen=BUFFER_SIZE)
        self._subscribers: set[asyncio.Queue[Any]] = set()
        self._task: asyncio.Task | None = None
        self._archive = archive
        self._archive_file = None
        self._write_meta()

    # ------------------------------------------------------------------ info
    def info(self) -> SessionInfo:
        return SessionInfo(
            id=self.id,
            status=self.status,
            interval_s=self.config.interval_s,
            created_at=self.created_at,
            vendor=self.collector.vendor,
            vendor_label=self.collector.vendor_label,
            collector=self.collector.name,
            target_label=target_label(self.config.target),
            label=self.config.label,
            devices=self.devices,
            metrics=self.collector.metrics,
            meta=self.meta,
            latest=self._samples[-1] if self._samples else None,
            last_error=self.last_error,
            sample_count=len(self._samples),
        )

    def recent(self, limit: int = 300) -> list[Sample]:
        if limit <= 0:
            return []
        return list(self._samples)[-limit:]

    # ------------------------------------------------------------- lifecycle
    async def start(self) -> None:
        self._task = asyncio.create_task(self._loop(), name=f"profiler-session-{self.id}")

    async def stop(self) -> None:
        if self.status != "stopped":
            self.status = "stopped"
        if self._task is not None and not self._task.done():
            self._task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self._task
        self._task = None
        await self.transport.close()
        if self._archive_file is not None:
            with contextlib.suppress(OSError):
                self._archive_file.close()
            self._archive_file = None
        self._broadcast({"type": "status", "status": self.status, "last_error": self.last_error})
        self._broadcast(None)

    async def _loop(self) -> None:
        interval = self.config.interval_s
        failures = 0
        while True:
            started = asyncio.get_running_loop().time()
            try:
                collection = await self.collector.collect(self.transport)
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # vendor tool failures must not kill sampling
                failures += 1
                self.status = "degraded" if failures < 3 else "error"
                self.last_error = f"{type(exc).__name__}: {exc}"
                self._broadcast(
                    {"type": "error", "message": self.last_error, "status": self.status}
                )
                await asyncio.sleep(min(interval * (2 ** min(failures, 4)), 10.0))
                continue

            failures = 0
            recovered = self.status != "running" or self.last_error is not None
            self.last_error = None
            self.status = "running"
            if recovered:
                self._broadcast({"type": "status", "status": "running", "last_error": None})
            self.devices = collection.devices
            sample = Sample(ts=time.time(), devices=collection.samples)
            self._samples.append(sample)
            self._archive_sample(sample)
            self._broadcast({"type": "sample", "sample": sample.model_dump(mode="json")})

            elapsed = asyncio.get_running_loop().time() - started
            await asyncio.sleep(max(0.0, interval - elapsed))

    # ------------------------------------------------------------ subscribers
    def subscribe(self) -> tuple[list[Sample], asyncio.Queue[Any]]:
        """Atomically register a listener and capture the current backlog."""
        queue: asyncio.Queue[Any] = asyncio.Queue(maxsize=SUBSCRIBER_QUEUE_SIZE)
        self._subscribers.add(queue)
        return self.recent(), queue

    def unsubscribe(self, queue: asyncio.Queue[Any]) -> None:
        self._subscribers.discard(queue)

    def _broadcast(self, event: dict | None) -> None:
        for queue in list(self._subscribers):
            if event is None:
                # The stream must always terminate; make room if a client lagged.
                while True:
                    try:
                        queue.put_nowait(None)
                        break
                    except asyncio.QueueFull:
                        with contextlib.suppress(asyncio.QueueEmpty):
                            queue.get_nowait()
                continue
            try:
                queue.put_nowait(event)
            except asyncio.QueueFull:
                # A slow browser only loses intermediate points, never the session.
                pass

    # -------------------------------------------------------------- archive
    def _write_meta(self) -> None:
        payload = {
            "type": "meta",
            "id": self.id,
            "created_at": self.created_at,
            "config": self.config.model_dump(mode="json", exclude={"target"}),
            "target_label": target_label(self.config.target),
            "vendor": self.collector.vendor,
            "collector": self.collector.name,
            "devices": [device.model_dump(mode="json") for device in self.devices],
            "metrics": [metric.model_dump(mode="json") for metric in self.collector.metrics],
        }
        try:
            self._archive.parent.mkdir(parents=True, exist_ok=True)
            self._archive_file = self._archive.open("a", encoding="utf-8", buffering=1)
            self._archive_file.write(json.dumps(payload, ensure_ascii=False) + "\n")
        except OSError:
            self._archive_file = None

    def _archive_sample(self, sample: Sample) -> None:
        if self._archive_file is None:
            return
        try:
            self._archive_file.write(
                json.dumps({"type": "sample", "sample": sample.model_dump(mode="json")}, ensure_ascii=False)
                + "\n"
            )
        except OSError:
            self._archive_file = None


class SessionManager:
    def __init__(self) -> None:
        self._sessions: dict[str, Session] = {}
        self._lock = asyncio.Lock()

    # ----------------------------------------------------------------- probe
    async def probe(self, target) -> ProbeResult:
        transport = build_transport(target)
        try:
            collector = await detect_collector(transport)
            collection, tools = await asyncio.gather(
                collector.collect(transport), detect_tools(transport)
            )
        finally:
            await transport.close()
        sample = Sample(ts=time.time(), devices=collection.samples) if collection.samples else None
        return ProbeResult(
            vendor=collector.vendor,
            vendor_label=collector.vendor_label,
            collector=collector.name,
            target_label=target_label(target),
            devices=collection.devices,
            metrics=collector.metrics,
            meta=collection.meta,
            sample=sample,
            tools=tools,
        )

    # ---------------------------------------------------------------- sessions
    async def start(
        self,
        config: SessionConfig,
        *,
        transport: Transport | None = None,
        collector: Collector | None = None,
    ) -> Session:
        transport = transport or build_transport(config.target)
        try:
            collector = collector or await detect_collector(transport)
            collection = await collector.collect(transport)
        except BaseException:
            await transport.close()
            raise
        if not collection.devices:
            await transport.close()
            raise NoCollectorError(
                f"{collector.vendor_label} 未返回任何设备；采集命令：{collector.name}"
            )

        from .config import sessions_dir

        archive = sessions_dir() / f"{int(time.time())}-{uuid.uuid4().hex[:8]}.jsonl"
        session = Session(
            config=config,
            transport=transport,
            collector=collector,
            devices=collection.devices,
            meta=collection.meta,
            archive=archive,
        )
        async with self._lock:
            self._sessions[session.id] = session
            stopped = [item for item in self._sessions.values() if item.status == "stopped"]
            while len(stopped) > 10:
                stale = stopped.pop(0)
                self._sessions.pop(stale.id, None)
        await session.start()
        return session

    def list(self) -> list[SessionInfo]:
        return [session.info() for session in self._sessions.values()]

    def get(self, session_id: str) -> Session:
        try:
            return self._sessions[session_id]
        except KeyError:
            raise SessionNotFound(session_id) from None

    async def stop(self, session_id: str, *, remove: bool = False) -> Session:
        session = self.get(session_id)
        await session.stop()
        if remove:
            async with self._lock:
                self._sessions.pop(session_id, None)
        return session

    async def shutdown(self) -> None:
        sessions = list(self._sessions.values())
        self._sessions.clear()
        await asyncio.gather(*(session.stop() for session in sessions), return_exceptions=True)
