# HG-Profiler 文档

- [功能说明](features.md)：支持的目标、芯片、指标、深度剖析工具、导出与限制。
- [接口文档](api.md)：REST、WebSocket、数据模型、状态码与调用示例。
- [架构设计](architecture.md)：后端模块、数据流、会话与任务生命周期、存储、安全与扩展点。
- [开发指南](development.md)：本地运行、前端构建、测试、新增采集器 / 剖析工具。
- [命令行工具](cli.md)：Rust CLI 的构建、目标选择、命令、JSON 输出与退出码。

运行时 FastAPI 还会自动生成交互式接口文档：

- Swagger UI：`http://<host>:<port>/docs`
- OpenAPI JSON：`http://<host>:<port>/openapi.json`

## 快速导航

| 我想… | 看这里 |
| --- | --- |
| 了解能采什么、怎么用 | [功能说明](features.md) |
| 调接口、接 WebSocket | [接口文档](api.md) |
| 用 CLI / 接入 agent | [命令行工具](cli.md) |
| 理解采集链路和任务模型 | [架构设计](architecture.md) |
| 新增 GPU 厂商或剖析工具 | [开发指南](development.md) |
| 了解安全风险与部署建议 | [架构设计 · 安全模型](architecture.md#安全模型) |
