use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};

use error::Error;
use hg_profiler::{collectors, error, metrics, models, profilers, transport, util};
use models::{
    ErrorOutput, JobInfo, JobOutput, JobsOutput, MetricsOutput, ProbeResult, Sample, ToolsOutput,
    SCHEMA,
};
use profilers::{RecordRequest, ToolId};
use transport::{SshTarget, Target};

// ---------------------------------------------------------------- args

struct Cursor {
    items: Vec<String>,
    pos: usize,
}

impl Cursor {
    fn new(items: Vec<String>) -> Self {
        Self { items, pos: 0 }
    }

    fn next(&mut self) -> Option<String> {
        let item = self.items.get(self.pos).cloned();
        if item.is_some() {
            self.pos += 1;
        }
        item
    }

    fn value(&mut self, flag: &str) -> Result<String, Error> {
        self.next()
            .ok_or_else(|| Error::Usage(format!("{flag} requires a value")))
    }

    fn rest(&mut self) -> Vec<String> {
        let rest = self.items[self.pos..].to_vec();
        self.pos = self.items.len();
        rest
    }
}

#[derive(Default)]
struct Common {
    ssh: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    key: Option<String>,
    password: Option<String>,
    passphrase: Option<String>,
    strict_host_key: bool,
    container: Option<String>,
    runtime: Option<String>,
}

impl Common {
    fn has_ssh_extras(&self) -> bool {
        self.port.is_some()
            || self.user.is_some()
            || self.key.is_some()
            || self.password.is_some()
            || self.passphrase.is_some()
            || self.strict_host_key
    }
}

fn parse_common(flag: &str, cursor: &mut Cursor, common: &mut Common) -> Result<bool, Error> {
    match flag {
        "--ssh" => common.ssh = Some(cursor.value("--ssh")?),
        "--port" => {
            let port = cursor.value("--port")?;
            common.port = Some(
                port.parse::<u16>()
                    .map_err(|_| Error::Usage(format!("invalid --port: {port}")))?,
            );
        }
        "--user" => common.user = Some(cursor.value("--user")?),
        "--key" => common.key = Some(cursor.value("--key")?),
        "--password" => common.password = Some(cursor.value("--password")?),
        "--passphrase" => common.passphrase = Some(cursor.value("--passphrase")?),
        "--strict-host-key" => common.strict_host_key = true,
        "--container" => common.container = Some(cursor.value("--container")?),
        "--runtime" => common.runtime = Some(cursor.value("--runtime")?),
        _ => return Ok(false),
    }
    Ok(true)
}

fn build_target(common: Common) -> Result<Target, Error> {
    let runtime = common
        .runtime
        .clone()
        .unwrap_or_else(|| "docker".to_string());
    if runtime != "docker" && runtime != "podman" {
        return Err(Error::Usage(format!(
            "invalid --runtime: {runtime} (expected docker or podman)"
        )));
    }
    if common.container.is_none() && common.runtime.is_some() {
        return Err(Error::Usage("--runtime requires --container".to_string()));
    }
    if common.container.is_none() && common.ssh.is_none() && common.has_ssh_extras() {
        return Err(Error::Usage(
            "SSH options require --ssh user@host".to_string(),
        ));
    }

    if let Some(container) = common.container.clone() {
        validate_container(&container)?;
        let host = match &common.ssh {
            Some(value) => Some(ssh_target(value, &common)?),
            None => None,
        };
        return Ok(Target::Container {
            runtime,
            container,
            host,
        });
    }
    match &common.ssh {
        Some(value) => Ok(Target::Ssh(ssh_target(value, &common)?)),
        None => Ok(Target::Local),
    }
}

