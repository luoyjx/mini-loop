# Proactive 0.6.0 · 一个工作区、一个调度方、回到原 Bot

## 结论先行

2026-12-30 从 `70660b4` 开始。按[上一阶段约定的三项验收](../PROACTIVE_CAPABILITIES.md)实现独立 Router。连接后，一次改期对全部客户端生效。只读文件的新风险会在指定 Bot 里问是否需要简报。即使专用进程还在执行，用户也能继续发送消息。收到结果后可以核对笔记、文件行号、任务标识和版本。没有增加收件箱或任务页面。

默认本机模式保留。安装在本机的 Mac 0.6.0（17）已连接回环服务，未添加真实项目文件。复测用的消息、授权和文件都来自独立临时目录。以下画面分别来自原生 Mac 和移动尺寸的 WebKit，均为本项目实测。

## 三组验收

| 目标 | 复现和观测 | 验收结果 |
| --- | --- | --- |
| 到期只发一次 | 连接两个独立浏览上下文，改期、取消、重开，另外强制结束临时服务，等原始截止时间过去，再重启两次并重放相同请求。 | 工作区身份不变，消息只追加一次。重复命令返回当前视图。旧按钮和复用 ID 改参数会被拒绝。第二个写入进程不能打开同一工作区。 |
| 有变化才打扰 | 明确授权并发送 `Watch Atlas`。先改普通说明，再加入一条阻塞风险。重启后重复检查七次。撤销授权、替换同名来源、持续读失败分别验证。 | 首读建立基准，普通编辑不提问。阻塞只问一次，包含文件名、时间和行号。读失败暂停，撤销终止相关工作。另一个 Bot 没有收到该消息。 |
| 委派后继续发言 | 对无资料的项目请求简报，补充笔记后恢复。用受控慢任务验证普通消息可继续提交，再测试取消、修改输入、错误归属和中断重启。最后运行真实子进程。 | 接单有独立的状态。旧尝试、已取消任务和错误 Bot 的回执都无法发布。真实结果包含正文、笔记引用、任务 ID、尝试号、来源版本、输入和结果摘要。 |

联调时复现了连接、临时读失败与事务恢复问题。移动 WebKit 在原有引用来源策略下发送请求时会携带空来源，产生 403。连接页改用同源策略，继续拒绝跨站请求。另一次在编辑器保存文件时出现短暂读取失败。服务现在等待 60 毫秒并复核授权后再读一次。新增测试验证稳定重读成功，以及期间停止跟踪时禁止继续读取。

Mac 默认 Node 22.12 需要显式启用内置 SQLite，且不提供 22.24 的事务状态属性。初次测试注入重复回执后，同一连接的下一次写入报 `cannot start a transaction within a transaction`。启动脚本现在自动检查 SQLite 可用性。当不能确认事务已结束时尝试回滚。测试在原连接上继续写入并验证修订号，在两个版本下均通过。

## 从 Mac 接到手机网页

[启动说明](../../proactive-router/README.md)和[代码职责](../PROACTIVE_CODE_ARCHITECTURE.md)列出运行方式、文件位置及权限。打开 **Window → Connect to Router… → This Mac → Connect**。从 **Router Connection…** 选择一个小型测试文件。确认共享后，还需在目标 Bot 发 `Watch Legal`。移除授权不会删除历史消息。下图为测试工作区内的已授权状态。

![Mac 文件授权](proactive-router-project-files-mac-2026-12-30.png)

向同一 Bot 发送 `Remember that Maya owns Atlas.` 和 `Prepare a brief on Atlas.`。简报和负责人回答都可以查看原文。图中是完成状态，慢任务期间可继续聊天由受控测试另行验证。

![Mac 简报与接续对话](proactive-router-specialist-mac-2026-12-30.png)

手机网页复测使用 402×874 浅色和 320×568 深色两个独立 WebKit 上下文。一端通过令牌表单进入，另一端模拟 Mac 嵌入预览的临时片段并确认地址中片段已清除。新建、改名、改期、撤销、重开、等待补充、回到引用、隔离草稿、停止跟踪和断开均通过。检查连接页没有修改离线历史，也没有安装离线 Service Worker。下图来自同一次测试，用户的未发草稿在文件变更和简报送达后仍保留。

