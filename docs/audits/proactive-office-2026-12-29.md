# Proactive 0.2.0 办公消息端交付记录

2026-12-29 在 Apple Silicon 和 macOS 27.0 上，从 `f0c59c3` 开始验证。默认工作区 Northstar 使用英文虚构数据。Mac 安装包已启动。原生 iOS 17 目标和 Mac 共用 SwiftUI 实现。本机仅有 Command Line Tools，未完成原生 iOS 构建、签名或 iPhone 真机测试。

## 收件箱中的一次决定

[Mac 收件箱](proactive-office-mac-2026-12-29.png)把发布阻塞、续约、董事会时间变化和代码审阅放在同一列表。消息先交代变化与打扰原因。用户可以打开[三个来源](proactive-office-sources-2026-12-29.png)，决定稍后再看、追问、拒绝或[编辑后审批](proactive-office-review-2026-12-29.png)。在选定消息中输入 “approve” 仍是一条追问。审批必须通过独立操作提交，客户端只能修改正文，不能替换收件人或指定工具。

交互取舍参考了 [Linear Inbox](https://linear.app/docs/inbox) 的稍后处理机制和 [Slack Block Kit](https://docs.slack.dev/block-kit/) 的消息内控件。这里的 Later 需手动恢复。审批页根据 [MCP 工具交互指南](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) 展示连接器、权限、接收方和最终正文。触发原因和来源摘录可以分别展开，日常消息无需先读工具调用日志。

| 在 Mac 上检查 | 结果 |
| --- | --- |
| 860 点宽与深色外观 | [窄窗折叠导航](proactive-office-compact-2026-12-29.png)，[深色界面](proactive-office-dark-2026-12-29.png) |
| 暂停 Drive 的使用 | [续约与会议工作流](proactive-office-workflows-2026-12-29.png)均显示阻塞，已读取的内容保持可见 |
| 独立 Router 增加一条 QA 记录 | [原线程更新](proactive-office-signal-2026-12-29.png)，来源数由 3 增至 4，旧版本无法批准 |
| 审阅并修改 Slack 草稿 | [MCP 回执](proactive-office-mcp-2026-12-29.png)显示沙箱发件箱记录，未投递到 Slack |

### 机型对应的网页预览

| [收件箱](proactive-office-phone-home-2026-12-29.png) | [消息](proactive-office-phone-thread-2026-12-29.png) | [审批](proactive-office-phone-approval-2026-12-29.png) | [回执](proactive-office-phone-receipt-2026-12-29.png) |
| --- | --- | --- | --- |
| ![收件箱](proactive-office-phone-home-2026-12-29.png) | ![消息](proactive-office-phone-thread-2026-12-29.png) | ![审批](proactive-office-phone-approval-2026-12-29.png) | ![回执](proactive-office-phone-receipt-2026-12-29.png) |

上图取自 402 × 874 的 WebKit 页面。它使用独立的浏览器存储，不能读取 Mac 或 Router 中的对话。Mac 内置预览也已验证。扫码服务只在测试中绑定回环地址，未测试局域网真机访问。

## 验证边界

- [原生消息端](../../apple/README.md)默认使用离线样例，只有样例写入 `office-v1.json`。原有 `workspace-v1.json` 在本次安装前后 SHA-256 一致。真实连接在进程内保留地址、可选令牌与工作区快照，默认不启动网络服务。
- [独立 Router](../../proactive-router/README.md)通过 MCP 标准输入输出完成工具发现与调用。没有运行任何 mini-loop 服务。Router 在独立进程中运行时，连续 94.5 秒没有客户端请求，下一次读取可见新增的 QA 证据，版本只增加一次，草稿保持待审。
- Slack、Linear、GitHub、Gmail、Calendar、Drive 均为样例来源。未登录真实办公账号，未接入模型或系统推送。示例 Router 根据已知工作流和证据回复，进程退出即清空。真实接入需要实现同一 HTTP 契约的服务和相应租户授权。未验证外部 HTTPS 服务。
- 安装包采用本机临时签名，没有公证。原生界面测试的样例写入、损坏文件和回执都在临时目录中。已安装版本只检查了来源、审批窗口、连接器和导航，未提交决定。

## 构建与回归

以下验证串行执行，使用 `nice -n 10`、5 GiB 任务树内存预算和 25% 系统可用内存下限。Go 环境使用两核、单包并发和 2 GiB 软限制。未安装新依赖。

| 命令或检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 18 项通过，包含 10 项办公协议与决策测试。SwiftPM 提示独立工具链所用的 native driver 选项将废弃。 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 17 项通过，涵盖 MCP 进程、HTTP、消息状态和历史网页回归。 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-inbox.mjs <临时应用包>` | 14 张窗口截图。检查了过期决定、手动检查、追问、回执、断开恢复、存档损坏保护、七项网页资产、POST 拒绝和本机文件隔离。首轮测试在有面板时退出超时，改为先关闭面板再结束测试进程后重跑通过。临时目录启动有 sandbox extension 提示。 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`cmp` | 构建、签名、已安装的可执行文件一致性检查通过。 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` 与 `plutil -lint` | 共享源码语法、工程和 Mac Info.plist 检查通过。编译器提示当前 macOS SDK 与 iOS 目标不匹配。 |
| 本机 WebKit 浏览器测试 | 进入线程、打开来源、编辑、审批、回执、重新加载均通过。没有页面错误和水平溢出。 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，无失败。Go 和 Python 运行时均无变更。 |
| 在 `research-site` 执行 `npm run content` 和 `npm test` | 重新生成 28 篇文档的索引，通过一致性检查、站点构建和 5 项页面测试。 |
| `ast-outline README.md`、Archify validate 和 deliver、`git diff --check`、`git diff --cached --check` | 架构检查 9/9 通过。已复核生成的 Proactive 区域和文档链接。 |

## 架构图

依据 [README 中的架构图](../../README.md#architecture)更新了[交互说明](../mini-loop-system.architecture.json)，并由 Archify 重新生成[交互式架构图](../mini-loop-system.architecture.html)。在原分层图上用内置图像工具只更新底部高亮区域，标出独立 Router、消息端、MCP 示例及隔离的手机网页预览。该图同时作为新[基础图](../mini-loop-layered-architecture.png)和[本轮高亮图](proactive-office-2026-12-29.png)。[完整提示词](proactive-office-2026-12-29.prompt.txt)与图片一同保存。
