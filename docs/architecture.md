# 架构设计

## 目标与原则

1. **同一套观测模型覆盖异构硬件**：厂商差异收敛在采集器和解析器内，API、前端、导出只面向统一指标。
2. **同一套传输覆盖本地 / SSH / 容器**：采集器与剖析工具只依赖命令执行抽象，不感知部署形态。
3. **低依赖、可单机运行**：FastAPI + 内存任务模型 + JSONL 归档，不引入数据库、消息队列或外部 Agent。
4. **故障可解释**：认证、工具缺失、GPU 不支持、解析失败都保留原始输出，并给出可操作的错误。
5. **可扩展**：新增 GPU 厂商只需实现 `Collector`；新增剖析工具只需实现 `BaseProfilingTool` 并注册。

## 系统上下文

```mermaid
flowchart LR
  UI["React 控制台<br/>浏览器"] -->|REST / WebSocket| API["FastAPI"]
  API --> SM["SessionManager"]
  API --> JM["ProfilingJobManager"]
  SM --> CO["Collectors<br/>NVIDIA / Ascend / Hygon"]
  JM --> PT["Profiling Tools<br/>ncu / nsys"]
  CO --> TR["Transport"]
  PT --> TR
  TR --> L["Local shell"]
  TR --> S["SSH / asyncssh"]
  TR --> C["docker / podman exec"]
  SM --> BUF["内存环形缓冲"]
  SM --> ARC["会话 JSONL"]
  JM --> JARC["任务 JSON"]
```

系统是单进程 asyncio 服务：

- 每个监控会话一个异步采样任务；
- 每个剖析任务一个异步任务，独立建立/关闭传输连接；
- API 与任务通过内存对象交互，WebSocket 向浏览器扇出事件；
- 进程退出时 `lifespan` 取消所有会话和任务。

## 后端模块

| 模块 | 职责 |
| --- | --- |
| `src/hg_profiler/api.py` | FastAPI 应用、REST/WS 路由、错误映射、静态站点、生命周期 |
| `src/hg_profiler/models.py` | Pydantic 线上模型：Target、Sample、Session、ProfilingRequest 等 |
| `src/hg_profiler/metrics.py` | 统一指标目录（ID、名称、单位、类别） |
| `src/hg_profiler/transports.py` | `LocalTransport` / `SSHTransport` / `ContainerTransport`，命令执行与取消 |
| `src/hg_profiler/collectors/` | 厂商探测、命令构造、输出解析、指标归一化 |
| `src/hg_profiler/sessions.py` | 会话生命周期、采样循环、缓冲、广播、归档 |
| `src/hg_profiler/profilers/` | ncu/nsys 命令构造、CSV 解析、任务生命周期、归档 |
| `src/hg_profiler/config.py` | 数据目录解析（`HG_PROFILER_DATA_DIR` / XDG） |
| `src/hg_profiler/web/static/` | 已构建的 React 前端、字体与样式 |

## 监控数据流

```mermaid
sequenceDiagram
  participant U as Browser
  participant A as FastAPI
  participant SM as SessionManager
  participant C as Collector
  participant T as Transport
  participant J as JSONL

  U->>A: POST /api/probe {target}
  A->>T: 建立连接
  A->>C: detect（并行三家）
  A->>C: collect 一次 + detect ncu/nsys
  A-->>U: ProbeResult

  U->>A: POST /api/sessions {target, interval}
  A->>SM: start()
  SM->>T: 新连接
  SM->>C: detect + 首次 collect
  SM->>SM: 创建 Session 并启动采样 task
  A-->>U: SessionCreated

  U->>A: WS /stream
  A->>SM: subscribe()
  A-->>U: hello + backlog

  loop 每个间隔
    SM->>C: collect()
    C->>T: 厂商命令
    T-->>C: 文本
    C-->>SM: Collection（归一化指标）
    SM->>SM: append Sample（最多 1200）
    SM->>J: 追加一行 JSONL
    SM-->>A: sample 事件
    A-->>U: {"type":"sample"}
  end

  U->>A: POST /stop
  A->>SM: stop()
  SM->>SM: cancel task / close transport
  SM-->>U: status stopped
```

### 探测与错误分层

- 探测命令并行发出（`asyncio.gather`），但 SSH 传输内部有锁，因此同一连接上的命令实际串行。
- 厂商工具不存在时只返回非零退出码，探测返回 `None`；最终得到 `NoCollectorError`（HTTP 422）。
- SSH/容器连接本身失败会抛出 `TransportError`；如果没有任何采集器命中且存在传输错误，优先返回该错误（HTTP 502），避免误报“没有 GPU”。
- 探测同时执行 `ncu --version`、`nsys --version`，结果写入 `ProbeResult.tools`。

## 采集器抽象

```python
class Collector(ABC):
    vendor: str
    vendor_label: str
    name: str
    metric_ids: tuple[str, ...]

    @classmethod
    async def detect(cls, transport) -> Collector | None: ...
    async def collect(self, transport) -> Collection: ...
```

