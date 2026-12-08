use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use hg_profiler::collectors::ascend::parse_npu_smi;
use hg_profiler::collectors::hygon::parse_rocm_json;
use hg_profiler::collectors::nvidia::{parse_nvidia_csv, FIELDS};
use hg_profiler::collectors::Collector;
use hg_profiler::models::{ProfilingResult, ProfilingSummaryItem};
use hg_profiler::profilers::{ncu, nsys, RecordRequest, ToolId};
use hg_profiler::transport::{
    CommandResult, ContainerTransport, LocalTransport, Transport, TransportError,
};

const NVIDIA_OUTPUT: &str = "\
0, GPU-11111111, NVIDIA GeForce RTX 5090, 580.173.02, 100, 12, 946, 32607, 43, 108.93, 575.00, 2940, 7001, 40
1, GPU-22222222, NVIDIA H100 80GB HBM3, 580.173.02, 0, [N/A], 10, 81559, 30, 70.00, 350.00, 345, 1593, [N/A]
";

const ASCEND_OUTPUT: &str = "\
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
";

const HYGON_OUTPUT: &str = r#"{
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
    "PCI Bus": "0000:C1:00.0"
  },
  "card1": {
    "Card series": "Radeon Instinct MI210",
    "GPU use (%)": "0",
    "GPU memory use (%)": "0",
    "Temperature (Sensor edge) (C)": "N/A",
    "Average Graphics Package Power (W)": "N/A",
    "VRAM Total Memory (B)": "68702699520",
    "VRAM Total Used Memory (B)": "0"
  },
  "system": {"Driver version": "6.1"}
}"#;

const NCU_RAW: &str = r#""ID","Process ID","Process Name","Host Name","Kernel Name","Context","Stream","Block Size","Grid Size","Device","CC","gpu__time_duration.sum","sm__throughput.avg.pct_of_peak_sustained_elapsed"
"","","","","","","","","","","","msecond","%"
"0","3662198","sharedBankConflicts","127.0.0.1","transposeCoalesced(float *, float *, int, int)","1","7","(32, 8, 1)","(256, 256, 1)","0","8.6","1.420832","22.600872"
"#;

const NSYS_STATS: &str = "\
Generating SQLite file /tmp/x.sqlite from /tmp/x.nsys-rep
Processing [/tmp/x.sqlite] with [cuda_api_sum.py]...
Time (%),Total Time (ns),Num Calls,Avg (ns),Med (ns),Min (ns),Max (ns),StdDev (ns),Name
100.0,100120519,1,100120519.0,100120519.0,100120519,100120519,0.0,nanosleep

Processing [/tmp/x.sqlite] with [cuda_gpu_kern_sum.py]...
Time (%),Total Time (ns),Instances,Avg (ns),Med (ns),Min (ns),Max (ns),StdDev (ns),Name
35.2,363913212,16302,22323.2,30032.5,8736,492261,26695.2,\"void mul_mat_vec_q(float const *)\"
12.0,120000000,20,6000000.0,6000000.0,1,2,3.0,\"void other_kernel()\"
";

struct FakeTransport {
    results: RefCell<VecDeque<CommandResult>>,
    commands: Rc<RefCell<Vec<String>>>,
}

impl FakeTransport {
    fn new(results: Vec<CommandResult>) -> (Self, Rc<RefCell<Vec<String>>>) {
        let commands = Rc::new(RefCell::new(Vec::new()));
        (
            Self {
                results: RefCell::new(results.into()),
                commands: commands.clone(),
            },
            commands,
        )
    }
}

impl Transport for FakeTransport {
    fn description(&self) -> String {
        "fake".to_string()
    }

    fn run(&self, command: &str, _timeout: Duration) -> Result<CommandResult, TransportError> {
        self.commands.borrow_mut().push(command.to_string());
        Ok(self
            .results
            .borrow_mut()
            .pop_front()
            .expect("fake transport ran out of results"))
    }
}

fn ok(stdout: &str) -> CommandResult {
    CommandResult {
        stdout: stdout.to_string(),
        stderr: String::new(),
        code: 0,
    }
}

fn summary_map(items: &[ProfilingSummaryItem]) -> std::collections::BTreeMap<String, String> {
    items
        .iter()
        .map(|item| (item.label.clone(), item.value.clone()))
        .collect()
}

fn ncu_request(command: &str) -> RecordRequest {
    RecordRequest {
        tool: ToolId::Ncu,
        command: command.to_string(),
        preset: None,
        metrics: Vec::new(),
        kernel_name: None,
        launch_count: 1,
        timeout_s: 600.0,
        trace: None,
    }
}

