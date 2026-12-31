# Proactive 的 iOS 与 macOS 客户端设计

## 摘要

**把一件事交给 Proactive**　打开[手机网页](phone.html)或 [Mac 客户端](../../apple/README.md)，选择“开始跟进项目”或“跟进项目”。填入项目 Atlas、联系人小陈和背景“我在等法务确认合同”。选择中文后起草，先核对正文，再编辑、复制。也可以直接在聊天里发 `帮我跟进 Atlas，问问小陈`。

**回来继续**　发给对方后，主动点“我已发出”。收到回复时打开顶部项目栏，记录“法务已通过，接下来交接”，就能看到下一稿并对照上一稿。再发 `记住：Atlas 排期调整到周五。`，项目栏会提示笔记有变化。问 `你在跟进什么？` 能看到当前 Bot 的进行中事项和建议。详情可以结束和重开跟进。需要定时再展开提醒，换稿或结束时会取消该稿的提醒。

起草采用本地规则。进展保存在当前对话，连接时共享给有权限的设备。主动开启模型改稿时，仍会先预览单次分享的笔记并单独确认。个人输入的项目进展不会自动成为模型笔记。详见[交互与验证记录](../audits/proactive-projects-2026-12-31.md)。

**任务交互研究**　打开[离线任务卡](dispatch.html)，从 **Draft on Mac** 试到复核、保留或单次模拟发送。切换顶部菜单可查看设备只读、签入、撤权、改稿冲突和回执丢失等情形。参见[官方资料对照、权限方案与验收计划](../PROACTIVE_TASK_INTERACTIONS.md)。此页面不接入真实服务。

**设计语言**　0.9.1 保留折带 P 标志。正式客户端使用一致的明暗色板、头像、文字层次和操作反馈。用浏览器打开[交互设计指南](design.html)可以切换明暗、复制色值、展开引用、输入草稿和测试改名校验。示例只在页面里显示。实际对话请打开[手机网页](phone.html)或 [Mac 应用](../../apple/README.md)。[界面对照和验证记录](../audits/proactive-style-2026-12-31.md)列出各端的覆盖范围。下文的 Milo 个人版仅作历史对照。

一个 Bot 持续维护一段对话。打开应用直接回到上次的 Bot，之前的消息和未发出的草稿都在原处。点聊天顶部的名称或头像可以改名，原 Bot 的历史与草稿继续保留。要隔离新主题，选择 **New bot** 并输入名称。Mac 左侧列出 Bot，右侧显示对话。iPhone 点 **Bots** 返回列表。向上回看时，原生端和手机网页在对话顶部显示双下箭头，避免挡住正文。切换 Bot 后返回会接着读，点箭头或发送消息可回到最新。本机重开应用或刷新网页时，已保存的阅读位置与草稿会一起恢复。回到底部后，下次打开显示最新消息。见[重开对照](../audits/proactive-resume-2026-12-30.md)。

**持续跟进**　0.9.0 的连接工作区可在时钟菜单里选择晨报、会议、安静时段和记忆示例。试试 `What do you remember?`，再点具体笔记旁的 **Forget** 查看二次确认。`Use Atlas notes once: Draft a launch update.` 会先列出即将分享的笔记。**Keep local** 可拒绝，模型无法自动读取项目文件。只读设备仍可查找记录。见[本轮验证](../audits/proactive-complete-2026-12-31.md)。

