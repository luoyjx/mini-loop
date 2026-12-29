# Proactive 0.4.7 · 接手项目时，回到原对话核对要求

2026-12-30，基线 `94295e7`。在同一个 Bot 里问 “What do you remember about Atlas?”，现在可以看到负责人、评审时间和简报要求。点击 **Show 3 sources** 就能按回答顺序核对三段原话。再次交接后，旧回答仍引用当时的负责人。

## 依据与取舍

- **画面**　[xAI 的 Expenses 对话示例](https://docs.grok.com/grok-bot/how-grok-bot-works#1-it-checks-its-memory)（页面更新于 2026-12-15）右侧提问要求说明使用了哪些信息，左侧一条回复分别列出姓名与时区、会议费用用卡规则、去年两日通票的 749 美元价格。它是官方网页中的教学示例，画面没有展示逐项引用。已有[两张 Grok Bot 官方截图](../PROACTIVE_PRODUCT_REFERENCES.md)展示多 Bot 和详情视图。[图册](../proactive/product-gallery.html)沿用四款产品的九张原图。
- **厂商说明**　[个人 Bot 的记忆](https://docs.grok.com/grok-bot/bots#see-correct-or-remove-a-memory)（2026-12-13）说明用户能在聊天里询问、更正和移除记忆，部分个人资料可以共享。[桌面查找旧内容](https://docs.grok.com/grok-bot/chat-and-collaboration#find-prior-work)（2026-12-22）介绍键盘入口和搜索更早消息。[手机搜索](https://docs.grok.com/grok-bot/mobile#search-and-review-prior-work)（2026-12-16）从首页查找消息等内容。未登录竞品，也没有据此推断它的存储和排序算法。
- **本轮决定**　用户想在项目交接后知道当前有效的要求。直接在原对话里问，最多列三条以控制手机阅读长度。有更多匹配时在答案末尾说明。原文核对、三条上限、严格按 Bot 隔离均为本项目的选择。保持一个 Bot 一条历史，不增加搜索页或共享资料。

## 复现和界面对照

在隔离存储里建立 Client strategy。用 “Remember that” 依次保存 Atlas 需要单页简报、Maya 负责 Atlas、评审日期为 5 月 8 日、AtlasX 暂停。发送 “Actually, Jordan Lee owns Atlas.”，再进行 32 轮无关问答、道谢、询问 Atlas，在输入框留下 “Draft the brief for Jordan”。共 78 条消息，项目笔记已在 Mac 首次加载的 60 条之外。

| 运行环境 | 0.4.6 | 0.4.7 | 展开引用 |
| --- | --- | --- | --- |
| Mac 原生 | [泛泛追问](proactive-recall-mac-before-2026-12-30.png) | [三条当前记录](proactive-recall-mac-after-2026-12-30.png) | [交接、日期和需求原话](proactive-recall-mac-sources-2026-12-30.png) |
| 手机网页 WebKit | [泛泛追问](proactive-recall-web-before-2026-12-30.png) | [刷新后保留答案与草稿](proactive-recall-web-after-2026-12-30.png) | [三段原文与时间](proactive-recall-web-sources-2026-12-30.png) |

旧版反问用户已经尝试过什么。新版本按写入先后倒序返回 Jordan Lee、5 月 8 日、单页简报。没有混入 AtlasX、另一个 Bot 的预算要求或 Maya 的旧分工。展开原话不产生新消息，草稿和网页本地记录保持不变。

在网页继续将负责人改成 Sam Rivera，按 “one page brief” 能查到带连字符的原文，按 “Maya” 找不到已被覆盖的旧分工。保存赞助人 Morgan 后再次问 Atlas，首条显示新赞助人，第二条显示新负责人，第三条显示评审日期。改名后刷新，[窄屏深色界面](proactive-recall-web-dark-2026-12-30.png)保留省略提示及三条对应引用。展开第一次回答仍是 Jordan Lee。切回另一 Bot，只返回该 Bot 的预算要求。

## 实现范围

- Swift 和网页用本地规则匹配英文问句和连续完整词组。仅检索当前 Bot 的明确保存记录与已接受的日期、负责人更正。普通笔记保留原文，无法自动判断两条一般性要求是否冲突。不做历史全文或语义搜索，不接入外部服务，设备之间也不共享记录。
- 日期和负责人先按事项分别取有效版本，再按词组过滤。前三条依据取自各自的最后写入。未指定主题的总览保留原有顺序。
- Apple 复用 SQLite 笔记索引，网页按消息顺序重建。只在按提问前的记录重算后与已存答案一致时显示引用。每次仅展开一条回答的来源。无新表或持久化 UI 状态。见[模块设计](../PROACTIVE_CODE_ARCHITECTURE.md)。
- 对照图取自真实运行的隔离调试版本。旧版只增加临时复现和截图步骤。手机截图来自 WebKit。用户的正式存储未写入测试数据。

## 验证

构建与重型检查低优先级串行执行，进程树 RSS 预算 5 GiB，主机可用内存阈值 25%。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 52 项通过。覆盖跨页、同一时间戳、单条分页、旧引用、交接、改名重开和 Bot 隔离 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 43 项通过，含无匹配、单条、多条、更多匹配提示及文本安全呈现 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-bots.mjs <调试应用>` | 新旧 Mac 对照。检查跨页原文、失效的展开请求、改名、草稿、选词、阅读位置和回环预览的 7 个静态资源。出现 WebKit 沙箱扩展提示，检查通过 |
| 手机网页 WebKit | 7 组脚本通过，402 × 874 和 375 × 667，浅色、深色和减少动态效果。检查输入、切换、日期、交接、出处、滚动和本轮项目问答 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | Mac 0.4.7 构建 11 安装并启动。打包的网页与源码一致。升级前后主 SQLite 文件及两份旧 JSON 的 SHA-256 相同 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 共享代码语法检查通过，有 macOS sysroot 提示。`xcrun --sdk iphoneos --show-sdk-path` 找不到 SDK。没有完成 iOS 原生类型检查、构建或 iPhone 16 Pro 真机验证 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，耗时 124.03 秒 |
| 架构 | 复核 README 大纲、Mermaid 及边界。Archify validate 和 deliver 通过，9/9，无警告和错误。检查交互图说明卡、深浅色、搜索、聚焦与 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 图册及研究站 | 4 款产品、9 张原图的链接与文字一致，切换、方向键、产品导航和深链接通过。`npm run content` 生成 29 份文档索引，`npm test` 通过 5 项。提交后以 `npm run content:check` 核验索引 |
| Git | `git diff --check` 和 `git diff --cached --check` |

[迭代标注图](proactive-recall-map-2026-12-30.png)与[原始编辑提示](proactive-recall-map-2026-12-30.prompt.txt)突出既有本机笔记查询、逐条引用和 Bot 隔离。生成图只解释本项目架构。没有增减架构组件。

下一轮对照 Claude Duet 的主对话，验证长时间离开后回到同一条历史，能否在核对原话时继续读上下文并保留正在写的回复。
