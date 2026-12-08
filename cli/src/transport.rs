use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::util::{expand_tilde, sh_quote};

const ENV_PREFIX: &str = "env LC_ALL=C LANG=C ";

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

pub fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

#[derive(Debug)]
pub struct TransportError {
    pub message: String,
    pub interrupted: bool,
}

impl TransportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            interrupted: false,
        }
    }

    fn interrupted() -> Self {
        Self {
            message: "interrupted".to_string(),
            interrupted: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CommandResult {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl CommandResult {
    pub fn ok(&self) -> bool {
        self.code == 0
    }

    fn timeout(timeout: Duration) -> Self {
        Self {
            stdout: String::new(),
            stderr: format!("command timed out after {}s", timeout.as_secs_f64()),
            code: 124,
        }
    }
}

pub trait Transport {
    fn description(&self) -> String;
    fn run(&self, command: &str, timeout: Duration) -> Result<CommandResult, TransportError>;
}

// ---------------------------------------------------------------- local

pub struct LocalTransport;

impl Transport for LocalTransport {
    fn description(&self) -> String {
        "local".to_string()
    }

    fn run(&self, command: &str, timeout: Duration) -> Result<CommandResult, TransportError> {
        let mut process = Command::new("sh");
        process.arg("-c").arg(format!("{ENV_PREFIX}{command}"));
        spawn_capture(process, timeout)
    }
}

// ------------------------------------------------------------------ ssh

#[derive(Clone, Debug)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub key_path: Option<String>,
    pub key_passphrase: Option<String>,
    pub strict_host_key: bool,
}

impl SshTarget {
    pub fn label(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }
}

pub struct SshTransport {
    target: SshTarget,
}

impl SshTransport {
    pub fn new(target: SshTarget) -> Self {
        Self { target }
    }
}

impl Transport for SshTransport {
    fn description(&self) -> String {
        self.target.label()
    }

    fn run(&self, command: &str, timeout: Duration) -> Result<CommandResult, TransportError> {
        let secret = self
            .target
            .password
            .as_ref()
            .or(self.target.key_passphrase.as_ref());
        let mut process = if let Some(secret) = secret {
            let mut process = Command::new("sshpass");
            if self.target.key_passphrase.is_some() && self.target.password.is_none() {
                process.args(["-P", "passphrase", "-e"]);
            } else {
                process.arg("-e");
            }
            process.env("SSHPASS", secret);
            process.arg("ssh");
            process
        } else {
            Command::new("ssh")
        };

        process.arg("-T");
        process.args(["-p", &self.target.port.to_string()]);
        process.args(["-o", "ConnectTimeout=10"]);
        if secret.is_none() {
            process.args(["-o", "BatchMode=yes"]);
        }
        if !self.target.strict_host_key {
            process.args(["-o", "StrictHostKeyChecking=no"]);
            process.args(["-o", "UserKnownHostsFile=/dev/null"]);
        }
        if let Some(key_path) = &self.target.key_path {
            process.args(["-i", &expand_tilde(key_path)]);
        }
        process.arg(format!("{}@{}", self.target.user, self.target.host));
        process.arg(format!("{ENV_PREFIX}{command}"));

        let result = spawn_capture(process, timeout)?;
        if result.code == 255 && result.stdout.trim().is_empty() {
            let detail = result.stderr.trim();
            return Err(TransportError::new(format!(
                "SSH connection to {} failed: {}",
                self.target.label(),
                if detail.is_empty() {
                    "exit code 255"
                } else {
                    detail
                }
            )));
        }
        Ok(result)
    }
}

// ------------------------------------------------------------ container

pub struct ContainerTransport {
    runtime: String,
    container: String,
    base: Box<dyn Transport>,
}

impl ContainerTransport {
    pub fn new(runtime: String, container: String, base: Box<dyn Transport>) -> Self {
        Self {
            runtime,
            container,
            base,
        }
    }
}

impl Transport for ContainerTransport {
    fn description(&self) -> String {
        format!(
            "{}:{}@{}",
            self.runtime,
            self.container,
            self.base.description()
        )
    }

    fn run(&self, command: &str, timeout: Duration) -> Result<CommandResult, TransportError> {
        let inner = format!(
            "{} exec {} {ENV_PREFIX}{}",
            self.runtime,
            sh_quote(&self.container),
            command
        );
        let result = self.base.run(&inner, timeout)?;
        if result.code == 125 {
            let detail = if result.stderr.trim().is_empty() {
                "container runtime refused the command".to_string()
            } else {
                result.stderr.trim().to_string()
            };
            return Err(TransportError::new(format!(
                "{} exec {} failed: {}",
                self.runtime,
                self.container,
                crate::util::truncate_chars(&detail, 400)
            )));
        }
        if result.code == 127 {
            let stderr = result.stderr.to_ascii_lowercase();
            if stderr.contains(&self.runtime.to_ascii_lowercase())
                && (stderr.contains("not found") || stderr.contains("no such file"))
            {
                return Err(TransportError::new(format!(
                    "{} is not installed on {}",
                    self.runtime,
                    self.base.description()
                )));
            }
        }
        Ok(result)
    }
}

// --------------------------------------------------------------- target

#[derive(Clone, Debug)]
pub enum Target {
    Local,
    Ssh(SshTarget),
    Container {
        runtime: String,
        container: String,
        host: Option<SshTarget>,
    },
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Local => "本地主机".to_string(),
            Target::Ssh(target) => target.label(),
            Target::Container {
                runtime,
                container,
                host,
            } => format!(
                "{}:{} @ {}",
                runtime,
                container,
                host.as_ref()
                    .map(|h| h.host.clone())
                    .unwrap_or_else(|| "local".to_string())
            ),
        }
    }

    pub fn build(&self) -> Box<dyn Transport> {
        match self {
            Target::Local => Box::new(LocalTransport),
            Target::Ssh(target) => Box::new(SshTransport::new(target.clone())),
            Target::Container {
                runtime,
                container,
                host,
            } => {
                let base: Box<dyn Transport> = match host {
                    Some(host) => Box::new(SshTransport::new(host.clone())),
                    None => Box::new(LocalTransport),
                };
                Box::new(ContainerTransport::new(
                    runtime.clone(),
                    container.clone(),
                    base,
                ))
            }
        }
    }
}

