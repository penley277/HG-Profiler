"""Transport composition and target validation tests."""

from __future__ import annotations

import unittest

from pydantic import TypeAdapter, ValidationError

from hg_profiler.models import ContainerTarget, LocalTarget, SSHTarget, Target
from hg_profiler.transports import CommandResult, ContainerTransport, target_label

TARGET_ADAPTER = TypeAdapter(Target)


class RecordingTransport:
    description = "fake-local"

    def __init__(self, result: CommandResult | None = None) -> None:
        self.commands: list[str] = []
        self.closed = False
        self.result = result or CommandResult("ok", "", 0)

    async def run(self, command: str, timeout: float = 15.0) -> CommandResult:
        self.commands.append(command)
        return self.result

    async def close(self) -> None:
        self.closed = True


class TransportTest(unittest.IsolatedAsyncioTestCase):
    async def test_local_cancel_terminates_promptly(self):
        import asyncio
        import time

        from hg_profiler.transports import LocalTransport

        transport = LocalTransport()
        task = asyncio.create_task(transport.run("sleep 5"))
        await asyncio.sleep(0.2)
        started = time.monotonic()
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await task
        self.assertLess(time.monotonic() - started, 2.0)

    async def test_container_wraps_command_and_env(self):
        base = RecordingTransport()
        transport = ContainerTransport(
            ContainerTarget(runtime="docker", container="trainer-0"), base
        )
        result = await transport.run("nvidia-smi -L")
        self.assertTrue(result.ok)
        self.assertEqual(len(base.commands), 1)
        self.assertIn("docker exec trainer-0 env LC_ALL=C LANG=C nvidia-smi -L", base.commands[0])
        self.assertEqual(transport.description, "docker:trainer-0@fake-local")
        await transport.close()
        self.assertTrue(base.closed)

    async def test_container_daemon_failure_is_transport_error(self):
        base = RecordingTransport(CommandResult("", "Cannot connect to the Docker daemon", 125))
        transport = ContainerTransport(ContainerTarget(container="missing"), base)
        with self.assertRaises(Exception) as raised:
            await transport.run("nvidia-smi")
        self.assertIn("Docker daemon", str(raised.exception))

    async def test_missing_gpu_tool_is_not_a_transport_error(self):
        base = RecordingTransport(CommandResult("", "nvidia-smi: not found", 127))
        transport = ContainerTransport(ContainerTarget(container="cpu-only"), base)
        result = await transport.run("nvidia-smi -L")
        self.assertEqual(result.code, 127)


class TargetModelTest(unittest.TestCase):
    def test_discriminated_union(self):
        local = TARGET_ADAPTER.validate_python({"kind": "local"})
        self.assertIsInstance(local, LocalTarget)
        ssh = TARGET_ADAPTER.validate_python(
            {"kind": "ssh", "host": "10.0.0.8", "user": "root", "password": "secret"}
        )
        self.assertIsInstance(ssh, SSHTarget)
        self.assertEqual(ssh.password.get_secret_value(), "secret")
        nested = TARGET_ADAPTER.validate_python(
            {
                "kind": "container",
                "runtime": "podman",
                "container": "trainer-0",
                "host": {"kind": "ssh", "host": "10.0.0.8", "user": "root"},
            }
        )
        self.assertIsInstance(nested, ContainerTarget)
        self.assertEqual(target_label(nested), "podman:trainer-0 @ 10.0.0.8")

    def test_container_name_rejects_shell_injection(self):
        with self.assertRaises(ValidationError):
            ContainerTarget(container="x;rm -rf /")
        with self.assertRaises(ValidationError):
            ContainerTarget(container="--rm")

    def test_ssh_host_rejects_whitespace(self):
        with self.assertRaises(ValidationError):
            SSHTarget(host="host name", user="root")


if __name__ == "__main__":
    unittest.main()
