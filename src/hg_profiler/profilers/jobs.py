"""Async profiling jobs with progress fan-out, cancellation and JSON archive."""

from __future__ import annotations

import asyncio
import contextlib
import json
import time
import uuid
from typing import Any

from ..config import data_dir
from ..models import ProfilingJobInfo, ProfilingRequest
from ..transports import Transport, build_transport, target_label
from . import get_tool
from .base import BaseProfilingTool, ToolUnavailableError

MAX_ACTIVE_JOBS = 2
MAX_RETAINED_JOBS = 20
SUBSCRIBER_QUEUE_SIZE = 64


class JobNotFound(KeyError):
    pass


class TooManyJobsError(RuntimeError):
    pass


class ProfilingJob:
    def __init__(
        self,
        request: ProfilingRequest,
        transport: Transport,
        tool: BaseProfilingTool,
    ) -> None:
        self.id = uuid.uuid4().hex[:12]
        self.request = request
        self.transport = transport
        self.tool = tool
        self.created_at = time.time()
        self.started_at: float | None = None
        self.finished_at: float | None = None
        self.status = "running"
        self.stage = "准备采集"
        self.return_code: int | None = None
        self.error: str | None = None
        self.result = None
        self.log = ""
        self.report_path: str | None = None
        self._task: asyncio.Task | None = None
        self._subscribers: set[asyncio.Queue[Any]] = set()

    # ------------------------------------------------------------------ info
    def info(self, *, include_payload: bool = True) -> ProfilingJobInfo:
        end = self.finished_at or time.time()
        elapsed = end - self.started_at if self.started_at else 0.0
        preset = self.request.preset or ("speed-of-light" if self.tool.id == "ncu" else "default")
        return ProfilingJobInfo(
            id=self.id,
            tool=self.tool.id,
            tool_label=self.tool.label,
            target_label=target_label(self.request.target),
            command=self.request.command,
            preset=preset,
            status=self.status,  # type: ignore[arg-type]
            stage=self.stage,
            created_at=self.created_at,
            started_at=self.started_at,
            finished_at=self.finished_at,
            elapsed_s=round(elapsed, 3),
            return_code=self.return_code,
            error=self.error,
            result=self.result if include_payload else None,
            log=self.log if include_payload else "",
            report_path=self.report_path,
        )

    # ------------------------------------------------------------- lifecycle
    async def start(self) -> None:
        self._task = asyncio.create_task(self._run(), name=f"profiling-job-{self.id}")

    async def cancel(self) -> None:
        if self._task is not None and not self._task.done():
            self._task.cancel()
            done, _ = await asyncio.wait({self._task}, timeout=1.5)
            if not done:
                abort = getattr(self.transport, "abort", None)
                if abort is not None:
                    with contextlib.suppress(Exception):
                        await abort()
                done, _ = await asyncio.wait({self._task}, timeout=5.0)
            if not done:
                self.status = "cancelled"
                self.stage = "已取消"
                self.error = self.error or "任务已取消。"
                self._broadcast(
                    {"type": "done", "job": self.info().model_dump(mode="json")}
                )
                self._broadcast(None)
                return
        with contextlib.suppress(asyncio.CancelledError):
            await self._task

    async def _set_stage(self, stage: str) -> None:
        self.stage = stage
        self._broadcast(
            {"type": "progress", "status": self.status, "stage": self.stage}
        )

    async def _run(self) -> None:
        self.status = "running"
        self.started_at = time.time()
        await self._set_stage("正在启动采集…")
        try:
            outcome = await self.tool.run(
                self.transport, self.request, self.id, self._set_stage
            )
            self.return_code = outcome.return_code
            self.log = outcome.log
            self.result = outcome.result
            self.report_path = outcome.result.report_path
            if not outcome.result.tables:
                self.status = "failed"
                self.error = outcome.error or "采集完成但没有可解析的结果表。"
            else:
                self.status = "succeeded"
                self.error = outcome.error
            self.stage = "完成" if self.status == "succeeded" else "失败"
        except asyncio.CancelledError:
            self.status = "cancelled"
            self.error = "任务已取消。"
            self.stage = "已取消"
            raise
        except Exception as exc:  # tool failures become job diagnostics
            self.status = "failed"
            self.error = f"{type(exc).__name__}: {exc}"
            self.stage = "失败"
        finally:
            if self.status == "running":
                self.status = "failed"
                self.error = self.error or "采集意外中止。"
            self.finished_at = time.time()
            with contextlib.suppress(Exception, asyncio.CancelledError):
                await self.transport.close()
            self._persist()
            self._broadcast({"type": "done", "job": self.info().model_dump(mode="json")})
            self._broadcast(None)

    # ------------------------------------------------------------ subscribers
    def subscribe(self) -> tuple[ProfilingJobInfo, asyncio.Queue[Any]]:
        queue: asyncio.Queue[Any] = asyncio.Queue(maxsize=SUBSCRIBER_QUEUE_SIZE)
        self._subscribers.add(queue)
        if self.status != "running":
            queue.put_nowait(None)
        return self.info(), queue

    def unsubscribe(self, queue: asyncio.Queue[Any]) -> None:
        self._subscribers.discard(queue)

    def _broadcast(self, event: dict | None) -> None:
        for queue in list(self._subscribers):
            if event is None:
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
                pass

    # -------------------------------------------------------------- archive
    def _persist(self) -> None:
        try:
            directory = data_dir() / "profiling"
            directory.mkdir(parents=True, exist_ok=True)
            payload = self.info().model_dump(mode="json")
            (directory / f"{self.id}.json").write_text(
                json.dumps(payload, ensure_ascii=False), encoding="utf-8"
            )
        except OSError:
            pass


