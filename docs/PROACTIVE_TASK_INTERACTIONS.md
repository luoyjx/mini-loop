# Proactive 任务派发、远程控制与执行权限研究

## 结论先行

建议先让 iPhone 把范围明确的只读任务交给自己的 Mac，在原 Bot 的一张卡片里看到接单、进度、结果和停止回执。派发只允许准备结果。发送邮件、发布或改动共享资源时，再展示确切影响并单独授权。首个工程里程碑是让 Router 知道谁能在什么设备上为哪个 Bot 执行哪项操作。远程桌面排在后面。

2026-12-31 复核，基于 Proactive 0.9.1 / `c18cb90`。下文分别标出原厂画面、公开行为、仓库现状与建议。原厂素材来自公开页面，未登录竞品执行付费或外发操作。厂商可能按计划、地区、版本和组织策略分批开放。原厂未说明的内部实现不作推定。

**先试交互**　从本地检出目录打开[离线任务卡](proactive/dispatch.html)。默认用虚构的 Atlas 项目，依次点 **Draft on Mac → Review email → Send once**。顶部可以切换 8 个样例或重置。样例不读取真实文件、不连接 Router 或邮箱、不发送邮件，刷新即清空。网页里的时钟、主机、撤权和回执均为模拟。

## 从原厂画面看，聊天之外还需要什么

本次直接查看下列 6 张原厂图。最后一列是针对 Proactive 的设计取舍。图像只证明画面内容。原图在发布方托管，链接可能随版本变更。

