# Proactive 0.4.8 · 从项目要求跳回当时的对话

2026-12-30，基线 `09ed1a3`。用户保存了“Atlas 需要一页简报”，下一条普通消息补充“法务签字前，报价仅供内部使用”。只读摘要很容易漏看限制。现在可以点引用旁的 **View in chat**，查看当时前后的消息，再点 **Back to answer** 继续写草稿。

## 公开依据

- **画面**　2026-12-30 再次打开 [Anthropic 产品页](https://claude.com/product/claude-duet)的[手机原图](https://claude.com/static/duet/r1a-hero-plate.png)（1400 × 1340）。周四 7:30 的简报提到发布邮件、候选人反馈、价格决定。下方 2:10 的跟进仍在同一对话。没有看到引用定位或返回按钮。其余产品沿用[四款产品的九张原图](../proactive/product-gallery.html)。
- **官方说明**　[Claude Duet 发布文](https://claude.com/resources/articles/claude-duet)（2026-10-21，12-10 更新）和[Duet 帮助](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet)介绍持续的主对话和历史检索。[Claude 的 Past chat citations](https://support.claude.com/en/articles/11817273-use-claude-s-chat-search-and-memory-to-build-on-previous-context#h_6e22373065)描述搜索引用可以链接回原会话。该页也明确 Duet 能检索 Claude 与 Duet 的聊天。
- **证据边界**　Claude 的原会话链接不足以证明 Duet 能跳到具体消息或保留返回位置。没有登录竞品，也未据此判断其内部索引。逐条定位、返回原回答以及只读当前 Bot 都是本项目的设计选择。

## 156 条消息的实测

Mac 使用临时工作目录，WebKit 使用独立浏览器上下文。旧版仅临时加入复现步骤和截图。新旧两版都用 Field marketing 这个 Bot，以同样的问答顺序测试。

1. 第 3 条发送 “Remember that Atlas needs a one-page brief.”，第 5 条补充 “Keep pricing internal until Legal signs off.”。后一句是普通对话，未要求记忆。
2. 穿插 62 轮其他问答，在第 135 条问 “What do you remember about Atlas?”。第 136 条回答引用第 3 条。继续 10 轮，留下草稿 “Draft the customer brief for Jordan”。Mac 返回该 Bot 时只加载最后 60 条，网页刷新后回到末尾。
3. 0.4.7 只显示第 3 条的原文。用户要自行翻找上下文，向下箭头会去第 156 条。0.4.8 直接定位第 3 条，描边提示目标，在同屏可以读到第 5 条限制。返回后仍能看见第 136 条回答与展开的引用。网页往返前后的本地存储序列化结果完全相同。

| 环境 | 旧版 | 新版展开引用 | 原始位置 | 返回回答 |
| --- | --- | --- | --- | --- |
| Mac 原生 | [旧版摘录](proactive-context-mac-before-2026-12-30.png) | [View in chat](proactive-context-mac-answer-2026-12-30.png) | [原文与下一条限制](proactive-context-mac-original-2026-12-30.png) | [改名后返回原回答](proactive-context-mac-return-2026-12-30.png) |
| 手机网页 WebKit | [旧版摘录](proactive-context-web-before-2026-12-30.png) | [View in chat](proactive-context-web-answer-2026-12-30.png) | [原文与下一条限制](proactive-context-web-original-2026-12-30.png) | [返回后保留草稿](proactive-context-web-return-2026-12-30.png) |

初次检查发现悬浮的返回按钮压住底部文字。两端现在都临时给这个操作留出空间，见[窄屏深色界面](proactive-context-web-dark-2026-12-30.png)。查看原文期间它替代向下箭头，返回后恢复通常的滚动操作。

## 模块边界

- SwiftUI 复用本机 SQLite 消息序号，按 Bot 向前读取缺失的两页并一次合并。网页按原消息对象找出对应位置，重复文字和时间都不作为定位键。返回操作以引用来源的那条回答为目标。详见[模块说明](../PROACTIVE_CODE_ARCHITECTURE.md)。
- 操作仅改变视图，不会把附近的讨论自动纳入记忆。切换 Bot、关闭引用、发送或重开会失去这次临时返回位置。重启和刷新仍回到最新消息。Mac 很远的定位需要在主线程补齐中间页，尚未量化数万条记录下的延迟。
- 没有新增存储字段、依赖或面板。Mac 与手机网页的数据各自保存在本地。真实会话未写入测试样本。没有调用外部 Agent 或发送消息。

## 验证

构建和重型检查低优先级串行执行，进程树 RSS 预算 5 GiB，主机可用内存阈值 25%。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 52 项通过 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 44 项通过，含同一内容重复保存、失效操作、跨 Bot 隔离和原回答定位 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-bots.mjs <调试应用>` | 新旧实机 Mac 调试版对照。检查跨两页取原文、重复操作、错 Bot、改名、返回位置、草稿、发送、分页、选词与回环预览。WebKit 有沙箱扩展提示，检查通过 |
| WebKit | 402 × 874、375 × 667，浅色、深色和减少动态效果。复查阅读、输入、日期、交接、笔记、改名和引用。新场景覆盖 Escape、切换、刷新、发送和三条来源的分别跳转。追加 320 × 568 验证，覆盖重复笔记、超长引用、按钮避让和模拟的跨标签页存储事件。 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | Mac 0.4.8 构建 12 已安装并启动。核对了打包网页和主程序，主 SQLite 文件和两份旧 JSON 的 SHA-256 未变 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 共享代码语法通过，有 macOS sysroot 提示。`xcrun --sdk iphoneos --show-sdk-path` 未找到 SDK。未完成 iOS 原生类型检查、构建及 iPhone 16 Pro 真机验证 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，耗时 123.82 秒 |
| 架构 | 复核 README 大纲、Mermaid 与客户端边界。Archify validate 和 deliver 通过，9/9，零错误和警告。检查交互图、明暗主题、搜索、节点聚焦和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 资料 | 九张原图链接、资料与图册内容一致，产品导航、深链接、左右键和首尾切换通过。研究站执行 `npm run content`、`npm test` 和提交后的 `npm run content:check`，29 份文档、5 项测试 |
| Git | `git diff --check` 与 `git diff --cached --check` |

[迭代标注图](proactive-context-map-2026-12-30.png)和[编辑提示原文](proactive-context-map-2026-12-30.prompt.txt)强调原文定位、返回回答与保留草稿。架构组件未增减。生成图只用于说明本项目，客户端截图均来自实际运行，竞品画面链接至原厂。

下轮对照 ChatGPT 的 dot，评估继续一项长对话时，用户写到一半的回复和正在看的消息在退出后能否一起恢复。
