# Proactive 0.4.3 · 在原对话中更正发布日期

2026-12-30，基线 `79b5ad6`。在 Product launch 中将发布日期从 10 月 14 日改到 21 日，Bot 之后只回答 21 日。最早的消息依然写着 14 日。改名、重新打开、跨过最近 60 条消息后结果一致。其他 Bot 的同名日期独立保存。

## 对照资料

本轮在浏览器里复核了两张发布方原图。其余场景沿用[四款产品的 8 张图册](../proactive/product-gallery.html)和[来源说明](../PROACTIVE_PRODUCT_REFERENCES.md)。下列日期均为 2026-12-30 查阅日期，未登录竞品账号实测。

| 来源 | 可核实的内容 | 对设计的影响 |
| --- | --- | --- |
| [Grok Bot 开发指南](https://grok.com/guides/bot/grok-bot-for-mobile-app-development)和[协作对话原图](https://media.x.ai/cdn-cgi/image/fit%3Dscale-down%2Conerror%3Dredirect%2Cwidth%3D720%2Cheight%3D415%2Cf%3Dauto/v1/website/grok-bot-guides-grok-bot-for-mobile-app-development-bots-handoff-chat-a5851460.jpg) | 桌面左栏选中 Mobile Orchestrator，右侧同一对话里出现后续信息和简短的协作记录 | 用户在原对话中获取更新 |
| [Grok Bot 记忆说明](https://docs.grok.com/grok-bot/bots#see-correct-or-remove-a-memory) | 文档说明个人 Bot 可以在对话中查看、更正或删除记忆，有些信息可以共享 | 直接在消息中更正。Proactive 继续隔离各 Bot 的日期，未实现共享或删除 |
| [OpenAI 发布页](https://openai.com/index/introducing-dots/)和[企业提案原图](https://images.ctfassets.net/kftzwdyauwt9/6FLrjxbFjTxYrhc6wKch43/85e34bf667a7837764568873e39a21b7/introducing-dots-carousel-proposal.png?w=3840&q=90&fm=webp) | 桌面左侧 Alfred 说明席位从 500 增至 750，右侧提案同步显示 750 和 36 万美元年费 | 回复明确复述新值。此图没有展示 Bot 在重启后如何读取旧记录 |
| [OpenAI 反馈教程](https://developers.openai.com/training/walkthroughs/personalize-your-dot) | 官方建议指出错误细节，并检查之后的结果 | 更正后再次询问日期，另测重新打开后的回答 |

上述资料无法证明竞品的存储结构。下述消息索引、匹配范围和回放规则均为本项目的实现选择。

## 同一组输入的对比

使用临时 SQLite 目录和独立 WebKit 上下文。未在用户实际会话中发送消息。旧版正常启动后加上相同的测试输入及截屏步骤，回复代码保持原样。

1. 在 Product launch 发送 “Remember that the release date is October 14.” 和 “Remember that Maya owns the launch notes.”
2. 发送 “Actually, the release date is October 21.”，随后问 “What do you remember?”
3. 0.4.2 仍列出 14 日。网页再发送一次明确记忆指令时，14 日和 21 日同时出现。
4. 0.4.3 立即确认 21 日，摘要只列出 21 日和 Maya 的分工。问 “What’s the release date?” 得到新日期。问 “What was my first message?” 得到 14 日的原文。

| 运行环境 | 0.4.2 | 0.4.3 |
| --- | --- | --- |
| Mac 原生调试应用 | [仍回答 14 日](proactive-corrections-mac-before-2026-12-30.png) | [原对话保留旧值，最新回答为 21 日](proactive-corrections-mac-after-2026-12-30.png) |
| 402 × 874 手机网页 | [更正被当成普通聊天](proactive-corrections-web-before-2026-12-30.png) | [确认新日期，其他笔记原位保留](proactive-corrections-web-after-2026-12-30.png) |

## 保存与边界

[BotArchive](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift) 只追加消息。显式保存和成功的更正复用当前 Bot 的笔记索引。[BotReply](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotReply.swift) 按消息序号整理同名日期，原始记录仍可翻阅。[网页](../proactive/phone.js) 只给成功的更正打标，依消息顺序读取。相同时间戳不影响结果。旧版聊天里没有被接受的更正不会在升级时生效。重复的显式日期笔记会在下次查询时按最新值汇总。

这是本机英文规则。需要先用 “Remember that” 明确保存一个具名日期，再用相同名称和完整英文月份更正。支持 “Actually,”、“Correction:” 和再发一条记忆指令。未保存的日期会提示先保存。普通陈述、仅发一天、相对日期、数字简写和含多个分句的更正不自动替换。没有通用语义记忆、跨设备同步、远端模型或 Router 调用。

## 验证记录

重型检查串行、低优先级运行。每项独立监测进程树 RSS 和主机可用内存，预算 5 GiB，可用内存低于 25% 时停止。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 45 项通过。覆盖 60 条之外的记忆、改名重开、不同 Bot、同一 Bot 下的两个日期、旧版导入、闰年与歧义输入 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 35 项通过，覆盖同时间戳、刷新、旧消息不追认及重复记忆 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | 原生改期、分页、切换、草稿和重新打开通过。回环预览检查 7 项资源、拒绝 POST 和排除用户文件。WebKit 启动有沙箱扩展提示，检查通过 |
| 移动 WebKit | 402 × 874 和 375 × 667 通过。验证日期更正、直接提问、改名刷新、另一 Bot 的日期和草稿、未保存时的更正、再次保存及阅读位置 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 0.4.3 构建 7 在本机安装并重新打开。升级前后均为欢迎页、空输入框。SQLite 主文件及两份旧 JSON 的 SHA-256 均一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 首次解析不接受裸正则，改为带分隔符的语法后重跑通过，仍有 macOS sysroot 警告。`xcrun --sdk iphoneos --show-sdk-path` 确认缺少 SDK。原生 iOS 未类型检查、构建或真机测试 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| 架构 | README 大纲已复核，Archify validate 和 deliver 各 9/9，零错误与警告。检查说明卡、深浅主题、查找、节点聚焦和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 图册和研究站 | 已检查图册脚本语法、8 张原图链接不变、画面描述和资料链接与研究文档相符。`cd research-site && npm run content && npm test` 生成 29 篇索引，5 项测试通过。 |
| 变更检查 | `git diff --check` 与 `git diff --cached --check` 通过。检查了本轮文档的本地链接目标。 |

[架构标注](proactive-corrections-map-2026-12-30.png)及[提示原文](proactive-corrections-map-2026-12-30.prompt.txt)仅用于在既有架构底图上标明对话内更正、历史保留和 Bot 隔离。上方实测对比来自运行中的原型，竞品图均链接原站。

下一轮检查长对话里如何核对一条记忆的来源，先复现用户找不到更正原文的场景，再决定是否需要增加交互。
