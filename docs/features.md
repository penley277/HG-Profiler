# 功能说明

HG-Profiler 是一个跨平台 GPU/NPU 观测控制台，覆盖两种工作负载：

1. **硬件监控**：周期性采样厂商 SMI 工具，观察利用率、显存、温度、功耗、频率等实时指标。
2. **深度剖析**：在目标环境包装用户 workload，运行 NVIDIA Nsight Compute / Nsight Systems，
   解析逐 kernel 计数器或 CUDA 时间线并展示结果。

两种模式共用同一套「本地 / SSH / 容器」目标接入方式，但互不依赖：可以只做实时监控，
也可以不启动采样、直接发起剖析任务。

除 Web 控制台外，`cli/` 提供无守护进程的 Rust CLI，使用相同的采集器与解析器，适合脚本与
agent 集成；用法见 [命令行工具](cli.md)。

## 支持矩阵

### 硬件采集

| 厂商 | 自动探测命令 | 采集工具 | 关键指标 |
| --- | --- | --- | --- |
| NVIDIA GPU | `nvidia-smi -L` | `nvidia-smi` | 利用率、带宽利用率、显存已用/总量/利用率、温度、功耗/功耗墙、SM/显存频率、风扇 |
| 华为昇腾 NPU | `npu-smi info` | `npu-smi` | AICore 利用率、显存已用/总量/利用率、HBM 已用/总量、温度、功耗 |
| 海光 DCU | `rocm-smi --json` / `hy-smi --json` | `rocm-smi` / `hy-smi` | 利用率、带宽利用率、显存已用/总量/利用率、温度、功耗、核心/显存频率、风扇 |

探测逻辑并行执行三家厂商的探测命令，按注册顺序 NVIDIA → Ascend → Hygon 选择第一个命中的采集器。
三家都没有命中时，接口返回可读的失败原因；如果所有探测都因 SSH/容器连接失败而中断，
则直接返回连接错误，而不是误报“没有 GPU”。

### 深度剖析

| 工具 | 依赖 | 结果 |
| --- | --- | --- |
| `ncu` | Nsight Compute CLI | 逐 kernel 指标表、汇总卡、原始 CSV 日志 |
| `nsys` | Nsight Systems CLI | GPU Kernel 汇总、CUDA API 汇总、日志、目标环境报告路径 |

> ncu / nsys 仅适用于 NVIDIA 环境。Nsight 版本必须支持目标 GPU；例如较旧的 Nsight Compute
> 在 Blackwell 上会报告 `Profiling is not supported on device`，该错误会原样展示在任务日志中。

## 指标目录

采集结果统一使用下列指标 ID，缺失值为 `null`，前端显示为 `—`。

| 指标 ID | 名称 | 单位 | 类别 | NVIDIA | Ascend | Hygon |
| --- | --- | --- | --- | :-: | :-: | :-: |
| `gpu.util` | 设备利用率 | % | utilization | ✓ | ✓ | ✓ |
| `gpu.memory.used` | 显存已用 | MiB | memory | ✓ | ✓ | ✓ |
| `gpu.memory.total` | 显存总量 | MiB | memory | ✓ | ✓ | ✓ |
| `gpu.memory.util` | 显存利用率 | % | memory | ✓ | ✓ | ✓ |
| `gpu.hbm.used` | HBM 已用 | MiB | memory |  | ✓ |  |
| `gpu.hbm.total` | HBM 总量 | MiB | memory |  | ✓ |  |
| `gpu.temperature` | 温度 | °C | thermal | ✓ | ✓ | ✓ |
| `gpu.power` | 实时功耗 | W | power | ✓ | ✓ | ✓ |
| `gpu.power.limit` | 功耗上限 | W | power | ✓ |  |  |
| `gpu.clock.sm` | 核心频率 | MHz | clock | ✓ |  | ✓ |
| `gpu.clock.mem` | 显存频率 | MHz | clock | ✓ |  | ✓ |
| `gpu.bandwidth.util` | 带宽利用率 | % | bandwidth | ✓ |  | ✓ |
| `gpu.fan` | 风扇转速 | % | thermal | ✓ |  | ✓ |

比率类指标由采集器从原始计数推导，例如显存利用率 = `memory.used / memory.total * 100`。
昇腾的总量为 0 时不会计算比率，避免除零产生误导读数。

## 使用流程

### 1. 选择目标

| 模式 | 说明 | 必填 |
| --- | --- | --- |
| 本地 | 在 API 服务所在主机执行命令 | 无 |
| SSH 远程 | 通过 asyncssh 在远程主机执行 | 主机、用户名、密码或私钥 |
| 容器 | 通过 `docker exec` / `podman exec` 在容器内执行 | 容器名；可指定远程宿主机 |

SSH 字段说明：

- `密码` 留空时不进行密码认证，使用私钥 / SSH agent / 默认密钥。
- `私钥路径` 指向 **API 服务器本机** 的私钥文件，不是目标机器上的路径。
- 密码和私钥口令只保存在内存中，不写入归档。
- API 支持 `key_passphrase` 与 `strict_host_key` 字段；当前 Web 表单未暴露口令输入框。
- 默认不校验 known_hosts（`strict_host_key=false`），生产环境建议开启并维护 known_hosts。