`Collection` 包含静态设备信息、每设备样本和元信息。采集器只返回统一 ID，
例如把 `nvidia-smi` 的 `utilization.gpu` 映射为 `gpu.util`，把 `memory.used / total`
计算为 `gpu.memory.util`。

缺失值统一为 `None`，避免用 0 伪造数据。

### 厂商适配

| 采集器 | 命令 | 解析方式 |
| --- | --- | --- |
| `NvidiaCollector` | `nvidia-smi --query-gpu=... --format=csv,noheader,nounits` | CSV；字段缺失时回退到兼容字段集 |
| `AscendCollector` | `npu-smi info` | 按表格行解析 NPU 卡级功率/温度与 chip 级利用率/内存 |
| `HygonCollector` | `rocm-smi` / `hy-smi --json` | JSON 卡片，模糊匹配不同版本文案；字节转 MiB |

## 传输层

```python
class Transport(Protocol):
    description: str
    async def run(command, timeout) -> CommandResult: ...
    async def abort() -> None: ...
    async def close() -> None: ...
```

### 本地

- 通过 `asyncio.create_subprocess_shell` 执行；
- 自动加 `env LC_ALL=C LANG=C`，保证厂商工具输出语言稳定；
- POSIX 上使用独立进程组（`start_new_session=True`）；
- 超时/取消使用 `killpg(SIGKILL)` 终止整个进程树，并 yield 一次事件循环以回收 SIGCHLD；
- 保留每个进程的 stdout/stderr，返回退出码。

### SSH

- `asyncssh` 懒连接，一个传输实例串行执行命令（内部锁）；
- 支持密码、私钥、口令、known_hosts 策略；
- 认证失败会附加密码/私钥/`ssh-copy-id` 提示；
- `abort()` 直接断开连接，用于取消远程任务。

### 容器

- 在基础传输上组合：`docker exec <container> env LC_ALL=C LANG=C <cmd>`；
- 基础传输可以是本地或 SSH；
- Docker daemon 错误（退出码 125）转换为 `TransportError`；
- 取消会杀掉 `docker exec` 客户端；容器内进程是否退出取决于运行时，属于尽力而为。

## 会话模型

`Session` 管理：

- 采样循环：采集 → 追加缓冲 → 写归档 → 广播 → 按间隔休眠；
- 失败退避：`interval * 2^failures`，上限 10 秒；
- 状态：`running` → `degraded` → `error`，恢复后广播 `running`；
- 订阅者：每个 WebSocket 一个 `asyncio.Queue`（容量 256），慢消费者丢中间事件；
- 环形缓冲：默认 1200 个样本（`deque(maxlen=1200)`）；
- 停止：取消 task、等待退出、关闭传输、关闭归档文件、广播 sentinel；
- 归档：每个会话一个 JSONL 文件，首行元数据，后续每行一个样本；
- 内存中已停止会话超过 10 个时，在下一次启动会话时淘汰最旧的会话。

`SessionManager` 负责探测、启动、查询、停止、删除，并在应用退出时统一关闭。

## 剖析任务模型

```mermaid
sequenceDiagram
  participant U as Browser
  participant A as FastAPI
  participant JM as JobManager
  participant T as Tool
  participant X as Transport
  participant F as Job JSON

  U->>A: POST /api/profilers/jobs
  A->>JM: start(request)
  JM->>X: 新连接
  JM->>T: probe(--version)
  alt 工具不可用
    JM-->>A: ToolUnavailableError (422)
  else 可运行
    JM->>JM: 创建 Job，检查并发上限
    JM->>T: run(transport, request, job_id, emit)
    T->>X: ncu / nsys 命令
    X-->>T: stdout/stderr
    T->>T: 解析 CSV / 生成结果表
    T-->>JM: RunOutcome
    JM->>F: 写任务 JSON
    JM-->>U: WebSocket done
  end
```

- `ncu`：单阶段，`--csv --page raw`，解析宽表；每张结果表最多 300 行。
- `nsys`：两阶段，先 `nsys profile` 生成 `.nsys-rep`，再 `nsys stats` 输出 CSV；
  报告路径 `/tmp/hg-profiler-<job-id>.nsys-rep`（目标环境）。
- 任务日志最多保留约 100 KB；ncu 每张表最多 300 行，nsys 每张表最多 200 行。
- 状态为 `succeeded` 的前提是至少有一张结果表；工具退出码非 0 时仍可成功，
  由 `error` 字段携带警告。
- 同一时刻最多 2 个运行中任务，内存最多保留 20 个任务。
- 取消时先取消 asyncio task，必要时调用 `transport.abort()`，保证接口在秒级返回。

## API 与事件模型

- REST 只做控制面：探测、会话、任务、导出。
- 采样数据不轮询，通过 WebSocket 推送。
- 会话 WS：`hello`（含 backlog）、`sample`、`error`、`status`。
- 任务 WS：`hello`、`progress`、`done`、`status`。
- 错误统一映射为 `HTTPException`：
  - 无 GPU / 工具不可用 → 422；
  - 连接 / 工具执行错误 → 502；
  - 并发超限 → 429；
  - 不存在 → 404。
