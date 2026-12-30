# Proactive 0.9.1 · Mac 与手机对话的品牌和组件规范

## 结论先行

沿用折带 P 标志，把靛紫色留给发送、确认、可交互文字和焦点。用户消息用浅色底靠右，Bot 的长回复直接排在阅读区。引用、状态和后续操作跟在答案下方。打开[设计指南](../proactive/design.html)可以切换明暗、复制色值和试用组件。页面用示例数据，输入内容只留在当前页面。实际产品可用 [Mac 程序](../../apple/README.md)和[手机网页](../proactive/phone.html)体验。

![浅色主题和色板](proactive-style-guide-2026-12-31.png)

## 设计决策

| 场景 | 约定 |
| --- | --- |
| 品牌 | 折带 P 标识产品与默认 Bot。新 Bot 用最多两个词的首字母。按 Bot ID 的 UTF-8 字节稳定选择靛紫、青绿、蓝或莓紫色。改名更新文字并保留配色。 |
| 阅读 | Mac 正文 15.5 pt，手机使用可缩放正文。用户文字和底色成对选择。Mac 头像与第一行顶部对齐，手机收回重复头像占用的宽度。 |
| 操作 | 发送和明确确认用实色，普通操作用细边框，原文入口使用文字链接。忘记的最终确认、移除与出错用红色。连接、重试和只读状态带文字。 |
| 尺度 | 以 4 为基础间距。普通按钮、选中行、用户消息和输入框分别用 10、12、16、20 的圆角。手机发送按钮在 44 点热区内绘制 36 点图块。 |
| 交互 | Mac 悬停改变底色和描边，按下后保留原命中范围。键盘焦点有描边，减少动态效果时关闭缩放。选中 Bot 有左侧标记。 |
| 欢迎页 | 本地与已连接的问候都可搜索。Set a reminder 和 Get a brief 只填充可编辑草稿。已有草稿时保护输入，防止覆盖。只读设备不显示这两个操作。 |
| 接入 | 连接、来源授权、模型选择、密钥编辑与预算共用颜色和控制样式。配对二维码保留固定白色边缘。没有新增面板、权限或数据存储。 |

## 配色和维护

[SwiftUI](../../apple/Apps/Shared/Components.swift) 使用原生动态色，[手机样式](../proactive/phone.css) 根据系统明暗切换变量。[交互组件](../../apple/Apps/Shared/Interaction.swift) 统一悬停、按下、焦点、告警和弱化处理。两端直接随安装包发布，运行时不加载设计指南。

| 用途 | 浅色 | 深色 |
| --- | --- | --- |
| 链接与焦点 | `#503BC4` | `#B9AFFF` |
| 发送与确认 | `#5943D6` | `#6851DC` |
| 正文 | `#191B2F` | `#F4F4FC` |
| 用户消息底色 | `#EFEDFF` | `#302B50` |
| 用户消息文字 | `#30265E` | `#EAE7FF` |
| 阅读背景 | `#FFFFFF` | `#15161F` |

新增色值时同步更新 Swift、CSS 和指南中 `#palette` 的色值表。运行 `node --test docs/proactive/design.test.mjs`，核对 19 组明暗色、4 种圆角和额外头像色对。48 组主要文字搭配的最低对比度为 4.82∶1。该检查按 sRGB 色值计算，未覆盖透明叠加、系统控件或所有辅助功能设置。

## 实际运行对照

截图使用临时存档和虚构的办公内容。Mac 来自原生调试应用，手机来自隔离 WebKit。带模型名称的界面使用模拟回复。

