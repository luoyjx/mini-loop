# Proactive 0.7.0 · 在原 Bot 选择模型、接收提醒与委派结果

## 结论先行

Proactive 0.7.0 允许同一 Bot 选择六家模型之一，随时切回本地回复。0.8.0 的基础判断已随本版交付，明确的办公指令可以在关闭模型时执行，模型提出的行动仍需用户确认。

办公场景里有三种不同的交代。“提醒我”要求到点回话。“有变化再告诉我”允许检查后保持安静。“我在等法务”只暴露了一个可能需要帮助的场景。Proactive 0.5.0 把三者分别落实为一次性提醒、按变化交付的项目简报和需要用户点选的跟进建议。它们都留在原 Bot 的连续对话中。重开后可以补查，旧消息仍能核对当时引用的原文。

本次对照七款产品。前四款沿用[十二张产品画面和出处](PROACTIVE_PRODUCT_REFERENCES.md)，增加官方技术和帮助文档、独立体验记录。另三款用于交叉核对美国办公产品里的交互习惯。动态网页取证日为 2026-12-30。下述产品行为来自公开资料，未登录竞品账号或实测其服务。本文将产品证据和本项目的工程选择分开记录。

## 0.7.0 的模型选择与 0.8.0 的基础判断

**选择保留在 Bot 上。** Mac 本机可配置 OpenAI、Anthropic、Google Gemini、DeepSeek、阿里云 Qwen 和 Z.ai GLM。用户在同一条历史里选择本地回复或其中一家。Mac 与手机连接页都能查看生成中的正文、停止请求、检查用量与费用。默认不发起云端调用。

**把执行权留给 Router。** 明确的提醒、记录、文件跟踪和项目简报继续由本地规则或专门进程处理。模型可以回答普通问题，也可根据新消息中的原话提出跟进或简报建议。提议只有在用户接受后才进入执行流程。模糊请求没有新增一套审批界面。

**控制长期成本。** 按 UTC 日预留共享预算。旧对话按 Bot、模型和密钥生效范围筛选，最多附带四轮。服务重启、超时或结果未落盘时不自动重发可能收费的请求。详见[模型与价格出处](../proactive-router/providers/README.md)及[接入验证与限制](audits/proactive-models-2026-12-30.md)。

## 0.6.0 已落地的三项能力

- **只有一处负责到期交付。** 用户连接独立工作区后，在一台设备改期、取消或稍后提醒，其他设备读取更新后的同一条记录。Router 有自己的时区和 SQLite 存档。设备全部关闭后仍能运行。主机休眠或服务离线会延迟，重启后补查。
- **先观察，再问是否帮忙。** 在 Mac 上授予单份 Markdown 或纯文本文件的只读访问，在目标 Bot 发送 `Watch Legal`。连续读取相同内容只处理一次，常规编辑不打扰。风险、期限或行动项发生变化时，问题附上文件行号，用户可选 **Prepare brief** 或 **Dismiss**。同一授权可供该工作区内其他 Bot 按需使用。
- **委派后继续聊天。** 发送 `Prepare a brief on Atlas.`。只读简报进程从原 Bot 的笔记和已跟踪的同名来源提取信息。资料不全时提示补充，结果过期时提示重试。最终回复附原文引用和 **Receipt**，可查看来源版本、任务标识与输入输出摘要。

这三项在新的共享工作区中生效。切换连接不复制已有本机历史、草稿或定时消息。单用户令牌、完整快照传输、约三秒一次的文件检查和规则式简报是当前边界。没有接入第三方账号、对外发送或系统推送。见[使用说明](../proactive-router/README.md)和[联调证据](audits/proactive-router-2026-12-30.md)。

## 从工作场景拆解能力

