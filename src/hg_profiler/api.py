"""FastAPI application: REST control plane, WebSocket stream and static UI."""

from __future__ import annotations

import csv
import datetime as dt
import io
from contextlib import asynccontextmanager
from pathlib import Path

from fastapi import FastAPI, HTTPException, Query, WebSocket, WebSocketDisconnect
from fastapi.responses import FileResponse, JSONResponse, Response
from fastapi.staticfiles import StaticFiles

from .collectors.base import CollectorError, NoCollectorError
from .metrics import catalog
from .models import (
    ProbeResult,
    ProfilingJobInfo,
    ProfilingRequest,
    ProfilingToolSpec,
    SessionConfig,
    SessionCreated,
    SessionInfo,
    Target,
    ToolInfo,
)
from .profilers import catalog as profiling_catalog
from .profilers import detect_tools
from .profilers.base import ToolUnavailableError
from .profilers.jobs import JobNotFound, ProfilingJobManager, TooManyJobsError
from .sessions import BUFFER_SIZE, SessionManager, SessionNotFound
from .transports import TransportError, build_transport

STATIC_DIR = Path(__file__).parent / "web" / "static"
INDEX_FILE = STATIC_DIR / "index.html"


def _probe_error(exc: Exception) -> HTTPException:
    if isinstance(exc, NoCollectorError):
        detail = str(exc)
        if exc.hints:
            detail += " 详情: " + "; ".join(exc.hints)
        return HTTPException(status_code=422, detail=detail)
    if isinstance(exc, (TransportError, CollectorError)):
        return HTTPException(status_code=502, detail=str(exc))
    return HTTPException(status_code=500, detail=f"{type(exc).__name__}: {exc}")


def _job_error(exc: Exception) -> HTTPException:
    if isinstance(exc, JobNotFound):
        return HTTPException(status_code=404, detail="剖析任务不存在")
    if isinstance(exc, (ToolUnavailableError,)):
        return HTTPException(status_code=422, detail=str(exc))
    if isinstance(exc, TooManyJobsError):
        return HTTPException(status_code=429, detail=str(exc))
    if isinstance(exc, TransportError):
        return HTTPException(status_code=502, detail=str(exc))
    return HTTPException(status_code=500, detail=f"{type(exc).__name__}: {exc}")