**按 Bot 使用模型**　Mac 在 **This Mac** 下打开 **Router → Models & usage** 配置密钥与共享预算。手机连接页点输入框旁的时钟，打开 **Model & usage…**。**Replies for …** 可选工作区默认、**Local only** 或已配置的模型。用 `Draft a short check-in for Maya.` 观察流式回答，点 **Stop** 停止生成，点模型行查看费用估算。普通静态预览和二维码页面没有模型入口。见[操作与限制](../../apple/README.md#use-a-cloud-model)和[手机画面](../audits/proactive-models-2026-12-30.md)。

**连接独立 Router**　Mac 通过 **Window → Connect to Router… → This Mac** 连接，再选 **Connected iPhone Preview** 查看同一工作区。网页由 Router 在 `/connected/phone.html` 提供，令牌用于读取和修改工作区。已连接的手机网页按修订号更新，草稿留在当前标签页。可直接尝试 `Prepare a brief on Atlas.` 或 `What are you watching?`。独立设备使用[显式 HTTPS 配置](../../proactive-router/README.md)。普通预览、二维码与下述本地演示继续只使用各自的存档。见[手机实测](../audits/proactive-router-2026-12-30.md)。

点输入框左侧的时钟可填入一条可编辑的示例或跳到本 Bot 的提醒。发送 `Remind me in 10 seconds to review the launch brief.`，到期后可点 **Snooze 15 min** 或 **Done**。发送 `I’m waiting for Legal to approve the Atlas brief.` 只会询问是否需要跟进。先记下 `Remember that Maya owns Atlas.`，再试 `Brief me on Atlas in 30 seconds if anything changes`。这段时间内将负责人更正为 Jordan 后，简报会引用更正消息。内容不变时只在原气泡下显示检查结果。网页运行期间可以到期送达，重开可补查，无系统通知。见[七款产品的能力取舍](../PROACTIVE_CAPABILITIES.md)和[双标签页实测](../audits/proactive-followup-2026-12-30.md)。

点放大镜打开 **Find in chat**，Mac 也可按 ⌘F，网页支持 ⌘F 或 Ctrl+F。试着查 “budget”，用上下箭头查看更早或更新的消息。匹配范围仅限当前 Bot 的全部消息，包括未记成笔记的原话。关闭后留在原处，输入框里的草稿仍在。见[旧消息查找和跨页恢复实测](../audits/proactive-find-2026-12-30.md)。

同一浏览器里的两个标签页同时发送时，网页会排队写入并重新核对草稿。需要 Web Locks 或 IndexedDB，均不可用时建议只用一个标签页。另一个标签页改了同一个 Bot 的名字时，先查看新的名字，再决定是否再次保存。

[一万条消息的实测](../audits/proactive-scale-2026-12-30.md)覆盖从末尾回看第 11 条再返回回答。Apple 端从上次的位置打开，点 **Earlier messages** 或 **Later messages** 翻页，同时最多加载 180 条。手机网页滚动时自动补齐两端的气泡，最多同时展示 180 条。Mac 重开后可以从草稿末尾续写。网页编辑时只保存当前 Bot 的草稿。切换时仅保存选择，刷新后仍回到上次的 Bot。多标签同时修改或存储空间不足时，出现提示的副本仅在该标签页中保留，关闭前请先保存好需要的内容。

在[手机网页](phone.html)依次发送 “Remember that Atlas wants a one-page brief.” 和 “Remember that Maya owns Atlas.”，再问 “What do you remember about Atlas?”。点 **Show 2 sources** 核对两条原话。查询只在这个 Bot 明确保存的笔记中匹配连续词组，最多显示最近三条。详见[跨页查询与交接验证](../audits/proactive-recall-2026-12-30.md)。

要查看笔记前后的讨论，点引用旁的 **View in chat**。目标消息出现描边，点输入框上方的 **Back to answer** 可回到刚才的回答。切换 Bot 或发送消息会清除返回位置。见[上下文实测](../audits/proactive-context-2026-12-30.md)。

将一份超过 4,000 个英文字符的简报粘贴到输入框。末尾文字会保留，发送按钮停用，提示显示超出量。切换 Bot 后回来可以继续修改。Mac 和网页允许用 Shift-Return 换行。详见[长草稿验证](../audits/proactive-input-2026-12-30.md)。

在[手机网页](phone.html)先发 “Remember that the release date is October 14.”，再发 “Actually, the release date is October 21.”。问 “What’s the release date?” 会得到 10 月 21 日。点回答下的 **Show source** 查看更正原文和时间。换到一个新 Bot，重复同一个问题，检查它没有带入日期。本地规则只访问当前 Bot 的历史。浏览器与原生客户端各自保存数据，不互相同步。Mac 版可以从 Window 菜单打开 iPhone Preview。参见 [Apple 客户端](../../apple/README.md)、[四款产品截图与设计取舍](../PROACTIVE_PRODUCT_REFERENCES.md)和[回答来源验证](../audits/proactive-sources-2026-12-30.md)。

项目交接也可以在同一个 Bot 里核对。先发送 “Remember that Maya owns the launch notes.”，再发 “Actually, Jordan Lee owns the launch notes.”。问 “Who owns the launch notes?” 将得到 Jordan Lee。点 **Show source** 可以看到交接原话。详见[负责人验证](../audits/proactive-owners-2026-12-30.md)。

## 历史个人版网页原型

以下记录保留早期体验与当时的架构设想。个人版的机票追踪和 Milo 对话仅用于回看 [历史双端网页](index.html)。当前办公版的产品边界和启动方式以 Apple 客户端与独立 Router 文档为准。

“帮我留意上海往返东京的机票，低于 2,000 元再告诉我。”六天后，Milo 带着 1,860 元的报价回到原来的对话。用户能看见这几天查过什么，能把预算改到 1,700 元，也能直接查看待选行程。这个原型要验证的是，用户能否放心把一件事交给 Milo，几天后随时接着做。

用浏览器打开 [index.html](index.html)。默认展示 Mac，可切换到 iPhone 或双端并排。见 [Mac 截图](../audits/proactive-continuity-mac-2026-12-28.png)、[iPhone 截图](../audits/proactive-continuity-ios-2026-12-28.png)和[验收记录](../audits/proactive-continuity-2026-12-28.md)。

## 先试一次跨天跟进

1. **回看约定。** 在 Mac 主对话看最初的委托和最新报价，再从跟进任务核对航线、价格条件和下次检查。触发前的十二次检查没有打扰用户，打开活动时间线，仍能查到 Milo 做过哪些检查。
2. **半路改变主意。** 切到 iPhone，把同一任务的提醒条件改为低于 1,700 元。原来的 1,860 元仍是当时有效的报价。连续两次在「推进演示」中选择东京机票追踪。第一次报价 1,930 元，Milo 只记下结果。第二次降到 1,660 元，主对话收到新消息。
3. **取回成果。** 回到 Mac，查看 Milo 自动整理的待选行程。从成果可以直接读到方案，无须翻找整段聊天。在记忆里把旅行偏好改为「旅行时每天只安排一个景点」，行程和导出的文本会一起变得宽松。演示不会预订或付款。
4. **换一类任务。** 看会前准备和晨报。前者围绕一场会议交付材料，后者按约定的节奏汇总重点。一次性的机票预算只约束这次跟进，长期偏好应在记忆中单独核对。
5. **自己交代一件事。** 试着输入「每天 9 点帮我跟进客户验收」。确认时间和目标后，在任务详情「补充线索」，填入客户回复。下一次检查会把它带回对话。刷新后也能回到同一件事。可以单独静音、暂停或结束这项任务。

## 四个产品带来的交互取舍

| 官方产品说明 | 值得借鉴的交互 | Milo 的设计取舍 |
| --- | --- | --- |
| [Meta Muse](https://muse.ai/blog/how-we-designed-muse) | 主对话可以一直延续，目标有独立的进度视图，行程等成果也能在对话外打开。 | 主对话承接委托和关键变化。跟进任务保存约定，成果保留可以反复查看的方案。 |
| [ChatGPT 的 dot](https://help.openai.com/en/articles/20001530-getting-started-with-your-dot) | 从头像进入活动，选择任务就能查看时间线和待回答的问题。 | 把可追溯的检查记录放在活动里。用户想知道“还在看吗”时有地方查，无须每天接收一条“没变化”。 |
| [Claude Duet](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet) | 晨报列出优先事项，还能提前起草材料。用户和助理共用任务清单，需决策时回到主对话。 | 晨报突出今天要决定的事。会前准备先给出可用的成果，用户接手时能直接判断还缺什么。 |
| [Grok Bot](https://docs.grok.com/grok-bot/initiative) | 新例程先建议，由用户决定是否添加。关闭通知后，检查仍可继续。 | 把同意长期跟进、允许打扰和暂停任务分开。用户要求降价才联系时，Milo 仍按约定查价。 |

以上依据截至 2026 年 12 月 28 日的公开产品说明。表中右栏是客户端设计意图，原型覆盖范围见验收记录。

## 网页能保留什么

同一页面的两个视图共享演示状态。浏览器允许本地存储时，页面通过 `localStorage` 保存进度。使用同一浏览器和地址重开，可以恢复并模拟补查。关闭页面期间没有任务在运行，清除站点数据会丢失进度。报价、消息与检查均为模拟数据，页面没有接入模型、真实票价、系统推送或外部写入，也没有在两台真实设备之间同步。

## 历史个人版的 SwiftUI 接入设想

[代码模块规划](../PROACTIVE_CODE_ARCHITECTURE.md)列出两个应用入口、五个 Swift 共享模块、网页适配器和对应的 Go 文件。可从[代码依赖图](modules.html)查看模块引用，再用[改价样例](examples/fare-v1.json)核对命令与同步批次。

[架构与模块设计](../PROACTIVE_AGENT_DESIGN.md)和[交互式架构图](agent.html)给出下一步的接入方案。首个接入服务端的版本建议由 Go 助理持有长期约定与检查进度。本轮独立原型由本机模拟这些行为。下列 Rust 观察机制供对照，保持独立部署。

- **先接任务和对话。** [Go 助理的持久任务](../../go/assistant/README.md#tasks)已把任务绑定到原对话，保存进展、下次检查和结果，支持催办、取消和停滞后交还用户。建议两端共用任务标识和版本。用 Mac 打开旧报价，在 iPhone 改价，再让旧检查返回，验收它只进入历史，不能覆盖新条件或触发过时的提醒。
- **再接观察与成果。** 在 Go 助理侧保存每次检查的时间、来源、报价、适用的条件版本和关联成果。没有收到报价时应显示缺少数据，不能推断票价没变。[Rust 主动观察](../RUST_PROACTIVE_AGENT.md#接口契约)默认关闭，提供会话级观察项、建议卡和活动摘要，无法用摘要还原每次报价。
- **最后验证重启和跨端。** 由在线宿主负责调度。客户端重新连接时先读取最新任务，再补齐活动。验收宿主重启、两端同时修改、同一报价重复到达，确保不遗漏新条件、不重复提醒。查询机票的授权不包含购买，真实下单需要另行确认和可核对的回执。