| 产品 | 官方材料中的行为 | 他人使用记录与可验证边界 | 我们采纳的部分 |
| --- | --- | --- | --- |
| Meta Muse | [提醒说明](https://www.meta.com/help/superintelligence/1484325780075655/)支持按当地时间安排、查询、修改或取消，过期时间重新确认。[设计文章](https://muse.ai/blog/how-we-designed-muse)（9 月 8 日）强调仅在发生重要变化或需用户输入时打扰。 | [Inc. 的预售追踪对比](https://www.inc.com/jason-aten/i-tried-claude-duet-its-best-feature-is-knowing-when-to-stop/91429200)（10 月 30 日）记录了一次重复七次告知“尚未开售”的经历。一个案例不能代表全体用户。 | 区分定时交付与有变化才发。活跃状态就近放在原气泡下，支持改期、取消和回查。 |
| ChatGPT dots | [任务和记忆](https://learn.chatgpt.com/docs/dots/tasks-and-memory)区分背景研究、日程、事件观察和多项委派。[控制说明](https://learn.chatgpt.com/docs/dots/controls)将停止主任务、委派和定时工作分开处理。 | [My2Cents 图文](https://www.my2cents.ai/deep-dive/openai-dots/)（12 月 19 日）描述一次晚约三分钟的回话，以及用户要求删除却只暂停的经历。此处没有服务时限保证。 | 建议、已排期、已送达、已取消分别记录。到期用实际处理时刻写消息。改期后旧操作失效，取消保留原文。 |
| Claude Duet | [产品页](https://claude.com/product/claude-duet)和[入门说明](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet)展示晨报、跟进承诺、准备草稿及把需决策的结果带回主聊天。 | [Zapier 的预览体验](https://zapier.com/blog/claude-duet/)（11 月 4 日）在连接多种数据源后观察到结合前一天操作的主动说明。它依赖已授权的上下文。 | 用当前 Bot 的明确笔记生成简报。在交付时重新取数，带上原始更正消息，允许核对后返回。 |
| xAI Grok Bot | [主动建议](https://docs.grok.com/grok-bot/initiative)（12 月 3 日）允许接受、忽略提议。[例程说明](https://docs.grok.com/grok-bot/skills-routines-and-automations)（12 月 1 日）指定每个例程由一个 Bot 负责，公开了时间与执行记录的区别。 | [一周使用记录](https://sudheerpaturi.com/ai/one-week-with-grok-bot-what-actually-worked-and-what-didnt/)（9 月 29 日）展示通过外部应用整理报告。短期体验不能证明长期成功率。 | 等待事项只触发一次询问。点选时间后才创建约定。结果回到原 Bot，用户可继续编辑另一个 Bot 的草稿。 |

更多逐条证据、冲突样例、版本和限制分别见 [Muse 与 Duet](audits/proactive-muse-duet-evidence-2026-12-30.md) 及 [dots 与 Grok Bot](audits/proactive-dot-grok-evidence-2026-12-30.md)。[真实画面索引](proactive/product-gallery.html)与本项目[实测截图](audits/proactive-followup-2026-12-30.md)分开保存。

## 用三款办公产品校准取舍

- **Slackbot 把触发条件说清楚。** [Slack 10 月 28 日公告](https://slack.com/blog/news/slackbot-proactive-ai-updates)把用户设定的消息、表情回应、列表项更新、频道创建列为事件入口，举了有人标记客户问题才生成建议的例子。这里借用可解释的触发条件。当前只识别用户主动提交的单句英文，不把粘贴的多行会议纪要、引用、历史导入或 Bot 自己的回复当作命令。Slack 事件接入还需要用户选定工作区和读取范围。
- **Copilot Cowork 先让人知道会发生什么。** [微软预览说明](https://support.microsoft.com/en-us/microsoft-365-copilot/cowork-manage-tasks-schedule-prompts)描述了在对话中交代自然语言时间，启用前确认计划，再按需编辑或暂停。Proactive 把用户亲自发送的明确命令当作一次授权。系统根据等待语句给出的提议始终要等用户选时间。输入框的时钟只插入可编辑的草稿，避免点一次示例就开始计时。
- **Gemini 区分准备时刻和交付时刻。** [Google 的日程说明](https://support.google.com/gemini/answer/16316416?hl=en)提到内容可以在送达前一小时内准备，也允许从聊天修改未来安排。对于可以很快完成的本地笔记查询，我们选择到期再生成。测试在排期后改项目负责人，用新负责人和引用的更正消息验收。重型工作以后需要单独确定提前量、数据截止时间和可接受的过期程度。

## 0.5.0 本地模式的实现和验收

采用一条 Bot 历史、一处输入框。时钟菜单提供可改写的英文示例和本 Bot 待办定位。输入框已有内容时禁用示例。可以在原消息下改期或取消，无需进入新的任务页面。

| 可直接发送的英文 | 要验证的结果 |
| --- | --- |
| `Remind me in 10 seconds to review the launch brief.` | 当地日期与时间、交付位置清楚。到期只追加一条。可选 **Done** 或 **Snooze 15 min**。 |
| `Remind me tomorrow at 9:30 AM to call Legal.` | **Change time** 可改到一小时后或次日上午九点，**Cancel reminder** 取消未来投递。输入已过时间或不存在的当地时间不创建安排。 |
| `I’m waiting for Legal to approve the Atlas brief.` | 询问是否跟进。忽略或点 **Dismiss** 不启动定时器，不联系 Legal。否定句、问题、多句不猜。 |
| `What are my reminders?` | 仅列本 Bot 的待触发项。点时钟选中一项能回到对应控制消息，即使它早于当前页。 |
| `Remember that Maya owns Atlas.` 然后 `Brief me on Atlas` | 返回当前 Bot 最近三条以内的有效匹配。允许逐条展开原文。无匹配时明确说明缺少笔记。 |
| `Brief me on Atlas in 30 seconds` 然后 `Actually, Jordan Lee owns Atlas.` | 到期读到 Jordan 并引用更正原文。之后再次更正也不改变旧简报来源。 |
| `Brief me on Atlas in 30 seconds if anything changes` | 把创建时的可见简报与检查时的文本比较。同文只显示 **Checked · No changes**，不追加消息或改变排序。换负责人时应送达一次。 |

### 数据与执行边界

1. **何时执行。** 相对时间支持 1 秒到 365 天的整数秒、分、小时或天，每天按 24 小时计算。今天或明天的绝对时间按设备当地时钟解析，保存为确定时刻。前台按最近截止时间唤醒，离开后可在恢复或重开时补查。关闭应用期间没有系统推送、后台执行或准点保证。
2. **如何判定变化。** 每次只检查一次。对比范围是项目简报的实际文本，包括顺序、前三条和是否省略更多。文本变化不等同于判断业务重要性。相同可见结果下的其他变化不会触发。改期保留最初比较文本，结束或取消后清除。用户明确选择稍后提醒时重新生成并交付。
3. **交付给谁。** 只按稳定 Bot ID 路由。Apple 在同一 SQLite 事务内追加消息、绑定引用、变更状态和更新时间。网页沿用同源写入协调，取最新快照并一次提交。旧页面或既无 Web Locks 又无 IndexedDB 的浏览器仍有同时写入风险。跨设备无同步。
4. **谁能执行。** 当前的本地规则仅处理明确时间和本 Bot 的记忆。独立 [Router Agent 实验](../proactive-router/README.md)未与客户端连接。没有接入外部账号、模型或真实委派。独立 Router 的共享模式在 0.6.0 单独实现。两种模式都不能据此推断竞品的内部架构。详见[代码落点](PROACTIVE_CODE_ARCHITECTURE.md)与[本轮实测](audits/proactive-followup-2026-12-30.md)。

## 0.6.0 阶段验收清单

| 顺序 | 交付边界 | 验收失败例 |
| --- | --- | --- |
| 1 · 单一调度方 | 把约定交给独立 Router 存储时，带上 Bot、原消息、约定版本、时间、来源与交付条件。服务端接管后设备只展示。 | 两个设备同时恢复时各发一次。改期后旧回执仍能发布。 |
| 2 · 只读事件 | 先接一种用户明确选择的 connector 或 MCP 资源。固定来源标识、权限范围、去重游标和可信更新时间。事件触发检查，交付条件单独判断。 | 重放七次同一事件发七条消息。撤权或读失败被误报为没有变化。 |
| 3 · 异步委派 | 重任务由专用 harness 接受，Router 保留任务标识与原 Bot，立即让用户继续聊天。完成携凭据返回，有阻塞时只问缺失的决定。 | 只收到接单回执就报完成。迟到进度覆盖完成。其他 Bot 收到结果。读取权限被扩大到对外发送。 |

验收优先级按信息泄露、重复打扰和误导用户的风险排列。外部读取、向第三方发送和持久化跨端记忆均需分别界定权限。
