"""HG-Profiler: cross-vendor GPU/NPU profiling console."""

from __future__ import annotations

import argparse


def main() -> None:
    import uvicorn

    parser = argparse.ArgumentParser(description="跨平台 GPU/NPU 性能采集控制台")
    parser.add_argument("--host", default="127.0.0.1", help="监听地址（默认 127.0.0.1）")
    parser.add_argument("--port", type=int, default=8000, help="监听端口（默认 8000）")
    parser.add_argument("--reload", action="store_true", help="开发模式热重载")
    args = parser.parse_args()

    uvicorn.run(
        "hg_profiler.api:app",
        host=args.host,
        port=args.port,
        reload=args.reload,
        log_level="info",
    )


__all__ = ["main"]
