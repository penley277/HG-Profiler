"""Parser tests using captured vendor output; no GPU hardware required."""

from __future__ import annotations

import json
import unittest
from unittest.mock import patch

from hg_profiler.collectors import COLLECTORS, detect_collector
from hg_profiler.collectors.ascend import parse_npu_smi
from hg_profiler.collectors.base import Collector
from hg_profiler.collectors.hygon import parse_rocm_json
from hg_profiler.collectors.nvidia import parse_nvidia_csv
from hg_profiler.metrics import get_metric
from hg_profiler.transports import TransportError

NVIDIA_OUTPUT = """0, GPU-11111111, NVIDIA GeForce RTX 5090, 580.173.02, 100, 12, 946, 32607, 43, 108.93, 575.00, 2940, 7001, 40
1, GPU-22222222, NVIDIA H100 80GB HBM3, 580.173.02, 0, [N/A], 10, 81559, 30, 70.00, 350.00, 345, 1593, [N/A]
"""

ASCEND_OUTPUT = """
+------------------------------------------------------------------------------------------------+
| npu-smi 24.1.rc2                  Version: 24.1.rc2                                            |
+---------------------------+---------------+----------------------------------------------------+
| NPU   Name                | Health        | Power(W)    Temp(C)           Hugepages-Usage(page)|
| Chip                      | Bus-Id        | AICore(%)   Memory-Usage(MB)  HBM-Usage(MB)        |
+===========================+===============+====================================================+
| 0     910B3               | OK            | 91.5        35                0    / 0             |
| 0                         | 0000:83:00.0  | 60          0    / 0          2921 / 65536         |
| 1                         | 0000:84:00.0  | 40          1024 / 65536      1024 / 32768         |
+===========================+===============+====================================================+
| 1     910B3               | Warning       | 70.2        40                0    / 0             |
| 0                         | 0000:85:00.0  | 5           2048 / 65536      2048 / 32768         |
+===========================+===============+====================================================+
"""

HYGON_OUTPUT = json.dumps(
    {
        "card0": {
            "Card series": "Radeon Instinct MI210",
            "GPU use (%)": "37",
            "GPU memory use (%)": "12",
            "Temperature (Sensor edge) (C)": "38.0",
            "Average Graphics Package Power (W)": "29.0",
            "sclk clock speed:": "(0) 1100Mhz",
            "mclk clock speed:": "1200Mhz",
            "Fan speed (%)": "20",
            "VRAM Total Memory (B)": "68702699520",
            "VRAM Total Used Memory (B)": "135247872",
            "PCI Bus": "0000:C1:00.0",
        },
        "card1": {
            "Card series": "Radeon Instinct MI210",
            "GPU use (%)": "0",
            "GPU memory use (%)": "0",
            "Temperature (Sensor edge) (C)": "N/A",
            "Average Graphics Package Power (W)": "N/A",
            "VRAM Total Memory (B)": "68702699520",
            "VRAM Total Used Memory (B)": "0",
        },
        "system": {"Driver version": "6.1"},
    }
)


class NvidiaParserTest(unittest.TestCase):
    def test_devices_and_metrics(self):
        collection = parse_nvidia_csv(NVIDIA_OUTPUT)
        self.assertEqual(len(collection.devices), 2)
        first = collection.samples[0].metrics
        self.assertEqual(first["gpu.util"], 100.0)
        self.assertEqual(first["gpu.memory.used"], 946.0)
        self.assertAlmostEqual(first["gpu.memory.util"], 2.9, places=1)
        self.assertEqual(first["gpu.clock.sm"], 2940.0)
        self.assertEqual(first["gpu.fan"], 40.0)
        self.assertIsNone(collection.samples[1].metrics["gpu.fan"])
        self.assertIsNone(collection.samples[1].metrics["gpu.bandwidth.util"])

    def test_empty_output_is_rejected(self):
        with self.assertRaises(Exception):
            parse_nvidia_csv("")


class AscendParserTest(unittest.TestCase):
    def test_multiple_chips_share_card_power(self):
        collection = parse_npu_smi(ASCEND_OUTPUT)
        self.assertEqual(len(collection.devices), 3)
        self.assertEqual(
            [device.uuid for device in collection.devices],
            ["npu0-chip0", "npu0-chip1", "npu1-chip0"],
        )
        first = collection.samples[0].metrics
        self.assertEqual(first["gpu.util"], 60.0)
        self.assertEqual(first["gpu.hbm.used"], 2921.0)
        self.assertEqual(first["gpu.hbm.total"], 65536.0)
        self.assertEqual(first["gpu.temperature"], 35.0)
        self.assertEqual(first["gpu.power"], 91.5)
        last = collection.samples[2].metrics
        self.assertEqual(last["gpu.temperature"], 40.0)
        self.assertEqual(last["gpu.power"], 70.2)
        self.assertEqual(last["gpu.memory.util"], 3.1)

    def test_zero_total_memory_has_no_ratio(self):
        collection = parse_npu_smi(ASCEND_OUTPUT)
        self.assertIsNone(collection.samples[0].metrics["gpu.memory.util"])


class HygonParserTest(unittest.TestCase):
    def test_json_metrics_and_units(self):
        collection = parse_rocm_json(HYGON_OUTPUT)
        self.assertEqual(len(collection.devices), 2)
        metrics = collection.samples[0].metrics
        self.assertEqual(metrics["gpu.util"], 37.0)
        self.assertEqual(metrics["gpu.bandwidth.util"], 12.0)
        self.assertEqual(metrics["gpu.clock.sm"], 1100.0)
        self.assertEqual(metrics["gpu.temperature"], 38.0)
        self.assertEqual(collection.devices[0].detail, "0000:C1:00.0")
        self.assertAlmostEqual(metrics["gpu.memory.total"], 65520.0, places=0)
        self.assertIsNone(collection.samples[1].metrics["gpu.temperature"])

    def test_invalid_json_is_empty(self):
        self.assertEqual(parse_rocm_json("rocm-smi: command failed").devices, [])


class CatalogTest(unittest.TestCase):
    def test_three_vendors_and_five_features(self):
        vendors = {collector.vendor for collector in COLLECTORS}
        self.assertEqual(vendors, {"nvidia", "ascend", "hygon"})
        for collector in COLLECTORS:
            self.assertGreaterEqual(
                len(collector.metric_ids),
                5,
                f"{collector.vendor} should expose at least five metrics",
            )
            for metric_id in collector.metric_ids:
                self.assertEqual(get_metric(metric_id).id, metric_id)

    def test_connection_failure_is_not_reported_as_missing_gpu(self):
        class FailingCollector(Collector):
            vendor = "nvidia"
            vendor_label = "NVIDIA"
            name = "fake"
            metric_ids = ("gpu.util",)

            @classmethod
            async def detect(cls, transport):
                raise TransportError("SSH authentication failed")

            async def collect(self, transport):
                raise AssertionError("unreachable")

        with patch("hg_profiler.collectors.COLLECTORS", (FailingCollector,)):
            with self.assertRaises(TransportError) as raised:
                import asyncio

                asyncio.run(detect_collector(object()))
        self.assertIn("SSH authentication failed", str(raised.exception))


if __name__ == "__main__":
    unittest.main()
