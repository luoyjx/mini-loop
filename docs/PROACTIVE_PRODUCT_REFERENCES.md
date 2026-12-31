# Proactive 对照研究 · 四款产品如何延续一段工作对话

## 结论先行

Grok Bot 最贴近「一个 Bot，一条长期对话」。Muse 展示了连续发言和在对话中提出连接建议，ChatGPT 的 dot 提供直接改名的入口，Claude Duet 展示怎样把需要决策的事带回主对话。Proactive 只在需要隔离新主题时创建新 Bot。0.5.0 在同一 Bot 内提供一次性提醒、需确认的跟进提议和到期再读取最新笔记的简报。见[到期交付与静默检查](audits/proactive-followup-2026-12-30.md)。

0.6.0 已把其中三项落到可选择连接的工作区。Muse 的重要变化再打扰对应文件游标与提议，dots 和 Duet 的委派与回报对应独立简报进程与带凭据的结果，Grok Bot 的单一归属对应由原 Bot 保留约定并交付。映射表达产品取舍，不能用来判断竞品后台如何实现。见[跨客户端实测](audits/proactive-router-2026-12-30.md)。

新增[七款产品能力研究与实现计划](PROACTIVE_CAPABILITIES.md)，结合 [Muse、Duet 深入证据](audits/proactive-muse-duet-evidence-2026-12-30.md)和 [dots、Grok Bot 深入证据](audits/proactive-dot-grok-evidence-2026-12-30.md)复核定时、主动性、权限和交付。原图仍按以下四款产品编目。

[打开原图对照图册](proactive/product-gallery.html)，通过左右方向键切换场景，点图可查看原尺寸。图册从发布方网站加载原图，需联网。

2026-12-30 核对了以下 12 张公开原图和对应说明。每张图均在浏览器里打开查看，包含媒体实测、厂商演示和商店宣传三类。未登录这些产品做端到端测试。原图链接指向发布方，图片可能随版本调整。下文把画面可见的行为、公开文档和本项目的选择分开记录。截图无法证明私有存储格式或内部调度方案。

2026-12-31 新增[任务派发、远程控制与执行权限研究](PROACTIVE_TASK_INTERACTIONS.md)，对照 dot、Duet、Muse、Grok Bot、Teams、Slack 和 GitHub 的画面与文档。[离线交互样例](proactive/dispatch.html)演示同一张卡片从派发到回执的变化，未接入真实邮箱或设备。

## xAI Grok Bot · 让人一眼知道在和谁说话