class ProfilingJobManager:
    def __init__(self) -> None:
        self._jobs: dict[str, ProfilingJob] = {}
        self._lock = asyncio.Lock()

    async def start(
        self,
        request: ProfilingRequest,
        *,
        transport: Transport | None = None,
        tool: BaseProfilingTool | None = None,
    ) -> ProfilingJob:
        tool = tool or get_tool(request.tool)
        transport = transport or build_transport(request.target)
        try:
            info = await tool.probe(transport)
            if not info.available:
                raise ToolUnavailableError(
                    f"{tool.label} 不可用：{info.error or '未安装或无法执行'}"
                )
            async with self._lock:
                active = sum(1 for job in self._jobs.values() if job.status == "running")
                if active >= MAX_ACTIVE_JOBS:
                    raise TooManyJobsError(
                        f"最多同时运行 {MAX_ACTIVE_JOBS} 个剖析任务，请先取消或等待。"
                    )
                self._prune()
                job = ProfilingJob(request, transport, tool)
                self._jobs[job.id] = job
        except BaseException:
            with contextlib.suppress(Exception):
                await transport.close()
            raise
        await job.start()
        return job

    def get(self, job_id: str) -> ProfilingJob:
        try:
            return self._jobs[job_id]
        except KeyError:
            raise JobNotFound(job_id) from None

    def list(self) -> list[ProfilingJobInfo]:
        jobs = sorted(self._jobs.values(), key=lambda job: job.created_at, reverse=True)
        return [job.info(include_payload=False) for job in jobs]

    async def cancel(self, job_id: str) -> ProfilingJob:
        job = self.get(job_id)
        await job.cancel()
        return job

    async def shutdown(self) -> None:
        jobs = list(self._jobs.values())
        self._jobs.clear()
        await asyncio.gather(*(job.cancel() for job in jobs), return_exceptions=True)

    def _prune(self) -> None:
        finished = [
            job
            for job in self._jobs.values()
            if job.status in {"succeeded", "failed", "cancelled"}
        ]
        while len(self._jobs) > MAX_RETAINED_JOBS and finished:
            stale = finished.pop(0)
            self._jobs.pop(stale.id, None)
