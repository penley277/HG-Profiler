# HG-Profiler

跨平台 GPU/NPU 性能采集控制台。通过 **本地 / SSH 远程主机 / 容器** 三种方式接入目标环境，统一采集
**NVIDIA、华为昇腾、海光 DCU** 的关键硬件指标，并通过 WebSocket 实时推送到 React 前端。

同时集成 **NVIDIA Nsight Compute（ncu）** 与 **NVIDIA Nsight Systems（nsys）** 深度剖析：
在目标环境包装用户 workload，采集逐 kernel 硬件计数器或 CUDA/NVTX 时间线，把解析后的指标表与原始日志展示到前端。

每条采集命令都在目标环境执行，原始厂商输出由各后端适配器解析并归一化到同一套指标模型，
因此前端、导出与会话归档不依赖任何具体芯片。

## 文档

- [功能说明](docs/features.md)：目标类型、芯片支持、指标目录、ncu/nsys 用法、导出与限制。
- [接口文档](docs/api.md)：REST、WebSocket、完整数据模型、状态码与 curl 示例。
- [架构设计](docs/architecture.md)：模块划分、监控/剖析数据流、传输层、存储与安全模型。
- [开发指南](docs/development.md)：本地运行、前端构建、测试、扩展新采集器与剖析工具。
- [命令行工具](docs/cli.md)：Rust CLI 的构建、目标选择、probe/sample/record、JSON 与退出码。

服务运行时另提供 Swagger UI：`http://<host>:<port>/docs`，OpenAPI JSON：`/openapi.json`。

## 支持矩阵

| 厂商 | 采集工具 | 关键指标（≥5） |
| --- | --- | --- |
| NVIDIA GPU | `nvidia-smi` | 设备利用率、显存占用/容量、显存利用率、温度、功耗/功耗墙、核心/显存频率、带宽利用率、风扇转速 |
| 华为昇腾 NPU | `npu-smi` | AICore 利用率、显存占用/容量、HBM 占用/容量、温度、功耗 |
| 海光 DCU | `rocm-smi` / `hy-smi` | 设备利用率、显存占用/容量、温度、功耗、核心/显存频率、带宽利用率、风扇转速 |

深度剖析工具（NVIDIA，目标环境需安装 CUDA Toolkit / Nsight）：

| 工具 | 采集内容 | 前端结果 |
| --- | --- | --- |
| `ncu` | 逐 kernel 硬件计数器：耗时、SM/DRAM/L2/L1 吞吐、Occupancy、访存字节 | Kernel 指标表、汇总卡、CSV 原始日志 |
| `nsys` | `cuda,nvtx,osrt` trace | GPU Kernel 汇总、CUDA API 汇总、报告文件路径、原始日志 |

设备自动识别：后端并行探测各厂商工具，首个命中者启用。厂商工具不可用时返回可读的探测失败原因。

## 架构

完整设计、时序图与扩展机制见 [docs/architecture.md](docs/architecture.md)。

```mermaid
flowchart LR
  UI[React Dashboard] -->|REST + WebSocket| API[FastAPI]
  API --> MGR[Session Manager]
  API --> JOB[Profiling Job Manager]
  MGR --> COL[Collector<br/>NVIDIA / Ascend / Hygon]
  JOB --> TOOL[ncu / nsys]
  COL --> TR[Transport]
  TOOL --> TR
  TR --> L[Local shell]
  TR --> S[SSH / asyncssh]
  TR --> C[docker / podman exec]
  MGR --> BUF[(Ring buffer)]
  MGR --> ARC[(JSONL archive)]
  JOB --> JARC[(Job JSON archive)]
```

- `src/hg_profiler/collectors/`：厂商适配器。`base.Collector` 定义探测、采集与指标目录；
  `nvidia.py`、`ascend.py`、`hygon.py` 只负责命令与解析。
- `src/hg_profiler/profilers/`：深度剖析工具。`ncu.py` / `nsys.py` 负责命令构造与 CSV 解析，
  `jobs.py` 负责异步任务、取消、进度广播与归档。
- `src/hg_profiler/transports.py`：命令执行抽象。容器传输可叠加在本地或 SSH 传输之上；
  本地命令在独立进程组中执行，取消/超时会终止整个进程树。
