# Proactive 0.5.0 · 到期交付与静默检查实测

## 结论先行

基于 `e7dd89e` 的 0.4.11 仅在用户发消息时回复。0.5.0（build 16）可以在原 Bot 回话、按需保持安静，并在应用恢复时补查。Mac 和手机网页均验证了当前对话之外的提醒、已更正的负责人、旧操作失效及用户仍在编辑的草稿。iOS 共用 SwiftUI 源码，仅做语法解析。

设计和验收条件见[七款产品对照](../PROACTIVE_CAPABILITIES.md)。以下是本项目自己的隔离样本，来源于 Debug Mac 版及 Playwright WebKit。手机网页截图不能用于证明原生 iPhone 交互。

## 用户能看到什么

| 操作 | 观察结果 |
| --- | --- |
| 从时钟菜单选择示例，发送 `I’m waiting for Legal to approve the Atlas brief.` | 示例只写入空草稿。发送后出现三个选项，无截止时间。选择明早九点后可改到一小时后。旧按钮失效，点取消并重开后仍为已取消。 |
| 先记下 Maya 负责 Atlas 和 5 月 8 日评审，再发 `Brief me on Atlas in 2 seconds`，马上改为 Jordan Lee | 实际计时后显示 Jordan Lee 和评审日期，展开可见两个来源。手机网页另用单条负责人笔记测试原话往返和后续再次更正，旧简报引用保持不变。 |
| 为 Atlas 和 Apollo 同时安排有变化才发的检查，仅修改 Atlas 负责人 | 只追加 Atlas 简报。Apollo 原回执显示 **Checked · No changes**。无变化的检查不会把 Bot 提到列表前面。 |
| 在另一个 Bot 写草稿或停在历史搜索结果时到期 | 保留当前 Bot、草稿、查找词和命中原文。新消息留在原 Bot。可通过对话里的向下箭头跳到最新，另一个 Bot 的列表行可提示有新提醒。 |
| 让浏览器写入返回配额错误，或故意让 SQLite 事务的一步失败 | 模拟浏览器配额错误时没有提前渲染到期消息。恢复存储并重开后仅投递一次。SQLite 失败注入验证命令、控制点、消息和引用一起回滚，恢复后可重试。 |

### Mac 原生

![710 × 510，等待事项仅提出跟进建议](proactive-followup-offer-mac-2026-12-30.png)

![1080 × 740，到期简报采用最新负责人，原始来源展开，输入框仍有草稿](proactive-followup-sources-mac-2026-12-30.png)

### 手机网页

| 402 × 874，尚未确认 | 402 × 874，简报引用原文 |
| --- | --- |
| ![跟进建议](proactive-followup-offer-web-2026-12-30.png) | ![简报来源](proactive-followup-source-web-2026-12-30.png) |

| 320 × 568，静默完成 | 320 × 568，负责人变化 |
| --- | --- |
| ![无新消息](proactive-followup-quiet-web-2026-12-30.png) | ![新消息和原草稿](proactive-followup-change-web-2026-12-30.png) |

## 复现与可靠性

- 使用[领域测试](../../apple/Packages/ProactiveKit/Tests/ProactiveDomainTests/BotFollowUpTests.swift)注入时钟，覆盖 1 秒和 365 天边界、当地中午与午夜、多次唤醒、重开、两个存储实例、多个 Bot 交错到期、改期及混合静默结果。未提交的时间表达、旧消息回放、否定和多句等待描述不产生计划。
- [Mac 窗口检查](../../apple/Apps/Shared/InterfaceCheck.swift)在临时目录启动，通过真实视图状态与窗口截图核对排期、确认、撤销、延后和搜索。定时用 1 秒或 2 秒。测试驱动直接调用 Store 操作，未逐个模拟鼠标点击。安装版只打开了时钟菜单核对五个示例，未在真实会话发送任何内容。
- [非持久 WebKit 检查](../../apple/scripts/test-long-chat.swift)在第二个空 Bot 排期两个一秒后检查的简报，期间更正负责人并保留草稿，重开后核验完成状态与来源。[网页规则测试](../proactive/phone.test.js)覆盖本地时刻、毫秒截止、改期与取消、变更比较、过期快照和损坏数据。
- 额外在隔离的同源双标签页观察主历史的成功写入。两个页面同时打开，提交一个两秒后到期的提醒，两个页面合计只写入一次送达。选择延后 15 分钟后，在两个页面同时模拟时钟超过下一次截止，再各自重开，合计新增一次写入。完成并刷新后仍只有两次投递。另一次在原截止前改到一小时后，越过原截止时间没有投递。选择另一个 Bot 后关闭选中页，后台页触发原 Bot 提醒，重开仍指向最后主动选择的 Bot 和它的草稿。
- 额外 WebKit 回归覆盖 320、375 和 402 像素宽度、浅色和深色、跨页来源、重命名、全文查找、输入法、草稿并发、配额失败、重载和隔离。10,000 条消息的刷新样本测量五次，页面加载后首个动画帧的导航计时中位数 42 ms，挂载 180 条。连续输入无主历史写入。原生同规模打开 `BotStore` 中位数约 0.24 ms。两项口径不同，均为本机合成样本，不代表应用冷启动或真机指标。

