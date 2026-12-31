# Proactive 0.10.0 任务派发与执行权限验收

2026-12-31，基线 `0049997`，Apple 构建号 21。Mac、iOS 共享客户端与手机网页已接入同一套 Router 任务协议。本机通过 Mac 原生界面、浏览器、独立 HTTPS 执行进程和隔离数据测试。iOS 原生构建、iPhone 16 Pro 真机、微软测试租户和异地网络仍待验证。本记录不作为生产上线证明。

[接入和恢复手册](../../proactive-router/TASKS.md) · [邮箱接入](../../proactive-router/GRAPH.md) · [最初的调研与验收约定](../PROACTIVE_TASK_INTERACTIONS.md)

## 对照范围

| 项目 | 当前实现 | 验收和边界 |
| --- | --- | --- |
| P0 设备与权限 | 每个设备独立到期和撤销。按 Bot 限制历史、增量、回复流与命令。按设备区分请求回执、本地草稿和重试记录。派发、停止、远程主机、发送分别授权。 | 同一请求在同一设备重试无第二次效果。另一个设备不能代替发送确认。旧聊天令牌不自动升级，缺失执行主机的旧启动请求被拒绝。单项 422 不锁死聊天。项目源目录和模型额度仍属于同一人的工作区。 |
| P1 派发与停止 | 在原 Bot 提议简报或邮件草稿。先展示主机和输入，确认后由受限子进程准备。结果保留原卡片引用。 | 跨 Bot 切换、关掉客户端、停止后迟到、撤权、重复提交、排队和失联分别处理。失联不显示停止成功，不转派其他主机。仅显式输入参与准备。 |
| P2 审阅与本机确认 | 编辑后版本递增，出现冲突可对照最新版。一次确认绑定工作区内的 Bot、任务、主机、设备、正文版本、地址和邮箱凭证。 | 测试换凭证、超时、撤权、改稿和并发。五分钟过期。任务使用固定简报提取或邮件排版，不调用付费模型，模型和预算授权仍由原聊天路径管理。 |
| P3 单次写入 | 可选 Microsoft Graph 委托登录。核对单个收件人、主题、正文及附件状态，记录不可变 ID 再提交。 | 模拟账号和本地 HTTP 服务验证拒绝、失去回执、延迟、重启、重复确认与查件。受理和已发副本分开显示。结果不明只查原件，不补发。未登录真实邮箱或发送真实邮件。Outlook 在最后读取与发送之间被外部改稿仍有风险。 |
| P4 远程执行和本机交接 | 将调研中的后续评估收窄为两个可控场景。授权工作进程主动通过 HTTPS 领单。手机可请求在 Mac 上用 TextEdit 打开本地草稿副本，须本机所有者另行确认。 | 工作进程只有租约、类型和指定文本。测试使用回环 TLS 和独立进程，未部署公网中继。Mac 调试验收到私有文件和回执，跳过实际唤起 TextEdit。正式版固定打开 TextEdit。副本编辑不会回传。没有屏幕接管、键鼠注入或任意指令通道。 |

## 可复查的界面

以下为隔离工作区里的真实 Mac 调试版截图，数据为虚构的 Atlas 项目。邮件确认与回执来自合成账号。第一次任务演示本机交接，第二次演示单次发送及核对。图中时间取本机时区。

[派发提案](proactive-tasks-proposal-2026-12-31.png) · [回到原草稿](proactive-tasks-draft-2026-12-31.png) · [本机交接确认](proactive-tasks-handoff-2026-12-31.png) · [单次邮件确认](proactive-tasks-review-2026-12-31.png) · [模拟已发副本](proactive-tasks-receipt-2026-12-31.png)