fn nsys_request(command: &str) -> RecordRequest {
    RecordRequest {
        tool: ToolId::Nsys,
        command: command.to_string(),
        preset: None,
        metrics: Vec::new(),
        kernel_name: None,
        launch_count: 1,
        timeout_s: 600.0,
        trace: None,
    }
}

#[test]
fn nvidia_parser_matches_vendor_output() {
    let collection = parse_nvidia_csv(NVIDIA_OUTPUT, FIELDS).unwrap();
    assert_eq!(collection.devices.len(), 2);
    let first = &collection.samples[0].metrics;
    assert_eq!(first["gpu.util"], Some(100.0));
    assert_eq!(first["gpu.memory.used"], Some(946.0));
    assert!((first["gpu.memory.util"].unwrap() - 2.9).abs() < 0.1);
    assert_eq!(first["gpu.clock.sm"], Some(2940.0));
    assert_eq!(first["gpu.fan"], Some(40.0));
    assert_eq!(collection.samples[1].metrics["gpu.fan"], None);
    assert_eq!(collection.samples[1].metrics["gpu.bandwidth.util"], None);
    assert_eq!(collection.meta["driver"], "580.173.02");
}

#[test]
fn nvidia_parser_rejects_empty_output() {
    assert!(parse_nvidia_csv("", FIELDS).is_err());
}

#[test]
fn ascend_parser_shares_card_power_across_chips() {
    let collection = parse_npu_smi(ASCEND_OUTPUT);
    assert_eq!(collection.devices.len(), 3);
    assert_eq!(
        collection
            .devices
            .iter()
            .map(|device| device.uuid.as_deref().unwrap())
            .collect::<Vec<_>>(),
        vec!["npu0-chip0", "npu0-chip1", "npu1-chip0"]
    );
    let first = &collection.samples[0].metrics;
    assert_eq!(first["gpu.util"], Some(60.0));
    assert_eq!(first["gpu.hbm.used"], Some(2921.0));
    assert_eq!(first["gpu.hbm.total"], Some(65536.0));
    assert_eq!(first["gpu.temperature"], Some(35.0));
    assert_eq!(first["gpu.power"], Some(91.5));
    assert_eq!(first["gpu.memory.util"], None);
    let last = &collection.samples[2].metrics;
    assert_eq!(last["gpu.temperature"], Some(40.0));
    assert_eq!(last["gpu.power"], Some(70.2));
    assert_eq!(last["gpu.memory.util"], Some(3.1));
}

#[test]
fn hygon_parser_reads_json_units() {
    let collection = parse_rocm_json(HYGON_OUTPUT);
    assert_eq!(collection.devices.len(), 2);
    let metrics = &collection.samples[0].metrics;
    assert_eq!(metrics["gpu.util"], Some(37.0));
    assert_eq!(metrics["gpu.bandwidth.util"], Some(12.0));
    assert_eq!(metrics["gpu.clock.sm"], Some(1100.0));
    assert_eq!(metrics["gpu.temperature"], Some(38.0));
    assert_eq!(collection.devices[0].detail, "0000:C1:00.0");
    assert!((metrics["gpu.memory.total"].unwrap() - 65520.0).abs() < 1.0);
    assert_eq!(collection.samples[1].metrics["gpu.temperature"], None);
}

#[test]
fn hygon_parser_ignores_invalid_json() {
    assert!(parse_rocm_json("rocm-smi: command failed")
        .devices
        .is_empty());
}

#[test]
fn collector_catalogs_expose_at_least_five_metrics() {
    let hygon = hg_profiler::collectors::hygon::HygonCollector {
        command: "rocm-smi".to_string(),
        flags: String::new(),
    };
    let collectors: Vec<&dyn Collector> = vec![
        &hg_profiler::collectors::nvidia::NvidiaCollector,
        &hg_profiler::collectors::ascend::AscendCollector,
        &hygon,
    ];
    for collector in collectors {
        assert!(collector.metric_ids().len() >= 5);
        for metric_id in collector.metric_ids() {
            assert!(hg_profiler::metrics::get(metric_id).is_some());
        }
    }
}

#[test]
fn ncu_parser_formats_table_and_summary() {
    let parsed = ncu::parse_ncu_csv(NCU_RAW);
    assert_eq!(parsed.row_count, 1);
    assert_eq!(
        parsed.table.columns,
        vec!["Kernel", "Grid", "Block", "耗时 (ms)", "SM 吞吐 (%)"]
    );
    assert_eq!(
        parsed.table.rows[0],
        vec![
            "transposeCoalesced(float *, float *, int, int)",
            "(256, 256, 1)",
            "(32, 8, 1)",
            "1.421",
            "22.6"
        ]
    );
    let summary = summary_map(&parsed.summary);
    assert_eq!(summary["Kernel 数"], "1");
    assert_eq!(summary["GPU 总耗时"], "1.421 ms");
    assert_eq!(summary["SM 吞吐峰值"], "22.6%");
}

