# 接口文档

- Base URL：`http://<host>:<port>`
- 请求与响应：`application/json; charset=utf-8`
- 时间戳：Unix 秒，浮点数
- 交互式文档：`GET /docs`（Swagger UI）、`GET /openapi.json`
- 当前版本：`0.1.0`

服务本身不提供鉴权。将接口暴露到非可信网络前，请在反向代理层增加认证与访问控制。

## 目录

- [错误处理](#错误处理)
- [数据模型](#数据模型)
- [系统接口](#系统接口)
- [硬件监控接口](#硬件监控接口)
- [深度剖析接口](#深度剖析接口)
- [WebSocket](#websocket)
- [参数限制](#参数限制)
- [调用示例](#调用示例)

## 错误处理

普通错误返回：

```json
{ "detail": "错误说明" }
```

| 状态码 | 含义 |
| --- | --- |
| `400` | 请求参数不合法（由 FastAPI/Pydantic 返回详细校验信息） |
| `404` | 会话或剖析任务不存在 |
| `422` | 探测到目标，但没有受支持的 GPU/NPU；或剖析工具不可用 |
| `429` | 同时运行的剖析任务超过 2 个 |
| `502` | SSH/容器连接失败、厂商工具执行失败、采集器解析失败 |
| `500` | 未预期的服务端错误 |
| `503` | 前端尚未构建（仅 `/` 页面） |

探测失败时：

- 所有厂商探测都因传输层错误中断 → `502`，并返回 SSH/容器错误；
- 传输正常但没有厂商工具命中 → `422`，`detail` 包含尝试过的命令及失败原因；
- 剖析工具不可用 → `422`，`detail` 包含工具名与探测错误。

WebSocket 找不到会话/任务时，发送一条错误消息后以关闭码 `4404` 断开。

## 数据模型

### Target（判别联合）

所有接口的 `target` 都使用 `kind` 判别。

#### 本地

```json
{ "kind": "local" }
```

#### SSH

```json
{
  "kind": "ssh",
  "host": "10.0.0.8",
  "port": 22,
  "user": "root",
  "password": "secret",
  "key_path": "~/.ssh/id_ed25519",
  "key_passphrase": "optional",
  "strict_host_key": false
}
```

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `host` | string | 是 | 主机名或 IP，不允许空白 |
| `port` | int | 否 | 默认 22 |
| `user` | string | 是 | 用户名，不允许空白 |
| `password` | string | 否 | 密码；留空则不进行密码认证 |
| `key_path` | string | 否 | **API 服务器本机** 的私钥路径 |
| `key_passphrase` | string | 否 | 私钥口令；API 支持，Web 表单未暴露 |
| `strict_host_key` | bool | 否 | 默认 `false`，即不校验 known_hosts |

认证失败会返回 `502`，并附加检查密码、私钥、`ssh-copy-id` 的提示。

#### 容器

```json
{
  "kind": "container",
  "runtime": "docker",
  "container": "trainer-0",
  "host": {
    "kind": "ssh",
    "host": "10.0.0.8",
    "user": "root"
  }
}
```

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `runtime` | `docker` / `podman` | 容器运行时 |
| `container` | string | 容器名或 ID，必须匹配 `[A-Za-z0-9][A-Za-z0-9_.-]*` |
| `host` | SSHTarget / null | `null` 表示本机容器 |

容器命令通过 `<runtime> exec <container> env LC_ALL=C LANG=C <command>` 执行。

### SessionConfig

```json
{
  "target": { "kind": "local" },
  "interval_s": 1.0,
  "label": "训练任务"
}
```

| 字段 | 类型 | 范围 | 说明 |
| --- | --- | --- | --- |
| `target` | Target | — | 采集目标 |
| `interval_s` | float | 0.2–60 | 采样间隔，默认 1.0 |
| `label` | string | ≤80 字符 | 可选会话标签 |

### MetricDef

```json
{
  "id": "gpu.util",
  "label": "设备利用率",
  "unit": "%",
  "category": "utilization",
  "description": "计算单元活跃时间占比",
  "higher_is_better": null
}
```

`category` 取值：`utilization`、`memory`、`thermal`、`power`、`clock`、`bandwidth`、`other`。

### DeviceInfo / DeviceSample / Sample

```json
{
  "index": 0,
  "name": "NVIDIA GeForce RTX 5090",
  "uuid": "GPU-...",
  "detail": ""
}
```

```json
{
  "ts": 1796604583.98,
  "devices": [
    {
      "index": 0,
      "name": "NVIDIA GeForce RTX 5090",
      "metrics": {
        "gpu.util": 100.0,
        "gpu.temperature": 43.0,
        "gpu.power": 107.17
      }
    }
  ]
}
```

`metrics` 只包含该厂商声明的指标；无法读取的值是 `null`。

### ProbeResult

```json
{
  "vendor": "nvidia",
  "vendor_label": "NVIDIA GPU",
  "collector": "nvidia-smi",
  "target_label": "本地主机",
  "devices": [DeviceInfo],
  "metrics": [MetricDef],
  "meta": { "tool": "nvidia-smi", "driver": "580.173.02" },
  "sample": Sample,
  "tools": [ToolInfo]
}
```

### ToolInfo

```json
{
  "id": "ncu",
  "label": "NVIDIA Nsight Compute",
  "available": true,
  "version": "2024.1.0.0",
  "error": null
}
```

### SessionInfo

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | 12 位十六进制会话 ID |
| `status` | enum | `running` / `degraded` / `error` / `stopped` |
| `interval_s` | float | 采样间隔 |
| `created_at` | number | 创建时间（Unix 秒） |
| `vendor` / `vendor_label` | string | `nvidia` / `ascend` / `hygon` |
| `collector` | string | 采集工具名，例如 `nvidia-smi` |
| `target_label` | string | 可读目标描述（不含凭据） |
| `label` | string | 用户标签 |
| `devices` | DeviceInfo[] | 初始设备列表 |
| `metrics` | MetricDef[] | 该采集器声明的指标目录 |
| `meta` | object | 工具/驱动等元信息 |
| `latest` | Sample / null | 最新样本 |
| `last_error` | string / null | 最近错误 |
| `sample_count` | int | 当前缓冲中的样本数（最多 1200） |

状态含义：

- `running`：正常采样；
- `degraded`：最近失败 1–2 次，仍在退避重试；
- `error`：连续失败 ≥3 次，仍在重试；
- `stopped`：已停止。

### SessionCreated

```json
{
  "session": SessionInfo,
  "stream_url": "/api/sessions/<id>/stream"
}
```

### ProfilingToolSpec

```json
{
  "id": "ncu",
  "label": "NVIDIA Nsight Compute",
  "description": "逐 kernel 采集硬件计数器…",
  "presets": [
    {
      "id": "speed-of-light",
      "label": "Speed of Light（推荐）",
      "description": "耗时与 SM / DRAM / L2 / L1 吞吐占比",
      "metrics": ["gpu__time_duration.sum", "..."]
    }
  ]
}
```

### ProfilingRequest

```json
{
  "target": { "kind": "local" },
  "tool": "ncu",
  "command": "python train.py --steps 20",
  "preset": "speed-of-light",
  "metrics": [],
  "kernel_name": ".*gemm.*",
  "launch_count": 1,
  "timeout_s": 600
}
```

| 字段 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `tool` | enum | `ncu` / `nsys` | 剖析工具 |
| `command` | string | 1–4096，单行 | 在目标环境执行的 workload 命令 |
| `preset` | string / null | ≤64 | 工具预设；ncu 默认 `speed-of-light`，nsys 默认 `default` |
| `metrics` | string[] | ≤32，`[A-Za-z0-9_.]+` | NCU 自定义指标；非空时覆盖预设 |
| `kernel_name` | string / null | ≤256，单行 | NCU kernel 正则过滤 |
| `launch_count` | int | 1–100 | NCU 每个 kernel 的采集次数 |
| `timeout_s` | int | 10–3600 | 采集超时，默认 600 |

`command` 会以目标用户权限通过 shell 执行；不要把它暴露给不可信调用方。

### ProfilingResult

```json
{
  "tool": "ncu",
  "summary": [
    { "label": "Kernel 数", "value": "128" },
    { "label": "GPU 总耗时", "value": "12.345 ms" }
  ],
  "tables": [
    {
      "title": "逐 Kernel 指标",
      "columns": ["Kernel", "Grid", "Block", "耗时 (ms)"],
      "rows": [["kernel_name", "(1024, 1, 1)", "(256, 1, 1)", "0.842"]]
    }
  ],
  "raw_output": "",
  "report_path": "/tmp/hg-profiler-xxx.nsys-rep"
}
```

- `rows` 中的值全部是字符串，已按工具输出的单位格式化；
- ncu 每张表最多 300 行，nsys 每张表最多 200 行；
- `report_path` 只在 nsys 中有值，且位于目标环境（容器模式为容器内部路径）。

### ProfilingJobInfo

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | 12 位任务 ID |
| `tool` / `tool_label` | string | `ncu` / `nsys` |
| `target_label` | string | 目标描述 |
| `command` | string | 用户命令 |
| `preset` | string | 实际使用的预设 |
| `status` | enum | `running` / `succeeded` / `failed` / `cancelled` |
| `stage` | string | 当前阶段，例如「正在生成 nsys 统计报告…」 |
| `created_at` | number | 创建时间 |
| `started_at` | number / null | 开始时间 |
| `finished_at` | number / null | 结束时间 |
| `elapsed_s` | float | 已运行/总耗时 |
| `return_code` | int / null | 工具退出码 |
| `error` | string / null | 失败原因；成功任务也可能带警告 |
| `result` | ProfilingResult / null | 解析后的结果（列表接口省略） |
| `log` | string | 工具原始输出（列表接口省略） |
| `report_path` | string / null | 目标环境报告路径 |

任务状态：

- `running`：正在执行；
- `succeeded`：至少解析出一张结果表；`error` 可能包含“进程退出码非 0，但结果可用”的警告；
- `failed`：未解析出结果，或工具执行异常；
- `cancelled`：被取消。

同时最多运行 **2** 个任务；内存中最多保留最近 **20** 个任务。
`GET /api/profilers/jobs` 返回的列表项省略大字段：`log` 为空字符串、`result` 为 `null`；
`GET /api/profilers/jobs/{id}` 返回完整内容。

## 系统接口

### `GET /api/health`

```json
{
  "status": "ok",
  "service": "hg-profiler",
  "version": "0.1.0",
  "sessions": 0,
  "profiling_jobs": 0
}
```

### `GET /api/metrics`

返回完整指标目录：

```json
{ "metrics": [MetricDef, "..."] }
```

## 硬件监控接口

### `POST /api/probe`

请求体：`Target`

响应：`ProbeResult`

作用：

1. 建立传输连接；
2. 并行探测 NVIDIA / Ascend / Hygon；
3. 采集一次样本；
4. 检测 `ncu` / `nsys` 可用性。

示例：

```bash
curl -s -X POST http://127.0.0.1:8000/api/probe \
  -H 'Content-Type: application/json' \
  -d '{"kind":"local"}'
```

### `POST /api/sessions`

请求体：`SessionConfig`

状态码：`201`

响应：`SessionCreated`

创建后立即开始后台采样。会话对象保存在内存中，样本同时追加到 JSONL 归档。

### `GET /api/sessions`

响应：`SessionInfo[]`

返回当前内存中的全部会话（包括已停止、尚未从内存淘汰的会话）。

### `GET /api/sessions/{session_id}`

响应：`SessionInfo`

不存在返回 `404`。

### `GET /api/sessions/{session_id}/samples`

查询参数：

| 参数 | 默认 | 范围 | 说明 |
| --- | --- | --- | --- |
| `limit` | 300 | 0–1200 | 返回最近 N 个样本 |

响应：

```json
{
  "session": SessionInfo,
  "samples": [Sample, "..."]
}
```

### `POST /api/sessions/{session_id}/stop`

停止采样、关闭传输连接、写入归档，并广播停止事件。

响应：`SessionInfo`（`status: "stopped"`）

### `DELETE /api/sessions/{session_id}`

停止并从内存移除会话。返回 `204`。

### `GET /api/sessions/{session_id}/export`

查询参数：`format=csv|json`，默认 `csv`。

- `csv`：`text/csv`，列头为
  `timestamp,iso_time,device_index,device_name,<metric ids...>`；
- `json`：`application/json`，`{ "session": ..., "samples": [...] }`。

导出包含当前缓冲中的全部样本（最多 1200 个），而不是 `limit` 限制后的部分。

响应带 `Content-Disposition: attachment`。

### `WS /api/sessions/{session_id}/stream`

见 [WebSocket](#websocket)。

## 深度剖析接口

### `GET /api/profilers/catalog`

响应：`ProfilingToolSpec[]`

返回已注册工具及其预设，不检测目标环境。

当前工具：

- `ncu`：`speed-of-light`、`occupancy`、`memory`；
- `nsys`：`default`。

### `POST /api/profilers/tools`

请求体：`Target`

响应：`ToolInfo[]`

在目标环境执行 `<tool> --version`，返回可用性与版本。工具缺失或连接失败通常封装在 `ToolInfo.error` 中返回 `200`（`available: false`）。

### `POST /api/profilers/jobs`

请求体：`ProfilingRequest`

状态码：`201`

响应：`ProfilingJobInfo`（启动时刻，通常 `status: "running"`）

执行流程：

- 先探测所选工具是否可用，不可用返回 `422`；
- 建立传输连接并启动异步任务；
- 当前运行任务数 ≥2 时返回 `429`。

示例：

```bash
curl -s -X POST http://127.0.0.1:8000/api/profilers/jobs \
  -H 'Content-Type: application/json' \
  -d '{
    "target": {"kind": "local"},
    "tool": "ncu",
    "command": "python train.py --steps 20",
    "preset": "speed-of-light",
    "launch_count": 1,
    "timeout_s": 600
  }'
```

### `GET /api/profilers/jobs`

响应：`ProfilingJobInfo[]`（按创建时间倒序，省略 `log` / `result`）

### `GET /api/profilers/jobs/{job_id}`

响应：完整 `ProfilingJobInfo`，包含结果与日志。

### `POST /api/profilers/jobs/{job_id}/cancel`

取消正在运行的任务；已完成任务返回当前状态不变。

本地命令会终止进程组；SSH 会关闭连接；容器取消为尽力而为。

### `GET /api/profilers/jobs/{job_id}/export`

下载完整任务 JSON（`application/json` + `Content-Disposition`）。

### `GET /api/profilers/jobs/{job_id}/log`

下载原始工具输出（`text/plain`）。无日志时内容为 `（暂无日志）`。

### `WS /api/profilers/jobs/{job_id}/stream`

见下一节。

## WebSocket

### 会话流：`/api/sessions/{session_id}/stream`

连接后首先发送：

```json
{
  "type": "hello",
  "session": SessionInfo,
  "backlog": [Sample, "..."]
}
```

随后事件：

```json
{ "type": "sample", "sample": Sample }
```

```json
{ "type": "error", "message": "nvidia-smi failed …", "status": "degraded" }
```

```json
{ "type": "status", "status": "running", "last_error": null }
```

停止时：

```json
{ "type": "status", "status": "stopped" }
```

之后服务端关闭连接。

- 新连接会收到最近样本作为 `backlog`；
- 慢客户端的中间样本可能被丢弃，但不会中断会话；
- 会话不存在：先发送 `{"type":"error","message":"会话不存在"}`，再以 `4404` 关闭。

### 剖析任务流：`/api/profilers/jobs/{job_id}/stream`

首先发送：

```json
{ "type": "hello", "job": ProfilingJobInfo }
```

运行期间：

```json
{ "type": "progress", "status": "running", "stage": "正在生成 nsys 统计报告…" }
```

完成时：

```json
{ "type": "done", "job": ProfilingJobInfo }
```

随后发送一条 `status` 事件并关闭连接：

```json
{ "type": "status", "status": "succeeded" }
```

如果连接时任务已经结束，`hello.job` 就包含最终结果，随后立即关闭。
任务不存在：`{"type":"error","message":"剖析任务不存在"}` + 关闭码 `4404`。

## 参数限制

| 项目 | 限制 |
| --- | --- |
| 采样间隔 | 0.2–60 秒 |
| 会话标签 | 80 字符 |
| 内存样本缓冲 | 每会话 1200 个 |
| 采样接口默认返回 | 最近 300 个，可调至 1200 |
| 剖析命令 | 1–4096 字符，单行 |
| 自定义 NCU 指标 | 最多 32 个 |
| Kernel 正则 | 256 字符 |
| Launch count | 1–100 |
| 剖析超时 | 10–3600 秒 |
| 同时运行剖析任务 | 2 |
| 内存保留剖析任务 | 20 |
| 剖析原始日志 | 约 100 KB 截断 |
| ncu 结果行 | 300 |
| nsys 每表行数 | 200 |
| 内存保留已停止会话 | 最近 10 个（启动新会话时清理） |

### 静态站点

| 路径 | 说明 |
| --- | --- |
| `GET /` | 返回构建后的 `index.html`；前端未构建时返回 `503` 与提示文本 |
| `GET /static/*` | 返回 `app.js`、`styles.css`、`fonts/*` 等静态资源 |
| `GET /docs` | Swagger UI（FastAPI 自动生成） |
| `GET /openapi.json` | OpenAPI 规范 |

## 调用示例

### 监控本地 GPU

```bash
BASE=http://127.0.0.1:8000
curl -s -X POST $BASE/api/probe -H 'Content-Type: application/json' \
  -d '{"kind":"local"}'

curl -s -X POST $BASE/api/sessions -H 'Content-Type: application/json' \
  -d '{"target":{"kind":"local"},"interval_s":1,"label":"demo"}'
```

### 远程 SSH 监控

```bash
curl -s -X POST $BASE/api/probe -H 'Content-Type: application/json' -d '{
  "kind":"ssh",
  "host":"10.0.0.8",
  "user":"root",
  "key_path":"~/.ssh/id_ed25519"
}'
```

### 容器内深度剖析

```bash
curl -s -X POST $BASE/api/profilers/jobs -H 'Content-Type: application/json' -d '{
  "target":{
    "kind":"container",
    "runtime":"docker",
    "container":"trainer-0",
    "host":{"kind":"ssh","host":"10.0.0.8","user":"root"}
  },
  "tool":"nsys",
  "command":"python train.py --steps 5",
  "timeout_s":900
}'
```

### 订阅 WebSocket

```bash
wscat -c ws://127.0.0.1:8000/api/sessions/<session-id>/stream
```

```bash
wscat -c ws://127.0.0.1:8000/api/profilers/jobs/<job-id>/stream
```

也可以使用浏览器原生 `WebSocket` 或 Python `websockets` 客户端。
