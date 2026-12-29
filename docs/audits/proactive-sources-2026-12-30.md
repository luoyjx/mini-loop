# Proactive 0.4.4 · 在日期回答下核对原文

2026-12-30，基线 `9cab326`。当一个项目多次改期时，用户需要知道每次回答依据的是哪条消息。现在点击日期回答下的 **Show source** 可以就地看到当时的用户原话和发送时间。更正记录可以早于最近 60 条消息。点击 **Hide source** 收起，不会发送消息或改动草稿。

## 本轮证据

- **原厂画面**　2026-12-30 打开 [Claude Duet 产品页](https://claude.com/product/claude-duet)的[周四晨报原图](https://claude.com/static/duet/r1a-hero-plate.png)，尺寸为 1400 × 1340。7:30 的消息概括了发布邮件、面试反馈和价格决定，2:10 的跟进接在下面。画面没有展示原消息引用控件。这张图与先前四项工作的晨报图不同，已作为第九张保留在[原图对照图册](../proactive/product-gallery.html#9)。
- **官方说明**　[Duet 帮助](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet)说明它可以搜索过往对话。[Claude Academy 的 Duet 教程](https://academy.claude.com/tutorials/use-claude-duet)建议核对数字或摘要对应的邮件、文件和表格。以上为当日查阅的公开资料，未登录竞品账号实测。
- **本项目的决定**　用户保留一条连续对话，需要核对的是自己在这段对话里说过的话。只在有依据的直接日期回答下提供一个入口，默认收起，不增加面板，也不跨 Bot 查找。原文、时间及展开位置均为 Proactive 自己的设计。

## 复现与对比

在隔离的本机数据库和手机 WebKit 上下文中，先向项目 Bot 发送 “Remember that the release date is October 14.”，再发 “Actually, the release date is October 21.”。继续 32 轮检查项和一个其他问题，最后问 “What’s the release date?” 并留下草稿。Mac 切换 Bot 后返回，手机网页刷新。

| 检查 | 0.4.3 | 0.4.4 |
| --- | --- | --- |
| Mac 原生调试版 | [答对 21 日，但最新 60 条中没有更正原文](proactive-sources-mac-before-2026-12-30.png) | [展开后显示原话与时间](proactive-sources-mac-after-2026-12-30.png)。仍只显示最近一页，草稿不变 |
| 手机网页，402 × 874 | [共 72 条，来源在视口之外](proactive-sources-web-before-2026-12-30.png) | [展开后无需往回翻](proactive-sources-web-after-2026-12-30.png)。收起前后浏览器保存的内容完全相同 |
| 手机网页，375 × 667 | 旧版没有核对入口 | [再次改到 22 日](proactive-sources-web-dark-2026-12-30.png)。分别展开两条回答，各自引用 21 日和 22 日的原文 |

## 实现和边界

- [BotArchive](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift) 按 Bot ID 和消息序号读取。额外向前看一条可覆盖回答恰好在页首的情况。相关页面一次读取问题之前的笔记，逐个匹配同页问题。切换到另一个 Bot 后，旧按钮无法展开前一个 Bot 的内容。
- [BotReply](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotReply.swift) 在整理笔记时保留最近一次写入的位置。处理每个问题时只使用早于这条问题的记录，重新生成的回答与已保存文本相同才显示来源。[网页](../proactive/phone.js) 按数组顺序处理，不依赖时间戳的唯一性。
- 来源由现有历史重建，数据库结构和浏览器存储格式不变。展开状态不落盘，发送消息、切换 Bot 或重新打开时收起。当前仅处理已明确保存的英文具名日期。普通回复、未保存日期和多条笔记的摘要都没有单条引用。没有接入云端模型、邮件或其他 Bot。

## 验证

按仓库约定逐项低优先级运行，进程树 RSS 预算 5 GiB，主机可用内存阈值 25%。没有在用户真实对话里发测试消息。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 46 项通过，含超出 60 条的来源、只读取回答一行、同值再次更正、改名重开、另一 Bot 同名日期以及不应显示引用的场景 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 36 项通过，含相同时间戳下原始消息对象的精确匹配 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | 验证调试应用的展开与收起、旧 Bot 操作失效、草稿、分页、阅读位置、重开和回环预览。WebKit 有沙箱扩展提示，检查通过 |
| WebKit | 402 × 874 与 375 × 667 的浅色、深色与减少动态效果场景通过。实点按钮，检查文字、可见范围、可访问状态、重载、改名、日期更正、换 Bot 和浏览器存储 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 0.4.4 构建 8 已安装并启动。原窗口停在欢迎页，输入框为空。切换版本后 SQLite 主文件和两份旧 JSON 的 SHA-256 均一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 语法通过，有使用 macOS sysroot 的警告。`xcrun --sdk iphoneos --show-sdk-path` 确认缺少 SDK，未对 iOS 原生目标进行类型检查、构建或真机测试 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| 架构 | README 大纲复核，Archify validate、deliver 各 9/9，无错误或警告。检查交互图的说明卡、深浅模式、查找、聚焦和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 图册和索引 | 图册脚本测试验证了 9 张图的链接、深链接、产品导航、首尾切换、方向键与场景文字。`cd research-site && npm run content && npm test` 索引 29 篇，5 项测试通过。 |
| Git | `git diff --check` 和 `git diff --cached --check` 通过 |

[本轮架构标注](proactive-sources-map-2026-12-30.png)和[编辑提示原文](proactive-sources-map-2026-12-30.prompt.txt)在既有架构底图上强调同 Bot 的日期来源。该生成图仅用于本项目的架构说明。产品图链接指向发布方，改动前后的界面来自运行中的测试客户端。

下一轮检查用户明确记下项目负责人之后，能否用自然的办公问题直接找回这个人，以及更换负责人时能否保持原有记录的作用范围。
