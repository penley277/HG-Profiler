# 开发指南

## 环境要求

- Python ≥ 3.12
- [uv](https://docs.astral.sh/uv/)（依赖与运行）
- Node.js ≥ 12 + npm（前端构建；推荐 Node 18+）
- Rust ≥ 1.75 + Cargo（仅构建 `cli/` 时需要）
- 目标环境中的厂商工具：`nvidia-smi` / `npu-smi` / `rocm-smi`
- 深度剖析：`ncu` / `nsys`（目标环境）
- `sshpass`（可选；CLI 使用 SSH 密码或私钥口令认证时需要）

## 本地运行

```bash
uv sync
cd frontend && npm install && npm run build && cd ..
uv run hg-profiler --host 127.0.0.1 --port 8000
```

打开 <http://127.0.0.1:8000>。需要局域网访问时改为 `--host 0.0.0.0`。

开发模式：

```bash
# 后端热重载
uv run hg-profiler --reload

# 前端监听（另一个终端）
cd frontend
npm run watch
```

前端构建产物写入 `src/hg_profiler/web/static/`：

- `app.js`：React 打包结果
- `styles.css`：从 `frontend/src/styles.css` 复制
- `fonts/*.woff2`：从 `@fontsource` 复制
- `index.html`：手写入口

提交前端改动前必须重新执行 `npm run build`，否则 Python 服务仍会提供旧产物。

## Rust CLI

`cli/` 是独立的 Cargo 工程，编译为单个二进制，不依赖 Python 运行时：

```bash
cd cli
cargo build --release
./target/release/hg-profiler probe --json
cargo test
cargo clippy --all-targets -- -D warnings
```

设计约束：

- 不引入 async runtime；命令执行使用 std 进程 + 独立进程组，超时/中断时 `kill(-pgid)`；
- 参数解析手写，依赖仅 `serde` / `serde_json` / `libc`；
- SSH 调用系统 `ssh`，密码/口令通过 `sshpass -e` 传递；
- 解析器位于 `cli/src/collectors/` 与 `cli/src/profilers/`，与 Python 版使用相同夹具；
- 发布用静态产物由 `./release.sh` 生成，CI 见 `.github/workflows/cli-release.yml`；
- 命令、JSON 输出与退出码约定见 [命令行工具](cli.md)。

## 项目结构

```text
.
├── src/hg_profiler/
│   ├── __init__.py          # CLI 入口 (uvicorn)
│   ├── api.py               # FastAPI 路由 / WebSocket / 静态站点
│   ├── models.py            # Pydantic 线上模型
│   ├── metrics.py           # 统一指标目录
│   ├── sessions.py          # 采样会话与环形缓冲
│   ├── transports.py        # 本地 / SSH / 容器命令执行
│   ├── collectors/
│   │   ├── __init__.py      # 采集器注册与探测
│   │   ├── base.py          # Collector / Collection / 解析工具
│   │   ├── nvidia.py
│   │   ├── ascend.py
│   │   └── hygon.py
│   ├── profilers/
│   │   ├── __init__.py      # 工具注册与目录
│   │   ├── base.py          # BaseProfilingTool / RunOutcome
│   │   ├── ncu.py
│   │   ├── nsys.py
│   │   └── jobs.py          # ProfilingJob / JobManager
│   └── web/static/          # 构建后的前端
├── frontend/
│   ├── src/
│   │   ├── App.jsx
│   │   ├── api.js
│   │   ├── components/
│   │   ├── hooks/
│   │   ├── styles.css
│   │   └── utils.js
│   └── build.mjs
├── cli/                     # Rust CLI（无守护进程）
│   ├── Cargo.toml
│   ├── release.sh           # 双架构 musl 静态产物
│   ├── src/
│   │   ├── main.rs          # 参数解析与子命令
│   │   ├── lib.rs
│   │   ├── collectors/      # 厂商采集与解析
│   │   ├── profilers/       # ncu / nsys 包装与解析
│   │   ├── transport.rs     # 本地 / SSH / 容器
│   │   └── …
│   └── tests/parsers.rs     # 固定输出夹具测试
├── .github/
│   └── workflows/
│       └── cli-release.yml  # CLI 静态产物 CI
├── tests/
│   ├── test_parsers.py
│   ├── test_sessions.py
│   ├── test_profilers.py
│   └── test_transports.py
├── docs/
└── README.md
```

## 测试

```bash
uv run python -m unittest discover -s tests -v
```

Rust CLI 使用同一批夹具：

```bash
cd cli
cargo test
cargo clippy --all-targets -- -D warnings
```

覆盖范围：

- 三家厂商解析器：N/A、多 chip、单位换算、零容量；
- 指标目录完整性（每家 ≥5 个指标）；
- 会话生命周期、广播、停止、归档脱敏、连接错误传播；
- 容器命令组合、目标参数校验；
- ncu raw CSV / nsys stats CSV 解析；
- 剖析任务完成、取消、工具不可用、归档；
- 本地进程组取消延迟。

Rust CLI 的测试覆盖三家厂商解析器、ncu/nsys CSV 解析与传输回放、容器命令组合、
本地超时与进程组终止。

单元测试不需要真实 GPU；真实硬件行为需在目标环境手工验证。
修改解析器时，优先使用真实工具输出作为固定夹具。

## 新增 GPU 采集器

### 1. 创建采集器

`src/hg_profiler/collectors/vendor.py`：

```python
from ..models import DeviceInfo, DeviceSample
from ..transports import Transport
from .base import Collection, Collector, CollectorError

class VendorCollector(Collector):
    vendor = "vendor"
    vendor_label = "Vendor GPU"
    name = "vendor-smi"
    metric_ids = ("gpu.util", "gpu.memory.used", "gpu.temperature", "gpu.power", "gpu.clock.sm")

    @classmethod
    async def detect(cls, transport: Transport) -> "VendorCollector | None":
        result = await transport.run("vendor-smi --version", timeout=8)
        return cls() if result.ok else None

    async def collect(self, transport: Transport) -> Collection:
        result = await transport.run("vendor-smi ...")
        if not result.ok:
            raise CollectorError(result.stderr[-400:])
        # 解析 → 统一指标
        return Collection(
            devices=[DeviceInfo(index=0, name="Vendor GPU 0")],
            samples=[DeviceSample(index=0, name="Vendor GPU 0", metrics={...})],
            meta={"tool": "vendor-smi"},
        )
```

### 2. 指标映射

- 尽量映射到 `src/hg_profiler/metrics.py` 中已有 ID；
- 新硬件特征需要新增 `MetricDef`（ID、名称、单位、category）；
- 缺失值使用 `None`，不要用 0 代替；
- 比率类指标由采集器从原始计数计算。

### 3. 注册

在 `src/hg_profiler/collectors/__init__.py`：

```python
COLLECTORS = (NvidiaCollector, AscendCollector, HygonCollector, VendorCollector)
```

探测按元组顺序选择第一个命中者，SSH/传输错误会被优先上报。

### 4. 测试

在 `tests/test_parsers.py` 增加固定输出夹具，验证：

- 设备数量与命名；
- 指标映射、单位转换、零值/N/A；
- 多设备/多 chip 关联；
- 指标目录覆盖 ≥5。

## 新增剖析工具

### 1. 实现工具

`src/hg_profiler/profilers/tool.py`：

```python
from ..models import ProfilingResult, ProfilingTable
from .base import BaseProfilingTool, RunOutcome, combine_log, diagnostic_line

class MyTool(BaseProfilingTool):
    id = "mytool"
    label = "My Profiler"
    description = "…"
    presets = {}

    async def run(self, transport, request, job_id, emit):
        await emit("正在采集…")
        result = await transport.run(f"mytool {request.command}", timeout=request.timeout_s)
        log = combine_log(result)
        if not result.ok:
            return RunOutcome(ProfilingResult(tool=self.id), result.code, log,
                              error=diagnostic_line(result.stderr))
        tables = [...]
        return RunOutcome(
            result=ProfilingResult(tool=self.id, tables=tables),
            return_code=result.code,
            log=log,
        )
```

要求：

- 至少返回一张 `ProfilingTable` 才会判定任务 `succeeded`；
- 原始输出写入 `log`，失败原因写 `error`；
- 超时/取消由 `Transport` 与 `ProfilingJob` 处理，工具本身不必额外实现取消；
- 结果表行数应设上限，避免 WebSocket 负载过大。

### 2. 注册

- `src/hg_profiler/profilers/__init__.py` 的 `TOOLS`；
- `src/hg_profiler/models.py` 中 `ProfilingRequest.tool` 的 `Literal`；
- 前端会自动读取 `/api/profilers/catalog` 和探测工具列表；
- 工具专属参数需要在 `ProfilingRequest` 与 `ProfilePanel` 中同时扩展。

### 3. 测试

在 `tests/test_profilers.py` 中：

- 用固定 stdout 测试解析器；
- 用 ReplayTransport 测试命令构造和结果归一化；
- 测试工具不可用与取消路径。

## 新增传输方式

实现 `Transport` 协议：

```python
class MyTransport:
    description = "..."

    async def run(self, command, timeout=15) -> CommandResult: ...
    async def abort(self) -> None: ...
    async def close(self) -> None: ...
```

在 `build_transport()` 中构造。注意：

- 命令必须加 `LC_ALL=C LANG=C`（或等价）以稳定解析；
- 超时与取消必须能终止/放弃正在执行的命令；
- 不要在错误信息中泄露密码或私钥内容。

## 调试

### 接口

```bash
curl -s http://127.0.0.1:8000/api/health
curl -s -X POST http://127.0.0.1:8000/api/probe \
  -H 'Content-Type: application/json' -d '{"kind":"local"}'
```

Swagger：<http://127.0.0.1:8000/docs>

### WebSocket

```bash
wscat -c ws://127.0.0.1:8000/api/sessions/<id>/stream
wscat -c ws://127.0.0.1:8000/api/profilers/jobs/<id>/stream
```

### 常见错误

| 现象 | 排查 |
| --- | --- |
| `Permission denied` | 密码/私钥错误、目标未授权该公钥、账号限制、2FA |
| `未检测到受支持的 GPU/NPU` | 目标未安装厂商工具，或命令不在 PATH |
| `docker is not installed` | 容器运行时缺失；SSH 模式下检查远程主机 |
| `Profiling is not supported on device` | Nsight 版本不支持当前 GPU，升级工具 |
| `普通用户没有 GPU 计数器权限` | ncu 需要权限配置 / root，参见 NVIDIA 文档 |
| WS 404 / 4404 | 会话或任务 ID 不存在，或服务已重启 |

### 环境变量

| 变量 | 作用 |
| --- | --- |
| `HG_PROFILER_DATA_DIR` | 覆盖会话/任务归档根目录 |
| `XDG_STATE_HOME` | 未设置 `HG_PROFILER_DATA_DIR` 时的状态目录基准 |
| `HG_PROFILER_SSH_PASSWORD` | Rust CLI 的 SSH 密码（等价于 `--password`） |
| `HG_PROFILER_SSH_PASSPHRASE` | Rust CLI 的私钥口令（等价于 `--passphrase`） |
| `SSH_AUTH_SOCK` | SSH agent socket（Python `asyncssh` 与 Rust CLI 的系统 `ssh` 均会使用） |

## 代码约定

- 所有线上数据使用 Pydantic 模型，避免裸 `dict`；
- 采集器/工具只依赖 `Transport`，不得直接建立 SSH/容器连接；
- 命令构造使用 `shlex.quote`，目标字段做白名单/字符校验；
- 不在日志与归档中写入密码、私钥口令；
- 异步任务必须处理 `CancelledError` 并关闭传输；
- 新增解析器必须有固定输出测试，不依赖真实 GPU；
- 前端改动后运行 `npm run build`，并确保 `styles.css` 同步复制到静态目录。

## 打包

```bash
cd frontend && npm run build && cd ..
uv build
```

`uv build` 生成 sdist 与 wheel；构建后端会把 `src/hg_profiler/web/static/`（含字体）
一并打入 wheel，安装后可直接运行，无需 Node 环境。

Rust CLI 独立构建与分发：

```bash
cd cli
./release.sh
# dist/hg-profiler-<version>-linux-{x86_64,aarch64}-musl.tar.gz
# dist/SHA256SUMS
```

产物为 musl 静态链接，不依赖目标机 glibc；脚本使用 rustup 的 musl target 与 `rust-lld`，
无需交叉编译器或 Docker。推送 `cli-v<version>` 标签时 `.github/workflows/cli-release.yml`
会自动构建并发布到 GitHub Release。开发机调试仍可直接 `cargo build --release`，或执行
`cargo install --path cli` 安装到 `~/.cargo/bin`。
