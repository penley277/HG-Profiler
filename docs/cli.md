# 命令行工具（Rust CLI）

`cli/` 是一个无守护进程的 Rust 命令行程序，直接复用控制台的采集器、ncu/nsys 包装逻辑与
「本地 / SSH / 容器」目标模型。它面向脚本与 agent 集成：单次进程、JSON/NDJSON 输出、
稳定退出码，不启动 HTTP 服务。

Python 服务与前端保持独立；两者可以同时使用，也可以只部署 CLI。

## 构建与安装

要求 Rust ≥ 1.75、Linux（依赖 Unix 进程组与信号语义）。

```bash
cd cli
cargo build --release
./target/release/hg-profiler --version
```

安装到 `~/.cargo/bin`：

```bash
cargo install --path cli
```

程序只依赖 `serde` / `serde_json` / `libc`，release 二进制约 670–780 KB。二进制名与
Python 控制台的 `hg-profiler` 相同，若两者都安装，后安装者会覆盖 PATH 中的同名命令。

## 发布产物与兼容性

[GitHub Releases](https://github.com/penley277/HG-Profiler/releases) 提供静态链接的
Linux 产物，覆盖服务器上最常见的两种架构：

| 产物 | 架构 | 典型环境 |
| --- | --- | --- |
| `hg-profiler-<version>-linux-x86_64-musl.tar.gz` | x86_64 | NVIDIA / 海光 DCU 服务器 |
| `hg-profiler-<version>-linux-aarch64-musl.tar.gz` | aarch64 | 鲲鹏 / 昇腾等 ARM 服务器 |

两个产物都使用 musl 静态链接：

- 不依赖目标机的 glibc / libgcc 版本，`ldd` 显示为 `not a dynamic executable`；
- 要求 Linux 内核 ≥ 3.2（aarch64 为 ≥ 3.7），与发行版无关（CentOS 7、Ubuntu 16.04 及更新系统均可）；
- 仍需要目标环境已安装厂商工具（`nvidia-smi`、`npu-smi`、`rocm-smi`）、
  `ncu` / `nsys`，以及 SSH / 容器运行时；这些是运行时依赖，不由 CLI 打包。

CLI 目前仅支持 Linux。macOS / Windows 未适配：进程组与信号处理、厂商 SMI 工具及
`ncu` / `nsys` 的调用语义都以 Linux 为目标。

本地构建双架构静态产物：

```bash
cd cli
./release.sh
# dist/hg-profiler-<version>-linux-{x86_64,aarch64}-musl.tar.gz
# dist/SHA256SUMS
```

脚本会自动补齐 rustup 的 musl target；aarch64 使用 Rust 自带的 `rust-lld` 交叉链接，
不需要额外安装交叉编译器或 Docker。验证产物：

```bash
file dist/.../hg-profiler     # 应包含 statically linked 或 static-pie linked
ldd  dist/.../hg-profiler     # 应输出 not a dynamic executable
```

推送 `cli-v<version>` 标签会触发 `.github/workflows/cli-release.yml`，自动构建并把两个
tarball 与 `SHA256SUMS` 上传到 GitHub Release。标签前先更新 `cli/Cargo.toml` 的
`version`，使产物名与标签一致：

```bash
git tag cli-v0.1.0
git push origin cli-v0.1.0
```

`cargo build --release` 生成的默认 glibc 动态二进制只适合当前构建机，不要直接分发到
旧系统；跨发行版分发请使用 `release.sh` 的静态产物。其他架构可按需构建：

```bash
rustup target add <triple>
cargo build --release --target <triple>
```

aarch64 交叉编译使用 `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/rust-lld`。

## 目标选择

默认在 CLI 所在主机执行；所有命令都支持以下参数。

| 参数 | 说明 |
| --- | --- |
| `--ssh user@host[:port]` | 通过系统 `ssh` 在远端执行 |
| `--user USER` / `--port PORT` | 覆盖 SSH 用户 / 端口 |
| `--key PATH` | 私钥路径（支持 `~`） |
| `--password VALUE` | SSH 密码，需要 `sshpass` |
| `--passphrase VALUE` | 私钥口令，需要 `sshpass` |
| `--strict-host-key` | 启用 known_hosts 校验（默认关闭） |
| `--container NAME` | 在容器内执行 |
| `--runtime docker\|podman` | 容器运行时，默认 `docker` |

SSH 使用系统 OpenSSH：密钥与 agent 无需额外依赖；密码/口令认证通过 `sshpass -e` 传递，
密码不会出现在进程参数中。未提供密码或口令时启用 `BatchMode=yes`，避免交互式挂起。

容器可与 SSH 组合，表示远程主机上的容器：

```bash
# 本地容器
hg-profiler probe --container trainer-0

# 远程主机上的容器
hg-profiler sample --ssh root@10.0.0.8 --container trainer-0 --runtime docker
```

## 命令一览

| 命令 | 用途 |
| --- | --- |
| `probe` | 探测厂商、设备、指标与 ncu/nsys 可用性，并采集首个样本 |
| `sample` | 周期采样，输出 NDJSON 事件流或文本 |
| `record ncu\|nsys` | 包装 workload 运行剖析工具，输出结构化结果 |
| `metrics` | 输出归一化指标目录 |
| `tools` | 输出 ncu/nsys 预设目录 |
| `jobs list\|get` | 读取本地剖析任务归档 |
| `version` | 打印版本 |

各子命令都支持 `-h` / `--help`（`version` 除外）。JSON 输出统一带 `"schema": "hg-profiler/v1"`。

### probe

```bash
hg-profiler probe
hg-profiler probe --json
hg-profiler probe --json --pretty
hg-profiler probe --ssh root@10.0.0.8 --key ~/.ssh/id_ed25519 --json
```

人类可读输出包含厂商、采集工具、设备、指标与工具版本。JSON 字段：

| 字段 | 内容 |
| --- | --- |
| `vendor` / `vendor_label` | `nvidia` / `ascend` / `hygon` 及展示名 |
| `collector` | 命中的 SMI 工具 |
| `target_label` | 本地或 `user@host:port` / `runtime:container @ host` |
| `devices` | `index`、`name`、`uuid`、`detail` |
| `metrics` | 该采集器支持的指标定义 |
| `meta` | 采集元数据，如 `tool`、`driver` |
| `sample` | 首个设备样本，缺失时为 `null` |
| `tools` | `ncu` / `nsys` 的 `available`、`version`、`error` |

`probe` 采集失败（无受支持设备、目标不可达）返回非零退出码。

### sample

周期采样，默认输出 NDJSON。首次采样立即输出，随后按 `--interval` 采样。

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `--interval SECS` | `1` | 采样间隔，0.2–60 |
| `--duration SECS` | `10` | 总时长；`0` 表示直到 Ctrl-C |
| `--count N` | 无 | 最多采样 N 次，与 `--duration` 先到者生效 |
| `--format jsonl\|text` | `jsonl` | 输出格式 |
| `--json` | – | `--format jsonl` 的别名 |
| `--out FILE` | 无 | 同时写入 NDJSON 归档（覆盖已有文件） |

```bash
# 采 30 秒，事件直接交给下游解析
hg-profiler sample --interval 1 --duration 30 --format jsonl

# 只取 5 个点，同时存档
hg-profiler sample --count 5 --interval 0.5 --out run.ndjson

# 远程主机上的容器
hg-profiler sample --ssh user@host --container trainer-0 --duration 60
```

事件类型：

```json
{"schema":"hg-profiler/v1","type":"meta","id":"…","interval_s":1.0,"vendor":"nvidia","devices":[],"metrics":[]}
{"type":"sample","sample":{"ts":1796713886.144,"devices":[{"index":0,"name":"NVIDIA GeForce RTX 5090","metrics":{"gpu.util":100.0}}]}}
{"type":"error","message":"collector unavailable: …","status":"degraded"}
{"type":"status","status":"stopped","last_error":null}
```

采集连续失败时状态会从 `running` 变为 `degraded`（前两次）再到 `error`，并按指数退避重试；
恢复后重新输出 `status: running`。`--out` 归档与 stdout 内容一致，包含 `meta`、`sample`、
`error`、`status` 事件。

`--duration 0` 时收到 SIGINT/SIGTERM 会停止采样，输出最终 `status: stopped` 并以 0 退出。

### record

包装一条 workload 运行 ncu 或 nsys。命令同步执行，完成后输出任务结果并默认归档。

```bash
# ncu：Speed of Light 预设
hg-profiler record ncu --command "python train.py --steps 20" --json

# ncu：自定义指标 + kernel 过滤
hg-profiler record ncu \
  --metrics gpu__time_duration.sum,dram__bytes.sum \
  --kernel '.*gemm.*' --launch-count 1 \
  -- python train.py --steps 20

# nsys：默认 cuda,nvtx,osrt trace
hg-profiler record nsys --timeout 900 --json -- python train.py
```

workload 有两种写法，二选一：

- `--command "CMD"`：原样作为 shell 命令执行（会经过目标环境 shell）；
- `-- <argv...>`：按 argv 逐项做 POSIX shell 引用后拼接，避免参数注入。

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `--preset ID` | ncu `speed-of-light`，nsys `default` | 采集预设 |
| `--metrics A,B` | 无 | ncu 自定义指标，覆盖预设 |
| `--kernel REGEX` | 无 | ncu kernel 过滤 |
| `--launch-count N` | `1` | ncu 每个 kernel 的采集次数，1–100 |
| `--trace LIST` | `cuda,nvtx,osrt` | nsys trace 集合 |
| `--timeout SECS` | `600` | workload 超时，10–3600 |
| `--no-save` | 否 | 不写入任务归档 |
| `--json` / `--pretty` | 否 | JSON 输出 |

ncu 预设：

| 预设 | 指标 |
| --- | --- |
| `speed-of-light` | 耗时 + SM / DRAM / L2 / L1 吞吐 |
| `occupancy` | 活跃 warp 占比 + 占用率限制因素 |
| `memory` | DRAM / L2 / L1 访存量与吞吐 |

nsys 固定执行两阶段：`nsys profile --trace=…` 生成报告，再调用
`nsys stats --report cuda_gpu_kern_sum --report cuda_api_sum --format csv`。
报告保留在目标环境 `/tmp/hg-profiler-<job-id>.nsys-rep`。

记录结果包含 `summary`、`tables`、原始日志与 `report_path`。只有解析到结果表才算成功；
例如 workload 没有 CUDA kernel 时，`ncu` / `nsys` 会返回 `status: failed` 与可读原因。

`record --json` 输出示例（省略部分字段）：

```json
{
  "schema": "hg-profiler/v1",
  "id": "1665685a1b8b",
  "tool": "ncu",
  "status": "succeeded",
  "stage": "完成",
  "return_code": 0,
  "elapsed_s": 12.345,
  "result": {
    "tool": "ncu",
    "summary": [{"label": "Kernel 数", "value": "3"}],
    "tables": [{"title": "逐 Kernel 指标", "columns": ["Kernel", "耗时 (ms)"], "rows": []}],
    "raw_output": "",
    "report_path": null
  },
  "log": "…",
  "report_path": null
}
```

任务归档写入 `$HG_PROFILER_DATA_DIR/profiling/<id>.json`；不设置时使用
`$XDG_STATE_HOME/hg-profiler/profiling/`，再退回到 `~/.local/state/hg-profiler/profiling/`。
归档与 Python 服务使用同一目录约定。

### metrics / tools

```bash
hg-profiler metrics --json          # 统一指标目录
hg-profiler tools --json --pretty   # ncu/nsys 预设目录
```

### jobs

```bash
hg-profiler jobs list
hg-profiler jobs list --json
hg-profiler jobs get 1665685a1b8b --pretty
```

`jobs list` 默认输出 `id / 状态 / 工具 / 耗时 / 错误` 五列；`jobs get` 输出归档的完整任务 JSON。
两个命令都只读取本地归档，不会重新执行或查询远端任务。

## 退出码

| 退出码 | 含义 |
| --- | --- |
| `0` | 成功 |
| `2` | 参数或目标配置错误 |
| `3` | 目标不可达（SSH / 容器连接失败） |
| `4` | 未检测到采集器，或 ncu/nsys 不可用 |
| `5` | 剖析失败（未生成结果表），或本地 I/O 失败 |
| `124` | 命令超时 |
| `130` | 被 SIGINT/SIGTERM 中断 |

使用 `--json` 时，未归入任务结果的错误也会在 stdout 输出
`{"schema":"hg-profiler/v1","error":"…"}`，诊断文本同时写入 stderr；stdout 始终只包含数据。

## 环境变量

| 变量 | 作用 |
| --- | --- |
| `HG_PROFILER_DATA_DIR` | 覆盖任务归档根目录 |
| `XDG_STATE_HOME` | 未设置 `HG_PROFILER_DATA_DIR` 时的状态目录基准 |
| `HG_PROFILER_SSH_PASSWORD` | SSH 密码，等价于 `--password` |
| `HG_PROFILER_SSH_PASSPHRASE` | 私钥口令，等价于 `--passphrase` |
| `SSH_AUTH_SOCK` | 系统 `ssh` 使用的 agent socket |

## 与 Python 服务的关系

| 能力 | Rust CLI | Python 服务 |
| --- | --- | --- |
| 本地 / SSH / 容器目标 | 支持 | 支持 |
| 三家厂商 SMI 采集 | 支持 | 支持 |
| ncu / nsys 包装与解析 | 支持 | 支持 |
| JSON / NDJSON 输出 | 支持 | REST / WebSocket |
| Web 控制台、实时曲线 | 无 | 支持 |
| 多会话、任务并发管理 | 单进程、同步执行 | 支持 |
| CSV 导出 | 无（可用 `jq` 处理 NDJSON） | 支持 |

CLI 的解析器使用与 Python 测试相同的固定输出夹具（见 `cli/tests/parsers.rs`）。
厂商输出格式变化时，两边应同步更新夹具与解析逻辑。

## 安全提示

- `--command` 会在目标环境经 shell 执行；仅在可信输入下使用，或改用 `-- <argv...>`。
- 密码与口令通过环境变量传给 `sshpass`，不会写入任务归档。
- 剖析需要目标用户具备 GPU 计数器权限；Nsight 版本需支持目标 GPU。