fn validate_container(name: &str) -> Result<(), Error> {
    if name.is_empty() || name.chars().count() > 128 {
        return Err(Error::Usage("invalid container name".to_string()));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric()
        || !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    {
        return Err(Error::Usage(format!("invalid container name: {name}")));
    }
    Ok(())
}

fn ssh_target(value: &str, common: &Common) -> Result<SshTarget, Error> {
    let (parsed_user, host_port) = match value.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_string()), host.to_string()),
        None => (None, value.to_string()),
    };
    let (host, parsed_port) = split_host_port(&host_port);
    let user = common
        .user
        .clone()
        .or(parsed_user)
        .or_else(|| std::env::var("USER").ok())
        .filter(|user| !user.is_empty())
        .ok_or_else(|| Error::Usage("SSH user is required (--user)".to_string()))?;
    if host.is_empty() {
        return Err(Error::Usage("SSH host is required".to_string()));
    }
    if host.chars().any(char::is_whitespace) || user.chars().any(char::is_whitespace) {
        return Err(Error::Usage(
            "SSH host and user must not contain whitespace".to_string(),
        ));
    }
    let password = common
        .password
        .clone()
        .or_else(|| std::env::var("HG_PROFILER_SSH_PASSWORD").ok())
        .filter(|value| !value.is_empty());
    let passphrase = common
        .passphrase
        .clone()
        .or_else(|| std::env::var("HG_PROFILER_SSH_PASSPHRASE").ok())
        .filter(|value| !value.is_empty());
    if password.is_some() && passphrase.is_some() {
        return Err(Error::Usage(
            "use either --password or --passphrase, not both".to_string(),
        ));
    }
    Ok(SshTarget {
        host,
        port: common.port.or(parsed_port).unwrap_or(22),
        user,
        password,
        key_path: common.key.clone(),
        key_passphrase: passphrase,
        strict_host_key: common.strict_host_key,
    })
}

fn split_host_port(value: &str) -> (String, Option<u16>) {
    if let Some(rest) = value.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|port| port.parse::<u16>().ok());
            return (host.to_string(), port);
        }
    }
    if let Some((host, port)) = value.rsplit_once(':') {
        if !host.contains(':') {
            if let Ok(port) = port.parse::<u16>() {
                return (host.to_string(), Some(port));
            }
        }
    }
    (value.to_string(), None)
}

// -------------------------------------------------------------- output

fn print_json<T: Serialize>(value: &T, pretty: bool) -> Result<(), Error> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    if pretty {
        serde_json::to_writer_pretty(&mut out, value)?;
    } else {
        serde_json::to_writer(&mut out, value)?;
    }
    writeln!(out)?;
    Ok(())
}