- `src/hg_profiler/sessions.py`：采样循环、环形缓冲、订阅者广播、错误退避与 JSONL 归档。
- `src/hg_profiler/api.py`：REST 控制面、WebSocket 推流、CSV/JSON 导出与静态站点。
- `frontend/`：React 18 + esbuild 单页控制台；构建产物写入 `src/hg_profiler/web/static/`。

## 快速开始

```bash
uv sync
# 前端已提交构建产物，修改前端后重新构建：
cd frontend && npm install && npm run build && cd ..

uv run hg-profiler --host 127.0.0.1 --port 8000
# 需要被其他机器访问时：
uv run hg-profiler --host 0.0.0.0 --port 8000
```

打开 <http://127.0.0.1:8000>：

1. 选择「本地 / SSH 远程 / 容器」，填写连接信息；
2. 「探测设备」确认厂商、设备、指标，以及 `ncu` / `nsys` 是否可用；
3. 「开始采集」，实时查看曲线、指标卡与全设备矩阵；
4. 切换到「深度剖析」，输入 workload 命令并启动 ncu / nsys 任务；
5. 导出 CSV / JSON，或读取归档 JSONL / 剖析任务 JSON。

SSH 支持密码或私钥（留空则使用 SSH agent / 默认密钥）。默认不校验 known_hosts，
需要严格校验时在 API 请求中设置 `strict_host_key: true`。

容器模式通过 `docker exec` / `podman exec` 在容器内执行采集命令，也可指定容器所在远程主机。

### 命令行（Rust CLI）

`cli/` 提供无守护进程的 Rust CLI，供脚本与 agent 调用，复用同一套采集器、解析器与目标接入逻辑：

```bash
cd cli && cargo build --release
./target/release/hg-profiler probe --json
./target/release/hg-profiler sample --interval 1 --duration 30 --format jsonl
./target/release/hg-profiler record ncu --json --command "python train.py"
```

构建、目标选择、NDJSON 事件、JSON schema 与退出码见 [docs/cli.md](docs/cli.md)。

预编译静态二进制见 [Releases](https://github.com/penley277/HG-Profiler/releases)：
x86_64 与 aarch64 两种架构，musl 静态链接，不依赖目标机 glibc 版本。

### ncu / nsys 深度剖析

- **ncu**：提供 Speed of Light、Occupancy、访存三套指标预设，也支持逗号分隔的自定义指标；
  可设置 kernel 正则过滤与每个 kernel 的采集次数。输出解析自 `ncu --csv --page raw`。
- **nsys**：固定采集 `cuda,nvtx,osrt`，随后调用 `nsys stats --format csv` 生成
  GPU Kernel 与 CUDA API 汇总表；`.nsys-rep` 报告保留在目标环境的
  `/tmp/hg-profiler-<job-id>.nsys-rep`。
- 两者均支持本地、SSH 与容器目标；任务通过 WebSocket 推送阶段与完成事件，可随时取消。
- 剖析任务元数据/结果归档于 `$HG_PROFILER_DATA_DIR/profiling/`。
- Nsight 版本需支持目标 GPU；例如旧版 Nsight Compute 在 Blackwell 上会返回
  “Profiling is not supported on device”。此类工具输出会原样展示在任务日志中。

> **安全提示**：深度剖析需要执行用户提供的命令行，命令会以目标用户权限运行。
> 请仅在可信环境使用，或将服务绑定在 `127.0.0.1` 并置于认证代理之后。

## API

以下为常用端点；完整字段、状态码、WebSocket 事件与示例见 [docs/api.md](docs/api.md)。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/health` | 健康检查 |
| `GET` | `/api/metrics` | 全量归一化指标目录 |
| `POST` | `/api/probe` | 探测厂商、设备、指标与首个样本 |
| `POST` | `/api/sessions` | 创建并启动采样会话 |
| `GET` | `/api/sessions` | 会话列表 |
| `GET` | `/api/sessions/{id}/samples?limit=300` | 最近样本 |
| `POST` | `/api/sessions/{id}/stop` | 停止会话 |
| `DELETE` | `/api/sessions/{id}` | 停止并移除会话 |
| `GET` | `/api/sessions/{id}/export?format=csv\|json` | 导出 |
| `WS` | `/api/sessions/{id}/stream` | `hello` / `sample` / `error` / `status` 事件流 |
| `GET` | `/api/profilers/catalog` | ncu / nsys 工具与预设目录 |
| `POST` | `/api/profilers/tools` | 在目标环境检测 ncu / nsys 可用性 |
| `POST` | `/api/profilers/jobs` | 启动 ncu / nsys 剖析任务 |
| `GET` | `/api/profilers/jobs` | 任务列表（不含大字段） |
| `GET` | `/api/profilers/jobs/{id}` | 任务详情、结果与日志 |
| `POST` | `/api/profilers/jobs/{id}/cancel` | 取消任务 |
| `GET` | `/api/profilers/jobs/{id}/export` | 导出任务 JSON |
| `GET` | `/api/profilers/jobs/{id}/log` | 下载原始日志 |
| `WS` | `/api/profilers/jobs/{id}/stream` | `hello` / `progress` / `done` 事件流 |

探测示例：

```bash
curl -X POST http://127.0.0.1:8000/api/probe \
  -H 'Content-Type: application/json' \
  -d '{"kind":"ssh","host":"10.0.0.8","user":"root","key_path":"~/.ssh/id_ed25519"}'
```

启动 NCU 剖析：

```bash
curl -X POST http://127.0.0.1:8000/api/profilers/jobs \
  -H 'Content-Type: application/json' \
  -d '{
    "target": {"kind": "local"},
    "tool": "ncu",
    "command": "python train.py --steps 20",
    "preset": "speed-of-light",
    "kernel_name": ".*gemm.*",
    "launch_count": 1,
    "timeout_s": 600
  }'