手机网页在 402 × 874 和 320 × 568 浏览器视口检查了任务创建、卡片回跳、小屏操作及授权展示。接入临时 Router 和实际子进程，走过提议、启动、请求并取消本机交接、修改至第二版、复核、提交、查件、刷新回跳。测试适配器共创建一封草稿并收到一次发送请求。其后收紧了启动时的主机核对和远端选择，相关行为由客户端与服务端联合测试覆盖。浏览器视口不能证明 iOS 编译或真机行为。

## 复现与检查

在仓库根目录使用 Node 22.24、Swift 6.4.2、Apple Silicon 和 64 GiB 内存。重型测试每次只执行一个，使用 `nice -n 10`，监控进程树 5 GiB 上限及系统可用比例 25% 下限。测试使用隔离的临时目录，未替换正在运行的应用、真实 Router 或用户会话。下表的 `$D` 指临时输出目录。

| 命令或检查 | 结果 |
| --- | --- |
| `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/*.test.js docs/proactive/*.test.mjs` | 232 项通过，0 跳过。含两个 Bot 的实时回复隔离、网页端限权设备启动独立 HTTPS 进程任务、离开后重连只有一个结果。 |
| `apple/scripts/test-domain.sh` | 100 项通过，覆盖共享 Swift 模块及任务凭证、主机、卡片与版本检查。 |
| `apple/scripts/test-long-chat.sh` | 23 项通过，含 Swift 和 WebKit 的千条与万条记录。 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh "$D/debug"` | 构建及本机签名通过。 |
| `node apple/scripts/test-connected.mjs "$D/debug/Proactive.app"` | 16 组通过，含权限拒绝后的聊天、连接修复、私有副本及邮箱替身。 |
| `node apple/scripts/test-bots.mjs "$D/debug/Proactive.app"` | 17 组通过，含离线状态、输入、历史、查询和 WebKit。两次原生验收启动时均有沙盒扩展提示，进程退出码为 0。 |
| `apple/scripts/build-mac.sh apple/.build/0.10.0` | 正式版构建通过，`codesign --verify --deep --strict` 与 `plutil -lint` 校验应用配置和工程文件通过。使用本机临时签名，未公证。 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 语法解析通过。编译器警告使用 macOS SDK，未进行 iOS 类型检查、链接或启动。 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，耗时 121.52 秒。未改动 Python 包、扫描器、守卫或 Go 代码。 |
| 架构与仓库 | README 架构复查、Archify 的 validate 与 deliver 两次 9/9 通过。检查过交互图的明暗主题和新增节点。全景下标签较小，可选中节点查看详情。`git diff --check` 通过。 |

以下 iOS 构建命令在编译前退出。开发目录是 `/Library/Developer/CommandLineTools`，没有完整 Xcode，`xcrun` 找不到 iPhoneOS 和 iPhoneSimulator SDK。

```sh
xcodebuild -project apple/Proactive.xcodeproj -scheme Proactive-iOS \
  -destination 'generic/platform=iOS Simulator' -derivedDataPath "$D/iOSBuild" \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build
```

后续真机检查需要在可信 HTTPS 上让 iPhone 16 Pro 连接测试工作区。从手机选择指定主机后退出，再从 Mac 核对结果并改稿。回到手机检查旧版本失效、原卡回跳、限权设备不可外发及撤销后连接终止。真实邮件检查另需授权的测试租户和测试收件人，完成一次提交后只核对原件。当前未满足完整验证后推送的条件。

## 架构证据

[交互式架构](../mini-loop-system.architecture.html)由[架构定义](../mini-loop-system.architecture.json)生成。按 README 的 Mermaid 复查任务权限、远程租约、Graph 连接器与本机交接边界。[架构底图](../mini-loop-layered-architecture.png)及[底图提示原文](../mini-loop-layered-architecture.prompt.txt)记录新模块。[本轮标注](proactive-tasks-map-2026-12-31.png)及[标注提示原文](proactive-tasks-map-2026-12-31.prompt.txt)强调 Proactive 的变化。生成图仅作架构说明，运行证据见上述截图和测试。
