# Proactive 0.4.5 · 交接后问一句谁负责

2026-12-30，基线 `b0a39f4`。项目资料从 Maya 交给 Jordan Lee 后，同一个 Bot 现在会直接回答 Jordan Lee。用户可以展开 **Show source** 核对交接原话。交接前的回答仍然引用 Maya 当时负责的那条记录。

## 本轮依据

- **画面**　复核 [OpenAI 发布页](https://openai.com/index/introducing-dots/)的[企业提案原图](https://images.ctfassets.net/kftzwdyauwt9/6FLrjxbFjTxYrhc6wKch43/85e34bf667a7837764568873e39a21b7/introducing-dots-carousel-proposal.png?w=3840&q=90&fm=webp)。Alfred 在对话里询问解决方案工程、安全和客户团队是否仍各自负责相应步骤。右侧列出单点登录、安全问卷和商务审批。沿用[图册第 5 张](../proactive/product-gallery.html#5)，未将同一张图重复计数。
- **教学示例**　[Personalize your dot](https://developers.openai.com/training/walkthroughs/personalize-your-dot) 建议区分下一步的执行人和审批人，示范如何限定只改日期和负责人。[Juniper Studio 演示](https://developers.openai.com/training/walkthroughs/get-started-with-your-dot)中的 Ginger 对照邮件和 Slack 清单，请客户明确谁来批准初稿。以上是 2026-12-30 查阅的厂商材料，未登录竞品实测。材料没有展示交接后的记忆实现。
- **设计决定**　用户明确保存的人选才是本地问答的依据。遇到 “approves” 或 “is reviewing”，保留原负责人。不会向团队发消息、改派外部任务或新增管理面板。

## 复现与对比

在临时 SQLite 和独立的 WebKit 上下文中发送 “Remember that Maya owns the launch notes.”，询问 “Who owns the launch notes?”。随后发送 “Actually, Jordan Lee owns the launch notes.”，再问 “Who’s responsible for the launch notes?”。

| 检查 | 0.4.4 | 0.4.5 |
| --- | --- | --- |
| Mac 原生调试版 | [摘要已有 Maya，两个问题却都得到泛泛的追问](proactive-owners-mac-before-2026-12-30.png) | [先回答 Maya，再回答 Jordan Lee](proactive-owners-mac-after-2026-12-30.png)。展开第二条可核对交接原话和时间 |
| 手机网页，402 × 874 | [未识别交接](proactive-owners-web-before-2026-12-30.png)。再次明确保存会在摘要中并列两人 | [新回答附有更正依据](proactive-owners-web-after-2026-12-30.png)。查看来源不影响草稿 |
| 手机网页，375 × 667 | 无法按事项查找负责人 | [再交给 Sam Rivera](proactive-owners-web-dark-2026-12-30.png)，摘要只保留这位现任负责人。另一事项的日期和负责人各自保留 |

## 实现和边界

- [BotReply](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotReply.swift) 与[手机网页](../proactive/phone.js)先限定当前 Bot，再按事项名称和类型区分负责人及日期。首次用 “Remember that” 明确保存，后续用 “Actually, …” 或 “Correction: …” 更正。也可以重复明确保存。只替换摘要中的对应项，原始对话始终保留。
- [BotArchive](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift) 复用已有 SQLite 笔记标记，无需迁移。网页只给接受的负责人更正加 `ownerCorrection`。重新打开时，未被旧版采纳的闲聊不会自动变成更正。每个回答只引用该问题之前已生效的用户原话。
- 支持有限的英文表达，例如单人姓名加 “owns” 或 “is responsible for”。姓名按一到三个大写字母开头的词匹配，事项名支持英文字母、数字、空格和连字符。没有目录身份核实、多人消歧、跨设备同步或外部委派。

## 验证

按仓库约定逐项低优先级运行，进程树 RSS 预算 5 GiB，主机可用内存阈值 25%。没有在用户真实对话里发测试消息。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 49 项通过，含交接前后原话、重开、改名、同名事项跨 Bot 隔离、审批及审阅不改变负责人 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 39 项通过，含旧版普通对话、重复保存、缺少初始记录和同名日期与负责人 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | 验证项目交接、新旧出处、展开与收起、旧 Bot 操作失效、草稿、分页、阅读位置、重开和回环预览。WebKit 有沙箱扩展提示，检查通过 |
| WebKit | 402 × 874 与 375 × 667 的浅色、深色与减少动态效果场景通过。实点按钮，检查文字、可见范围、可访问状态、重载、改名、两次交接、日期更正、换 Bot 和浏览器存储 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 0.4.5 构建 9 已安装并启动。原窗口停在欢迎页，输入框为空。切换版本后 SQLite 主文件和两份旧 JSON 的 SHA-256 均一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 语法通过，有使用 macOS sysroot 的警告。`xcrun --sdk iphoneos --show-sdk-path` 确认缺少 SDK，未对 iOS 原生目标进行类型检查、构建或真机测试 |
| `.venv/bin/python -m pytest -q` | 2564 项通过，28 项跳过，104 条警告，耗时 131.49 秒 |
| 架构 | README 大纲复核，Archify validate、deliver 各 9/9，无错误或警告。检查交互图的说明卡、深浅模式、查找、聚焦和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 图册和索引 | 图册脚本测试验证了 9 张图的链接、深链接、产品导航、首尾切换、方向键与场景文字。研究站运行 `npm run content`、`npm test` 和 `npm run content:check`，核对生成内容与索引。 |
| Git | `git diff --check` 和 `git diff --cached --check` 通过 |

[本轮架构标注](proactive-owners-map-2026-12-30.png)和[编辑提示原文](proactive-owners-map-2026-12-30.prompt.txt)说明同一 Bot 内的负责人更正与来源。沿用现有组件和存储边界。生成图仅用于本项目的架构说明，产品原图链接指向发布方。前后对比来自实际运行的隔离测试客户端。

下一轮对照 Muse，检查用户快速切换 Bot 时，未发送草稿和输入法组合文字能否始终留在原对话。