- 静态站点由同一进程提供：`/` 返回 `index.html`，`/static/*` 提供 JS/CSS/字体。

## 存储布局

```text
$HG_PROFILER_DATA_DIR/
├── sessions/
│   └── <unix-ts>-<rand>.jsonl     # 首行 meta，后续每行 sample
└── profiling/
    └── <job-id>.json              # 完整 ProfilingJobInfo
```

- 默认 `$XDG_STATE_HOME/hg-profiler`，否则 `~/.local/state/hg-profiler`；
- 会话归档的 meta 行不包含 target（密码、私钥口令不会落盘）；
- 剖析任务归档不含 target，但包含用户命令；命令中如含密钥由使用者自行负责；
- 内存中的会话/任务与磁盘归档是两套生命周期，重启后 API 不自动恢复内存对象。

## 前端架构

```mermaid
flowchart TD
  App["App.jsx<br/>视图/目标/错误"] --> Target["TargetForm<br/>目标与探测"]
  App --> Dash["Dashboard<br/>监控"]
  App --> Profile["ProfilePanel<br/>深度剖析"]
  Dash --> Chart["LineChart / Sparkline"]
  Dash --> Table["DeviceTable"]
  Profile --> Result["ResultView<br/>汇总+表"]
```

- React 18，函数组件 + hooks；无路由库，使用 `view` 状态切换「硬件监控 / 深度剖析」。
- 数据流：
  - `useSessionStream` 负责 WS 重连（指数退避）、hello + backlog、采样缓冲；
  - `useProfilingJob` 负责任务阶段与最终结果；
  - 探测、会话、任务、导出通过 `api.js` 的 `fetch` 封装。
- 视觉系统集中在 `frontend/src/styles.css`：
  - 石墨灰基底 + 单一信号橙；
  - IBM Plex Sans / Mono 本地字体；
  - 主读数、次级读数、明细表三级信息密度；
  - 移动端双行顶栏，采样/剖析时隐藏目标栏，图表横向滚动。
- 构建：`esbuild` 单入口打包到 `src/hg_profiler/web/static/app.js`；
  字体与 CSS 由 `build.mjs` 复制；产物随 Python wheel 分发。

## 安全模型

### 风险

- **命令执行**：剖析接口接受任意单行 shell 命令，并以目标用户权限执行。
- **凭据**：SSH 密码/私钥口令保存在进程内存；不进入归档，但可能出现在进程内存转储或日志中。
- **主机校验**：默认关闭 SSH known_hosts 校验，存在中间人风险。
- **无内置鉴权**：任何能访问 API 的调用方都能探测、采样、执行剖析命令。
- **报告文件**：nsys 报告保留在目标环境 `/tmp`，可能包含 workload 数据。

### 建议

1. 默认绑定 `127.0.0.1`；
2. 对外访问时使用反向代理 + 认证、IP 白名单或 VPN；
3. 使用专用、低权限的 SSH 账号；
4. 开启 `strict_host_key=true` 并维护 known_hosts；
5. 不在命令中硬编码长期密钥；
6. 在生产环境限制容器运行时和可执行命令白名单（如需强隔离，应在网关层实现）。

## 扩展点

### 新增 GPU 厂商

1. 新建 `src/hg_profiler/collectors/vendor.py`，实现 `Collector`；
2. 声明 `vendor`、`vendor_label`、`name`、`metric_ids`；
3. 映射到现有指标；确有新指标时在 `metrics.py` 添加 `MetricDef`；
4. 在 `collectors/__init__.py` 的 `COLLECTORS` 注册；
5. 为解析器增加固定输出夹具测试。

### 新增剖析工具

1. 新建 `src/hg_profiler/profilers/tool.py`，继承 `BaseProfilingTool`；
2. 实现 `run()`，返回 `RunOutcome`（结果表 + 日志 + 错误/警告）；
3. 在 `profilers/__init__.py` 的 `TOOLS` 注册；
4. 在 `models.ProfilingRequest.tool` 的 `Literal` 增加 ID；
5. 前端工具选择来自 `/api/profilers/catalog` 与探测结果，通常无需改 UI；
   如需工具专属参数，在 `ProfilePanel` 增加字段并扩展请求模型。

### 新增传输方式

实现 `Transport` 协议（`run` / `abort` / `close`），在 `build_transport` 中构造即可；
采集器和剖析工具无需修改。

## 设计取舍

- **命令行而非厂商 SDK**：兼容现有集群、容器和远程主机，不要求 Python 侧安装 CUDA/HIP 绑定；
  代价是依赖工具输出格式，需要夹具测试兜底。
- **统一指标而非原样透传**：前端和导出稳定；代价是新硬件特征需要显式扩展指标目录。
- **进程内任务而非 Celery/队列**：单机部署简单、取消链路短；代价是不支持多副本共享任务状态。
- **JSONL 归档而非数据库**：易于查看、追加和迁移；代价是历史检索能力有限。
- **WebSocket 扇出而非轮询**：实时性高；慢客户端会丢中间样本，但不会拖垮采集任务。
