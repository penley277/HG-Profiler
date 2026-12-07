"""Command transport abstraction.

A transport only knows how to execute a read-only shell command somewhere:
locally, on an SSH host, or inside a container on either. Collectors therefore
contain no connection logic and can be reused across deployment shapes.
"""

from __future__ import annotations

import asyncio
import contextlib
import os
import re
import shlex
import signal
from dataclasses import dataclass
from typing import Protocol

from .models import ContainerTarget, LocalTarget, SSHTarget, Target

DEFAULT_TIMEOUT = 15.0
_ENV_PREFIX = "env LC_ALL=C LANG=C "


class TransportError(RuntimeError):
    pass


@dataclass(frozen=True)
class CommandResult:
    stdout: str
    stderr: str
    code: int

    @property
    def ok(self) -> bool:
        return self.code == 0


def _env_command(command: str) -> str:
    return _ENV_PREFIX + command


async def _terminate(proc: asyncio.subprocess.Process) -> None:
    """Kill a process group and reap it, yielding once so SIGCHLD is processed."""
    if proc.returncode is not None:
        return
    if os.name == "posix":
        with contextlib.suppress(ProcessLookupError, PermissionError):
            os.killpg(proc.pid, signal.SIGKILL)
    with contextlib.suppress(ProcessLookupError):
        proc.kill()
    # Without one loop turn, await proc.wait() has been observed to block until
    # the child would have exited on its own.
    await asyncio.sleep(0)
    with contextlib.suppress(Exception, asyncio.CancelledError):
        await proc.wait()


class Transport(Protocol):
    description: str

    async def run(self, command: str, timeout: float = DEFAULT_TIMEOUT) -> CommandResult:
        ...

    async def abort(self) -> None:
        """Terminate any command currently in flight (best effort)."""

    async def close(self) -> None:
        ...


class LocalTransport:
    def __init__(self) -> None:
        self.description = "local"
        self._procs: set[asyncio.subprocess.Process] = set()

    async def run(self, command: str, timeout: float = DEFAULT_TIMEOUT) -> CommandResult:
        spawn_kwargs: dict = {}
        if os.name == "posix":
            # A profiling tool spawns the workload; kill the whole group on cancel.
            spawn_kwargs["start_new_session"] = True
        proc = await asyncio.create_subprocess_shell(
            _env_command(command),
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
            stdin=asyncio.subprocess.DEVNULL,
            **spawn_kwargs,
        )
        self._procs.add(proc)
        # asyncio.wait() (unlike wait_for(communicate())) delivers cancellation
        # immediately, so a cancelled profiling job can kill the child at once.
        communicate = asyncio.create_task(proc.communicate())
        try:
            done, _ = await asyncio.wait({communicate}, timeout=timeout)
            if communicate not in done:
                await _terminate(proc)
                communicate.cancel()
                with contextlib.suppress(asyncio.CancelledError):
                    await communicate
                return CommandResult("", f"command timed out after {timeout:g}s", 124)
            stdout, stderr = communicate.result()
        except asyncio.CancelledError:
            await _terminate(proc)
            communicate.cancel()
            raise
        finally:
            self._procs.discard(proc)
            if proc.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    proc.kill()
        return CommandResult(
            stdout.decode("utf-8", "replace"),
            stderr.decode("utf-8", "replace"),
            proc.returncode if proc.returncode is not None else 1,
        )

    async def abort(self) -> None:
        procs = list(self._procs)
        for proc in procs:
            await _terminate(proc)
            self._procs.discard(proc)

    async def close(self) -> None:
        return None


