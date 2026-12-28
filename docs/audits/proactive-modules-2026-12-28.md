# Proactive 代码模块规划审阅

## 摘要

基于 `ac24087` 核对 [README 架构图](../../README.md#architecture)、[现有助理](../../go/assistant/README.md)、[产品设计](../PROACTIVE_AGENT_DESIGN.md)及[网页原型](../proactive/README.md)。[代码模块规划](../PROACTIVE_CODE_ARCHITECTURE.md)补充了拟议包、文件、调用边界、存储责任和分批验收方式。未创建 Swift 工程、API 或新运行时包，未调整已有服务的权限、依赖、拓扑和默认值。

## 架构图

[交互式代码依赖图](../proactive/modules.html)依据[独立规范](../proactive/modules.architecture.json)生成。[静态预览](../proactive/modules.png)由交互图导出。实线只展示主要依赖，虚线表示协议样例校验，不代表宿主和客户端运行时共享文件。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/proactive/modules.html
specification_sha256: d4dfbc3d943acd06ce1163ef5fd0efc8a84371937c4c027ae7905b9b8449adbd
specification_bytes: 4650
artifact_sha256: 26a62ddac40364125d6e12d2a1de30c5f60993d45098d69c105b851a9e033cef
artifact_bytes: 615015
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

用 Archify 对提案图与[全局系统图规范](../mini-loop-system.architecture.json)分别运行 `validate architecture`、`deliver architecture`，使用 `--quality showcase --json`。两图都通过 9 项检查。全局图临时输出与[原图](../mini-loop-system.architecture.html)逐字节一致。在 Chromium 中查看系统图的 Go 助理区域与提案图的明暗主题，操作章节、搜索、聚焦和导出，检查输出 PNG。

[本轮审阅配图](proactive-modules-2026-12-28.png)由内置图像工具按[完整提示词](proactive-modules-2026-12-28.prompt.txt)编辑[通用底图](../mini-loop-layered-architecture.png)。金色表示本轮关注的 Go 个人助理、接入、设备身份、工具审批和本地数据库。HTTP / SSE 是底图原有标签，拟议设备 API 使用 HTTP 快照和增量读取，不假定已有设备 SSE 服务。

## 验证记录与证据范围

- `node --test docs/proactive/session.test.js` 通过原型的 5 项状态测试。在 `go/` 复跑[上次记录的 17 条助理测试](proactive-design-2026-12-28.md#已验证的现有行为)，全部通过，命令为 `GOPROXY=off go test -parallel=2 -count=1 -v -run <该记录中的正则> ./assistant`。
- 用临时 Node 脚本核对 [JSON 样例](../proactive/examples/fare-v1.json)与设计文档的 K9 请求和回执一致。模拟同键重试、异文冲突、旧版本冲突和迟到报价。重复处理同一页后游标为 c45，消息为 M40 与 M45，检查为 R13、R14、R15，最新价为 166000 分，成果保留两个版次。这里只验证样例内部一致性。
- 在 `research-site/` 使用 Node 22.24.0 运行 `npm run content` 和 `npm test`。索引 28 篇，构建与 5 项测试通过。调用构建后的 Worker 检查两篇设计文档的详情页、互链、图和样例链接。文档提交后再次生成索引并检查来源提交号。
- 用 `ast-outline` 检查文档结构，核对本地路径、图回执，运行 `git diff --check` 和 `git diff --cached --check`。串行验证使用 `nice -n 10`、`GOMAXPROCS=2`、`GOMEMLIMIT=2GiB`，保留原 GOFLAGS 并追加 `-p=1`。64 GiB 主机的进程树 RSS 上限为 5 GiB，系统空闲低于 25% 时停止，未触发资源停止。
- 代码规划中的测试为未来验收项。没有实际接通设备或后端，未做 Swift 编译、真机和外部效果验证。未修改 Python、Go 或 Rust 运行时，未跑全仓 pytest、Python 专项守卫、全量 Go 测试、vet、race 或 Rust 构建。
