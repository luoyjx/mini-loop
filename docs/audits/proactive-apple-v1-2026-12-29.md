# Proactive 第一版验收记录 · 2026-12-29

## 结论先行

从 `d7af6d1` 出发，交付了 [Apple 工程与操作说明](../../apple/README.md)、可本地构建的原生 Mac 应用、共享的 iOS 源码和[独立手机网页](../proactive/phone.html)。这台 Mac 已运行安装后的原生应用，能用随包的 WebKit 页面离线检查手机交互。iPhone 16 Pro 的网页验证使用浏览器视口，未安装原生 iPhone 应用，未确认真机 Safari 连接成功。数据来自演示规则，所有进度均为本地状态。

| 检查点 | 实际结果 |
| --- | --- |
| [Mac 首屏](proactive-apple-v1-mac-2026-12-29.png) | 三栏主对话、提醒价、13 次历史报价、静默记录和下次检查时间均可见。 |
| [改价后再检查](proactive-apple-v1-price-2026-12-29.png) | 提醒价改到 ¥1,700 后，¥1,930 只记日志，¥1,660 更新成果并主动提醒。夹在两次查价之间的晨报也按时更新。 |
| [Mac 内置手机预览](proactive-apple-v1-preview-2026-12-29.png) | 直接加载包内手机网页。安装版实际打开「在 iPhone 上预览」和「推进演示」，核对三项任务后返回主窗口。默认无 TCP 监听。 |
| [手机网页](proactive-apple-v1-phone-2026-12-29.png) | WebKit 402 × 874 模拟截图。触摸、键盘视口、草稿隔离、任务推进、重开补查、搜索和主屏幕指南通过。 |

## 环境与限制

- Apple Silicon，macOS 27.0，Swift 6.4.2，macOS 27.2 SDK。开发目录为独立的 Command Line Tools。Mac 使用本机临时签名，未做开发者分发签名或公证。
- `xcodebuild -version` 报告需要完整 Xcode。`xcrun --sdk iphoneos --show-sdk-path` 和 `xcrun --sdk iphonesimulator --show-sdk-path` 均找不到 SDK。有效代码签名身份为零，USB 清单没有 iPhone。
- 用实际局域网地址启动过扫码监听并生成二维码。系统应用防火墙等待传入连接许可，测试请求超时。未调整防火墙、代理或系统授权。最终安装版默认不开启监听，手机实测需要同一子网和 Mac 的入站许可。回环请求的通过范围限于本机。
- 独立工具链的默认 SwiftPM 构建服务初始化失败，切换到原生驱动并指定工具链自带的 Swift Testing 框架和插件目录后通过。该驱动有弃用提示，完整 Xcode 分支未实测。命令行启动临时应用时出现一次文件沙盒扩展警告，界面渲染、测试数据读写和截图均成功。

## 验证

重型命令逐项执行，使用 `nice -n 10`，任务进程树 RSS 预算 5 GiB，系统空闲比例下限 25%。设置 Go 两个调度线程、2 GiB 软内存目标和串行构建，Swift 构建最多两个工作线程。测试不使用真实航班、邮件、日历或模型服务。

| 门禁 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 8/8。覆盖条件变更、边界价格、静音、行程、重开补查、暂停、过期、草稿去重、用户确认和记忆。 |
| `apple/scripts/build-mac.sh` 与 Debug 构建 | 均成功。安装产物为 arm64。对安装目录执行 `codesign --verify --deep --strict` 通过，13 个手机资源均与仓库原件逐字节一致。 |
| Debug 应用 `--ui-check` | 临时工作区验证主界面、跟进详情、调整提醒价、审批、成果库和自建线索。检查切换任务时的草稿隔离、跨话题回复、重载与损坏文件保护。 |
| Debug 应用 `--ui-check --phone-preview` | 仅绑定回环。全部 13 个文件与包内一致，访问 workspace-v1.json 返回 404，POST 返回 405，停止预览后本地页面仍可见。 |
| `plutil -lint`、`xmllint --noout`、`bash -n` | 工程和属性列表、两个共享方案、三个 shell 脚本通过。工程对象引用和资源路径已检查。 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 应用和领域源码语法通过。编译器提示使用的是 macOS SDK，本项不能验证 iOS API 类型、链接、签名或安装。 |
| `node --check` 与 `node --test docs/proactive/session.test.js` | 脚本语法通过，6/6 会话测试通过。 |
| Playwright WebKit、Chromium | 覆盖 402 × 874、402 × 734、874 × 402、375 × 667、320 × 568、430 × 932，含暗色、模拟安全区与键盘、刷新、线索、原网页隔离。Chromium 等待弹层动画稳定后复测通过。回环安全上下文的离线缓存仅含 11 项，普通局域网 HTTP 不启用该缓存。 |
| `.venv/bin/python -m pytest -q` | 串行执行，2,564 通过、28 跳过、104 条警告，耗时 149.60 秒。进程树 RSS 峰值 445.3 MiB，系统最低空闲比例 75%。 |
| 架构和差异检查 | 复核 `ast-outline README.md`、Mermaid 独立边界和五个节点。Archify validate 与 deliver 的 showcase 检查 9/9，零错误、零警告。Chromium 检查浅色、暗色、搜索、说明卡和导出 SVG。执行 `git diff --check` 与暂存差异检查。 |

未改 Go、Rust、Python 包、扫描器或行为守卫，未运行这些模块的专用构建、扫描和变异门禁。未新增或移除顶层研究报告，未重新发布 Research Atlas。

## 架构图

[README](../../README.md#architecture) 定义原生工作区和可选静态预览边界。[交互规格](../mini-loop-system.architecture.json)生成[交互图](../mini-loop-system.architecture.html)。新增的独立一行表示 SwiftUI、ProactiveDomain、设备存档和手机网页，未接入现有运行时。图中没有从网页到原生存档的路径。

[本轮高亮图](proactive-apple-v1-2026-12-29.png)使用内置 ImageGen 编辑上轮底图，保留已有层次并用底部金色横栏标明原型。该图同时成为[新的底图](../mini-loop-layered-architecture.png)。[完整生成提示词](proactive-apple-v1-2026-12-29.prompt.txt)与[底图提示词](../mini-loop-layered-architecture.prompt.txt)一致。界面证据为运行截图，架构插图只表达模块边界。