fn print_value(value: &Value, pretty: bool) -> Result<(), Error> {
    print_json(value, pretty)
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn print_help() {
    println!(
        "\
hg-profiler {version}
轻量跨厂商 GPU/NPU 采集与剖析 CLI。

用法:
  hg-profiler <command> [options]

命令:
  probe              探测厂商、设备、指标与 ncu/nsys 可用性
  sample             周期采样并输出 NDJSON 事件流
  record <tool>      包装 workload 运行 ncu / nsys 并输出结构化结果
  metrics            输出归一化指标目录
  tools              输出 ncu / nsys 预设目录
  jobs list|get      读取本地剖析任务归档
  version            打印版本

目标 (默认本地):
  --ssh user@host[:port]   通过系统 ssh 在远端执行（需已配置密钥或 ssh-agent）
  --port PORT              SSH 端口
  --user USER              SSH 用户
  --key PATH               SSH 私钥路径
  --password VALUE         SSH 密码（需要 sshpass；也可用 HG_PROFILER_SSH_PASSWORD）
  --passphrase VALUE       私钥口令（需要 sshpass；也可用 HG_PROFILER_SSH_PASSPHRASE）
  --strict-host-key        启用 known_hosts 严格校验（默认关闭）
  --container NAME         在容器内执行（docker/podman exec）
  --runtime docker|podman  容器运行时（默认 docker）

通用:
  --json                   输出 JSON
  --pretty                 缩进 JSON
  -h, --help               显示帮助
  -V, --version            显示版本

sample:
  --interval SECS          采样间隔（0.2-60，默认 1）
  --duration SECS          总时长（0 表示直到中断，默认 10）
  --count N                最多采样 N 次
  --format jsonl|text      输出格式（默认 jsonl）
  --out FILE               写入 NDJSON 归档（覆盖已有文件）

record:
  --command CMD            以 shell 命令包装 workload
  -- <argv...>             以参数形式包装 workload（自动做 shell 引用）
  --preset ID              ncu: speed-of-light|occupancy|memory, nsys: default
  --metrics A,B            ncu 自定义指标（逗号分隔）
  --kernel REGEX           ncu kernel 过滤
  --launch-count N         ncu 每个 kernel 采集次数（默认 1）
  --trace LIST             nsys trace 集合（默认 cuda,nvtx,osrt）
  --timeout SECS           workload 超时（10-3600，默认 600）
  --no-save                不写入任务归档

退出码:
  0 成功  2 参数错误  3 目标不可达  4 工具不可用  5 剖析失败  124 超时  130 中断
",
        version = env!("CARGO_PKG_VERSION")
    );
}

fn print_version() {
    println!("hg-profiler {}", env!("CARGO_PKG_VERSION"));
}

// -------------------------------------------------------------- probing

fn cmd_probe(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut common = Common::default();
    let mut json_output = false;
    let mut pretty = false;

    while let Some(arg) = cursor.next() {
        if parse_common(&arg, &mut cursor, &mut common)? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--json" => json_output = true,
            "--pretty" => pretty = true,
            other => {
                return Err(Error::Usage(format!("unexpected argument: {other}")));
            }
        }
    }

    let target = build_target(common)?;
    let transport = target.build();
    let collector = collectors::detect_collector(&*transport)?;
    let collection = collector.collect(&*transport)?;
    if collection.devices.is_empty() {
        return Err(Error::Collector(format!(
            "{} 未返回任何设备；采集命令：{}",
            collector.vendor_label(),
            collector.name()
        )));
    }
    let tools = profilers::detect_tools(&*transport);
    let sample = if collection.samples.is_empty() {
        None
    } else {
        Some(Sample {
            ts: now(),
            devices: collection.samples.clone(),
        })
    };
    let result = ProbeResult {
        schema: SCHEMA,
        vendor: collector.vendor().to_string(),
        vendor_label: collector.vendor_label().to_string(),
        collector: collector.name().to_string(),
        target_label: target.label(),
        devices: collection.devices.clone(),
        metrics: collector.metrics(),
        meta: collection.meta.clone(),
        sample,
        tools,
    };

    if json_output {
        print_json(&result, pretty)?;
    } else {
        println!("vendor: {} ({})", result.vendor_label, result.vendor);
        println!("collector: {}", result.collector);
        println!("target: {}", result.target_label);
        println!("devices:");
        for device in &result.devices {
            match &device.uuid {
                Some(uuid) => println!("  {}  {}  [{}]", device.index, device.name, uuid),
                None => println!("  {}  {}", device.index, device.name),
            }
        }
        println!(
            "metrics: {}",
            result
                .metrics
                .iter()
                .map(|metric| metric.id)
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("tools:");
        for tool in &result.tools {
            if tool.available {
                println!(
                    "  {}  {}",
                    tool.id,
                    tool.version.as_deref().unwrap_or("available")
                );
            } else {
                println!(
                    "  {}  unavailable: {}",
                    tool.id,
                    tool.error.as_deref().unwrap_or("unknown error")
                );
            }
        }
    }
    Ok(0)
}

// -------------------------------------------------------------- sampling

enum SampleFormat {
    Jsonl,
    Text,
}

fn cmd_sample(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut common = Common::default();
    let mut interval = 1.0f64;
    let mut duration = 10.0f64;
    let mut count_limit: Option<u64> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut format = SampleFormat::Jsonl;

    while let Some(arg) = cursor.next() {
        if parse_common(&arg, &mut cursor, &mut common)? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--interval" => {
                interval = cursor
                    .value("--interval")?
                    .parse()
                    .map_err(|_| Error::Usage("invalid --interval".to_string()))?;
            }
            "--duration" => {
                duration = cursor
                    .value("--duration")?
                    .parse()
                    .map_err(|_| Error::Usage("invalid --duration".to_string()))?;
            }
            "--count" => {
                count_limit = Some(
                    cursor
                        .value("--count")?
                        .parse()
                        .map_err(|_| Error::Usage("invalid --count".to_string()))?,
                );
            }
            "--out" => out_path = Some(PathBuf::from(cursor.value("--out")?)),
            "--format" => {
                let value = cursor.value("--format")?;
                format = match value.as_str() {
                    "jsonl" => SampleFormat::Jsonl,
                    "text" => SampleFormat::Text,
                    other => {
                        return Err(Error::Usage(format!(
                            "invalid --format: {other} (expected jsonl or text)"
                        )))
                    }
                };
            }
            "--json" => format = SampleFormat::Jsonl,
            other => return Err(Error::Usage(format!("unexpected argument: {other}"))),
        }
    }
    if !(0.2..=60.0).contains(&interval) {
        return Err(Error::Usage(
            "--interval must be between 0.2 and 60".to_string(),
        ));
    }
    if duration < 0.0 {
        return Err(Error::Usage("--duration must be >= 0".to_string()));
    }
    if count_limit == Some(0) {
        return Err(Error::Usage("--count must be >= 1".to_string()));
    }

    let target = build_target(common)?;
    let transport = target.build();
    let collector = collectors::detect_collector(&*transport)?;
    let mut collection = collector.collect(&*transport)?;
    if collection.devices.is_empty() {
        return Err(Error::Collector(format!(
            "{} 未返回任何设备；采集命令：{}",
            collector.vendor_label(),
            collector.name()
        )));
    }

    let id = new_job_id();
    let mut archive = match &out_path {
        Some(path) => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            Some(fs::File::create(path)?)
        }
        None => None,
    };

    let meta = json!({
        "schema": SCHEMA,
        "type": "meta",
        "id": id,
        "created_at": now(),
        "interval_s": interval,
        "vendor": collector.vendor(),
        "vendor_label": collector.vendor_label(),
        "collector": collector.name(),
        "target_label": target.label(),
        "devices": collection.devices,
        "metrics": collector.metrics(),
        "meta": collection.meta,
    });
    emit_event(&meta, &format, &mut archive, true)?;

    let start = Instant::now();
    let mut emitted = 0u64;
    let mut failures = 0u32;
    let mut status = "running";

    // The initial collection doubles as the first sample.
    let mut sample = Sample {
        ts: now(),
        devices: std::mem::take(&mut collection.samples),
    };
    emit_sample(&sample, &format, &mut archive)?;
    emitted += 1;

    let mut next_sleep = interval;
    loop {
        if crate::transport::interrupted() {
            break;
        }
        if duration > 0.0 && start.elapsed().as_secs_f64() >= duration {
            break;
        }
        if let Some(limit) = count_limit {
            if emitted >= limit {
                break;
            }
        }
        if next_sleep > 0.0 && !sleep_interruptible(Duration::from_secs_f64(next_sleep)) {
            break;
        }
        let tick = Instant::now();

        match collector.collect(&*transport) {
            Ok(collection) => {
                failures = 0;
                if status != "running" {
                    status = "running";
                    emit_event(
                        &json!({"type": "status", "status": "running", "last_error": null}),
                        &format,
                        &mut archive,
                        false,
                    )?;
                }
                sample = Sample {
                    ts: now(),
                    devices: collection.samples,
                };
                emit_sample(&sample, &format, &mut archive)?;
                emitted += 1;
            }
            Err(error) => {
                failures += 1;
                status = if failures < 3 { "degraded" } else { "error" };
                let message = error.to_string();
                let event = json!({
                    "type": "error",
                    "message": message,
                    "status": status,
                });
                emit_event(&event, &format, &mut archive, false)?;
                let backoff = (interval * 2f64.powi(failures.min(4) as i32)).min(10.0);
                if !sleep_interruptible(Duration::from_secs_f64(backoff)) {
                    break;
                }
                next_sleep = interval;
                continue;
            }
        }
        // Keep the requested cadence without accumulating collection drift.
        next_sleep = (interval - tick.elapsed().as_secs_f64()).max(0.0);
    }

    let final_event = json!({"type": "status", "status": "stopped", "last_error": null});
    emit_event(&final_event, &format, &mut archive, false)?;
    if let Some(file) = &mut archive {
        let _ = file.flush();
    }
    Ok(0)
}

