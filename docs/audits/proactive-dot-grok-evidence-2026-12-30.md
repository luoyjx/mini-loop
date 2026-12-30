# ChatGPT dots 与 Grok Bot 的主动跟进证据

## 结论先行

长期办公对话里，用户要能分清 Bot 提议了什么、已经安排了什么、实际交付了什么。建议 Proactive 先让一个 Bot 在原对话里提出跟进、确认提醒、到期重读最新笔记并附上原文。提醒是否送达、是否仍要执行、是否允许外发，需要分别判断。

核对日期为 2026-12-30。下表记录厂商发布页与使用说明，未标日期的页面按查阅日记录。公开体验来自作者自述，无法代表每个账号的表现。本轮没有登录竞品账号。既有画面与场景见[产品证据索引](../PROACTIVE_PRODUCT_REFERENCES.md)。文档描述的后台行为不能从静态截图推导。

## ChatGPT dots

[OpenAI 发布页](https://openai.com/index/introducing-dots/)于 2026-09-29 发布，12 月 14 日更新了可用范围。下列操作以 ChatGPT Learn 的具体说明为准。

| 能力 | 官方资料及日期 | 可核实的行为和边界 |
| --- | --- | --- |
| 并行委派 | [Tasks and memory](https://learn.chatgpt.com/docs/dots/tasks-and-memory)，12 月 30 日查阅 | 交给多个后台 agent 的任务可以并行，用户仍可给 dot 发消息。云端线程可从多端打开，连接电脑上的本地 Codex 任务需要回到该电脑查看。 |
| 定时与回查 | [Recurring tasks](https://learn.chatgpt.com/docs/dots/tasks-and-memory#recurring-tasks)，12 月 30 日查阅 | 用户可约定检查对象、时区、截止日、值得通知的变化和交付地点，要求复述保存结果，再通过聊天列出、修改或取消。通知规则可单独调整。 |
| 事件触发 | [Event monitoring](https://learn.chatgpt.com/docs/dots/tasks-and-memory#event-monitoring)，12 月 30 日查阅 | 需服务支持该类事件，并明确约定要看的事件及通知条件。单独连接 Slack 不会创建监控任务。 |
| 主动研究 | [Proactive research](https://learn.chatgpt.com/docs/dots/tasks-and-memory#proactive-research)，12 月 30 日查阅 | 后台可以读取允许访问的材料、与过去决策对照、留下私有笔记。研究本身不发送消息、不改应用、不控制设备。后续动作另受权限约束。 |
| 记忆与受众 | [Tasks and memory](https://learn.chatgpt.com/docs/dots/tasks-and-memory)，12 月 30 日查阅 | 同一 dot 可在 ChatGPT 和 Slack 使用自己的笔记。两处对话仍分别展示。引用私下给出的期限准备更新，不代表有权向团队透露私聊。 |
| 看进展与停止 | [Control your dot](https://learn.chatgpt.com/docs/dots/controls)，12 月 30 日查阅 | Activity 可看带日期的进展，文件和具体结果回原任务查。暂停主任务可能留下仍在执行的委派和定时任务，须分别停止。已做的动作不会自动撤销。 |

**公开体验。** [My2Cents，2026-12-19，含截图](https://www.my2cents.ai/deep-dive/openai-dots/)记录一次 21:18 的检查约晚三分钟回到聊天。作者要求删除定时事项时，dot 暂停了重复检查，作者再去 Scheduled 删除记录。这次观察能解释为什么应展示实际状态，不能据此给投递延迟定上限。[TechRadar，2026-12-27](https://www.techradar.com/ai-platforms-assistants/chatgpt/ive-been-using-chatgpt-dots-for-weeks-here-are-9-useful-things-they-could-do-for-you-in-2027)描述在 Gmail 跟踪稿件期限和编辑要求，给出的示范指令明确要求定期检查。设置监控的条件仍以厂商说明为准。

## Grok Bot

| 能力 | 官方资料及更新日期 | 可核实的行为和边界 |
| --- | --- | --- |
| 有选择地跟进 | [When your Bot takes initiative](https://docs.grok.com/grok-bot/initiative)，2026-12-03 | 主 Bot 结合可读应用、聊天、记忆与例程判断是否值得开口。桌面建议可接受或忽略。没有有用变化时保持安静。 |
| 单 Bot 归属 | [Skills and routines](https://docs.grok.com/grok-bot/skills-routines-and-automations)，2026-12-01 | 每个例程由一个 Bot 执行。可以从聊天交代，修改时回到聊天说明改动。暂停或删除影响以后运行。 |
| 时间解释 | [Skills and routines](https://docs.grok.com/grok-bot/skills-routines-and-automations)，2026-12-01 | 可跟随电脑时区或指定办公室时区。08:05 创建每天 08:00 执行的例程，首次运行在次日。支持 Test 的例程会真的调用工具，结果回到聊天。 |
| 事件替代轮询 | [When your Bot takes initiative](https://docs.grok.com/grok-bot/initiative)，2026-12-03 | 主 Bot 可自行把自己已启用、只报告结果的例程切为事件触发，事后在聊天说明。用户改回后应尊重选择。该例外不适用于发邮件或修改其他应用的工作。 |
| 手机查结果 | [Skills and routines](https://docs.grok.com/grok-bot/skills-routines-and-automations)，2026-12-01 | 手机可在 Bot 资料中查看例程最近运行，区分运行中、成功和失败，并可查看失败原因。例程创建成功仅证明已保存。 |
| 减少重复打扰 | [Settings and notifications](https://docs.grok.com/grok-bot/settings-and-notifications)，2026-12-16 及[主动检查说明](https://docs.grok.com/grok-bot/initiative)，2026-12-03 | 使用 macOS 或 Windows 桌面端时，自己 Bot 的提醒优先到桌面。手机还受系统权限与 Bot 开关限制。关提醒后，主动检查仍可进行。 |

**公开体验。** [Sudheer Paturi，2026-09-29](https://sudheerpaturi.com/ai/one-week-with-grok-bot-what-actually-worked-and-what-didnt/)记录每周五检查搜索表现、写入 Notion、发送摘要的个人工作流，一周体验不能保证长期可靠性。[Marketer Matt，2026-12-22](https://marketermatt.com/blog/how-to-use-grok-bot)报告相互重叠的 Bot 产生重复工作，每小时空检查也消耗额度。应先测量触发频率和重复投递，再决定是否增加轮询。

## Proactive 的设计取舍与验收建议

以下为本项目的设计判断。公开资料没有披露竞品的存储结构、投递保证或内部调度算法。

| 使用场景 | 可观察的验收条件 |
| --- | --- |
| 等法务确认 Atlas | 只提出是否需要跟进。用户忽略后无定时事项，不联系法务。 |
| 明早跟进 | 保存时回显具体本地时间和交付位置。查询只列本 Bot 待触发事项。取消后重开不补发。 |
| 到期前换负责人 | 简报到期再读取该 Bot 已明确保存的笔记，优先展示最近三条有效内容。引用可回到更正原文。无命中时说明没有笔记。 |
| 临时离开、重复打开 | 既有提醒到期后，应用恢复时只补一次，保留实际交付时间。过期按钮不能重复推迟。前台补发不能承诺设备关机时推送。 |
| 后续接入 connector 和 harness | 区分读取范围、触发条件、外发授权和完成凭据。主对话可继续，重任务结果按原 Bot 和委派标识核对后回写。没有回执时不宣告交付。 |
