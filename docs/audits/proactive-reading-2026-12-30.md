# Proactive 0.4.2 · 切换 Bot 后接着读

2026-12-30，基线 `818504e`。在 Mac 和手机网页里，向上回看长对话后切到另一个 Bot，再回来时仍能看到原消息。点输入框上方的向下箭头或发送新消息，会回到最新。位置只在当前应用进程或网页内有效。应用重启或页面刷新后保留 Bot、历史和草稿，打开最新消息。

## 外部证据与取舍

- [Meta 的 Muse 设计文章](https://muse.ai/blog/how-we-designed-muse)说明主对话会长期延续，使用者可以连续发消息。本轮重新核对了文章，并复用前一轮在浏览器查看的 [Zapier 实测截图](https://images.ctfassets.net/lzny33ho1g45/weoolgKKqCEKth1WbotL6/eef3aea9952d59779447e43837d150a7/image2.png)。输入框上方可见消息数和下箭头。[Inc. 的 iPhone 画面](https://img-cdn.inc.com/image/upload/f_webp%2Cq_auto%2Cc_fit%2Cw_1024/vip/2026/09/CleanShot-2026-09-19-at-16.12.13%402x.png)也能看到悬浮箭头。
- [Claude Duet 官方说明](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet)描述了持续主会话。[TechPP 对聊天页的标注](https://techpp.app/explained/claude-duet-icons-symbols)明确将向下箭头解释为回到最新消息。后者是第三方说明。未登录两款产品测试。
- 这些资料支持为长对话提供回到最新消息的入口。按 Bot 暂存阅读位置是根据本机复现作出的设计选择。截图无法证明竞品的存储策略。原型没有接入推送或后台消息流，未添加未读数字。

## 复现与改动

| 场景 | 0.4.1 | 0.4.2 |
| --- | --- | --- |
| Mac 缩小窗口，切换再返回 | [读到 Hiring note 34](proactive-reading-mac-before-2026-12-30.png)，缩放后[跳至 45 至 47](proactive-reading-mac-reset-2026-12-30.png)，距末尾为零 | [阅读位置](proactive-reading-mac-reading-2026-12-30.png)与[切换返回](proactive-reading-mac-resumed-2026-12-30.png)都在同一条回复，缩放前后与返回后消息序号均为 81 |
| Mac 超过首次加载的 60 条消息 | 重新选择 Bot 只取最后一页 | 测试预设了第 11 条的位置，返回后[加载了 96 条并显示早期内容](proactive-reading-mac-old-page-2026-12-30.png)。[发送后](proactive-reading-mac-sent-2026-12-30.png)距底部不超过 2 pt |
| 手机网页切换 Bot | 96 条消息中，从第 14 条跳到[第 87 条](proactive-reading-web-pre-resumed-2026-12-30.png)，滚动偏移从 1,142 变成 6,986 CSS px | [切回仍在第 14 条](proactive-reading-web-post-resumed-2026-12-30.png)。改变视口和多行草稿后，首条可见消息与容器顶部仍相差约 −24.3 CSS px。点箭头后[回到末尾](proactive-reading-web-post-latest-2026-12-30.png) |

[SwiftUI](../../apple/Apps/Shared/ChatView.swift) 只在距末尾超过 48 pt 时显示 **Jump to latest**。[BotStore](../../apple/Apps/Shared/BotStore.swift) 为每个 Bot 保存一个消息序号，拒绝来自其他 Bot 的迟到回调。回到以前的页面时从最近一页向前加载到目标页。恢复粒度是消息，较长消息中间的像素位置可能变化。远距离回看需要多读几页，本轮未测万条以上历史的恢复延迟。

[手机网页](../proactive/phone.js) 用消息下标与像素偏移定位，前提是对话按顺序追加。恢复时重新测量排版，距末尾 48 CSS px 内视为已经到底。没有修改 SQLite、浏览器持久化格式或 Router 边界。

## 验证

在 64 GiB 主机上串行运行，`nice -n 10`，进程树 RSS 预算 5 GiB，系统空闲阈值 25%，`GOMEMLIMIT=2GiB`、`GOMAXPROCS=2`、`GOFLAGS=-p=1`。没有资源中止。使用独立临时数据库和全新 WebKit 页面。未改 Go、Python 包、扫描器或守卫。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 42 项通过 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 32 项通过，含 100 条模拟消息下的换行、跨 Bot 切换、追加与 48 px 边界 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | Mac 原生验证阅读、缩放、切换、跨页、发送、改名、草稿、回忆隔离及重新打开。回环预览验证 7 项公开资源、私有文件隔离与拒绝 POST。WebKit 有沙箱扩展提示，检查通过 |
| 移动 WebKit | 402 × 874、375 × 667。对两个长对话和一段短对话复现并回归。切换、调整视口、四行草稿、改名、点击回到底部、发送、刷新均通过 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 0.4.2 构建 6 已安装。原应用停在欢迎页，输入框为空。打开新版后欢迎页正常，无多余按钮。SQLite 主文件及两份旧 JSON 的 SHA-256 与升级前一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 语法通过。当前机器只有 Command Line Tools，提示使用 macOS sysroot，`xcrun --sdk iphoneos --show-sdk-path` 找不到 SDK。原生 iOS 未类型检查、构建或真机验证 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| 架构 | README 大纲复核，Archify validate 和 deliver 各 9/9，零错误与警告。核对哈希，检查浏览器渲染的说明卡与 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 研究索引及差异 | `cd research-site && npm run content && npm test`，29 篇，5 项通过。`git diff --check` 和 `git diff --cached --check` 通过 |

[本轮架构标注](proactive-reading-map-2026-12-30.png)和[原始编辑提示](proactive-reading-map-2026-12-30.prompt.txt)仅说明 Proactive 的阅读位置保留在内存中。此图为架构底图的生成式标注，和竞品截图分开保存。

下一轮优先复现同一个 Bot 对同一事项先后收到两个日期时的回复，检查旧日期是否仍被当作有效信息，并验证另一个 Bot 的日期不会被改动。
