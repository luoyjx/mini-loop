# Proactive 0.9.0 · 从早上交代工作到另一台设备接着看

## 结论先行

在 0.7.0 已接入六家模型和 0.8.0 初版意图判断的基础上，本版把例程、会议准备、变更提醒、记忆管理和恢复放回原 Bot。继续使用独立 Node Router。没有新建收件箱、任务面板、审批中心或另一套宿主。2026-12-31 验证的是本机 Mac 正式安装包、隔离的原生 Mac 测试应用、手机尺寸 WebKit、真实 HTTP 回环和临时 SQLite。下面的界面均为实际运行结果，示例使用虚构项目和合成模型响应。

## 交给 Bot 后会发生什么

| 场景 | 验收结果 |
| --- | --- |
| `Send me a morning brief every weekday at 8 AM ET.` | 显示下次时间，可暂停、恢复、取消或按编号改期。跨夏令时保持当地时刻。过夜补发按原定日期去重，仍保留下一个工作日自己的排期。相同主题重叠时只投递一次。 |
| `Prepare me for the Atlas meeting tomorrow at 2 PM PT.` | 会前一小时准备。改期使旧操作失效。会议已开始便不打扰。定时简报只用当前笔记和仍有授权且近期核实过的观察。 |
| `Quiet hours from 6 PM to 8 AM ET.` | 等安静时段结束再核实最新变化。撤回的信号不补发。同一观察来源在五分钟内的变化合并。单次明确提醒继续准点。例程简报每 Bot 每十五分钟最多三条，延后的简报投递前重新取数。 |
| `What do you remember?` | 查看笔记、编号和原文，更正后同项目旧值不再参与提取。确认忘记后，早期版本不会复活。原聊天和已发出的引用保留。另一个 Bot 不受影响。 |
| `Use Atlas notes once: Draft a short update for Maya.` | 展示问题、具体服务商、最多三条匹配笔记。合计不超过 8,000 字节。十分钟内选择 **Send once** 才能发起。取消、过期、换密钥、换模型或更改相关笔记会阻止旧授权。中途遗忘时停止处理。后续聊天排除这次内容。 |
| 观察一个只读来源 | 使用 MCP 2025-11-25 的 [初始化](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)、[HTTP 传输](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)与[读取资源](https://modelcontextprotocol.io/specification/2025-11-25/server/resources)。回环服务验证 JSON 和 SSE、匹配 URI、重定向拒绝、初始化期间撤权、发现重要变化及用户确认后的独立简报回执。没有连接第三方账号。 |
| `Alert me when Atlas is below $1,800.` | 只检查已观察的本机文件里明确的单一美元价格行。13 次报价测试中前 12 次静默，第 13 次低于门槛才提醒。相等、重复、币种不明、冲突和过期读取均不会误发。重设限额后重新核对。 |
| 新手机与丢失的设备 | 通过本机 CLI 签发有期限的只读或聊天权限。只读可看所有 Bot，不可写命令。单独撤销后请求与流读取返回 401，其他设备仍可用。Mac 返回原本机存档，手机网页回到连接表单。 |

## 运行画面

| 交互 | Mac | 手机 WebKit |
| --- | --- | --- |
| 计划与免打扰 | [工作日晨报](proactive-complete-routine-mac-2026-12-31.png) · [报价提醒](proactive-complete-price-mac-2026-12-31.png) | [暂停后恢复](proactive-complete-routine-web-2026-12-31.png) · [窄屏静默时段](proactive-complete-quiet-web-2026-12-31.png) |
| 核对记忆 | [查看原文](proactive-complete-memory-mac-2026-12-31.png) · [确认遗忘](proactive-complete-forget-mac-2026-12-31.png) | [更正后只列最新版本](proactive-complete-notes-web-2026-12-31.png) |
| 限定分享 | [预览一条笔记](proactive-complete-share-notes-mac-2026-12-31.png) | [预览两条笔记并选择是否发送](proactive-complete-preview-web-2026-12-31.png) |
| 设备与恢复 | [丢失回执](proactive-complete-disconnected-mac-2026-12-31.png) · [只读权限](proactive-complete-read-only-mac-2026-12-31.png) | [只读手机](proactive-complete-read-web-2026-12-31.png) |

## 传输测量

[回环测试](../../proactive-router/delivery.test.mjs)生成 10,000 条普通消息。读取初始工作区后发送 `What are you watching?`，再拉全量。两种 Node 版本均测得同一终态的全量 JSON 为 875,210 字节，增量为 1,379 字节，减少约 99.84%。复原后两者逐字段一致。数字不含 HTTP 头和 TLS，不代表打开冷启动、数据库写入或带有大量控制项的历史。冷启动和游标过期仍要全量读取，SQLite 仍整份提交。

故意损坏增量时只补 GET，没有重复创建 Bot。丢弃已成功写入的响应后，在原工作区按请求 ID 核实投递并保留后续输入。服务商变更不能把未确认的草稿静默重试到另一家。测试同时覆盖授权失效、用户切到另一个 Bot 和旧按钮重放。

## 本轮检查

使用 64 GiB Mac，顺序执行重型检查。验证进程用 `nice -n 10`，限制进程树 RSS 为 5 GiB，系统可用内存最低要求 25%。调试构建观察到的最高值约 4,021 MiB。没有因内存压力停止。

- `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` 在 Node 22.24 与 22.12 分别通过 181 项。后者加 `--experimental-sqlite`。包括 12 项例程、12 项记忆、5 项价格、4 项 MCP、4 项设备与传输、5 项登录启动以及此前的服务商和恢复检查。
- `apple/scripts/test-domain.sh` 通过 93 项。`apple/scripts/test-long-chat.sh` 通过 22 项。`CONFIGURATION=Debug apple/scripts/build-mac.sh` 生成隔离应用。`node apple/scripts/test-bots.mjs <app>` 通过 17 项，`node apple/scripts/test-connected.mjs <app>` 通过 12 组。两次图形测试均提示沙盒扩展警告，完整执行到末尾并正常退出。
- 一次联调的模拟模型在本地问题完成前返回，导致“最后一个回答”检查超时。测试现在等客户端收到插入的本地答案后再交付第一条模拟回复，第二条等客户端停止。正式请求仍由真实供应商决定响应速度。
- 额外的临时 WebKit 脚本使用 402 × 874 和 320 × 568 窗口，验证双客户端切换、重载草稿、坏增量恢复、授权终止、模型流式交互、单次分享与用量。手动核对截图，关键区域无横向溢出。
- `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` 通过。正式安装包 0.9.0（19）和本地 Release 内容一致。重启原本机服务后，工作区标识、消息摘要与旧的三个存档校验一致。当前为 **Local only**，没有测试消息进入用户存档。
- `.venv/bin/python -m pytest -q` 通过 2,564 项，跳过 28 项，104 条警告。未修改 Go、Python 包、扫描器或守卫。`git diff --check` 无错误。

## 架构证据

[README 主图](../../README.md#architecture)把例程、记忆和增量读取保留在唯一 Router 内，文件和 MCP 共用只读观察流程。内置 imagegen 更新了[分层底图](../mini-loop-layered-architecture.png)和[精确提示词](../mini-loop-layered-architecture.prompt.txt)，再将底部 Proactive 区域改为暖色强调，见[本轮高亮图](proactive-complete-map-2026-12-31.png)与[精确提示词](proactive-complete-map-2026-12-31.prompt.txt)。底图仅作概览，权限与状态以实现及主图为准。

已用 `ast-outline README.md` 复核。Archify 根据[交互图规格](../mini-loop-system.architecture.json)重新生成[可浏览架构图](../mini-loop-system.architecture.html)。检查明暗模式、搜索、聚焦、说明和 SVG 导出。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 723c1b13551b6c3c6cdd5cc06f109c689fae622b41c4588929bd38b4f89f0650
artifact_sha256: 891639a2f76928568a45a6199df4e7eea13e991912d41d6e4777b3b5ab29c584
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

## 接入边界

- 原生 iPhone 缺 iPhoneOS SDK。`xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` 仅通过语法检查并提示使用 macOS sysroot。未签名或安装真机版本。
- 六家模型协议仍以合成响应验证，当前工作区没有已配置的 API 密钥。没有用真实办公账号、付费模型或公网 MCP 测试。密钥保存在 Mac 私有明文配置文件。已获授权的外部请求无法靠事后遗忘撤回。没有对外发信、转账、下单或日历写入。
- 设备权限是同一工作区的读写分级。工作区内所有 Bot 对同一令牌可见。手机通过网络访问需先有可信 HTTPS。没有云中继、系统推送或多租户接管。Mac 自动登录启动已用隔离系统调用和真实 plist 工具验证，本机未开启。休眠、断电和退出登录都会影响准点性。
- [早期 Go 路线](../PROACTIVE_AGENT_ROADMAP.md)保留为另一套实验。当前交付以独立 Router 和单 Bot 连续历史为边界。[使用方法](../../proactive-router/README.md#connected-office-work)包含设备、模型和只读资源的配置方式。