#[test]
fn ncu_command_quotes_kernel_filter() {
    let mut request = ncu_request("python train.py --steps 2");
    request.kernel_name = Some(".*gemm.*".to_string());
    request.launch_count = 3;
    let command = ncu::build_command(&request, &["gpu__time_duration.sum".to_string()]);
    assert!(command.contains("--page raw"));
    assert!(command.contains("--launch-count 3"));
    assert!(command.contains("--kernel-name 'regex:.*gemm.*'"));
    assert!(command.ends_with("python train.py --steps 2"));
}

#[test]
fn ncu_preset_metrics_and_unknown_preset() {
    let mut request = ncu_request("/bin/true");
    request.preset = Some("memory".to_string());
    let metrics = ncu::metrics_for(&request).unwrap();
    assert!(metrics.contains(&"dram__bytes.sum".to_string()));

    request.preset = Some("missing".to_string());
    assert!(ncu::metrics_for(&request).is_err());
}

#[test]
fn ncu_run_parses_replayed_output() {
    let (transport, _) = FakeTransport::new(vec![ok(NCU_RAW)]);
    let outcome = ncu::run(&transport, &ncu_request("python bench.py"), &mut |_| {}).unwrap();
    assert_eq!(outcome.return_code, 0);
    assert_eq!(outcome.result.tables.len(), 1);
    assert_eq!(outcome.result.tables[0].title, "逐 Kernel 指标");
}

#[test]
fn nsys_parser_handles_multiple_report_blocks() {
    let (tables, summary) = nsys::parse_nsys_stats(NSYS_STATS);
    assert_eq!(
        tables
            .iter()
            .map(|table| table.title.as_str())
            .collect::<Vec<_>>(),
        vec!["CUDA API 汇总", "GPU Kernel 汇总"]
    );
    assert_eq!(tables[1].rows.len(), 2);
    let values = summary_map(&summary);
    assert_eq!(values["Kernel 种类"], "2");
    assert_eq!(values["Kernel 调用"], "16,322");
    assert_eq!(values["GPU 总耗时"], "483.913 ms");
    assert_eq!(values["CUDA API 调用"], "1");
}

#[test]
fn nsys_parser_skips_reports_without_tables() {
    let (tables, summary) = nsys::parse_nsys_stats(
        "Generating SQLite file /tmp/x.sqlite\nSKIPPED: no CUDA kernel data.\n",
    );
    assert!(tables.is_empty());
    assert!(summary.is_empty());
}

#[test]
fn nsys_run_replays_profile_and_stats() {
    let (transport, commands) = FakeTransport::new(vec![ok("Generated report"), ok(NSYS_STATS)]);
    let outcome = nsys::run(
        &transport,
        &nsys_request("python bench.py"),
        "abc123",
        &mut |_| {},
    )
    .unwrap();
    let commands = commands.borrow();
    assert_eq!(commands.len(), 2);
    assert!(commands[0].contains("nsys profile"));
    assert!(commands[1].contains("nsys stats --report cuda_gpu_kern_sum"));
    assert_eq!(outcome.result.tables[0].title, "CUDA API 汇总");
    assert!(outcome
        .result
        .report_path
        .as_deref()
        .unwrap()
        .ends_with(".nsys-rep"));
}

#[test]
fn container_transport_wraps_command_and_env() {
    let (base, commands) = FakeTransport::new(vec![ok("ok")]);
    let transport = ContainerTransport::new(
        "docker".to_string(),
        "trainer-0".to_string(),
        Box::new(base),
    );
    let result = transport
        .run("nvidia-smi -L", Duration::from_secs(1))
        .unwrap();
    assert!(result.ok());
    assert_eq!(
        commands.borrow()[0],
        "docker exec trainer-0 env LC_ALL=C LANG=C nvidia-smi -L"
    );
}

#[test]
fn local_transport_reports_success_and_timeout() {
    let transport = LocalTransport;
    let result = transport.run("printf hi", Duration::from_secs(2)).unwrap();
    assert_eq!(result.stdout, "hi");
    assert!(result.ok());

    let started = Instant::now();
    let result = transport
        .run("sleep 5", Duration::from_millis(200))
        .unwrap();
    assert_eq!(result.code, 124);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn empty_profiling_result_is_serializable() {
    let result = ProfilingResult::empty("ncu");
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["tool"], "ncu");
    assert_eq!(json["report_path"], serde_json::Value::Null);
}
