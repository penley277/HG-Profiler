"""Runtime configuration."""

from __future__ import annotations

import os
from pathlib import Path


def data_dir() -> Path:
    """Directory for session archives. Override with HG_PROFILER_DATA_DIR."""
    configured = os.environ.get("HG_PROFILER_DATA_DIR")
    if configured:
        return Path(configured).expanduser().resolve()
    state_home = os.environ.get("XDG_STATE_HOME")
    base = Path(state_home).expanduser() if state_home else Path.home() / ".local" / "state"
    return base / "hg-profiler"


def sessions_dir() -> Path:
    path = data_dir() / "sessions"
    path.mkdir(parents=True, exist_ok=True)
    return path