class SSHTransport:
    def __init__(self, target: SSHTarget) -> None:
        self.target = target
        self.description = f"{target.user}@{target.host}:{target.port}"
        self._conn = None
        self._lock = asyncio.Lock()

    async def _connect(self):
        if self._conn is not None:
            return self._conn
        try:
            import asyncssh
        except ImportError as exc:  # pragma: no cover - dependency is declared
            raise TransportError("asyncssh is not installed") from exc

        kwargs: dict = {
            "host": self.target.host,
            "port": self.target.port,
            "username": self.target.user,
            "connect_timeout": 10,
        }
        if not self.target.strict_host_key:
            kwargs["known_hosts"] = None
        if self.target.password is not None:
            kwargs["password"] = self.target.password.get_secret_value()
        if self.target.key_path:
            kwargs["client_keys"] = [os.path.expanduser(self.target.key_path)]
            if self.target.key_passphrase is not None:
                kwargs["passphrase"] = self.target.key_passphrase.get_secret_value()
        try:
            self._conn = await asyncssh.connect(**kwargs)
        except Exception as exc:
            message = str(exc)
            if "permission denied" in message.lower():
                endpoint = f"{self.target.user}@{self.target.host}"
                copy_id = (
                    f"ssh-copy-id -p {self.target.port} {endpoint}"
                    if self.target.port != 22
                    else f"ssh-copy-id {endpoint}"
                )
                message += (
                    "。SSH 认证失败：请确认用户名/密码正确，或在“私钥路径”中填写"
                    " API 主机上可读的私钥（例如 ~/.ssh/id_rsa）；也可先执行"
                    f" {copy_id} 将本机公钥写入目标 ~/.ssh/authorized_keys。"
                )
            raise TransportError(
                f"SSH connection to {self.description} failed: {message}"
            ) from exc
        return self._conn

    async def run(self, command: str, timeout: float = DEFAULT_TIMEOUT) -> CommandResult:
        async with self._lock:
            conn = await self._connect()
            try:
                result = await asyncio.wait_for(
                    conn.run(_env_command(command), check=False), timeout=timeout
                )
            except asyncio.TimeoutError:
                return CommandResult("", f"command timed out after {timeout:g}s", 124)
            except Exception as exc:
                self._conn = None
                return CommandResult("", f"SSH command failed: {exc}", 255)
        return CommandResult(result.stdout, result.stderr, result.exit_status)

    async def abort(self) -> None:
        conn = self._conn
        self._conn = None
        if conn is not None:
            with contextlib.suppress(Exception):
                getattr(conn, "abort", conn.close)()

    async def close(self) -> None:
        if self._conn is not None:
            self._conn.close()
            await self._conn.wait_closed()
            self._conn = None


class ContainerTransport:
    """Executes commands inside a container through a base transport."""

    def __init__(self, target: ContainerTarget, base: Transport) -> None:
        self.target = target
        self.base = base
        self.description = f"{target.runtime}:{target.container}@{base.description}"

    async def run(self, command: str, timeout: float = DEFAULT_TIMEOUT) -> CommandResult:
        inner = " ".join(
            [
                self.target.runtime,
                "exec",
                shlex.quote(self.target.container),
                _env_command(command),
            ]
        )
        result = await self.base.run(inner, timeout=timeout)
        if result.code == 125:
            detail = result.stderr.strip() or "container runtime refused the command"
            raise TransportError(
                f"{self.target.runtime} exec {self.target.container} failed: {detail[:400]}"
            )
        if result.code == 127 and re.search(
            rf"\b{self.target.runtime}\b.*(not found|no such file)", result.stderr, re.I
        ):
            raise TransportError(
                f"{self.target.runtime} is not installed on {self.base.description}"
            )
        return result

    async def abort(self) -> None:
        await self.base.abort()

    async def close(self) -> None:
        await self.base.close()


def build_transport(target: Target) -> Transport:
    if isinstance(target, LocalTarget):
        return LocalTransport()
    if isinstance(target, SSHTarget):
        return SSHTransport(target)
    if isinstance(target, ContainerTarget):
        base: Transport = SSHTransport(target.host) if target.host else LocalTransport()
        return ContainerTransport(target, base)
    raise TransportError(f"unsupported target: {target!r}")


def target_label(target: Target) -> str:
    if isinstance(target, LocalTarget):
        return "本地主机"
    if isinstance(target, SSHTarget):
        return f"{target.user}@{target.host}:{target.port}"
    if isinstance(target, ContainerTarget):
        host = target.host.host if target.host else "local"
        return f"{target.runtime}:{target.container} @ {host}"
    return str(target)