容器名必须匹配 `[A-Za-z0-9][A-Za-z0-9_.-]*`；运行时限定为 `docker` 或 `podman`。

### 2. 探测

点击「探测设备」后：

- 识别厂商、设备列表和可用指标；
- 返回首个样本，前端可直接展示利用率 / 温度 / 功耗；
- 同时检测 `ncu` 与 `nsys` 的可用版本，供深度剖析使用。

探测失败会显示具体原因，例如 SSH 认证失败、容器运行时不存在、厂商工具缺失。

### 3. 启动采样

- 采样间隔：0.2–60 秒，默认 1 秒。
- 每个会话在内存保留最近 **1200** 个样本，并同时写入 JSONL 归档。
- WebSocket 推送最新样本；停止后仍可查看 / 导出当前会话的缓冲数据。
- 采样失败会进入 `degraded`，连续失败 3 次后标记 `error`，并采用指数退避重试；
  恢复后自动回到 `running`。
- 最多同时运行 2 个剖析任务；采样会话数量未做硬限制，但历史完成会话会保留最近 10 个在内存中。

### 4. 深度剖析

1. 先探测目标，确认 `ncu` / `nsys` 可用；
2. 输入在目标环境执行的 workload 命令（单行，例如 `python train.py --steps 20`）；
3. 选择工具与参数；
4. 启动后通过 WebSocket 接收阶段变化，可随时取消；
5. 完成后查看汇总、结果表、原始日志，或导出 JSON。

#### ncu 参数

| 字段 | 说明 |
| --- | --- |
| `preset` | `speed-of-light` / `occupancy` / `memory`，默认 Speed of Light |
| `metrics` | 自定义 NCU 指标名列表；非空时覆盖预设 |
| `kernel_name` | kernel 正则过滤，例如 `.*gemm.*` |
| `launch_count` | 每个 kernel 的采集次数，1–100 |
| `timeout_s` | 采集超时，10–3600 秒 |

`ncu` 路径使用 `--csv --page raw` 输出，前端将耗时、SM/DRAM/L2/L1 吞吐等列转为可读表格。
结果表最多展示 300 个 kernel 行；原始输出保留在任务日志中（约 100 KB 截断）。

#### nsys 参数

- 固定采集 `cuda,nvtx,osrt`；
- 随后执行 `nsys stats --report cuda_gpu_kern_sum --report cuda_api_sum --format csv`；
- 报告保留在目标环境的 `/tmp/hg-profiler-<job-id>.nsys-rep`
  （容器模式下位于容器内部）；
- 每张统计表最多展示 200 行。

## 导出与归档

| 内容 | 位置 / 接口 |
| --- | --- |
| 会话 CSV | `GET /api/sessions/{id}/export?format=csv` |
| 会话 JSON | `GET /api/sessions/{id}/export?format=json` |
| 会话归档 | `$HG_PROFILER_DATA_DIR/sessions/*.jsonl` |
| 剖析任务 JSON | `GET /api/profilers/jobs/{id}/export` |
| 剖析原始日志 | `GET /api/profilers/jobs/{id}/log` |
| 剖析归档 | `$HG_PROFILER_DATA_DIR/profiling/<job-id>.json` |

`HG_PROFILER_DATA_DIR` 未设置时使用 `$XDG_STATE_HOME/hg-profiler`，再回退到
`~/.local/state/hg-profiler`。

会话 CSV 列为：

```text
timestamp,iso_time,device_index,device_name,<metric ids...>
```

会话 JSON 包含 `session` 元数据与全部缓冲样本；剖析 JSON 包含任务信息、结果表与日志。
目标连接信息（密码、私钥口令）不会写入磁盘。

## 前端

- 两个视图：**硬件监控** 与 **深度剖析**。
- 监控页突出 4 个主读数，其余指标收进次级读数列表，最后是全设备矩阵。
- 支持设备切换、指标选择、实时曲线、CSV/JSON 导出、停止采样。
- 深度剖析页包含工具选择、命令编辑器、参数、任务状态、汇总卡、结果表、日志与最近任务。
- 响应式：移动端自动隐藏目标栏；顶栏折叠为两行；图表横向滚动保证轴标签可读。
- 视觉采用石墨灰底 + 单一信号橙，避免纯黑在 OLED 等屏幕上的暗部细节丢失。

## 已知限制

- ncu / nsys 只支持 NVIDIA；其他厂商的深度剖析工具尚未接入。
- Nsight 工具版本必须支持目标 GPU；否则任务会失败并展示工具原始输出。
- 本地任务取消会终止整个进程组；SSH 取消会关闭连接；容器方式受运行时行为影响，
  容器内进程可能不会立即终止。
- 服务本身不内置鉴权；深度剖析会执行任意用户命令，必须部署在可信网络或认证代理之后。
- 会话历史只保留内存中的最近会话；完整样本以 JSONL 归档为准，当前没有历史会话浏览页面。
- Web 表单未暴露 `key_passphrase` 和 `strict_host_key`，可通过 API 调用使用。

## 安全提示

深度剖析命令会以目标用户权限执行，等同于远程命令执行能力。建议：

- 默认绑定 `127.0.0.1`；
- 对外提供服务时使用反向代理 + 身份认证 / IP 白名单；
- 使用最小权限的 SSH 账号；
- 不要在命令中硬编码密钥；目标凭据不会进入归档，但命令本身会。