```

会话归档位于 `$HG_PROFILER_DATA_DIR/sessions/`，默认
`~/.local/state/hg-profiler/sessions/`。归档首行为元数据，后续每行一个样本；
目标连接信息（含密码、私钥口令）不会写入磁盘。

## 指标模型

所有后端输出统一为：

```json
{
  "ts": 1796604583.98,
  "devices": [
    {"index": 0, "name": "NVIDIA GeForce RTX 5090",
     "metrics": {"gpu.util": 100.0, "gpu.temperature": 43.0, "gpu.power": 107.17}}
  ]
}
```

指标 ID 与单位定义在 `src/hg_profiler/metrics.py`；缺失值统一为 `null`，前端显示 `—`。
比率类指标由后端在原始计数基础上计算（例如显存利用率 = 已用 / 总量）。

## 扩展新 GPU

更多实现细节与剖析工具扩展见 [docs/development.md](docs/development.md)。

1. 新建 `src/hg_profiler/collectors/vendor.py`，继承 `Collector`：
   - 声明 `vendor`、`vendor_label`、`name` 与 `metric_ids`；
   - 实现 `detect()`（工具是否可用）；
   - 实现 `collect()`（执行命令并返回 `Collection`）。
2. 解析结果映射到已有指标 ID；确有新硬件特征时在 `metrics.py` 中新增 `MetricDef`
   （`category` 决定前端卡片配色）。
3. 在 `collectors/__init__.py` 的 `COLLECTORS` 注册。
4. 为解析器添加固定文本/JSON 夹具测试，无需真实硬件。

采集器只依赖 `Transport`，因此本地、SSH 与容器三种部署方式自动复用。

## 扩展新的剖析工具

1. 新建 `src/hg_profiler/profilers/vendor.py`，继承 `BaseProfilingTool`：
   - 声明 `id`、`label`、`description` 与 `presets`；
   - 实现 `run()`：构造工具命令，调用 `transport.run()`，返回 `RunOutcome`；
   - 工具可用性检测默认执行 `<id> --version`，可按需覆盖 `probe()`。
2. 在 `profilers/__init__.py` 的 `TOOLS` 注册，并在 `models.ProfilingRequest.tool`
   的 `Literal` 中加入新工具 ID。
3. 解析工具输出为 `ProfilingTable` / `ProfilingSummaryItem`，前端会自动渲染表格与汇总卡。
4. 使用固定输出夹具为解析器补充测试；`ncu`/`nsys` 的测试位于 `tests/test_profilers.py`。

## 验证

```bash
uv run python -m unittest discover -s tests -v
```

测试覆盖三家厂商的解析器（含 `N/A`、多芯片、单位换算、零容量）、指标目录完整性、
会话生命周期/广播/停止/归档脱敏、容器命令组合与目标参数校验，以及
ncu raw CSV / nsys stats CSV 解析、任务完成/取消/不可用工具处理、
本地进程组取消延迟与剖析任务归档。