## 验证与交付

资源检查串行执行，使用 `nice -n 10`、进程树 5 GiB 预算、主机可用内存 25% 下限、`GOMAXPROCS=2`、`GOFLAGS=-p=1`、`GOMEMLIMIT=2GiB`，保留已有编译选项。未增添依赖。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 71 项通过，含 11 项跟进测试 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 76 项通过 |
| `apple/scripts/test-long-chat.sh` | Swift 和 WKWebView 通过，覆盖 1,000 与 10,000 条记录及 502 与 4,997 条笔记 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <临时应用>` | 通过，窗口输出 17 组 PASS |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | Release、签名检查、Info.plist 和 Xcode 工程文件通过。安装前后核对应用二进制与四项网页资源。 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 共享语法通过，提示使用 macOS sysroot。本机只有 Command Line Tools，缺 iPhoneOS SDK。未做 iOS 类型检查、模拟器构建、签名或真机运行。 |
| `.venv/bin/python -m pytest -q` | 2,564 通过，28 跳过，104 条警告。未改 Go、Python 包、扫描器或守卫，未运行 Go 和 Python 专项门禁。 |

在 `research-site` 运行 `npm run content` 和 `npm test`，索引 30 篇报告，内容一致性、站点构建和 5 项测试通过。执行 `git diff --check` 和 `git diff --cached --check` 核对改动。未对外部署或推送。

本地已更新 `$HOME/Applications/Proactive.app` 并重新打开。0.4.11 包暂留于 `/tmp/proactive-inchat/proactive-0.4.11.bundle`。两个旧 JSON 和当前 SQLite 主文件在更新前和新版打开后校验值一致。

## 架构证据

[README 的架构图](../../README.md#architecture)仍把客户端与独立 Router 分开。更新现有客户端、存储和网页节点，内部增加到期状态与简报来源，未增删底图中的组件。使用内置 imagegen 从[底图](../mini-loop-layered-architecture.png)局部编辑出[架构标注](proactive-followup-map-2026-12-30.png)，[原始提示词](proactive-followup-map-2026-12-30.prompt.txt)随附。金色区域解释本地投递边界。该图仅作架构说明。

通过 `ast-outline README.md` 复核架构段落。以 Archify 对 [JSON](../mini-loop-system.architecture.json) 执行 `validate architecture` 与 `deliver architecture`，均使用 `--quality showcase --json`，重新生成[交互图](../mini-loop-system.architecture.html)。检查浅深色、搜索、聚焦、说明卡与 SVG 导出。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 297842275368f725ac1aee43856b8d84eed0ca5498d5f0a33256a88fc1b4189d
artifact_sha256: 7e8469a2b4948845f1fe62c5b6ff3ab0e113b9e010b4abe0d213b0657a3bada6
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

## 使用边界

支持固定英文句式和一次性本地检查。没有周期调度、系统推送、跨设备同步、外部连接器读取或真实委派。不支持写入协调的浏览器仍有并发覆盖风险。主记录写满会阻止新投递，丢失浏览器数据也会失去该浏览器的提醒。后续优先验证 iPhone 原生交互和单一调度方的跨设备去重。