def create_app(
    manager: SessionManager | None = None,
    profiler_manager: ProfilingJobManager | None = None,
) -> FastAPI:
    session_manager = manager or SessionManager()
    job_manager = profiler_manager or ProfilingJobManager()

    @asynccontextmanager
    async def lifespan(app: FastAPI):
        yield
        await job_manager.shutdown()
        await session_manager.shutdown()

    app = FastAPI(
        title="HG-Profiler",
        version="0.1.0",
        description="跨平台 GPU/NPU 远程性能采集控制面",
        lifespan=lifespan,
    )
    app.state.manager = session_manager
    app.state.profiler_manager = job_manager

    @app.get("/api/health")
    async def health() -> dict:
        return {
            "status": "ok",
            "service": "hg-profiler",
            "version": app.version,
            "sessions": len(session_manager.list()),
            "profiling_jobs": len(job_manager.list()),
        }

    @app.get("/api/metrics")
    async def metrics_catalog():
        return {"metrics": catalog()}

    @app.post("/api/probe", response_model=ProbeResult)
    async def probe(target: Target) -> ProbeResult:
        try:
            return await session_manager.probe(target)
        except (NoCollectorError, TransportError, CollectorError) as exc:
            raise _probe_error(exc) from exc

    @app.get("/api/profilers/catalog", response_model=list[ProfilingToolSpec])
    async def profiler_catalog() -> list[ProfilingToolSpec]:
        return profiling_catalog()

    @app.post("/api/profilers/tools", response_model=list[ToolInfo])
    async def profiler_tools(target: Target) -> list[ToolInfo]:
        transport = build_transport(target)
        try:
            return await detect_tools(transport)
        except TransportError as exc:
            raise HTTPException(status_code=502, detail=str(exc)) from exc
        finally:
            await transport.close()

    @app.post("/api/profilers/jobs", response_model=ProfilingJobInfo, status_code=201)
    async def create_profiling_job(request: ProfilingRequest) -> ProfilingJobInfo:
        try:
            job = await job_manager.start(request)
        except (ToolUnavailableError, TooManyJobsError, TransportError) as exc:
            raise _job_error(exc) from exc
        return job.info()

    @app.get("/api/profilers/jobs", response_model=list[ProfilingJobInfo])
    async def list_profiling_jobs() -> list[ProfilingJobInfo]:
        return job_manager.list()

    @app.get("/api/profilers/jobs/{job_id}", response_model=ProfilingJobInfo)
    async def get_profiling_job(job_id: str) -> ProfilingJobInfo:
        try:
            return job_manager.get(job_id).info()
        except JobNotFound as exc:
            raise _job_error(exc) from exc

    @app.post("/api/profilers/jobs/{job_id}/cancel", response_model=ProfilingJobInfo)
    async def cancel_profiling_job(job_id: str) -> ProfilingJobInfo:
        try:
            job = await job_manager.cancel(job_id)
        except JobNotFound as exc:
            raise _job_error(exc) from exc
        return job.info()

    @app.get("/api/profilers/jobs/{job_id}/export")
    async def export_profiling_job(job_id: str):
        try:
            job = job_manager.get(job_id)
        except JobNotFound as exc:
            raise _job_error(exc) from exc
        return JSONResponse(
            job.info().model_dump(mode="json"),
            headers={
                "Content-Disposition": f'attachment; filename="profiling-{job_id}.json"'
            },
        )

    @app.get("/api/profilers/jobs/{job_id}/log")
    async def profiling_job_log(job_id: str) -> Response:
        try:
            job = job_manager.get(job_id)
        except JobNotFound as exc:
            raise _job_error(exc) from exc
        return Response(
            content=job.info().log or "（暂无日志）",
            media_type="text/plain; charset=utf-8",
            headers={
                "Content-Disposition": f'attachment; filename="profiling-{job_id}.log"'
            },
        )

    @app.post("/api/sessions", response_model=SessionCreated, status_code=201)
    async def create_session(config: SessionConfig) -> SessionCreated:
        try:
            session = await session_manager.start(config)
        except (NoCollectorError, TransportError, CollectorError) as exc:
            raise _probe_error(exc) from exc
        return SessionCreated(
            session=session.info(),
            stream_url=f"/api/sessions/{session.id}/stream",
        )

    @app.get("/api/sessions", response_model=list[SessionInfo])
    async def list_sessions() -> list[SessionInfo]:
        return session_manager.list()

    @app.get("/api/sessions/{session_id}", response_model=SessionInfo)
    async def get_session(session_id: str) -> SessionInfo:
        try:
            return session_manager.get(session_id).info()
        except SessionNotFound as exc:
            raise HTTPException(status_code=404, detail="会话不存在") from exc

    @app.get("/api/sessions/{session_id}/samples")
    async def get_samples(
        session_id: str, limit: int = Query(default=300, ge=0, le=BUFFER_SIZE)
    ):
        try:
            session = session_manager.get(session_id)
        except SessionNotFound as exc:
            raise HTTPException(status_code=404, detail="会话不存在") from exc
        return {
            "session": session.info(),
            "samples": [sample.model_dump(mode="json") for sample in session.recent(limit)],
        }

    @app.post("/api/sessions/{session_id}/stop", response_model=SessionInfo)
    async def stop_session(session_id: str) -> SessionInfo:
        try:
            session = await session_manager.stop(session_id)
        except SessionNotFound as exc:
            raise HTTPException(status_code=404, detail="会话不存在") from exc
        return session.info()

    @app.delete("/api/sessions/{session_id}", status_code=204)
    async def delete_session(session_id: str) -> Response:
        try:
            await session_manager.stop(session_id, remove=True)
        except SessionNotFound as exc:
            raise HTTPException(status_code=404, detail="会话不存在") from exc
        return Response(status_code=204)

    @app.get("/api/sessions/{session_id}/export")
    async def export_session(
        session_id: str, format: str = Query(default="csv", pattern="^(csv|json)$")
    ):
        try:
            session = session_manager.get(session_id)
        except SessionNotFound as exc:
            raise HTTPException(status_code=404, detail="会话不存在") from exc
        info = session.info()
        samples = session.recent(BUFFER_SIZE)
        if format == "json":
            payload = {
                "session": info.model_dump(mode="json"),
                "samples": [sample.model_dump(mode="json") for sample in samples],
            }
            return JSONResponse(
                payload,
                headers={
                    "Content-Disposition": f'attachment; filename="profiler-{session_id}.json"'
                },
            )

        buffer = io.StringIO()
        writer = csv.writer(buffer)
        metric_ids = [metric.id for metric in info.metrics]
        writer.writerow(["timestamp", "iso_time", "device_index", "device_name", *metric_ids])
        for sample in samples:
            iso = dt.datetime.fromtimestamp(sample.ts).isoformat(timespec="milliseconds")
            for device in sample.devices:
                writer.writerow(
                    [
                        f"{sample.ts:.3f}",
                        iso,
                        device.index,
                        device.name,
                        *[
                            "" if device.metrics.get(metric_id) is None else device.metrics[metric_id]
                            for metric_id in metric_ids
                        ],
                    ]
                )
        return Response(
            content=buffer.getvalue(),
            media_type="text/csv; charset=utf-8",
            headers={
                "Content-Disposition": f'attachment; filename="profiler-{session_id}.csv"'
            },
        )

    @app.websocket("/api/sessions/{session_id}/stream")
    async def stream(websocket: WebSocket, session_id: str) -> None:
        await websocket.accept()
        try:
            session = session_manager.get(session_id)
        except SessionNotFound:
            await websocket.send_json({"type": "error", "message": "会话不存在"})
            await websocket.close(code=4404)
            return

        backlog, queue = session.subscribe()
        try:
            await websocket.send_json(
                {
                    "type": "hello",
                    "session": session.info().model_dump(mode="json"),
                    "backlog": [sample.model_dump(mode="json") for sample in backlog],
                }
            )
            while True:
                event = await queue.get()
                if event is None:
                    await websocket.send_json({"type": "status", "status": "stopped"})
                    break
                await websocket.send_json(event)
        except WebSocketDisconnect:
            pass
        finally:
            session.unsubscribe(queue)

    @app.websocket("/api/profilers/jobs/{job_id}/stream")
    async def profiling_stream(websocket: WebSocket, job_id: str) -> None:
        await websocket.accept()
        try:
            job = job_manager.get(job_id)
        except JobNotFound:
            await websocket.send_json({"type": "error", "message": "剖析任务不存在"})
            await websocket.close(code=4404)
            return

        info, queue = job.subscribe()
        try:
            await websocket.send_json(
                {"type": "hello", "job": info.model_dump(mode="json")}
            )
            while True:
                event = await queue.get()
                if event is None:
                    await websocket.send_json({"type": "status", "status": job.status})
                    break
                await websocket.send_json(event)
        except WebSocketDisconnect:
            pass
        finally:
            job.unsubscribe(queue)

    if STATIC_DIR.is_dir():
        app.mount("/static", StaticFiles(directory=STATIC_DIR), name="static")

    @app.get("/", include_in_schema=False)
    async def index():
        if not INDEX_FILE.is_file():
            return Response(
                "前端尚未构建：请在 frontend/ 目录执行 npm install && npm run build",
                status_code=503,
                media_type="text/plain; charset=utf-8",
            )
        return FileResponse(INDEX_FILE)

    return app


app = create_app()