- [桌面端 · 协作对话](https://media.x.ai/cdn-cgi/image/fit%3Dscale-down%2Conerror%3Dredirect%2Cwidth%3D720%2Cheight%3D415%2Cf%3Dauto/v1/website/grok-bot-guides-grok-bot-for-mobile-app-development-bots-handoff-chat-a5851460.jpg)（官方指南截图，[xAI · App development 原文](https://grok.com/guides/bot/grok-bot-for-mobile-app-development)）。左侧选中 Mobile Orchestrator，右侧消息之间穿插向其他 Bot 发信的简短记录。人可以继续输入。
- [桌面端 · Bot 详情](https://media.x.ai/cdn-cgi/image/fit%3Dscale-down%2Conerror%3Dredirect%2Cwidth%3D800%2Cheight%3D500%2Cf%3Dauto/v1/website/grok-bot-guides-grok-bot-101-anatomy-2135357a.jpg)（官方指南截图，[xAI · Grok Bot 101 原文](https://grok.com/guides/bot/grok-bot-101)）。左栏的不同 Bot 各自显示头像和最后一行消息。中间是 Grocery 的对话，右栏展示日程等信息。
- [桌面端 · Marketplace 对话与搜索入口](https://media.x.ai/cdn-cgi/image/fit%3Dscale-down%2Conerror%3Dredirect%2Cwidth%3D800%2Cheight%3D500%2Cf%3Dauto/v1/website/grok-bot-guides-grok-bot-101-chain-8599ce17.jpg)（[Grok Bot 101](https://grok.com/guides/bot/grok-bot-101)，2026-09-11，[图册直达](proactive/product-gallery.html#12)）。左栏有 Search，选中的是 mr. marketplace。中间可见咖啡机截图、Send that reply 和 Hold off 两个选项、用户回复与输入框。右侧 Routines 下有 Marketplace watch，还能看到电脑预览。图中未展开搜索结果。

官方说明每个 Bot 有自己的对话和长期职责，部分用户资料和云电脑仍共享。聊天顶部的名称可以进入详情并改名。 [Bot 身份与改名](https://docs.grok.com/grok-bot/bots) · [共享范围](https://docs.grok.com/grok-bot/faq)

2026-12-30 复核 [Grok Bot 的记忆说明](https://docs.grok.com/grok-bot/bots#see-correct-or-remove-a-memory)。官方说明个人 Bot 可以在对话里查询、更正或删除记忆，部分事实可共享。[Bot 管理说明](https://docs.grok.com/grok-bot/bots#organize-your-roster)（2026-12-13 更新）还区分了隐藏和复制。隐藏保留原来的历史，iPhone 复制一个 Bot 时沿用角色配置，副本不带原对话、已学记忆和附件。

[Expenses 对话演示](https://docs.grok.com/grok-bot/how-grok-bot-works#1-it-checks-its-memory)（官方网页示例，页面更新于 2026-12-15）在一条回答中列出个人信息、会议付款规则和去年的票价。画面里没有逐条展开原文的操作。此示例独立于图册。

**查找范围与恢复**　以下行为来自官方说明，不能仅从上图的 Search 入口判断。

- [桌面快捷键](https://docs.grok.com/grok-bot/chat-and-collaboration#keyboard-shortcuts)（2026-12-22 更新）区分两种查找方式。在 Mac 上，⌘F 查当前对话，⌘K 跨对话找消息和文件。当[搜索结果](https://docs.grok.com/grok-bot/chat-and-collaboration#find-prior-work)提示只查了最近消息时，可以选择 Search older。
- [手机搜索](https://docs.grok.com/grok-bot/mobile#search-and-review-prior-work)（2026-12-16 更新）从首页查消息、Bot、群聊、文件和定时任务。[手机消息说明](https://docs.grok.com/grok-bot/mobile#message-a-bot)提到离开时按会话保存草稿。[常见问题](https://docs.grok.com/grok-bot/faq)说明同账号的 Bot 和对话跨设备同步，未承诺草稿或阅读位置也同步。
- [Grok Bot 版本记录](https://grok.com/product/bot/changelog)在 2026-12-18 的 Desktop 1.13.1+ 条目中提到，切换对话或刷新时保留正在查看的早期消息。2026-12-15 的 iPhone 1.31.0+ 条目说明切换 Bot 后直接显示近期消息，实时回复和通知同时到达时保持时间顺序。官方没有说明每页大小或定位算法。

**本项目的选择**　Proactive 以 Bot ID 绑定消息、草稿和记忆。使用 **Find in chat** 时，只在当前 Bot 的全部消息中匹配字面内容，从最近一条开始查看。若问 “What do you remember about Atlas?”，则查看最多三条匹配的有效笔记，在回答下展开原文和时间。新主题建独立 Bot，记忆保持隔离。尚不支持删除记忆。

## Meta Muse · 在对话里建立身份

- [桌面端 · 给助手取名](https://images.ctfassets.net/lzny33ho1g45/weoolgKKqCEKth1WbotL6/eef3aea9952d59779447e43837d150a7/image2.png)（Zapier 实测截图，[Zapier 原文](https://zapier.com/blog/muse-ai/)）。助手在消息里提供名称选项。选中的 Rumi 同时出现在回复和顶部头像下方，输入框上方还有新消息提示。
- [iPhone · 深色对话](https://img-cdn.inc.com/image/upload/f_webp%2Cq_auto%2Cc_fit%2Cw_1024/vip/2026/09/CleanShot-2026-09-19-at-16.12.13%402x.png)（Inc. 实测截图，[Inc. · Jason Aten 原文](https://www.inc.com/jason-aten/metas-new-muse-ai-agent-read-my-private-messages-i-never-asked-it-to/91408202)）。三张手机画面中，顶部保留助手身份。屏幕下方有蓝色下箭头和常驻输入框。

2026-12-30 另在 [Meta 设计文章 · 后台工作配图](https://muse.ai/blog/how-we-designed-muse#work-title)查看了 Veda 的官方界面。顶部头像下方是 Checking price，Today 下有雨衣库存、尺码和校历三条记录。配图来自 2026-09-08 的文章，未显示消息输入过程。浏览器能在原文中显示这张图，单独打开图片被拦截。保留原文定位链接，未计入图册。

[Meta 入门帮助](https://www.meta.com/help/superintelligence/1331373868832401/)（2026-12-30 查阅）明确支持在上一条尚未回复时继续发消息。主聊天与旁聊共享上下文。官方设计文章解释了为什么要用气泡区分连续的发言。 [官方设计过程](https://muse.ai/blog/how-we-designed-muse) · [官方技术说明](https://muse.ai/blog/security-and-safety-for-ai-agents-our-approach-with-muse)

2026-12-30 在 [Meta 连接器平台的产品图](https://platform.muse.ai/#platform-growth-heading)核对到一个会议场景。用户请 Muse 总结会议笔记，回复建议接入 Granola 并在日终提供摘要，随后出现带 **Connect** 按钮的 Granola 卡片。背景列表里能看到 Gmail。图片的替代文字提到 Gmail，前景卡片实际写着 Granola。浏览器能在原发布页看到画面，直接打开独立图片受限，未计入图册。没有实际授权连接或验证摘要送达。

[Meta 数据管理说明](https://www.meta.com/help/superintelligence/2225571704857152/)分别介绍消息和记忆，删除消息后仍可能保留从中学到的信息。结合设计文章对长期聊天与连续输入的说明，本轮检查气泡移出屏幕后能否重新找到原话，以及编辑草稿是否影响对话。页面未披露 Muse 的存储结构、分页策略或性能数据。Proactive 仍保留完整历史，渲染范围变化不影响已保存的原文。

**本项目的选择**　保留主聊天和顶部身份入口。0.4.2 用向下箭头回到最新消息。Proactive 用独立 Bot 隔离新主题。0.4.6 让用户能把长简报完整贴入输入框，超限时在原地编辑。0.4.10 让网页按 Bot 分开写入草稿，Mac 重开草稿时从末尾续写。Mac 和网页的回车快捷键避开输入法选词。这些都是本项目的决定。上述资料未说明 Muse 的草稿保存和选词规则。

## OpenAI ChatGPT dot · 在对话里确认谁负责下一步

- [桌面端 · 企业提案](https://images.ctfassets.net/kftzwdyauwt9/6FLrjxbFjTxYrhc6wKch43/85e34bf667a7837764568873e39a21b7/introducing-dots-carousel-proposal.png?w=3840&q=90&fm=webp)（官方场景展示图，[OpenAI · Introducing dots 原文](https://openai.com/index/introducing-dots/)）。左侧 Alfred 逐项确认单点登录、安全问卷和商务审批由哪个团队负责。右侧提案分列三项工作，席位从 500 增至 750，年费为 36 万美元。
- [桌面端 · 身份编辑](https://cdn.openai.com/devhub/tracks/chatgpt-101/images/examples/dot-ginger.webp)（官方教程视频封面，[OpenAI · Personalize your dot 原文](https://developers.openai.com/training/walkthroughs/personalize-your-dot)）。左侧是外观选项，右侧显示 ginger、头像预览和 Save。铅笔入口的操作来自教程文字。
- [桌面端 · Todd 跟进分析图表](https://images.ctfassets.net/8su2tbn87fck/2HokIgyhpqwi4hRGh15CFw/f2e1f3b15fd4ea8d62245e9d6e67bfd9/4079-19587.png?q=80&fm=webp&w=1920)（官方场景展示图，[OpenAI · Dots](https://chatgpt.com/dots/)，2026-12-30 查看）。用户请 Todd 比较两批样本并更新图 2。回复指出差异集中在低光照样本，右侧列出进行中和过去的工作。页面替代文字写的是 API 迁移，与原图不符。
- [桌面端 · Jojo 跟进编辑器测试](https://images.ctfassets.net/8su2tbn87fck/2hwJCxoqhgGSVNtU7SCh37/f77711b585825d8a8538d30db5a80b96/4079-22526.png?fm=webp&q=80&w=1920)（官方场景展示图，[OpenAI · Dots](https://chatgpt.com/dots/)，2026-12-30 查看）。左侧是 UX 测试会议笔记。右侧 Jojo 说明已测试导出流程，询问是否发送预览，得到同意后回报结果并附上三张预览图。

官方教程在桌面端演示了悬停后用铅笔编辑身份。帮助中心说明可以在名称或头像入口改名。 [身份编辑教程](https://developers.openai.com/training/walkthroughs/personalize-your-dot) · [使用说明](https://help.openai.com/en/articles/20001530-getting-started-with-your-dot) · [跨设备演示](https://developers.openai.com/training/walkthroughs/dots/get-started)

2026-12-30 复核[官方教程](https://developers.openai.com/training/walkthroughs/personalize-your-dot)。教程建议明确指出错误细节，再通过后续结果验证。其中的改稿示例把变更限制在日期和负责人，另有示例要求区分下一步的执行人和审批人。[Juniper Studio 入门演示](https://developers.openai.com/training/walkthroughs/get-started-with-your-dot)里，Ginger 对照客户邮件和 Slack 清单，向客户询问谁来批准初稿。演示没有替客户指定人选。提案原图和教程都无法证明产品如何持久保存交接记录。

[跨设备教学示例](https://developers.openai.com/training/walkthroughs/dots/get-started#continue-on-another-device)在电脑和手机两侧显示同一个 Alfred，手机一侧接着电脑端的问题确认分工。[渠道说明](https://learn.chatgpt.com/docs/dots/channels?site_locale=en)区分了共享的记忆和各渠道可见的消息。两份资料均在 2026-12-30 核对。它们没有说明是否恢复某条消息的滚动位置或未发出的草稿。

**本项目的选择**　0.4.9 在同一设备或浏览器中按 Bot 保存阅读位置。恢复已读到的消息与草稿，不增加任务面板或跨端同步。Mac 顶栏支持悬停和按下反馈，手机端直接点名称或头像。只编辑名称，省去装扮和资料页。只有用户明确保存负责人后才接受更正。日期与负责人独立记忆，审批和审阅不自动认作负责。用户可以再次提问，在原对话中核对每条答案的来源。

## Anthropic Claude Duet · 把需要判断的事带回对话

- [手机端 · 晨间简报](https://claude.com/static/duet/phone-0.png)（官方产品界面图，[Anthropic · Claude Duet 原文](https://claude.com/product/claude-duet)）。一条 Morning brief 列出四项工作，合同需要确认，回复已起草，议程和报销已经处理。底部能看到 Chat、Tasks 和 Make。
- [iPhone · 会前提醒](https://is1-ssl.mzstatic.com/image/thumb/PurpleSource211/v4/00/fe/4b/00fe4b6a-bcc7-c144-4b54-628f4dc815d7/medium_2_start.png/460x998bb.jpg)（美国 App Store 宣传图，[Anthropic · App Store 原文](https://apps.apple.com/us/app/claude-duet-by-anthropic/id6803276000)）。通知将晨报和十点会议的准备材料放在一起。画面是商店宣传合成图，不能据此判断真实通知频率。
- [手机端 · 周四晨报与跟进](https://claude.com/static/duet/r1a-hero-plate.png)（[Anthropic 产品页](https://claude.com/product/claude-duet)主图，2026-12-30 复核）。周四 7:30 的晨报列出发布邮件、候选人反馈和价格决定。下方 2:10 的跟进仍在原对话里。图里没有展示历史消息的引用入口。

[Duet 官方教程](https://academy.claude.com/tutorials/use-claude-duet)建议核对数字和摘要背后的原始邮件、文档或表格。官方帮助说明 Duet 能搜索过往对话。能否跳转到具体一条消息仍未证实。

官方帮助明确主会话持续存在，话题频道共享记忆。任务完成或需要决定时会回到主会话。 [主会话与频道](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet) · [产品演示](https://claude.com/product/claude-duet)

2026-12-30 复核时，[TechPP 的 Duet 界面标注](https://techpp.app/explained/claude-duet-icons-symbols)还将向下箭头解释为回到最新消息的操作，数字表示下方的新消息数。这是第三方交互说明。

2026-12-30 复核了 1400 × 1340 的周四晨报原图，以及 [Anthropic 的发布说明](https://claude.com/resources/articles/claude-duet)（2026-10-21 发布，12-10 更新）。[Claude 帮助的 Past chat citations 段落](https://support.claude.com/en/articles/11817273-use-claude-s-chat-search-and-memory-to-build-on-previous-context#h_6e22373065)明确写到，历史搜索的引用可以链接回原会话。该文也提到 Duet 可以搜索 Claude 与 Duet 中的聊天。公开证据没有展示 Duet 定位到单条消息后再返回原回答的操作。

**本项目的选择**　0.4.8 在每条展开的引用旁提供 **View in chat**，只在当前 Bot 内跳转。读完前后文后，点 **Back to answer** 回到引用这条消息的回答。0.4.4 在日期回答下提供 **Show source**。用户可以直接核对原话和时间，后续更正不影响旧回答的来源。当前有本地提醒，回到底部的箭头不显示推测的未读数量。新 Bot 仍隔离上下文，暂不加共享频道、任务页或推送。

## 当前差距与落地顺序

| 工作场景 | 当前行为与差距 | 处理与验证方式 |
| --- | --- | --- |
| 项目正式定名 | 0.4.0 只允许新建，换名容易留下两个 Bot 和分散的历史 | 0.4.1 点顶部名称或头像即可改名。保留原 ID、草稿、历史、已加载页和列表顺序。见[实测记录](audits/proactive-rename-2026-12-30.md) |
| 回看十天前的讨论 | 0.4.1 缩小 Mac 窗口后滚到了末尾。手机网页切回工作 Bot 后从第 14 条跳到了第 87 条 | 0.4.2 同一次打开期间按 Bot 恢复位置。点箭头或发消息回到底部。见[复现与截图](audits/proactive-reading-2026-12-30.md) |
| 纠正已记下的日期 | 0.4.2 在改期后仍回答旧日期，重复明确保存会同时列出两天 | 0.4.3 在同一 Bot 里按名称更新英文日期。重开后仅回答新值，原文和其他 Bot 的日期保持不变。见[对比截图与测试](audits/proactive-corrections-2026-12-30.md) |
| 核实发布日期是谁在何时确认的 | 0.4.3 可答对日期，但原话已在最近 60 条消息之外 | 0.4.4 在回答下按需展开当时的用户原文和时间，保留当前草稿。见[来源验证](audits/proactive-sources-2026-12-30.md) |
| 发布说明换了负责人 | 0.4.4 记得整句笔记，直接问谁负责却没有答案。再次保存时旧人和新人同时出现 | 0.4.5 只更新当前 Bot 里同一件事的负责人。新旧回答分别引用当时的原话。见[交接前后对比](audits/proactive-owners-2026-12-30.md) |
| 连续输入项目简报 | 0.4.5 的手机网页把 4,052 个字符截成 4,000 个，遗漏最后的内部使用限制。模拟选词结束时的回车也会发出草稿 | 0.4.6 保留超长草稿并提示超出量。修正回车判断。见[输入前后对照](audits/proactive-input-2026-12-30.md) |
| 接手项目，重新核对之前的要求 | 0.4.6 能回答特定日期和负责人，但按项目提问时只给出泛泛的建议 | 0.4.7 先纳入交接与日期更正，再按项目词组筛选当前 Bot 的笔记。见[78 条消息的前后对照](audits/proactive-recall-2026-12-30.md) |
| 想核实一条要求附近的限制条件 | 0.4.7 能展示引用，但限制条件可能写在紧接着的普通聊天里。翻回很早的记录后，下箭头只能带用户去对话末尾 | 0.4.8 可以定位原话，再回到正在查看的回答。见[156 条消息的跨页对照](audits/proactive-context-2026-12-30.md) |
| 回看讨论时退出应用 | 0.4.8 恢复草稿但滚回末尾。在 144 条记录中，第 11 条的项目要求不再可见 | 0.4.9 在本机恢复各 Bot 的位置，回到底部或成功发送后清除。见[重开前后对照](audits/proactive-resume-2026-12-30.md) |
| 从一万条消息中继续工作 | 0.4.9 重开到早期位置时原生端要读到末尾，网页重新构建所有气泡 | 0.4.10 原生端直接读取附近一页，网页按需渲染。见[长对话性能实测](audits/proactive-scale-2026-12-30.md) |
| 当初的限制写在普通消息里 | 0.4.10 的笔记回忆无法找到没有存为笔记的原话 | 0.4.11 查找当前 Bot 的完整消息历史，沿匹配结果查看上下文。见[本次验收记录](audits/proactive-find-2026-12-30.md) |
| 明早跟进法务，把项目变化带回原聊天 | 0.4.11 只能被动回答，企图从普通聊天启动跟进有误判风险 | 0.5.0 先询问再定时。可改期、取消、推迟和查本 Bot 的待触发项。条件简报只在可见内容改变时投递。见[验收与限制](audits/proactive-followup-2026-12-30.md) |
| 长任务结束后接着聊 | 0.5.0 的本地提醒无法代表专用进程已完成工作 | 0.6.0 连接独立 Router 后，接单、待补充和完成按固定 Bot ID 归还。切换 Bot 不改变交付位置。见[异常恢复与回执](audits/proactive-router-2026-12-30.md) |
| 起草对外说明时控制模型费用 | 0.6.0 只有本地规则与独立简报 | 0.7.0 支持逐 Bot 配置模型。0.8.0 基础判断分离明确指令和待确认建议。见[协议与费用验证](audits/proactive-models-2026-12-30.md) |
| 让 Bot 跟进一周工作 | 一次提醒需要反复设置，无法只让模型临时查阅一项资料 | 0.9.0 可按工作日准备简报，预览和确认一次性笔记分享，手机可续读和单独撤权。见[多端实测](audits/proactive-complete-2026-12-31.md) |

### 0.4.11 手动验收

已按用户要求停止每小时定时迭代。以下步骤用于一次性验收。请使用独立的测试会话，具体结果和未验证的平台见[验收记录](audits/proactive-find-2026-12-30.md)。

1. **查找普通消息**　在两个 Bot 中分别写入同名项目。当前 Bot 的早期和近期消息都包含同一个关键词，再留一份未发送的草稿。检查英文查找忽略大小写，标点按原样匹配，默认显示最近一条。往早、往晚查找都应停在对应原文，关闭时保留阅读位置和草稿。切换 Bot 后查找内容应清空。
2. **连续翻阅历史**　用一万条消息定位到早期记录，向前、向后跨过多个分页边界，再通过引用回到原回答并跳到最新。检查原生端同时保留的消息不超过 180 条，避免出现跳行、重复或缺失。这个上限仅适用于当前显示的记录，完整历史仍在本地。
3. **网页多标签页写入**　在同一浏览器两个标签页编辑并尝试发送，分别检查同一 Bot 和不同 Bot。确认较旧的页面不能覆盖另一页已保存的消息，失败时草稿仍可恢复。单独记录浏览器能力和存储不足时的限制。

### 0.4.10 长对话复查结果

[0.4.9](audits/proactive-resume-2026-12-30.md)验证了 144 条消息下的定位。[0.4.10](audits/proactive-scale-2026-12-30.md)用 1,000 条和 10,000 条隔离记录复查，以下为一万条时的测量与交互结果。初始化用时为本机五次测量的中位数。

| 场景 | 0.4.9 或该版修复前 | 0.4.10 实测 |
| --- | --- | --- |
| 原生端重开第 11 条 | 读取 10,000 条，会话数据初始化 932 毫秒 | 显示 41 条，初始化约 0.24 毫秒。可前后翻页和跳到最新 |
| 手机网页重开 | 构建 10,000 个消息气泡，刷新到首帧检查约 2,372 毫秒 | 同时渲染 180 个，约 46 毫秒。七次跨过边界仍能接着读 |
| 手机网页输入 100 个字符 | 主历史被重写 100 次 | 主历史零次重写。双标签冲突保留独立副本，写入失败可重试 |
| Mac 重开后续写 | 自动全选 42 个字符，输入后原文被替换 | 插入点位于末尾，追加后原文完整 |
| 阅读引用时缩窄网页 | 高亮的原话移出可见区域 | 可继续看到来源。已主动滚走时维持读者自己的位置 |

同一万条消息另设笔记密集样本。4,997 条笔记中穿插两次负责人更正，原生端直接查询负责人的事务耗时从 2,677 毫秒降到 30 毫秒左右，复跑为 36 毫秒。回看时三个阶段的回答各自引用当时的负责人。跨 Bot 同名项目与同一项目的日期独立验证。手机网页在 320 像素宽度能完整显示 Account review，顶部双下箭头不会盖住长消息。

三个 Bot 各有一万条消息。三方都讨论 Atlas，记录的负责人各不相同。六次切换以前要写六遍完整历史，现在只写六条选择记录。刷新、查看引用和发送后，另外两份草稿保持原样。

参见[当前客户端架构](PROACTIVE_AGENT_DESIGN.md)和[代码模块](PROACTIVE_CODE_ARCHITECTURE.md)。