| 新风险出现后询问 | 同意后的简报与回执 |
| --- | --- |
| ![手机网页主动询问](proactive-router-event-web-2026-12-30.png) | ![手机网页简报回执](proactive-router-receipt-web-2026-12-30.png) |

## 复测记录

下列任务串行运行，降低优先级，测试进程树 RSS 上限为 5 GiB，系统可用内存低于 25% 时停止。没有触发资源中止。

- `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` 在 Node 22.24 和 22.12（后者增加 `--experimental-sqlite`）各通过 105 项，包含临时 CLI 崩溃恢复、受信临时证书下的 HTTPS 回环互通以及联网、离线与原 MCP 示例用例。
- `apple/scripts/test-domain.sh` 通过 78 项。`apple/scripts/test-long-chat.sh` 通过 1,000 与 10,000 条本地历史、分页、查找、引用往返、提醒、草稿和配额恢复。另跑 WebKit 输入、双标签页并写、加载和滚动回归。10,000 条离线网页历史五次中位数为首帧 54 毫秒，输入 1 毫秒，最多 180 个消息行，输入期间未写历史。
- `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 后，以 `node apple/scripts/test-bots.mjs <Debug应用>` 和 `node apple/scripts/test-connected.mjs <Debug应用>` 分别验证本机界面和临时 Router。后者覆盖 5 组交互，含授权工具写入与撤销、保留另一来源、登录预览和跨工作区切换。系统记录了一条沙箱扩展警告，两次程序均执行至最后一组断言并成功退出。
- `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` 通过。安装版本实际连接成功，原生文件选择器可打开并取消，没有授权个人文件。客户端原有两个 JSON 和 SQLite 主文件在升级前后 SHA-256 一致。`apple/scripts/router.sh` 的启动、状态、停止、再次启动和重复启动均实测，只有一个本机监听端口。
- `.venv/bin/python -m pytest -q` 两轮均通过 2,564 项，跳过 28 项。事务兼容性修复前后分别有 105 和 104 条警告。未改 Python 包、扫描器、守卫或 Go 代码。`git diff --check` 通过。

## 架构证据

[README 架构图](../../README.md#architecture)将可选工作区与旧 MCP 研究样例分开。新增独立 Router、SQLite、项目文件和简报进程。用内置 imagegen 更新[分层底图](../mini-loop-layered-architecture.png)与[精确提示词](../mini-loop-layered-architecture.prompt.txt)，再局部编辑生成[本轮高亮图](proactive-router-map-2026-12-30.png)与[精确提示词](proactive-router-map-2026-12-30.prompt.txt)。底部金色区域标明独立的调度、读取与委派边界。模块关系以 README 和交互图为准。

复核 `ast-outline README.md`。用 Archify 从 [JSON](../mini-loop-system.architecture.json) 验证并重新交付[交互图](../mini-loop-system.architecture.html)，调整连线转折和文字间距。检查明暗模式、查找、聚焦、说明卡和 SVG 导出。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 4a8556dce28ee923fbd6e29e8cc58962f27fc83cc8c262d7c50a78b15559ea02
artifact_sha256: 8a772316ca3ec0df2ce3eba73b564baa19411953a3e9655a4b7eff0c31172840
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 2
```

## 已知限制

- 缺少 iPhoneOS SDK。`xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` 只验证共享 Swift 语法，并提示使用了 macOS sysroot。未完成原生 iOS 编译、签名或真机测试。HTTPS 测试仅在本机回环执行。
- 当前为单用户工作区，令牌覆盖其中全部 Bot 和授权来源。数据库保存明文，含跟踪所需的来源快照。无第三方发送、系统级推送、云模型或多租户隔离。专用进程采用固定规则提取简报。Node 的权限选项限制文件读取与子进程，不能作为网络隔离的证明。
- 工作区变更采用整份快照，写入和传输会随历史增长。文件检查有间隔，可能错过两次读取之间的短暂变化。服务休眠或停止期间无法准点提醒。后续应先测真实 iPhone 的回连和长历史传输，再评估增量读取与设备级撤权。
