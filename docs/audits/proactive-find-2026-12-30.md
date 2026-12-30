# Proactive 0.4.11 · 在当前 Bot 找回原话

## 结论先行

2026-12-30，基于 `22e47f7` 的一次性交付，Mac 0.4.11（15），手机网页缓存 `bots-13`。每小时自动任务已删除。当前 Bot 的普通消息和已更正的原文都能查找。Apple 端翻遍一万条消息，最多同时保留 180 条聊天记录。网页在支持协调的同源标签页中保护并发写入。引文、草稿与查找均限定在各自 Bot 内。

[Mac 查找截图](proactive-find-mac-early-2026-12-30.png) · [手机网页首条命中](proactive-find-web-early-2026-12-30.png) · [窄屏深色模式](proactive-find-web-narrow-2026-12-30.png) · [可操作的网页](../proactive/phone.html) · [代码模块](../PROACTIVE_CODE_ARCHITECTURE.md)

## 为什么做这些改动

[四款产品的 12 张公开原图](../PROACTIVE_PRODUCT_REFERENCES.md)沿用原有 11 个锚点，新增 [Grok Bot 的 Marketplace 画面](../proactive/product-gallery.html#12)。2026-09-11 的 [Grok Bot 101](https://grok.com/guides/bot/grok-bot-101) 展示左侧 Search、当前 Bot、咖啡机截图、回复选项和输入框。画面没有展示搜索结果。2026-12-22 更新的[桌面快捷键说明](https://docs.grok.com/grok-bot/chat-and-collaboration#keyboard-shortcuts)明确区分 ⌘F 和跨会话搜索。[手机说明](https://docs.grok.com/grok-bot/mobile#search-and-review-prior-work)包含更广的搜索入口。[版本记录](https://grok.com/product/bot/changelog)提到桌面 1.13.1+ 切换或刷新后保留旧消息，iPhone 1.31.0+ 打开时显示近期对话。

本项目取当前 Bot 内的查找和连续阅读。没有增加跨 Bot 结果、收件箱或工作流侧栏。分页宽度、队列和 SQLite 实现均为本项目选择。未登录竞品测试。下面的客户端截图都来自隔离样本，和原厂的产品证据分开。

## 验收项目与结果

### 1. 一句话没有记成笔记，也要能查到

验收条件为在第 1、第 5,001 和最后一条消息里找出同一关键词，默认停在最新一条。每条消息只计一次，另一 Bot 的同词、未发送的输入和展开的引用不计。关闭后保留读点，切换 Bot 时清空查询。

- 手机网页在 [旧版](proactive-find-web-before-2026-12-30.png)没有对话内查找。新版 402 × 874 的 WebKit 样本里查 `budget` 得到三条。跨页卸载再挂载，标记仍指向正确原文。验证触控、⌘F、Ctrl+F、Enter、Shift+Enter、Esc、模拟输入法组合事件和包含表情、中文及标点的字面匹配。320 × 568 深色下操作目标至少 44 CSS 像素，无横向溢出。
- Mac 真窗口用 ⌘F 打开查找。260 条消息中的 `Review item 12` 有 22 条命中，用户消息与包含该短语的本地演示回复分别计数。检查[最新回复](proactive-find-mac-recent-2026-12-30.png)、[较早原话](proactive-find-mac-early-2026-12-30.png)和[收起后续读](proactive-find-mac-closed-2026-12-30.png)。旧查询、换 Bot、在查找完成前手动翻页都不得让过期结果接管当前页面。
- 系统 SQLite 只读连接只返回序号。核对一万条消息、相同时间戳、带特殊符号的查询、改名后的欢迎语、未提交写入隔离和数据库文件被移走后的行为。独立读连接不会重建被移走的文件。英文只折叠 ASCII 大小写。

### 2. 长消息要看得见命中那一行

验收条件为 710 × 510 Mac 窗口中，120 行会议议程的首行、中段和末行都能读到匹配词，关闭查找不把长消息拉回第一行。

[只居中气泡时](proactive-find-mac-last-before-2026-12-30.png)显示命中却看不到第 120 行。修复后先按范围定位，再用同宽、同字体的前缀测出命中所在行。复核[第 1 行](proactive-find-mac-first-2026-12-30.png)、[第 84 行](proactive-find-mac-middle-2026-12-30.png)、[第 120 行](proactive-find-mac-last-2026-12-30.png)及[收起之后](proactive-find-mac-close-long-2026-12-30.png)。双下箭头移到标题栏，避免遮挡正文。

### 3. 连续翻页不会把整段历史留在消息数组里

验收条件为每个方向都遍历完整的 10,000 个 ID，不能重复或漏行。翻页最多保留 180 行，跳回末尾或发送成功只保留最新 60 行。引用的来源或原回答被移出窗口后仍能往返。

用临时 SQLite 存档写入 10,000 条同时间戳的消息，每条 2,000 个 ASCII 字符。旧版与新版分进程、分方向运行，各取 166 页，逐条核对序号和 20,000,000 字节正文。下表是相对首屏的进程常驻内存增量，含运行时缓存，不代表整机或 iOS 内存。

| 方向 | 0.4.10 峰值行数 | 0.4.11 峰值行数 | 0.4.10 末页增量 | 0.4.11 末页增量 | 新版单页耗时中位数 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 从新到旧 | 10,000 | 180 | 32.22 MiB | 8.72 MiB | 1.34 ms |
| 从旧到新 | 10,000 | 180 | 32.31 MiB | 8.91 MiB | 1.40 ms |

[向前翻页](proactive-find-mac-earlier-2026-12-30.png)时原边界序号 506，首个可见行 499。[向后翻页](proactive-find-mac-later-2026-12-30.png)时原边界 625，首个可见行 625。跳回末尾的误差不超过 2 pt。存档重开第 11 条时载入 41 条，一万条样本初始化 5 次中位数为 0.285 ms，仅计存储初始化。

### 4. 两页分别写消息和修改 Bot

验收条件为两页使用各自草稿同时发送后，第三页重开能读到两条消息和各自的回复。两页使用同一草稿版本只应生成一个回合。等待中的旧请求不能改发新文字，不能串到其他 Bot。

| 独立 WebKit 样本 | 触发交错的方法 | 保护前 | 保护后 |
| --- | --- | --- | --- |
| 安全上下文，两个同源标签页 | 在序列化主历史时暂停 120 ms，再让两页继续 | 0.4.10 有 3/3 次只剩一条 | Web Locks 有 3/3 次保留两条 |
| 普通 HTTP，两个同源标签页 | 模拟手机预览环境，在写入主历史前暂停 120 ms | 仅有最终比对时 3/3 次只剩一条 | IndexedDB 协调后 3/3 次保留两条 |

这些是人为拉长竞争窗口的复现次数，不能推算生产丢失率。使用 Playwright 拦截浏览器请求，在本地提供静态文件，未向互联网发送消息。示例为 “Ask Maya for the timeline.” 和 “Confirm the launch budget.”。比较[原先重开](proactive-find-web-race-before-2026-12-30.png)和[保护后重开](proactive-find-web-race-2026-12-30.png)。

- 验证共享草稿只消费一次、等待时重复点击、改写及离开对话。另开标签页改其他 Bot 后，来源和返回按钮仍指向原始消息对象，查找高亮、焦点和草稿保留。验证真正点击返回并重新打开引文。
- 同时创建两个 Bot 后分别发送，验证结果各归其主。同名创建只成功一个。同一 Bot 被改名后，另一页保留输入并提示[名称冲突](proactive-find-web-rename-2026-12-30.png)。再次保存才覆盖。原来包含 `bot-1`、`bot-2`、`bot-3` 的合法 v1 样本会生成重复 ID，重开报错。新版跳过已有 ID，创建 `bot-4` 并正常重开。
- [拒写场景](proactive-find-web-refusal-2026-12-30.png)保留查找结果和原始输入，恢复写入后重试只追加一对消息。WKWebView 中显式占住一个 IndexedDB 写事务，另一条连接等待，最后检查协调库的记录数为 0。[事务调度规范](https://www.w3.org/TR/IndexedDB-3/#transaction-scheduling)解释了同范围事务的先后顺序。实际数据仍在 localStorage，草稿冲突副本可在 sessionStorage 中，关闭标签页会丢失该副本。
- 仅协作的同源网页受保护。不同协议、端口、浏览器或设备不会共享对话。没有 [Web Locks](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API) 且 IndexedDB 也不可用时，最终版本核对只能拒绝已检测到的陈旧写入，无法保证完全同时提交安全。参见 [HTML Web Storage](https://html.spec.whatwg.org/multipage/webstorage.html#introduction)。浏览器完全禁止存储时，仅本页临时可用。

### 5. 刷新时按绝对消息位置恢复

验收条件为查找 `budget`，在第 5,001 条附近离开查找，刷新后首个可见气泡和偏移保持不变，误差小于 2 CSS 像素。

一次复测中，第 4,996 条变成第 4,906 条，恰好差半个窗口。WebKit 加载跟踪显示，样式未生效时流容器的显示高度和内容高度都是 6,122 像素，写入非零滚动值会被截为 0。样式生效后实际视口只有 720 像素。现在等样式可用再启动，并在页面首次显示时根据当前 Bot 的绝对下标再次定位。

| 复现路径 | 修复前偏移 | 修复后偏移 |
| --- | ---: | ---: |
| WebKit 路由延迟返回 phone.css 105 ms | 10/10 | 0/10 |
| 在 pageshow 注入滚动归零 | 10/10 | 0/10 |
| 普通重开不同下标和负偏移 | 0/36 | 0/36 |
| 查找、双向翻页、关闭和刷新 | 首次回归偶发，随后 10 次未复现 | 0/10 |

三 Bot 额外样本中，仅当前 Bot 有一万条消息。查找、输入及切换均未写入主记录。发送、改名、创建仍各写一次完整 JSON，所测 UTF-8 大小分别为 819,964、819,964、820,027 字节。该数字是编码后的数据量，不代表浏览器实际占用空间。独立输入样本重开首帧检查 5 次中位数为 44 ms，输入 100 个字符的同步处理共约 1 ms，未重写或序列化历史。网页启动仍解析完整历史。

## 验证与交付

环境为本机 macOS 27.0、Apple Swift 6.4.2、Node 22.24.0。重型验证串行执行，进程优先级为 `nice -n 10`，监控任务进程树 5 GiB RSS 预算和系统可用比例 25% 下限。Swift 编译使用两个并行任务。Go 子进程环境为 `GOMAXPROCS=2`、`GOMEMLIMIT=2GiB`、`GOFLAGS=-p=1`。仅操作隔离测试档和临时浏览器上下文。

- `apple/scripts/test-domain.sh` 通过 60 项。`apple/scripts/test-long-chat.sh` 通过 Swift 和非持久 WKWebView 的一千及一万条样本、双向分页、旧引用与草稿、发送失败重试、后台查找和 502 / 4,997 条笔记的检查。
- `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` 通过 67 项。额外的临时 WebKit 脚本覆盖 320 × 568、375 × 667 和 402 × 874、暗色、跨页引用、改名、交接、输入上限、草稿冲突、配额、并发、延迟加载及重开。脚本未引入项目依赖。图册验证包含 12 张图、全部原图和出处、旧链接、前后导航、方向键及产品切换。
- `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-bots.mjs <临时目录>/Proactive.app` 通过。用真实 AppKit 文本编辑器向查找栏输入，关闭后检查草稿未改写、未全选。调试进程打开 WebKit 时打印一条临时路径沙盒扩展警告，七个资源、回环预览和 POST 拒绝检查均通过。
- `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict` 和 `plutil -lint` 通过。已安装到 `~/Applications/Proactive.app`。发布包首次检查发现打开查找后焦点有时留在消息框。修复后重建、安装并验证 ⌘F 直接聚焦 Find in chat，Escape 回到消息框。仅检查控件，没有在用户的应用中输入或发送任何内容。实际存档 `bots-v1.sqlite` 和旧文件 `workspace-v1.json`、`office-v1.json` 升级前后 SHA-256 一致。
- `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` 语法检查通过，使用 macOS SDK 的警告保留。当前开发目录为 Command Line Tools，`xcrun --sdk iphoneos --show-sdk-path` 找不到 iOS SDK。未做原生 iOS 类型检查、构建、签名或 iPhone 16 Pro 真机验证。
- 首次 `.venv/bin/python -m pytest -q` 为 2,563 通过、28 跳过，`test_the_budget_is_shared_across_expensive_routes` 返回 200，预期 429。该测试依赖真实的分钟窗口，本次没有足够证据确认是否恰好跨分钟。未修改 Python 代码。`.venv/bin/python -m pytest -q python/tests/test_rate_limit.py` 原样复测 6 项通过。原样全量复跑通过 2,564 项，跳过 28 项，104 条警告，耗时 116.74 秒。
- 在 `research-site` 运行 `npm run content` 和 `npm test`，索引 29 篇报告，5 项测试通过。运行 `git diff --check` 和 `git diff --cached --check`。
- 未更改 Go、Python 包、扫描器或守卫，因此没有运行 Go 全库测试、vet 以及 Python 的 invariants、scans 和 guards 专项检查。未向外推送或发布。

## 架构证据

[README 架构图](../../README.md#architecture)中的客户端和独立 Router 仍是两个边界。查找和分页位于现有客户端与本地存储以内。网页协调库为空，不持有聊天。未增删分层图的模块。使用内置图像工具基于[分层底图](../mini-loop-layered-architecture.png)编辑了[本次标注](proactive-find-map-2026-12-30.png)，底栏标出查找、窗口上限和写入保护。[原样提示词](proactive-find-map-2026-12-30.prompt.txt)一并保存。该图用于解释架构，竞品画面和客户端验收截图均来自实际界面。

`ast-outline README.md` 检查了架构段落。使用 Archify 对 [JSON 规格](../mini-loop-system.architecture.json) 运行 `validate architecture` 和 `deliver architecture`，均为 `--quality showcase --json`。查看生成的[交互图](../mini-loop-system.architecture.html)的明暗主题和 Proactive 卡片，检查节点查找、聚焦和 SVG 导出。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 2dbb332d165521a0578e1e56c71454896d1a38ccc6d5d8f673c879b6f329c6da
artifact_sha256: 5ba4d8e0dc5a5abaac1e5488879bd455743817728d05c05ca41d841be97cefb2
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

## 已知边界

当前是本机原型。客户端使用本地规则回复，独立 Router、专门执行器、真实连接器、推送和跨设备同步尚未接入。网页在存储被禁用或容量不足时，内存里的草稿可能随刷新丢失。当前最重要的未验证项是原生 iPhone 上的软件键盘、动态字体和超长消息定位。浏览器侧需关注多份大对话共用配额时，创建、改名和发送仍会整份重写的开销。没有后续定时执行。
