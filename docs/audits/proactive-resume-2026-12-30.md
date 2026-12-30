# Proactive 0.4.9 · 重开后从上次读到的消息继续

2026-12-30 · Mac 构建 13、共享 SwiftUI 代码、手机网页。以 `f12eacf` 中的 0.4.8 为基线。

在 144 条项目讨论中，用户停在第 11 条核对简报要求，正在写给 Maya 的跟进。旧版重开后草稿还在，讨论却滚到了末尾。新版在本机恢复同一 Bot 的阅读位置。用户回到底部或成功发送后，下次打开就显示最新消息。没有增加面板。

## 对照材料与设计依据

2026-12-30 查阅 [OpenAI Dots 发布页](https://chatgpt.com/dots/)，逐张打开两幅 1920 × 1081 官方展示图。未登录产品实测。[图册](../proactive/product-gallery.html#10)保留原始在线链接和画面说明。

- [Todd 原图](https://images.ctfassets.net/8su2tbn87fck/2HokIgyhpqwi4hRGh15CFw/f2e1f3b15fd4ea8d62245e9d6e67bfd9/4079-19587.png?q=80&fm=webp&w=1920)中用户要求对比两批样本并更新图 2，回复提到低光照样本并展示图表，右边有工作列表。页面替代文字提及 API 迁移，与图中场景不符。记录以可见画面为准。
- [Jojo 原图](https://images.ctfassets.net/8su2tbn87fck/2hwJCxoqhgGSVNtU7SCh37/f77711b585825d8a8538d30db5a80b96/4079-22526.png?fm=webp&q=80&w=1920)左边是 UX 测试笔记，右边是测试导出后的询问、用户同意和带三张预览图的回复。
- [Alfred 教学演示](https://developers.openai.com/training/walkthroughs/dots/get-started#continue-on-another-device)在电脑和手机上展示同一场周六绘画活动的分工。手机上接着讨论谁带铅笔和速写本。[渠道说明](https://learn.chatgpt.com/docs/dots/channels?site_locale=en)区分了同一个 dot 的记忆和特定渠道可见的消息，例如 Slack 仅显示经由 Slack 的交流。

这些资料支持「回到同一个助手，接着上一件事」的使用场景。它们未披露滚动位置、未发草稿的恢复规则或底层存储。以下设计来自本项目中可复现的问题。原生应用与网页独立保存，未实现跨端同步。

## 实测对照

| 环境 | 退出或刷新前 | 0.4.8 重开 | 0.4.9 重开 |
| --- | --- | --- | --- |
| Mac 调试版 | [第 11 条](proactive-resume-mac-reading-2026-12-30.png) | [末尾](proactive-resume-mac-before-2026-12-30.png) | [第 11 条和草稿](proactive-resume-mac-after-2026-12-30.png) |
| 手机 WebKit 402 × 874 | [第 11 条](proactive-resume-web-reading-2026-12-30.png) | [末尾](proactive-resume-web-before-2026-12-30.png) | [第 11 条和草稿](proactive-resume-web-after-2026-12-30.png)，[375 × 667 深色](proactive-resume-web-dark-2026-12-30.png) |

1. 建立独立的 Launch review，写入 72 轮、144 条消息。第 11 条要求 Atlas 使用一页简报，第 13 条要求法务签字前不得公开定价，随后两轮写入负责人和日期。草稿为 “Check the estimate with Maya before Friday”。
2. Mac 在新旧临时源码副本中加入相同的调试启动与截图步骤，分别指定隔离数据库。第一次进程标记第 11 条，切换到另一 Bot 再切回后退出。第二次进程读取该版本的同一份数据库。旧版只加载最新 60 条，位置为空。新版读到 144 条，恢复序号 12，原始 Bot 的欢迎消息占用序号 1。两次均确认 Bot 名和草稿未变。截图脚本仅用于对照，仓库的 `InterfaceCheck.swift` 保留了独立的恢复回归检查。
3. WebKit 使用同一时间戳构造记录。滚到第 11 条再刷新。旧版距离底部为 0，新版首条可见消息仍为索引 10，相对偏移在刷新前后均为 0.25 CSS 像素。滚动前后主会话序列化内容完全一致。另查改名、切换到没有草稿的 Bot、返回、发送、跳到底部和无效数据。

## 实现与边界

- 原生端首次保存非空位置时创建 SQLite 表 `reading_positions`，仅记录 Bot ID 和消息序号，读写均核对归属。正常打开旧库无需改写。按每页 60 条回读至该消息，按气泡恢复。发送成功时在同一事务中清掉当前 Bot 的草稿和位置。
- 网页以 Bot ID 区分 `proactive:phone:reading:v1:` 键，只保存索引、偏移和总数。主会话已被其它标签页修改时跳过过期写入。条数不符或格式错误时显示末尾。存储不可用时仅在本页记忆。
- 滚动静止 180 毫秒后合并写入。切换 Bot、退出前台或正常离开时尽量立即写入。异常中止可能丢失最后一次滚动。仅恢复阅读位置，引用展开状态和返回原回答的临时入口不跨进程保留。
- 非常久远的位置需要加载从当前位置到末尾的历史，尚未对上万条记录的冷启动计时。下一轮对照 Muse 的公开资料，量测这一成本并检查输入是否受阻。

## 验证

构建与重型检查均以低优先级串行运行，进程树 RSS 预算 5 GiB，系统可用内存阈值 25%。没有新增依赖，未触碰 Python 包、Go 代码和远端仓库。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 54 项通过，包括跨 Bot 归属、重开、改名及发送清理 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 46 项通过，包括首条消息、小数偏移、损坏数据和禁用存储 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-bots.mjs <调试应用>` | 通过。检查回读两页、切换、延迟保存、跳转、发送清理、草稿、引用、输入与本机预览的 7 个资源。调试运行出现沙箱扩展提示 |
| WebKit | 10 组通过。覆盖 320 × 568、375 × 667、402 × 874，浅色、深色及减少动态效果。复查改名、阅读、纠正、原文、负责人、输入、项目笔记、返回回答、窄屏与重开 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | Mac 0.4.9 构建 13 已安装并启动。打包网页和可执行文件与构建产物一致。安装及重开前后，主 SQLite 与两份旧 JSON 的 SHA-256 未变 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 共享代码语法通过，有 macOS sysroot 提示。`xcrun --sdk iphoneos --show-sdk-path` 未找到 SDK。未完成 iOS 类型检查、原生构建和 iPhone 16 Pro 真机验证 |
| `.venv/bin/python -m pytest -q` | 2,564 通过，28 跳过，104 条警告，129.62 秒 |
| 架构 | 复核 README 大纲、Mermaid 和边界说明。Archify validate、deliver 通过，9/9，零错误和警告。检查明暗主题、搜索、节点聚焦与 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 资料 | 11 张图与资料链接、分组、导航、方向键和旧的 9 个直达链接通过。研究站运行 `npm run content`、`npm test` 和提交后的 `npm run content:check`，29 份文档、5 项测试 |
| Git | `git diff --check` 和 `git diff --cached --check` |

[本轮架构标注图](proactive-resume-map-2026-12-30.png)与[完整编辑提示](proactive-resume-map-2026-12-30.prompt.txt)突出本机续读与草稿保留。没有增减架构组件。生成图仅用于解释本项目，界面对照取自实际运行，竞品图直接链接原厂。