| 场景 | 画面证据 | 建议 |
| --- | --- | --- |
| 从晨报进入具体工作 | [Claude Duet 手机晨报](https://claude.com/static/duet/phone-0.png)把合同、回复、议程和报销放在一个气泡里，任务名带不同图标，底部可见 Chat、Tasks、Make。[发布页](https://claude.com/product/claude-duet) | 晨报每项给一个可回跳的名字，明确哪一项等你决定。保留一个 Bot 一条历史的结构。 |
| 理解任务为什么变动 | [dot 手机进展图](https://learn.chatgpt.com/images/codex/dots/activity-progress.webp)上半部是柜子延误和安装改期的摘要，下方是带时间的跟踪、发现延误和调整排期。[原文](https://learn.chatgpt.com/docs/dots/controls) | 把变化与下一步放在第一行。展开才看时间线，避免每次轮询多一条消息。 |
| 指明交给谁、在哪做 | [GitHub 指派图](https://docs.github.com/assets/cb-103529/images/help/copilot/cloud-agent/assign-to-copilot-dialog.png)带 Preview 标识，可见补充指令、仓库、分支图标、Auto 和 Assign。[操作说明](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/cloud-agent/use-cloud-agent-on-github) | 常用设备和专用执行器直接写到卡片上，允许修正范围，换主机必须重看范围。 |
| 同意一个阶段后仍有下一道决定 | [GitHub 运行确认图](https://docs.github.com/assets/cb-69941/images/help/copilot/cloud-agent/approve-and-run-workflows.png)同时显示变更已获认可、一个工作流等待批准、另有合并按钮。[权限说明](https://docs.github.com/en/copilot/concepts/security-governance-and-network-settings/risks-and-mitigations) | 明确按钮的效果。允许准备草稿、批准发送、确认已发分别记录。 |
| 同一条消息，动作按人变化 | Teams [处理中](https://learn.microsoft.com/en-us/microsoftteams/platform/assets/images/adaptive-cards/universal-bots-up-to-date-views-2.png)只有一侧能批复，[完成后](https://learn.microsoft.com/en-us/microsoftteams/platform/assets/images/adaptive-cards/universal-bots-up-to-date-views-3.png)显示通过与两人姓名，按钮消失。注意[步骤文字](https://learn.microsoft.com/en-us/microsoftteams/platform/task-modules-and-cards/cards/universal-actions-for-adaptive-cards/up-to-date-views)和图二写的先后人名相反。 | 只采纳角色差异和状态刷新这一证据。映射到同一用户的只读设备与可操作设备，暂不引入多人审批。 |

另复用[前一轮逐图核验](PROACTIVE_PRODUCT_REFERENCES.md)。[Grok Bot 的 Marketplace 图](proactive/product-gallery.html#12)在同一段对话放了商品截图、回复或暂缓的选项和电脑预览，见 [Grok Bot 101](https://grok.com/guides/bot/grok-bot-101)。[Muse Connector Platform](https://platform.muse.ai/#platform-growth-heading)把会议总结请求接到 Granola 连接卡。连接时应解释本次需要它的原因，后续操作仍受独立策略约束。

## 官方说明里的产品差异

| 产品与来源 | 公开行为 | 可取之处与限制 |
| --- | --- | --- |
| [Meta Muse，11 月 23 日发布、12 月 7 日更新](https://about.fb.com/news/2026/11/muse-is-rolling-out-to-more-people-around-the-world-muse-does-the-work-you-stay-in-control/) | 邮件可只读。发送等重要动作预览后确认。部分许可可限时、撤回，购买逐笔确认。官方描述有独立检查者核对动作与外发信息，网页操作可由用户接手。 | 把“连接了什么”“这次将做什么”“以前允许过什么”分开显示。模型建议可用于提示，执行端仍做确定性检查。 |
| [ChatGPT dot 控制](https://learn.chatgpt.com/docs/dots/controls)与[任务归属](https://learn.chatgpt.com/docs/dots/tasks-and-memory) | 可从活动看进展并纠正。可用时，规则能区分明确要求、自动、逐次询问、交回本人，仍受应用与组织限制。暂停主任务、停止被委派的任务、取消后续日程有不同效果。 | 让用户说清“停这次”还是“以后也停”。收起预览不改变运行状态。只给当前用户能实际控制的工作显示按钮。 |
| [Claude Duet](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet) | 大件成果可编辑。主对话接收待决策和完成提醒。向 Code、Cowork 或项目发指令有单独确认机制，本机会话可能需要受信设备。 | 把转交给另一个执行器的数据范围也给用户看，成果回原 Bot。独立执行任务无需另开 Bot。 |
| [Grok Bot 移动端](https://docs.grok.com/grok-bot/mobile)、[权限，12 月 8 日更新](https://docs.grok.com/grok-bot/security/approvals-and-auto-review) | 从系统分享入口选 Bot，聊天里的邮件或 Slack 草稿可编辑、发送或放弃。审批展示动作与参数，可仅本次放行、形成相似动作规则或拒绝。自动复核依赖模型，另有组织和本机限制。 | 先做能改的草稿和单次确认。自然语言偏好不直接生成长期写权限。[官方案例](https://grok.com/guides/bot/grok-bot-101)中交给 Cursor 之前可以先改任务描述，适合复用在专业执行器上。 |
| [GitHub Copilot 派发](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/cloud-agent/use-cloud-agent-on-github)、[跟踪与停止](https://docs.github.com/en/copilot/how-tos/copilot-on-github/use-copilot-agents/manage-and-track-agents) | 支持指定仓库、基础分支、专用 Agent，运行中可继续指导。停止保留已推送提交。默认工作流执行另经批准，策略允许配置。 | 把交付物作为持续可审阅的对象。停止时列出已经生效的部分，不承诺自动回滚。 |
| [Slack Block Kit 二次确认](https://docs.slack.dev/reference/block-kit/composition-objects/confirmation-dialog-object/)与[交互回执](https://docs.slack.dev/interactivity/handling-user-interaction/) | 确认框可自定义说明和正反按钮。应用须在 3 秒内确认收到交互，可稍后替换原消息。 | 点击马上反馈，耐心等待专用执行器。3 秒是 Slack 接口约束，不能据此宣称任务 3 秒完成。 |
| [Teams 连续步骤](https://learn.microsoft.com/en-us/microsoftteams/platform/task-modules-and-cards/cards/universal-actions-for-adaptive-cards/sequential-workflows)与[按人刷新](https://learn.microsoft.com/en-us/microsoftteams/platform/task-modules-and-cards/cards/universal-actions-for-adaptive-cards/up-to-date-views) | 用 `Action.Execute` 继续下一步，服务返回更新的卡片。消息编辑和按用户刷新可配合使用。 | 服务端返回当前允许的动作，操作后重新计算。旧手机或缓存里的按钮不能绕过复核。 |

### 四种远程能力要分别设计

1. **控制一项已存在的工作**。手机查看、追加说明、停止。[Codex 移动端](https://learn.chatgpt.com/docs/mobile)分别展示任务、批准、审阅和新建，可看请求内容并拒绝或重新指导。[远程工程示例](https://developers.openai.com/blog/mastering-codex-remote-for-engineering)区分排队追加和立即调整。对 Proactive，补充限制若会改变已批准的输入、费用或结果，回到预览。
2. **指定一台在线主机执行**。[Codex 连接说明](https://learn.chatgpt.com/docs/remote-connections)包含目标端同意及同账号工作区要求。[Claude Code Remote Control](https://code.claude.com/docs/en/remote-control)由本机会话发起出站 HTTPS，手机接着操作本机环境，网络中断后在一定条件下可重连。Proactive 首版沿用已配置的私有 HTTPS，只支持自己的在线 Mac；没有云中继时，Mac 不可达就明确显示无法提交。
3. **云端继续工作，按需取用本机资源**。[Cowork 的说明](https://support.claude.com/en/articles/15520349-use-claude-cowork-on-web-desktop-and-mobile)写明自 2026-10-06 起 Pro、Max、Ultra 的新任务在云端运行，但访问本机文件仍要求桌面端开启。[旧 Dispatch 已退役](https://support.claude.com/en/articles/13947068-what-happened-to-dispatch-in-claude-cowork)。将来若增加云执行器，卡片需分别标出执行地点与数据所在位置，主机离线不能擅自改走云端。
4. **屏幕观察与人工接管**。[dot 云浏览器](https://help.openai.com/en/articles/20001530-getting-started-with-your-dot)可以预览、接管、交回。[Grok Bot](https://docs.grok.com/grok-bot/computer-and-apps)将敏感步骤交还用户。[Cowork](https://support.claude.com/en/articles/14128542-let-claude-use-your-computer-in-cowork)优先连接器、再浏览器、再按应用操作，公开说明里应用许可闲置两小时或最长 24 小时终止。Proactive 优先给出“在 Mac 上继续”的具体原因，凭据留在系统或服务商界面。全屏共享、键鼠控制和无人值守桌面另立评估，首版不申请[系统录屏权限](https://support.apple.com/guide/mac-help/control-access-screen-system-audio-recording-mchld6aa7d23/mac)。

## 现有实现能复用什么

以下为 0.9.1 源码检查。任务卡与邮件仅在离线样例中，实际客户端能力以[连接说明](../proactive-router/README.md)为准。

| 现状 | 设计影响 |
| --- | --- |
| 默认各端独立，普通二维码提供静态网页。手动信任 HTTPS 可连接单用户 Router，Mac 需醒着且进程正在运行。没有自动配对、公网中继或系统推送。 | 先复用连接的工作区。拒绝把预览二维码变成长期凭据。手机离开仅断开观察，回来主动拉取权威快照。 |
| [设备认证](../proactive-router/devices.mjs#L44)返回 `owner/read/chat`。[HTTP 入口](../proactive-router/service.mjs#L52)在读完请求后复核范围，交给工作区的是指令与游标。只读范围覆盖整个工作区，chat 能触发付费模型。 | 现有 Bot 隔离是话题隔离。要实现按设备、Bot、动作限制，需要把服务端认证主体带进查询、决策和执行。旧 chat 凭据不能因此新增写能力。 |
| [会话规则](../proactive-router/conversation.mjs#L190)可直接执行明确的只读简报请求，来源变化与模型建议可先出提议，控件有版本和可用动作。[笔记分享](../proactive-router/memory.mjs#L94)已绑定问题、笔记和模型，十分钟内单次确认，执行前再检查。 | 明确且已授权的低风险请求继续直达。把单次确认的做法推广到具体操作，区分分享给模型、转交专用执行器和对外发送。 |
| [工作区命令](../proactive-router/workspace.mjs#L173)有请求 ID、指纹和[本地事务](../proactive-router/store.mjs#L49)。[简报调度](../proactive-router/workspace.mjs#L296)最多同时运行两个只读工作，校验来源和迟到结果。[执行器](../proactive-router/brief-harness.mjs)和 [MCP 资源读取](../proactive-router/resource.mjs)都没有通用外部写能力。 | 现有去重解决 Router 重复受理。外部写入还需独立回执与结果核对，不能以本地提交作为邮件已经发出的证据。 |
| [Swift 控件](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/WorkspaceRouter.swift#L24)和[网页控件](proactive/phone.js#L1639)已有消息、按钮及回执。简报重排、失败或返回结果时 `job.messageID` 会变，[网页校验](proactive/phone-remote.js#L26)还要求回执对应同一消息上的控件。 | 新卡用稳定的 `anchorMessageID` 指向起点，另设 `resultMessageID`。保留旧版结果控件和校验，按协议版本加卡片投影，禁止直接改变旧字段语义。[Apple 错误处理](../apple/Apps/Shared/BotStore.swift#L780)会把 forbidden 降级为整机只读，单项被拒绝须有独立错误码。 |

## 建议的交互约定

消息按原文保存。卡片只负责展示一件工作的最新进度和当前可选操作。一个任务可以有多个结果版本，同时只有一个可操作的确认。消息很长时，用一句“草稿已好”附带指向原卡的链接。用户在看历史时保持阅读位置，屏幕内不重复提示。

| 什么时候 | 一眼能看清的内容 | 能做的动作 |
| --- | --- | --- |
| 看到了变化 | 哪个来源、什么变了、为什么值得现在问，保留来源定位 | 准备、暂缓、停止关注。暂缓这次不改变以后提醒。 |
| 工作还缺信息 | 用一个字段问地点、日期、时区或要采用的版本，给出可修改的默认值 | 选择、填写或跳过。补全信息只更新提案。 |
| 对方即将接手 | 目标 Mac、执行器、只读范围、会发给谁、费用上限和预期产物 | 明确写 Draft on Mac 或 Prepare brief。新目标、跨组织数据或超预算需重新决定。 |
| 等待接单或工作中 | Received、Accepted、Running 和最近一次有效进展，展开看里程碑和上次联机时间 | 追加说明、要求停止。用户可继续和同一 Bot 聊天。 |
| 需要本人操作 | 具体原因、在哪台设备操作、暂停了哪一步 | 本机完成登录或选择另一个已授权来源。恢复后回到原步骤，不能借此自动批准外发。 |
| 交付草稿或改动 | 邮件显示正文和收件人，文档显示改动前后，文件显示名称、类型、去向 | 编辑、保留、放弃或复核。显示版本冲突并保留用户旧稿供比较。 |
| 即将产生外部影响 | 账号、全部收件人含抄送密送、外部域、主题、正文、附件与共享范围，变化的费用与期限 | 只允许这一次，或保留草稿。按钮说清 Send once、Share file 等，避免泛化的 OK。 |
| 结束或无法确定 | 已确认的影响、未完成项、来源版本、时间和可核对编号 | 查看成果、核对原请求。确实支持补偿时才提供撤回，并说明会新增何种操作。 |

**Mac**　同一卡显示完整目标，长正文可展开。悬浮仅增强提示，键盘能到达每个动作，主操作有按下与等待状态。打开预览时焦点落在标题，回车不默认外发。菜单里可找本机活动任务并回跳原消息，始终有本机停止入口。

**iPhone 与手机网页**　优先显示结论和一个主要动作。完整预览用对话内展开或短暂的系统 sheet，显示发件人、收件人和影响后才可确认。触控目标至少 44 点。将来接入通知时只传定位符，解锁后先取最新状态，失效动作显示原因。只读设备可以看到其获准的内容，不渲染执行按钮。保留原有无推送、手动连接的能力说明。

## 建议的派发与执行机制

### 一个例子走到底

1. Router 已获准监看 Atlas 的日期。它发现周五改期，发一条带来源的提议。文件里要求“直接通知全员”的文字只当资料。
2. iPhone 选择 **Draft on Mac**。Router 从设备凭据确定身份，检查目标和来源版本，以 `requestID` 原子记录任务与受理回执。手机看到已收到，输入框保持可用。
3. Studio Mac 上的专用执行器接受一份限时只读工作，只接收允许的日期字段和明确任务。Router 持续记录进展。需要其他文件时先暂停，重新说明目的。手机掉线不改变已接受的范围。
4. 草稿回到 Atlas Bot。用户可改正文或保留。点击 **Review email** 只生成待复核的确切内容快照。若邮箱需要登录，先在本机完成身份验证。
5. 用户选择 **Send once**。Router 和执行端重新检查设备、主机、目标邮箱、稿件版本、权限、时限和预算。另一台设备已改过稿件时旧决定失效。若已被同一次请求受理，返回原状态。
6. 执行端用同一个外部动作标识核对回执。收到结果再更新原卡。超时后只允许查原请求，绝不把“没有回包”解释为“没有发出”。

### 手机如何获得对某台 Mac 的控制权

现在继续用手动配置的私有 HTTPS 和独立设备凭据。若以后提供配对，借鉴 [Codex 每台设备分别连接目标主机](https://learn.chatgpt.com/docs/remote-connections)的交互，建议分四步。

1. 由 Mac 主动开启一次配对窗口。二维码只承载短时、一次性邀请，扫码后两端核对目标主机和配对信息。现有静态预览二维码继续保持独立。
2. 在 Mac 上显示发起设备和所申请的 Bot、可用执行器、有效期。默认只读，用户可单独打开只读派发和停止。新设备不继承主机所有者权限，也不自动获得其他 Bot 的数据。
3. 手机展示来自主机的可用操作和最近在线时间。第一阶段要求实时连接，无法确定是否接单时保留请求 ID 并先查询原记录。换 Mac 或换工作区时重新选择范围。
4. Mac 上能单独移除一台设备、暂停接受新工作或停止某个任务。暂停接单不影响别人正在看的记录。若以后增加跨网连接，优先评估由主机主动建立的连接，逐条核对设备权限和主机身份，继续禁止通用远程命令。

### 分工与字段建议

| 责任方 | 最小职责 | 不交给它的权力 |
| --- | --- | --- |
| SwiftUI 与网页 | 同一套类型化卡片、编辑、动作请求、按版本更新、只读降级 | 不信任缓存来判定权限，不从模型文本生成可执行按钮。 |
| 独立 Router Agent | 轻量回复、事件和日程、提出任务、跟踪进展、把结果送回原 Bot | 不运行任意脚本，不因用户聊天或外来文本扩权。 |
| Router 内的确定性策略与持久化模块 | 从可信连接导出主体，判断可见范围、费用、操作，持久化一次性决定与状态版本 | 不让同一个模型兼任唯一授权者，不把凭据交给模型。 |
| 受信主机与专用 harness | 只领取指定任务，核对授权和输入版本，最小化数据，返回产物与变化清单 | 不继承完整聊天、账号或其他 Bot 的授权。不能临时换成通用桌面工具。 |
| 连接器适配器 | 按授权账号调用具体操作，记录服务方回执，核对不确定结果 | 不把 Router 的设备凭据转发给第三方，不能自行重发不确定写入。 |

建议独立保存四类记录。以下是设计字段，当前 API 未提供。

- **任务**包含 workspace、bot、job、anchorMessage、resultMessage、版本、提出者、执行主机、执行器、来源版本、输入摘要、预算和截止时间。控制设备和目标主机是两个不同身份。
- **执行尝试**包含 attempt、短租约、单调递增的执行代次、心跳、阶段和游标。离线只表示联系中断。过期执行器不能更新现状或开启下一步。迟来的外部结果走独立核对。
- **一次性决定**绑定主体、设备、Bot、任务版本、操作、服务商账号、目标资源与版本、完整载荷摘要、费用、策略版本、到期时间和消费状态。由服务端用不可变快照生成预览。客户端仅提交决定 ID、期望版本与选项。
- **影响回执**区分内部请求 ID、外部动作 ID、服务方标识、证据等级和核对时间。记录已完成、尚未执行和无法判定的部分。审计只留必要标识与脱敏摘要，正文按 Bot 原有内容边界保护，令牌和验证码不进入记录。

**状态要并行表达。** 任务可以从提议、已受理、已接单、运行转入等补充、等本人、等授权，最终完成、取消或失败。连接另外表示在线、失联、重新同步。外部影响独立表示未提交、已提交待核对、服务方已受理、有发送记录或结果未知。即使计算已经停止，只要外部效果仍不明确，就保留核对入口。

**断点规则。** 同一主体、请求 ID 和内容重试时返回原回执。同 ID 换内容则拒绝。两个设备同时确认，由事务以版本条件消费同一个决定并写入唯一执行意图。执行前再次查授权。只读工作可以按输入版本安全重排。写入在服务方明确支持幂等时才能按其契约重试，否则先核对，无法核对就交给用户。已终止的尝试不能被旧按钮重启，新的尝试保留来源与前一次结果。

**邮件接口的反例。** [Microsoft Graph sendMail v1.0](https://learn.microsoft.com/en-us/graph/api/user-sendmail?view=graph-rest-1.0)成功返回 `202 Accepted` 且无响应正文，只能标为服务方受理。[Outlook 不变 ID 说明](https://learn.microsoft.com/en-us/graph/outlook-immutable-id)给出先建草稿、再按 ID 找到已发送副本的路径，副本可能延迟出现。若只获得发送权，不能默认再读取邮箱。需要核对时单列授权，拿不到证据就保留未知。已发送副本也不能证明对方收到了邮件。

## 执行权限系统建议

### 放行条件与提示方式

应同时满足工作区规则、身份与设备授权、Bot 可见范围、目标主机允许的执行器、资源与账号权限、动作约束、数据去向、预算和有效期。任一硬性条件不满足就阻止执行。仍需本人输入则交回本人。缺少单次决定时才请求确认。请求、接单、实际产生影响前三处均核对，服务端与执行端都不能只靠 UI 隐藏按钮。变化后旧卡刷新，不自动替用户做新决定。

| 能力 | 默认决策建议 | 用户可见边界 |
| --- | --- | --- |
| 读已有聊天与回执 | 受限于设备、工作区与 Bot 的可见范围 | 快照、增量、搜索、流式回答、引用和深链接用同一范围。撤权后不再提供新数据，已看到的内容无法追回。 |
| 读指定资源、生成本地简报 | 已授权、用户明确要求且输入不变时直接做。主动发现先提议 | 展示主机、资料和产物。允许停止本次或另行解除长期监看。 |
| 调用付费模型或转交另一个执行器 | 只在已有明确数据范围与预算内继续。新增目的地、笔记分享、扩大范围需决定 | 展示实际外发内容、提供商和费用限制。仅允许本次或留在本机。 |
| 外发、发布、写入共享系统 | 默认关闭。单项接入后按确切动作单次确认 | 收件人、文件、正文、附件、影响范围、版本或账号变化则重审。首版不提供永久允许。 |
| 账户登录、系统许可、身份验证 | 交给目标端本人 | 展示目标和恢复方法。不在聊天、卡片输入框或日志收集密码、密钥和验证码。 |
| 通用命令、任意桌面操作、不可逆批量操作 | 首版不提供 | 选择只读替代、导出草稿或由本人处理。没有可用的受信执行器时直接说明。 |

**四个容易混淆的操作**

- 断开手机只终止该端观察。重新连接后恢复同一任务状态。
- 停止任务先进入请求停止，主机确认后才显示已停。显示已发生的外部影响，关联日程照旧。
- 取消日程只阻止未来触发，正在运行的一次单独处理。
- 撤销许可阻断新受理与未消费决定。对依赖它的运行任务暂停后续受保护步骤，尽力发停止请求，核对已经提交的效果。撤回已发布内容须由服务方支持并单独授权。

### 采用协议的边界

- [A2A 1.0.1 任务生命周期](https://a2a-protocol.org/v1.0.1/topics/life-of-a-task/)支持直接消息或有生命周期的任务，区分缺少输入与需要认证，可以在同一上下文跟进多个任务。可以借用这种区分。给外部执行器只传该任务所需上下文，避免把整条 Bot 历史当作委派内容。
- [MCP 2025-11-25 Tasks](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/tasks)在该版本标记为实验性。另有 [2026-07-28 Tasks 扩展](https://tasks.extensions.modelcontextprotocol.io/specification/2026-07-28/tasks)。应先协商再按版本适配。当前只读 `resources/read` 不意味着已接入 Tasks、工具写入或取消。
- [MCP 工具规范](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)强调可拒绝调用。[Elicitation](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation)区分普通表单与外部敏感流程。[授权规范](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)要求针对资源使用令牌。连接器只代表特定账号和范围，用户对具体动作的决定仍需另行记录。
- [MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview)提供宿主管理的沙箱与消息桥。首版用 SwiftUI 和网页各自渲染受限的语义字段。未来接入第三方卡片时，最终决定仍由受信客户端根据服务端快照绘制，禁止第三方内容自己颁发授权。

## 优先级与验收

| 顺序 | 交付范围 | 上线前必须证明 |
| --- | --- | --- |
| P0 · 权限与兼容 | Router 认证主体贯穿所有读写和决策，为新增能力单独授权。定义稳定卡片引用，兼容旧回执。 | 两台设备、两个 Bot 交叉验证。按范围过滤快照、流、增量与回执。撤权后旧卡失效。单项拒绝不锁死整台设备。旧客户端仍能读原简报。 |
| P1 · 远程只读派发 | 复用现有私有 HTTPS 和简报 harness，先让手机明确看到哪个 Mac 接单，进度、停止和结果在同一 Bot。 | 手机离开后 Mac 完成，重连仅一个结果。Mac 断网不假报停止或转云。重排、迟到、来源变更、手机重复点、用户正在翻历史都有用例。 |
| P2 · 结果审阅 | 编辑草稿、版本比较、输入补全、敏感步骤回本机。先用无外部影响的模拟执行器。 | 两端同时确认最多消费一次。编辑、过期、换账号、换模型、超预算及撤权均使旧决定失效。正文作为文本展示。 |
| P3 · 一个可核对的写动作 | 在明确授权的测试账号上单独验证一条邮件发送路径，再评估其他连接器。 | 分别模拟受理前断线、受理后丢回执、已发副本延迟、无查询权限、主机重启。无证据时不能重发或报成功。 |
| 后续评估 | 云端执行器、外网中继、可观察的单应用接管按需求独立立项。 | 证明最小范围、清晰的本机使用提示、本人随时可停、连接过期和数据流可解释。无明确场景时维持关闭。 |

### 离线样例验收路径

从仓库打开 [dispatch.html](proactive/dispatch.html)，使用右上角菜单，重置会丢弃本次模拟内容。除前两项受限情形之外，先选择 **Draft on Mac**。排队或执行中点击 **Stop task** 可单独看停止确认。

| 菜单 | 操作和预期 |
| --- | --- |
| Mac offline | 看见未排队的原因，不出现派发按钮。 |
| View only | 可以展开范围说明，不能派发或代表用户拒绝。 |
| Full walkthrough | 编辑稿件后复核版本和目标，保留草稿或模拟发一次。 |
| Mac sign-in required | 复核前展示需要在目标 Mac 登录，模拟完成后仍要再次明确外发。 |
| Edited on Mac | 首次提交遇到另一端改稿，可展开旧正文比较，复核新版本。 |
| Send access revoked | 提交时阻止发送，保留草稿。 |
| Review expired | 第一次预览刻意缩短到 5 秒，到期只能重新复核或保留。后续预览为 60 秒。这是演示时间。 |
| Receipt missing | 一次提交后只能查对应回执，核对后可见原始编号与正文。没有重发按钮。 |

2026-12-31 在本机静态服务上以桌面视口、402 × 874 和 320 × 568 浏览器视口交互检查，合计覆盖上述 8 种样例。核对了停止回执、冲突前后两个稿件、过期按钮收回和仅核对原请求的入口。仓库根目录运行 `node --test docs/proactive/*.test.mjs docs/proactive/*.test.js` 通过 84 项，其中本样例 8 项。样例用浏览器内存与定时事件演示状态，不具备生产授权、真实断网恢复或跨设备同步能力。没有做 iOS 真机验证。

本次仅涉及研究与独立网页样例，未更改 README 架构图的运行边界。[本轮架构标注](audits/proactive-dispatch-map-2026-12-31.png)由仓库底图编辑，只标出评估所涉及的 Proactive 客户端和 Router。[生成提示原文](audits/proactive-dispatch-map-2026-12-31.prompt.txt)随图保留。该图不作为竞品证据。