// --------------------------------------------------------- process spawn

fn spawn_capture(mut process: Command, timeout: Duration) -> Result<CommandResult, TransportError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A profiling tool re-spawns the workload; keep it in its own group.
        process.process_group(0);
    }
    process
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let program = process.get_program().to_string_lossy().into_owned();
    let mut child = process
        .spawn()
        .map_err(|error| TransportError::new(format!("failed to start {program}: {error}")))?;

    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let stdout_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stderr.read_to_end(&mut buffer);
        buffer
    });

    let pid = child.id() as libc::pid_t;
    let started = Instant::now();
    let status = loop {
        if interrupted() {
            terminate(&mut child, pid);
            let _ = join_readers(stdout_thread, stderr_thread);
            return Err(TransportError::interrupted());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                terminate(&mut child, pid);
                let _ = join_readers(stdout_thread, stderr_thread);
                return Err(TransportError::new(format!(
                    "failed to wait for {program}: {error}"
                )));
            }
        }
        if started.elapsed() >= timeout {
            terminate(&mut child, pid);
            let _ = join_readers(stdout_thread, stderr_thread);
            return Ok(CommandResult::timeout(timeout));
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    let (stdout, stderr) = join_readers(stdout_thread, stderr_thread);
    Ok(CommandResult {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        code: status.code().unwrap_or(1),
    })
}

fn join_readers(
    stdout: std::thread::JoinHandle<Vec<u8>>,
    stderr: std::thread::JoinHandle<Vec<u8>>,
) -> (Vec<u8>, Vec<u8>) {
    (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    )
}

fn terminate(child: &mut Child, pid: libc::pid_t) {
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
