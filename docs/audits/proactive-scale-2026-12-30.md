# Proactive 0.4.10 · 在一万条消息中继续工作

2026-12-30，构建 14。对照基线为 `2fb2e65` 中的 0.4.9。延续[上次对 144 条消息的验证](proactive-resume-2026-12-30.md)。本轮用隔离样本检查更久的历史、多人交接以及草稿保存失败。所有消息都留在原 Bot，只在主动新建 Bot 时隔离主题。

## 对照资料

- **官方画面**　2026-12-30 在 [Meta 的 Muse 连接器平台](https://platform.muse.ai/#platform-growth-heading)看到用户请助手总结会议笔记。助手提议接入 Granola 并在日终汇总。前景卡片写着 Granola，有 **Connect** 按钮。背景列表里能看到 Gmail，页面的替代文字也提到 Gmail。保留发布页链接，直开图片受限，未加入[四款产品的 11 张直链图](../proactive/product-gallery.html)。
- **官方说明**　[2026-09-08 的 Muse 设计文章](https://muse.ai/blog/how-we-designed-muse)与[入门帮助](https://www.meta.com/help/superintelligence/1331373868832401/)介绍长期主聊天和连续发言。[数据管理说明](https://www.meta.com/help/superintelligence/2225571704857152/)说明删掉消息后，学到的信息仍可能保留。帮助页均于 2026-12-30 查阅。
- **产品判断**　办公用户需要回看责任人变更的原话，还要能接着写未发出的跟进消息。这里验证本项目的可见窗口、引用和草稿。公开资料没有披露 Muse 的分页、存储或性能。本轮没有登录竞品、连接账号或验证会议摘要送达。其余三款沿用[上次已核验的材料](../PROACTIVE_PRODUCT_REFERENCES.md)。

## 验收与实测

| 用户操作与验收条件 | 复现的问题 | 本轮结果 |
| --- | --- | --- |
| 退出后重开，直接看到第 11 条 | Apple 从末尾读出一万条才能回到早期讨论 | 根据 Bot 和消息序号直接定位。样本中保留 41 条，最多先显示 60 条。可以向前、向后翻页 |
| 手机上在一万条消息中回看引用，往返不丢位置 | 每次重开都构建一万个气泡 | 滚动时保留重叠节点，最多 180 个气泡。七次越过窗口边界，首个可见气泡未换，偏移差小于 1.5 像素 |
| 连续输入时不重写历史 | 100 次编辑触发 100 次完整序列化和写入 | 主历史读取、序列化、写入都为零。只写当前 Bot 的小草稿。刷新可续写 |
| 在 Mac 恢复草稿后立即续写 | 自动全选 42 个 UTF-16 单位，输入后覆盖原文 | 首次自动聚焦时把插入点移到末尾。部分选区、输入法标记和后来的手动选择保持原样 |
| 缩小视口或重开长引用，能找到对应上下文 | 缩小时原话移出视口。引文占满屏幕时保存了下一条的偏移 1,037，超过可见高度 436 | 缩小时保留仍在读的原话，主动滚走后不拉回。重开时引文收起，定位到所属回答 |
| 存储失败后能重试，多个标签页不重复发送旧稿 | 两处都写满时界面显示已发，但落盘仍是原来 23 条。后台页错过两次发送后还可能恢复第一稿 | 运行中失败保留输入，恢复后重试仅新增一轮。已消费的版本跟随每条新用户消息，连续发送后重开不会复活旧稿 |
| 查找负责人，历史回答继续引用交接当时的记录 | 笔记密集时要重复解析同一批笔记才能给新回答附上原话 | 新回答复用查询选中的来源。每次重放只编译一次匹配规则。三次回答分别追溯到 Maya、Jordan 和 Ari |
| 窄屏看长消息，按钮不遮字 | 320 像素宽时 Account review 被截短，箭头覆盖了 44 像素高的正文 | 手机网页将双下箭头移到右上角，点击区 44 × 44。常见名称完整显示，超长名称保留省略号 |
| 切换 Bot、刷新、发送，另外两个 Bot 的历史和草稿不变 | 三个 Bot 各一万条，六次切换写入主记录六次 | 六次切换主记录零次写入，选择记录合计 180 个 UTF-16 单位。历史版本变化后忽略旧选择 |

### 重开与输入

Mac 使用相同的 Swift 6 编译参数，单独创建临时 SQLite 数据库。所有消息时间戳相同，目标是 Launch review 的第 11 条，原始序号为 12。目标附近只有一条明确保存的笔记，没有需要重建来源的回答。结果取五次中位数，建库和灌入数据在计时之外。[逐次原始数据](proactive-scale-2026-12-30.csv)将原生和网页独立执行的同序号样本并排记录。

| 规模 | Swift 初始化，毫秒 | Swift 持有消息数 | WebKit 首帧检查，毫秒 | 网页消息气泡 |
| --- | --- | --- | --- | --- |
| 1,000 | 90.95 → 0.21 | 1,000 → 41 | 240 → 45 | 1,000 → 180 |
| 10,000 | 932.43 → 0.24 | 10,000 → 41 | 2,372 → 46 | 10,000 → 180 |

- Swift 只测 `BotStore.init`。单独分页后先降到 3.8 毫秒。对明显无关的句子跳过负责人、日期的完整匹配后，五次中位数约 0.24 毫秒。这个数字不含进程启动、视图绘制或冷磁盘耗时。41 指交给视图的消息数，SQL 还可以多读边界和笔记。
- WebKit 采用桌面环境中的 402 × 874 移动视口，减少动态效果。通过文件 URL 载入隔离页面。计时终点为页面 load 后安排的首个动画帧回调中确认首条可见消息的时刻。它不是系统首帧、完整交互就绪或真机测速。
- 100 次合成 input 事件在同一轮 JavaScript 中触发，每次追加一个字符。主历史从每次重写变为只写本 Bot 草稿。支持 `field-sizing: content` 的环境由浏览器处理高度，旧版回退到测量。CSV 中的批量耗时只表示同步处理成本，最后一列按写入字符串长度统计，不代表落盘字节数。
- 另用 WebKit 键盘自动化逐字输入 ` with the team on Zoom` 共 22 个字符，每个字符等下一帧再继续。事件均为浏览器标记的可信 input。事件捕获至下一帧回调的中位数为 724.5 → 9 毫秒。新版本写入 22 次小草稿，刷新后全文一致。该测量没有计入物理键盘与屏幕显示延迟。

### 交接、切换和恢复

另建一万条的笔记密集样本。第 1 条记下 Maya，第 4,997 条更正为 Jordan，第 9,997 条更正为 Ari，在每次更正后查询。普通笔记使用团队会议内容。序号按时间顺序推进，屏幕外的旧引用仍用当时的有效值。下表对比本轮优化笔记解析前后的相同样本，每格为五次中位数，单位为毫秒。重开尾页包含打开一个新数据库连接，发送包含本地两条消息的写事务。

| 笔记数 | 重开尾页 | 询问负责人 | 按项目询问 | 回看中段 |
| --- | --- | --- | --- | --- |
| 502 | 143.61 → 4.90 | 272.81 → 3.43 | 281.38 → 4.80 | 79.47 → 1.84 |
| 4,997 | 1,371.25 → 29.12 | 2,676.99 → 30.10 | 2,530.84 → 45.68 | 625.88 → 14.76 |

最终回归脚本复跑，4,997 条笔记时查询负责人约 36 毫秒。再将普通项目笔记替换为各自不同事项的负责人记录，比较复用语法规则前后的三次中位数，查询约 929 → 53 毫秒。仍会顺序处理本 Bot 的早期笔记，没有持久化派生的答案索引。

网页另设三个各一万条消息的 Bot，分别记录 Atlas 的三组负责人。轮流查看项目早期、中段和当前回答，再从引用返回。六次切换原先每次改写 1,603,902 个 UTF-16 单位，累计 9,623,412。改动后只保存标识和主记录版本。新旧切换耗时均在 10–16 毫秒附近。本次改善主要体现在减少写入。重新打开第二个 Bot 后再回到第一个发送，另外两组消息和草稿保持原值。

## 运行画面

| 操作 | 对照截图 |
| --- | --- |
| Mac 长历史和草稿 | [旧版重开](proactive-scale-mac-before-2026-12-30.png) · [新版定位](proactive-scale-mac-reading-2026-12-30.png) · [修复前续写覆盖](proactive-scale-mac-replaced-2026-12-30.png) · [修复后追加](proactive-scale-mac-appended-2026-12-30.png) |
| Mac 从末尾回到第 11 条 | [查看原话](proactive-scale-mac-source-2026-12-30.png) · [返回回答](proactive-scale-mac-return-2026-12-30.png) · [从旧页发送后回到末尾](proactive-scale-mac-sent-2026-12-30.png) |
| 手机网页长对话 | [恢复阅读](proactive-scale-web-reading-2026-12-30.png) · [末尾引用](proactive-scale-web-answer-2026-12-30.png) · [第 11 条](proactive-scale-web-source-2026-12-30.png) · [回到回答](proactive-scale-web-return-2026-12-30.png) |
| 手机网页缩窄到 320 像素 | [原话移出视口](proactive-scale-web-narrow-before-2026-12-30.png) · [保留高亮原话](proactive-scale-web-narrow-after-2026-12-30.png) · [按钮遮字](proactive-scale-web-toolbar-before-2026-12-30.png) · [按钮移到顶部](proactive-scale-web-toolbar-after-2026-12-30.png) |
| 长引文和重开 | [只显示引文](proactive-scale-web-quote-2026-12-30.png) · [重开跳到末尾](proactive-scale-web-quote-before-2026-12-30.png) · [重开回到回答](proactive-scale-web-quote-after-2026-12-30.png) |
| 保存失败 | [标签页副本提示](proactive-scale-web-conflict-2026-12-30.png) · [保存失败仍显示已发](proactive-scale-web-lost-2026-12-30.png) · [保留草稿等待重试](proactive-scale-web-retained-2026-12-30.png) |

这些画面来自本轮运行的隔离样本。旧版重开使用 0.4.9。续写覆盖、原话移出视口、箭头遮字及写满后丢稿均在本轮的中间版本复现。不同截图用于对照对应问题，最终安装版以构建 14 的资源为准。

## 可复现验证

从仓库根目录运行 [长历史检查](../../apple/scripts/test-long-chat.sh)。它编译[独立测试入口](../../apple/scripts/test-long-chat.swift)，使用一次性 SQLite 与非持久化 WKWebView。离屏 WebView 模拟两次前台滚动事件，结束后还原可见性。另在独立 WebKit 页面验证实际滚动、输入、刷新与切换。外部基线采样、双标签压力和截图工具仅在本轮临时目录使用，仓库保留样本规则、数据和核心回归脚本。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 57 项通过。覆盖双向分页、同时间戳、跨 Bot、交接后立即返回的来源与重新查询完全相同 |
| `apple/scripts/test-long-chat.sh` | 1,000 和 10,000 条通过。含前后翻页、引用两端立即重开、连续两次发送、空重复提交、短会话读点、配额恢复和两档笔记压力 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 61 项通过，包括主记录写入计数、旧内联草稿、晚到的选择版本、过期位置、后台标签页与重试 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | 通过。含发送后 50 毫秒切换、引用往返、输入法和回环服务的 7 个公开资源。临时包出现沙箱扩展提示，进程正常结束 |
| WebKit 交互 | 10 组原回归通过。另测长历史、两个独立标签页、强制配额失败、三 Bot 隔离、过期选择、顶部按钮、明暗主题和 320 × 568 至 568 × 320 横屏等尺寸 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 本地签名、工程和 plist 通过。Mac 应用已安装并启动。补入切换优化后再打包，安装目录和最终构建内容一致。主 SQLite 与两份旧 JSON 在更新和启动前后 SHA-256 相同 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 语法通过，有 macOS sysroot 提示。`xcrun --sdk iphoneos --show-sdk-path` 未找到 iOS SDK。未执行原生 iOS 类型检查、模拟器构建或 iPhone 16 Pro 真机测试 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，134.25 秒 |
| 资料和研究站 | 图册链接、分组、11 张直接链接、旧定位、左右键和切图通过。研究站运行 `npm run content`、`npm test`、`npm run content:check`，索引 29 份文档，5 项测试通过 |
| 仓库 | `git diff --check`、`git diff --cached --check`，本地提交。未更改 Python、Go 或扫描器实现，无新增依赖，未发布或推送 |

重型任务按低优先级串行运行。本机内存 64 GiB，任务进程树 RSS 预算 5 GiB，系统可用内存下限 25%。本轮无资源中断。

### 架构记录

已复查 [README 架构图与边界](../../README.md#architecture)，同步[结构规格](../mini-loop-system.architecture.json)，通过 Archify 的 validate、deliver 生成[交互图](../mini-loop-system.architecture.html)。明暗主题、搜索、节点聚焦和导出 SVG 均通过。[本轮标注图](proactive-scale-map-2026-12-30.png)与[原始提示](proactive-scale-map-2026-12-30.prompt.txt)突出长对话按需加载和草稿分开保存。项目组件没有增减，原底图保持不变。生成图仅解释本项目的架构。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 8f5b0cce946ede5eada9b7571c674e81c5c8424bd95434e9111331d82392de62
artifact_sha256: e48ce5ba574ee65a3731012a46aadb88cab98ccf74aaeff9b8bc684c0c01a62c
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

## 边界与下轮

1. 下一轮重点对照 Grok Bot。复用三 Bot 样本，把一方的消息逐步换成长简报，测网页创建、改名与发送的主记录写入量和可恢复性。启动仍解析完整 JSON，切换仍会核对主记录。浏览器多键写入没有原子事务，两个标签页完全同时提交仍需专门验证。
2. 原生端直接重开与远距离引用的初始窗口受限。持续点 Earlier messages 或 Later messages 会累积已加载页面。下一轮用一万条连续翻页记录 RSS、视图更新时间和返回位置，先证实影响再决定是否回收远端页面。
3. 网页冲突副本通常只保留到标签页关闭。共享与临时存储均写不进时，刷新会丢失仅存在内存的编辑。客户端仍采用本机演示回复，未接入独立 Router、专门执行器、真实连接器、推送或跨设备同步。