fn emit_event(
    value: &Value,
    format: &SampleFormat,
    archive: &mut Option<fs::File>,
    meta: bool,
) -> Result<(), Error> {
    if let Some(file) = archive {
        let line = serde_json::to_string(value)?;
        writeln!(file, "{line}")?;
    }
    match format {
        SampleFormat::Jsonl => {
            let mut stdout = io::stdout().lock();
            serde_json::to_writer(&mut stdout, value)?;
            writeln!(stdout)?;
            stdout.flush()?;
        }
        SampleFormat::Text => {
            if meta {
                let vendor = value
                    .get("vendor_label")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let collector = value.get("collector").and_then(Value::as_str).unwrap_or("");
                let target = value
                    .get("target_label")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let devices = value
                    .get("devices")
                    .and_then(Value::as_array)
                    .map(|devices| devices.len())
                    .unwrap_or(0);
                println!("vendor={vendor} collector={collector} target={target} devices={devices}");
            } else {
                let event = value.get("type").and_then(Value::as_str).unwrap_or("event");
                match event {
                    "error" => eprintln!(
                        "error: {}",
                        value.get("message").and_then(Value::as_str).unwrap_or("")
                    ),
                    "status" => println!(
                        "status={}",
                        value.get("status").and_then(Value::as_str).unwrap_or("")
                    ),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn emit_sample(
    sample: &Sample,
    format: &SampleFormat,
    archive: &mut Option<fs::File>,
) -> Result<(), Error> {
    let value = json!({
        "type": "sample",
        "sample": serde_json::to_value(sample)?,
    });
    match format {
        SampleFormat::Jsonl => emit_event(&value, format, archive, false)?,
        SampleFormat::Text => {
            let text = sample_text(sample);
            println!("{text}");
            if let Some(file) = archive {
                writeln!(file, "{}", serde_json::to_string(&value)?)?;
            }
        }
    }
    Ok(())
}

fn sample_text(sample: &Sample) -> String {
    let mut text = format!("ts={:.3}", sample.ts);
    for device in &sample.devices {
        let metrics = device
            .metrics
            .iter()
            .map(|(key, value)| match value {
                Some(value) => format!("{key}={value}"),
                None => format!("{key}=null"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        text.push_str(&format!(" | #{} {} {}", device.index, device.name, metrics));
    }
    text
}

fn sleep_interruptible(duration: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < duration {
        if transport::interrupted() {
            return false;
        }
        let remaining = duration.saturating_sub(started.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
    !transport::interrupted()
}

// -------------------------------------------------------------- recording

fn cmd_record(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut common = Common::default();
    let mut json_output = false;
    let mut pretty = false;
    let mut tool_id: Option<ToolId> = None;
    let mut command: Option<String> = None;
    let mut argv: Option<Vec<String>> = None;
    let mut preset: Option<String> = None;
    let mut metric_list: Vec<String> = Vec::new();
    let mut kernel_name: Option<String> = None;
    let mut launch_count = 1u32;
    let mut timeout_s = 600.0f64;
    let mut trace: Option<String> = None;
    let mut save = true;

    while let Some(arg) = cursor.next() {
        if arg == "--" {
            argv = Some(cursor.rest());
            break;
        }
        if parse_common(&arg, &mut cursor, &mut common)? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--json" => json_output = true,
            "--pretty" => pretty = true,
            "--command" => command = Some(cursor.value("--command")?),
            "--preset" => preset = Some(cursor.value("--preset")?),
            "--metrics" => {
                metric_list = cursor
                    .value("--metrics")?
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "--kernel" => kernel_name = Some(cursor.value("--kernel")?),
            "--launch-count" => {
                let value = cursor.value("--launch-count")?;
                launch_count = value
                    .parse()
                    .map_err(|_| Error::Usage("invalid --launch-count".to_string()))?;
            }
            "--timeout" => {
                timeout_s = cursor
                    .value("--timeout")?
                    .parse()
                    .map_err(|_| Error::Usage("invalid --timeout".to_string()))?;
            }
            "--trace" => trace = Some(cursor.value("--trace")?),
            "--no-save" => save = false,
            other if other.starts_with('-') => {
                return Err(Error::Usage(format!("unexpected argument: {other}")));
            }
            other => {
                if tool_id.is_some() {
                    return Err(Error::Usage(format!("unexpected argument: {other}")));
                }
                tool_id = Some(ToolId::parse(other)?);
            }
        }
    }

    let tool = tool_id.ok_or_else(|| {
        Error::Usage("record requires a tool: hg-profiler record ncu|nsys -- <argv...>".to_string())
    })?;

    let command = match (command, argv) {
        (Some(_), Some(_)) => {
            return Err(Error::Usage(
                "use either --command or -- <argv...>, not both".to_string(),
            ))
        }
        (Some(command), None) => validate_command(&command, 4096)?,
        (None, Some(argv)) => {
            if argv.is_empty() {
                return Err(Error::Usage("empty workload argv after --".to_string()));
            }
            let joined = argv
                .iter()
                .map(|part| util::sh_quote(part))
                .collect::<Vec<_>>()
                .join(" ");
            validate_command(&joined, 4096)?
        }
        (None, None) => {
            return Err(Error::Usage(
                "record requires --command or -- <argv...>".to_string(),
            ))
        }
    };
    if let Some(name) = &kernel_name {
        validate_command(name, 256)?;
    }
    for metric in &metric_list {
        if !metric
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.'))
        {
            return Err(Error::Usage(format!("invalid NCU metric name: {metric}")));
        }
    }
    if !(1..=100).contains(&launch_count) {
        return Err(Error::Usage(
            "--launch-count must be between 1 and 100".to_string(),
        ));
    }
    if !(10.0..=3600.0).contains(&timeout_s) {
        return Err(Error::Usage(
            "--timeout must be between 10 and 3600".to_string(),
        ));
    }
    if tool == ToolId::Nsys {
        if let Some(preset) = &preset {
            if preset != "default" {
                return Err(Error::Usage(format!("unknown nsys preset: {preset}")));
            }
        }
    }

    let request = RecordRequest {
        tool,
        command,
        preset,
        metrics: metric_list,
        kernel_name,
        launch_count,
        timeout_s,
        trace,
    };
    if tool == ToolId::Ncu {
        profilers::ncu::metrics_for(&request)?;
    }

    let target = build_target(common)?;
    let transport = target.build();
    let tool_info = profilers::probe(tool, &*transport)?;
    if !tool_info.available {
        let message = format!(
            "{} 不可用：{}",
            tool.label(),
            tool_info.error.as_deref().unwrap_or("未安装或无法执行")
        );
        if json_output {
            print_json(
                &ErrorOutput {
                    schema: SCHEMA,
                    error: message.clone(),
                },
                pretty,
            )?;
        } else {
            eprintln!("hg-profiler: {message}");
        }
        return Ok(4);
    }

    let job_id = new_job_id();
    let created_at = now();
    let started_at = now();
    let preset = request.effective_preset();
    let mut emit = |value: &str| {
        eprintln!("{value}");
    };
    let outcome = profilers::run(tool, &*transport, &request, &job_id, &mut emit);

    let finished_at = now();
    let elapsed_s = round3(finished_at - started_at);
    let (status, result, return_code, error, log, report_path, failure_code) = match outcome {
        Ok(outcome) => {
            let succeeded = !outcome.result.tables.is_empty();
            let code = if succeeded {
                0
            } else if outcome.return_code == 124 {
                124
            } else {
                5
            };
            let error = if succeeded {
                outcome.error
            } else {
                Some(
                    outcome
                        .error
                        .clone()
                        .unwrap_or_else(|| "采集完成但没有可解析的结果表。".to_string()),
                )
            };
            (
                if succeeded { "succeeded" } else { "failed" },
                Some(outcome.result.clone()),
                Some(outcome.return_code),
                error,
                outcome.log,
                outcome.result.report_path,
                if succeeded { None } else { Some(code) },
            )
        }
        Err(error) => {
            let code = error.exit_code();
            (
                "failed",
                None,
                None,
                Some(error.to_string()),
                String::new(),
                None,
                Some(code),
            )
        }
    };
    let status_stage = match status {
        "succeeded" => "完成",
        _ => "失败",
    };

    let job = JobInfo {
        id: job_id,
        tool: tool.id().to_string(),
        tool_label: tool.label().to_string(),
        target_label: target.label(),
        command: request.command.clone(),
        preset,
        status: status.to_string(),
        stage: status_stage.to_string(),
        created_at,
        started_at: Some(started_at),
        finished_at: Some(finished_at),
        elapsed_s,
        return_code,
        error,
        result,
        log,
        report_path,
    };

    if save {
        archive_job(&job);
    }
    if json_output {
        print_json(
            &JobOutput {
                schema: SCHEMA,
                job: job.clone(),
            },
            pretty,
        )?;
    } else {
        print_job_text(&job);
    }

    Ok(failure_code.unwrap_or_default())
}

fn validate_command(value: &str, max_len: usize) -> Result<String, Error> {
    if value.contains('\0') || value.contains('\n') || value.contains('\r') {
        return Err(Error::Usage(
            "command must be a single line without NUL bytes".to_string(),
        ));
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Usage("command must not be empty".to_string()));
    }
    if trimmed.chars().count() > max_len {
        return Err(Error::Usage(format!(
            "command is longer than {max_len} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn print_job_text(job: &JobInfo) {
    println!("status: {}", job.status);
    println!("tool: {} ({})", job.tool, job.tool_label);
    println!("target: {}", job.target_label);
    println!("command: {}", job.command);
    println!("elapsed: {:.3}s", job.elapsed_s);
    if let Some(code) = job.return_code {
        println!("return_code: {code}");
    }
    if let Some(error) = &job.error {
        println!("error: {error}");
    }
    if let Some(report) = &job.report_path {
        println!("report: {report}");
    }
    if let Some(result) = &job.result {
        if !result.summary.is_empty() {
            println!("summary:");
            for item in &result.summary {
                println!("  {}: {}", item.label, item.value);
            }
        }
        for table in &result.tables {
            println!("table: {}", table.title);
            println!("  {}", table.columns.join("\t"));
            for row in &table.rows {
                println!("  {}", row.join("\t"));
            }
        }
    }
    println!("job_id: {}", job.id);
}

// ------------------------------------------------------------ catalogs

fn cmd_metrics(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut json_output = false;
    let mut pretty = false;
    while let Some(arg) = cursor.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--json" => json_output = true,
            "--pretty" => pretty = true,
            other => return Err(Error::Usage(format!("unexpected argument: {other}"))),
        }
    }
    if json_output {
        print_json(
            &MetricsOutput {
                schema: SCHEMA,
                metrics: metrics::CATALOG.to_vec(),
            },
            pretty,
        )?;
    } else {
        for metric in metrics::CATALOG {
            println!(
                "{}\t{}\t{}\t{}",
                metric.id, metric.unit, metric.category, metric.label
            );
        }
    }
    Ok(0)
}

fn cmd_tools(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut json_output = false;
    let mut pretty = false;
    while let Some(arg) = cursor.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--json" => json_output = true,
            "--pretty" => pretty = true,
            other => return Err(Error::Usage(format!("unexpected argument: {other}"))),
        }
    }
    let tools = profilers::catalog();
    if json_output {
        print_json(
            &ToolsOutput {
                schema: SCHEMA,
                tools: tools.clone(),
            },
            pretty,
        )?;
    } else {
        for tool in tools {
            println!("{} — {}", tool.id, tool.label);
            println!("  {}", tool.description);
            for preset in tool.presets {
                println!(
                    "  preset {}: {} ({})",
                    preset.id, preset.label, preset.description
                );
            }
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------- jobs

fn cmd_jobs(args: Vec<String>) -> Result<i32, Error> {
    let mut cursor = Cursor::new(args);
    let mut json_output = false;
    let mut pretty = false;
    let mut action: Option<String> = None;
    let mut job_id: Option<String> = None;
    while let Some(arg) = cursor.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(0);
            }
            "--json" => json_output = true,
            "--pretty" => pretty = true,
            other if other.starts_with('-') => {
                return Err(Error::Usage(format!("unexpected argument: {other}")));
            }
            other => {
                if action.is_none() {
                    action = Some(other.to_string());
                } else if job_id.is_none() {
                    job_id = Some(other.to_string());
                } else {
                    return Err(Error::Usage(format!("unexpected argument: {other}")));
                }
            }
        }
    }
    match action.as_deref() {
        Some("list") => {
            let jobs = list_jobs();
            if json_output {
                print_json(
                    &JobsOutput {
                        schema: SCHEMA,
                        jobs,
                    },
                    pretty,
                )?;
            } else {
                for job in jobs {
                    println!(
                        "{}\t{}\t{}\t{:.3}s\t{}",
                        job.get("id").and_then(Value::as_str).unwrap_or(""),
                        job.get("status").and_then(Value::as_str).unwrap_or(""),
                        job.get("tool").and_then(Value::as_str).unwrap_or(""),
                        job.get("elapsed_s").and_then(Value::as_f64).unwrap_or(0.0),
                        job.get("error").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Some("get") => {
            let id =
                job_id.ok_or_else(|| Error::Usage("jobs get requires a job id".to_string()))?;
            let path = profiling_dir().join(format!("{id}.json"));
            let text = fs::read_to_string(&path)
                .map_err(|_| Error::Usage(format!("job not found: {id}")))?;
            let value: Value = serde_json::from_str(&text)?;
            print_value(&value, pretty)?;
        }
        _ => {
            return Err(Error::Usage(
                "usage: hg-profiler jobs list|get <id>".to_string(),
            ))
        }
    }
    Ok(0)
}

fn list_jobs() -> Vec<Value> {
    let directory = profiling_dir();
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut jobs: Vec<(f64, Value)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let created_at = value
            .get("created_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if let Some(object) = value.as_object_mut() {
            object.remove("result");
            object.remove("log");
        }
        jobs.push((created_at, value));
    }
    jobs.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    jobs.into_iter().map(|(_, value)| value).collect()
}

// ------------------------------------------------------------- archives

fn data_dir() -> PathBuf {
    if let Ok(configured) = std::env::var("HG_PROFILER_DATA_DIR") {
        if !configured.is_empty() {
            return PathBuf::from(util::expand_tilde(&configured));
        }
    }
    let base = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".local/state")
        });
    base.join("hg-profiler")
}

fn profiling_dir() -> PathBuf {
    data_dir().join("profiling")
}

fn archive_job(job: &JobInfo) {
    let directory = profiling_dir();
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    if let Ok(text) = serde_json::to_string(job) {
        let _ = fs::write(directory.join(format!("{}.json", job.id)), text);
    }
}

fn new_job_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in nanos.to_le_bytes().iter().chain(pid.to_le_bytes().iter()) {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:012x}", hash & 0x0000_ffff_ffff_ffff)
}

// ----------------------------------------------------------------- main

fn run(args: Vec<String>) -> Result<i32, Error> {
    if args.is_empty() {
        print_help();
        return Ok(0);
    }
    if args[0] == "-h" || args[0] == "--help" {
        print_help();
        return Ok(0);
    }
    let command = args[0].as_str();
    let rest = args[1..].to_vec();
    if matches!(command, "-V" | "--version") {
        print_version();
        return Ok(0);
    }
    match command {
        "probe" => cmd_probe(rest),
        "sample" => cmd_sample(rest),
        "record" => cmd_record(rest),
        "metrics" => cmd_metrics(rest),
        "tools" => cmd_tools(rest),
        "jobs" => cmd_jobs(rest),
        "help" => {
            print_help();
            Ok(0)
        }
        "version" => {
            print_version();
            Ok(0)
        }
        other => Err(Error::Usage(format!("unknown command: {other}"))),
    }
}

fn wants_json_output(args: &[String]) -> bool {
    let mut iter = args.iter().take_while(|arg| arg.as_str() != "--");
    while let Some(arg) = iter.next() {
        if arg.as_str() == "--json" {
            return true;
        }
        if arg.as_str() == "--format" && iter.next().map(String::as_str) == Some("jsonl") {
            return true;
        }
    }
    false
}

fn main() {
    transport::install_signal_handlers();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json_requested = wants_json_output(&args);
    let code = match run(args) {
        Ok(code) => code,
        Err(Error::Interrupted) => 130,
        Err(error) => {
            if json_requested {
                let _ = print_json(
                    &ErrorOutput {
                        schema: SCHEMA,
                        error: error.to_string(),
                    },
                    false,
                );
            }
            eprintln!("hg-profiler: {error}");
            error.exit_code()
        }
    };
    std::process::exit(code);
}
