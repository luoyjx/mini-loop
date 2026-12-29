# Proactive 0.3.0 · 对话、主动询问与异步委派

2026-12-29，以 `815328a` 为复核基线。Mac 和 iPhone 共用的 SwiftUI 客户端以 Chat 为首页。独立 Router Agent 可以先回答轻量问题，把用户确认的简报交给另一个进程，再将结果送回原对话。工作证据、连接器和外发审批有各自的入口。mini-loop 运行时没有变动。

## 在简报完成前继续对话

1. 打开 Chat，助手指出结账测试失败与发布时间冲突。**Why now?** 展示 Linear、GitHub 和 Slack 的原始摘录。选择 **Not now** 或直接拒绝会关闭当次邀请。
2. 点击 **Prepare brief**，或紧接邀请回复 “Yes, please!”。用户收到任务确认，可以取消工作，也可以继续提问。简短同意不会批准对外发布。
3. 实测 Mac 调试客户端连接独立 Agent 和 MCP 样例。发布分析任务尚未结束时，用户问 “When is the board meeting?”，助手根据日历回答会议提前到 1 PM PT。用户又安排了三秒提醒。提醒和最终报告各到达一次，草稿仍待单独审批。
4. 查看 Activity 可以取消尚未完成的任务或提醒。停用所需连接器、暂停工作流、关闭或搁置线程也会停止相关任务。失败后可以重新委派。

![Mac 主对话中的发布风险和主动询问](proactive-chat-mac-2026-12-29.png)

![专业进程运行期间即时回答会议时间](proactive-chat-working-2026-12-29.png)

![同时跟踪专业任务和定时提醒](proactive-chat-activity-2026-12-29.png)

![提醒和专业简报回到原对话](proactive-chat-report-2026-12-29.png)

## 手机网页验证

以下为 402 × 874 的移动 WebKit 实测截图。网页在浏览器中模拟时钟与专业任务，重开时重放记录。未使用真实设备、iOS 模拟器或原生通知。

| 主动询问 | 工作期间继续聊天 | 定时提醒与结果 |
| --- | --- | --- |
| ![询问](proactive-chat-phone-home-2026-12-29.png) | ![进行中](proactive-chat-phone-running-2026-12-29.png) | ![结果](proactive-chat-phone-result-2026-12-29.png) |

## 运行边界

- **默认体验**。本机 SwiftUI 模拟一次重要事件、定时消息和八秒简报。只保存本机办公演示的 JSON，兼容旧版决定。安装前后个人原型文件的 SHA-256 一致。网页样例使用自己的浏览器存储。
- **独立 Agent**。Node.js 22 参考实现使用示例 MCP 工具和英文规则。专业 Harness 运行实际子进程，按模板整理所选证据，模拟约七秒处理时间。状态保存在独立服务进程内，重启会清空。启动和接入见[协议与执行器](../../proactive-router/README.md)。
- **通知**。设备通知默认关闭。可选本地提醒由系统安排。应用须在运行中收到事件或结果，才能针对这些消息触发本地通知。没有 APNs，也未测试授权弹窗或锁屏投递。iOS 回到前台后才检查新消息。
- **外部连接**。未连接实际企业账户、模型或生产执行器。所有测试均使用虚构工作区。审批仅生成沙箱回执，未向外部发送内容。

## 验证记录

宿主机为 Apple Silicon Mac。重型检查逐项以 `nice -n 10` 执行，进程树 RSS 预算 5 GiB，系统可用内存阈值 25%，默认 `GOMAXPROCS=2`、`GOFLAGS=-p=1`、`GOMEMLIMIT=2GiB`。没有资源中断。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 28 项 Swift 测试通过，含迁移、委派、即时问答、时间推进、权限变化、取消和恢复 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 32 项通过，含子进程、并发问答、失败、迟到结果和网页重放。Node 报告模拟时钟实验性提示 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-inbox.mjs <调试应用>` | 调试构建、Mac 界面、独立 Agent、MCP、审批、7 个预览资源、错误恢复通过。WebKit 记录了一条沙箱扩展诊断，预览资源校验成功 |
| 真实时钟下的主动检查 | 启动隔离的 Node 服务，只读快照，未提交任何命令。第 90 秒收到唯一待回应的 QA 邀请，任务数为 0，草稿保持待审。另在安装版的离线对话中观察到自动到达的 QA 消息 |
| 移动 WebKit 本地回放 | 402 × 874，验证来源、委派、并行问答、提醒、结果、重开、编辑与审核。页面无脚本异常或水平溢出 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 0.3.0 发布版、本地签名、工程与 Info.plist 通过。已安装并打开，确认 Chat、来源、Activity、五分钟预设、取消返回及四个可选委派主题 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | Swift 共享源码语法通过。只有 macOS SDK，解析器提示目标与 sysroot 不同。原生 iOS 未类型检查、构建、签名、安装或真机验证 |
| `.venv/bin/python -m pytest -q` | 2,564 通过，28 跳过，104 条警告 |
| 架构复核 | README 的 Mermaid 与交互规范一致。Archify validate 和 deliver 各通过 9/9，0 错误、0 警告，完成可视检查 |
| 研究站与差异 | 索引生成 28 篇文档，5 项站点测试通过。检查命令为 `npm run content`、`npm test`、`git diff --check` 与 `git diff --cached --check` |

没有修改 Go、Python 包、扫描器或其守护逻辑，未触发相应专项验证。构建与测试入口见 [Apple 说明](../../apple/README.md)。

## 架构图

底部金色区域突出独立 Router Agent、对话、定时提醒和异步专业任务的关系。其余层表示 mini-loop 既有运行时。底图和本轮高亮图使用同一份 ImageGen 输出。权威拓扑以 [README](../../README.md#architecture) 和[交互图](../mini-loop-system.architecture.html)为准。

![独立 Router Agent 与专业 Harness](proactive-chat-2026-12-29.png)

[本轮原始提示词](proactive-chat-2026-12-29.prompt.txt) · [底图提示词](../mini-loop-layered-architecture.prompt.txt) · [Agent 模块设计](../PROACTIVE_AGENT_DESIGN.md) · [代码入口和任务协议](../PROACTIVE_CODE_ARCHITECTURE.md)