| 场景 | Mac | 手机网页 |
| --- | --- | --- |
| 连接后第一次打开 | [可搜索的问候](proactive-style-welcome-mac-2026-12-31.png) | [问候与示例](proactive-style-welcome-web-2026-12-31.png) |
| 负责人更正和输入草稿 | [紧凑窗口](proactive-style-compact-mac-2026-12-31.png) | [展开原文](proactive-style-chat-web-2026-12-31.png) |
| 深色或窄屏 | [深色对话](proactive-style-dark-mac-2026-12-31.png) | [320 像素宽、22 像素大字号查找](proactive-style-large-find-web-2026-12-31.png) |
| 工作区用量 | [模型配置](proactive-style-models-mac-2026-12-31.png) | [深色模型选择](proactive-style-models-web-2026-12-31.png) |
| 记忆和操作 | [新版](proactive-style-memory-mac-2026-12-31.png) · [0.9.0](proactive-complete-memory-mac-2026-12-31.png) | [新版](proactive-style-notes-web-2026-12-31.png) · [0.9.0](proactive-complete-notes-web-2026-12-31.png) |

## 复现和边界

- 依照 [Apple 验证命令](../../apple/README.md#build-and-test) 构建调试版。连接测试会在临时 Router 中搜索问候语，再进入独立的 Atlas 对话。长对话脚本使用非持久化 WebKit，先检查示例按钮能填入草稿且不会发送，再检查旧消息、查找和跨页恢复。
- 浏览器打开指南，切换 Dark，展开 Show source，点击 Set a reminder，检查发送示例后只在本页出现气泡。清空改名输入框会显示错误。用 1280、402、320 像素宽度复查。
- 在手机网页打开新 Bot，试用示例后刷新，再改名、找原话、返回列表。检查 402 × 874 浅色、320 × 568 深色和根字号 22 像素时的横向溢出。连接版再查找跨越标题和提示的 `on? Ask`。恢复后检查原消息、草稿、按钮状态与只读访问。桌面 WebKit 使用 16 像素根字号，避免把仅适合 iOS 的系统文字样式解析成 13 像素。
- 本机仅有 Command Line Tools，未安装 iPhoneOS SDK。iOS 17 目标仅做 Swift 语法解析，有 macOS sysroot 警告。尚未验证原生 iPhone 的系统字号、键盘、VoiceOver 和签名安装。
- [架构基线](../../README.md#architecture) 为 `8c6b789`。改动在原有 SwiftUI 和手机 Web 端内，示例复用既有草稿入口。Router、存储、授权和消息投递边界未变。[本轮架构高亮](proactive-style-map-2026-12-31.png)依据[底图](../mini-loop-layered-architecture.png)和[精确提示词](proactive-style-map-2026-12-31.prompt.txt)生成，浅紫色标出客户端。运行截图与示意图分开保存。

## 验证结果

2026-12-31 在 64 GiB Mac 上用低优先级串行验证，按进程树监测 RSS，预算为 5 GiB，系统可用内存阈值为 25%。最高记录约 3,946 MiB，无资源中止。

| 检查 | 结果 |
| --- | --- |
| `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/design.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | Node 22.24 通过 185 项，含 4 项设计检查 |
| `apple/scripts/test-domain.sh` 和 `apple/scripts/test-long-chat.sh` | 93 项和 23 项通过，包含 1,000 和 10,000 条记录，新增触控尺寸及草稿保护检查 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh`，`node apple/scripts/test-bots.mjs <app>`，`node apple/scripts/test-connected.mjs <app>` | 本地 17 项、连接 12 组通过。图形验证启动有沙盒扩展警告，均正常退出 |
| 临时 WebKit 验证 | 指南明暗切换、输入和重置通过。手机本地及连接两种模式在上述两种尺寸通过，覆盖示例、跨行搜索、字号、改名、草稿、引文、只读、模型选择、停止与多设备联动 |
| `apple/scripts/build-mac.sh`，`codesign --verify --deep --strict`，`plutil -lint` | 通过。0.9.1（20）已安装，安装目录与 Release 内容相同，启动后恢复原本机连接。工作区、对话、配置以及三份本机存档校验一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 语法检查通过，真机和模拟器受 SDK 限制 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| 文档和提交 | 40 条新增相对链接有效，README 结构和 `git diff --check` 通过。未修改 Python 包、Go、扫描器、运行时守卫或研究站索引源 |
