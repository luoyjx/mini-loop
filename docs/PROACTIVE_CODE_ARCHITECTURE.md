# Proactive Agent 代码模块规划

## 摘要

Proactive 0.9.0 用独立的 Bot 标识贯穿选择、草稿、消息顺序和历史查询。每个 Bot 只有一条可持续追加的对话。默认使用本地模式。可选连接模式由独立 Router 持有共享历史、定时检查和异步简报任务。模型回复默认关闭，按 Bot 启用。

## 0.9.0 在独立 Router 上落实的模块

桌面端和手机连接页只显示原 Bot 的历史、证据和可操作消息。`proactive-router/` 的 Node 进程继续拥有工作区、截止时间与接单权。下文早期 Go 方案描述的是另一条宿主演进路径。本版没有启动 Go 服务，也不要求 mini-loop 会话常驻。

| 新增模块 | 负责什么 | 如何检查 |
| --- | --- | --- |
| [routines](../proactive-router/routines.mjs) 和 [routine-time](../proactive-router/routine-time.mjs) | 把例程、会议与静默时段换算为绝对时刻。按原排期日去重。机器恢复后合并错过的周期，重新校验来源 | [跨时区与恢复](../proactive-router/routines.test.mjs) |
| [memory](../proactive-router/memory.mjs) | 按当前 Bot 的用户原话管理笔记、偏好、纠正和遗忘。临时授权绑定问题、来源序号和内容、服务商、密钥生效范围与十分钟时限 | [拒绝过期授权和撤销在途分享](../proactive-router/memory.test.mjs) |
| [resource](../proactive-router/resource.mjs) 和 [threshold](../proactive-router/threshold.mjs) | 通过 MCP 只读指定文本。美元阈值独立作用于获准的本机文件。读取、撤权、事件去重和简报回执沿用原流程 | [MCP 回环](../proactive-router/resource.test.mjs)和[连续报价](../proactive-router/threshold.test.mjs) |
| [devices](../proactive-router/devices.mjs) 和 [service](../proactive-router/service.mjs) | 单用户工作区按设备签发只读或聊天授权，独立失效。读完命令体后再检查权限。已撤销的设备不能继续拉取生成片段 | [权限与传输](../proactive-router/delivery.test.mjs) |
| [WorkspaceRouter](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/WorkspaceRouter.swift)、[RouterHistory](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterHistory.swift) 和[手机适配器](proactive/phone-remote.js) | 核对工作区、版本、原长度、追加数量和引用范围。坏增量只补读，不重发写入。用已提交消息的请求标识核对丢失的回执 | [Swift 增量与草稿](../apple/Packages/ProactiveKit/Tests/ProactiveDomainTests/RouterDeltaTests.swift) |
| [launchd](../proactive-router/launchd.mjs) | 由本机用户显式注册登录启动。沿用单一工作区和回环端口。默认关闭 | [配置与冲突测试](../proactive-router/launchd.test.mjs) |

### 传输和恢复

客户端附带 `X-Proactive-Base`。宿主只缓存最近 64 个已返回版本的 Bot 消息条数，返回所有 Bot 的新顺序、控制项、例程状态和新消息。绝对序号使跨页引用继续有效。旧版本、冷启动和游标过期均可读全量。SQLite 仍以整份状态提交，网络传输的改善不能外推到落盘开销。参见[一万条消息的测量](audits/proactive-complete-2026-12-31.md)。

### 同一 Bot 中的资料边界

文件和 MCP 内容仅供已授权的本地观察与只读简报。定时简报还要核对本进程的成功读取记录。一次性模型提问只带预览过的内容与问题。旧回答引用原文，后续检索按新记忆状态重新计算。忘记一条笔记会连同被它替换的旧版本停止参与检索，历史原文和已交付的成果保留。

## 0.7.0 模型调用与 0.8.0 的意图判断

| 模块 | 输入、结果与权限 |
| --- | --- |
| [RouterModelOptions](../apple/Apps/Shared/RouterModelOptions.swift)、[RouterKeyEditor](../apple/Apps/Shared/RouterKeyEditor.swift) 和 [RouterModelSettings](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterModelSettings.swift) | 本机 Mac 连接自己的服务后可编辑单个密钥、默认模型、每日预算和输出限制。[RouterPrivateFile](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterPrivateFile.swift) 负责检查文件、检测外部修改和私有写入。 |
| [RouterModels](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterModels.swift) 和[连接页](proactive/phone-remote.js) | 客户端读取已配置状态、当前选择、费用与进度。可切换当前 Bot。HTTP 不提供读写密钥的接口。 |
| [intelligence](../proactive-router/intelligence.mjs) 和 [conversation](../proactive-router/conversation.mjs) | 先识别明确的办公指令，保留原文。普通问题才进入模型分支。只接受对应用户原话中完整片段的简报或跟进建议，用户点选后由既有规则处理。 |
| [model-settings](../proactive-router/model-settings.mjs) 和 [model-runtime](../proactive-router/model-runtime.mjs) | 检查本机配置，核对实际服务商，在发起请求前持久化预算预留。每个 Bot 最多五个未完成请求，串行执行。工作区允许三个 Bot 同时生成。 |
| [providers/index](../proactive-router/providers/index.mjs) 和 [stream](../proactive-router/providers/stream.mjs) | 服务商、模型、HTTPS 端点与请求参数固定。共用五家的 Chat Completions 格式，Claude 使用 Messages。只输出正文、用量和完成状态。 |

### 从发送到落盘

1. 客户端随消息发送 `expectedProvider`。选择过期或旧客户端缺少云端意图时，不把消息静默交给其他模型。普通提问先和请求回执一起落库。模型不阻塞本地指令或独立的简报进程。
2. 只携带新问题及同一 Bot、同一模型配置生效期间至多四组已完成的普通问答。加入旧问答前按 UTF-8 计算系统指令与问题的累计长度，上限 12,000 字节。新问题始终保留。更换实际服务商或密钥即停止旧任务，重设可用上下文。原历史可继续阅读。
3. 服务端只向选定端点请求一次。客户端有生成任务时，通过已认证的 `GET /v1/streams` 读取累计正文。片段只留在内存。完成时将正式回复与费用结算一起写入 SQLite。插入其他消息后，迟到的回复附上原问题摘要。
4. 掉线重连可重新读取片段或最终消息。提交失败只重试本地写入。重启后无法判明是否已计费时保留预估费用，由用户决定是否再次发起。只读简报的恢复策略见下节。

[费用与协议](../proactive-router/providers/README.md) · [六家适配与故障注入记录](audits/proactive-models-2026-12-30.md)

## 0.6.0 连接模式的实际模块

| 入口 | 归属与约束 |
| --- | --- |
| [RouterForm](../apple/Apps/Shared/RouterForm.swift) 与 [RouterProjectFiles](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterProjectFiles.swift) | Mac 可读本机连接文件或手动连接 HTTPS。只有前者能用系统文件选择器增删只读授权。修改前再核对工作区连接，原子替换权限为 0600 的清单。 |
| [WorkspaceRouter](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/WorkspaceRouter.swift)、[RouterHistory](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/RouterHistory.swift) 与 [手机网页适配器](proactive/phone-remote.js) | 使用服务返回的 Bot 顺序、消息、引用和按钮。显示中的 Bot、草稿和阅读位置保留在各端。网页适配器只在 Router 提供的连接页启用。 |
| [service](../proactive-router/service.mjs) 与 [store](../proactive-router/store.mjs) | 同一进程可监听本机 HTTP 和显式配置的 HTTPS。用私有目录、令牌和独占 SQLite 连接隔离工作区。写命令与请求回执同一事务提交。 |
| [conversation](../proactive-router/conversation.mjs) 与 [workspace](../proactive-router/workspace.mjs) | Router 复用手机网页中的纯对话规则，持有唯一闹钟、跟踪状态、授权绑定和任务尝试号。承诺与交付按 Bot ID 生效。原工作区和新工作区之间没有自动迁移。 |
| [source](../proactive-router/source.mjs) 与 [brief-harness](../proactive-router/brief-harness.mjs) | 固定单文件，验证大小、文件类型、身份和修改时间。用内容摘要比较快照。只在任务需要时通过标准输入交给独立的[简报进程](../proactive-router/brief-worker.mjs)。 |

### 一次联网发送与恢复

1. 客户端发送 `workspaceID`、`requestID`、操作及对应 Bot。交互按钮另带记录版本与原消息位置。请求重放复用已提交的结果，返回当前视图。旧版本、错误工作区、同一 ID 改参数均拒绝。写失败保留草稿。
2. 聊天与委派接单可立即提交。服务在本地进程中安排最近的截止时刻，启动时先补查。已接单的只读工作独立执行，最多两个并发。失败、等待补充、取消和完成在同一对话可区分。运行中断可重试执行，交付前按原 Bot、任务、尝试和当前输入校验。该机制只适用于无外部写入的简报任务。
3. 服务有活动跟踪时约每三秒读取一次。相同内容不发消息，普通变化只更新游标，重要变化生成可拒绝的提议。编辑器保存时若文件暂时不可读，等待 60 毫秒并复核权限后只重试一次。持续失败暂停并明确告知。停止跟踪、替换授权或文件内容更新都会令旧提议失效。
4. 活动客户端约每两秒查询修订号。未变化只返回 204，有变化时返回完整对话快照，排除本机路径、原始文件游标与静默对比基线。用户已看到的摘录会保留。服务端写入会序列化完整工作区。原有万条消息测试仅衡量本机存储和界面，不代表网络吞吐。

[启动和权限约定](../proactive-router/README.md) · [端到端验证](audits/proactive-router-2026-12-30.md)

## 当前代码入口与本地模式

| 模块 | 职责 |
| --- | --- |
| [WorkspaceView](../apple/Apps/Shared/WorkspaceView.swift) | 两栏或单栏导航，复用名称表单创建或重命名 Bot |
| [ChatView](../apple/Apps/Shared/ChatView.swift) | 当前 Bot 的消息、分页与行内查找，高亮命中原文，发送时绑定 Bot 标识 |
| [BotStore](../apple/Apps/Shared/BotStore.swift) | 恢复上次选择和草稿，限制分页窗口，切换时取消查找，拒绝旧输入框的迟到事件 |
| [BotFollowUp](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotFollowUp.swift) | 仅解析新发送的指令，限定美式时间表达，验证跟进状态与用户操作 |
| [BotArchive](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift) | 持久化 Bot、消息、草稿和当前选择，首次导入旧版主对话 |
| [BotDatabase](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotDatabase.swift) | 系统 SQLite 连接、参数绑定、写事务和可取消的只读查找 |
| [BotReply](../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotReply.swift) | 按需读取首条、末条或当前 Bot 的显式记录，按事项和记录类型应用已接受的日期或负责人更正 |
| [手机网页](proactive/phone.js) | 独立的 Bot 状态、旧样例读取、浏览器本地保存及同源标签页变动处理 |

### 一次发送

1. 从输入框捕获 Bot 标识，核对它仍然被选中。名称经过规范化并检查重复。数据库查询只用标识选择对应历史。
2. 在同一写事务内获取需要的上下文，生成规则回复，顺序写入两条消息并清空当前 Bot 草稿。写入失败则回滚，其他 Bot 不变。
3. 当前窗口已包含末尾时直接追加。若仍有更晚的消息，Apple 端先备好最后 58 条，写入成功后与新一轮合并显示。发送和跳至最新使用单独的滚动请求，向后翻页不会强制回到底部。

### 本地约定如何回到原 Bot

1. **识别与保存**　`FollowUpCommand.parse` 和 `followUpReply` 只运行在新发送路径。使用原回执消息序号作为约定 ID。等待语句生成 `offered`，没有截止时间。明确指令或用户选定时间后进入 `scheduled`。改期、取消、完成和延后均需核对 Bot、当前按钮所在消息与原快照。
2. **按需唤醒**　`BotStore` 只持有一个最近截止时间的可取消任务。网页 `armFollowUps` 只保留一个计时器。待排期为空时不轮询。最长一次休眠 60 秒，以便调整设备时间后恢复。打开和重新活跃时重新判定。导入和回放消息均不执行时间指令。
3. **事务投递**　`bot_follow_ups` 按需创建，以部分索引查找可执行项。`deliverDue` 在写事务里再次查询，按到期时间与 ID 顺序处理。同一批次里每个 Bot 只折叠一次笔记。普通提醒写一条消息。简报写消息和 `bot_brief_sources` 的有序原文序号。两者都将控制点转到新消息，保留原始时间线、草稿、选择和读点。失败回滚后可重试。
4. **检查与通知分开**　只有指定 `if anything changes` 的简报才在创建时存可见文本基线。比较一致标记 `unchanged`，无新消息，无 Bot 活动更新时间。改期保留基线，取消或执行清除基线。`delivered` 可以 `done` 或明确延后 15 分钟。已送达简报再次延后按最新信息重发。原引用不随新更正改变。
5. **网页多标签页**　`changeHistory` 先协调写者，重新加载最新快照。`deliverFollowUps` 仅改候选副本，`save` 成功后才呈现。静默完成也需要写状态。`followUps` 引用消息的绝对下标，`briefSources` 保存当时引用的位置。定时写入继承上次主动选择的 Bot。只追加 `followUpDelivery` 消息时，保留旧页面引用对象、草稿和阅读位置。浏览器没有写入协调能力时仍可能发生竞争。

[交互和边界](PROACTIVE_CAPABILITIES.md) · [实测与限制](audits/proactive-followup-2026-12-30.md)

### 按项目找回早期笔记

- `What do you remember about Atlas?` 触发 `BotReply.MemoryKey.topic` 或网页对应的 `memoryQuestion` 分支。两端将大小写与 Unicode 组合形式归一，按非字母数字分词，查找完整的连续词组。`one page brief` 能匹配 `one-page brief`，`Atlas` 不匹配 `AtlasX`。普通聊天不会被自动收录。
- 保存的每条笔记保留正文和来源位置。更正同一事项的日期或负责人会替换其当前内容，原消息不变。查询沿写入顺序倒查，跳过已被替代的版本，遇到第四条匹配就停，返回前三条和省略提示。普通笔记保留原文，不推断语义上的替代关系。原有无主题的总览仍按最初保存次序列出。
- Apple 复用按 Bot 和消息序号组织的 SQLite 笔记索引。网页在内存中按当前 Bot 的消息顺序重建，分词结果仅在本次处理时复用。未引入搜索服务、新表、同步或外部调用。见[查询与原文对照](audits/proactive-recall-2026-12-30.md)。

### 当前 Bot 的全文查找

- **范围**　Find in chat 按存档中的原文匹配，结果包含普通消息、历史回复与已被更正的旧说法。只折叠 ASCII 英文字母大小写，忽略查找词首尾空白。标点按字面处理。欢迎语使用当前名称。每条消息只返回一次，展开的来源不重复计数。跳转到结果时从最新开始，高亮首处命中。
- **Swift**　`BotStore` 延迟 110 毫秒发起查找。只有可发送的 `MessageSearch` 值、Bot ID 和查找词交给后台任务。它按路径打开独立的只读 SQLite 连接，用绑定参数、`instr` 和 `lower` 查询该 Bot 的有序序号。切换 Bot、关闭、翻页、发送或改变查找词时取消旧任务，SQLite 进度回调也检查取消。返回主线程后再核对取消状态和 Bot 标识。跨页复用 `messagePage`。超高气泡用同宽文字测量命中所在位置，调整滚动锚点。
- **网页**　`findMessages` 按倒序遍历当前 Bot 的消息并记录下标和命中区间。输入时合并 100 毫秒内的修改，输入法选词结束后再查找。目标在窗口外时先移动渲染范围，再把 `mark` 元素滚入视口。成功发送、切换 Bot 或查看来源会收起查找。
- **开销**　两端均扫描该 Bot 的历史，结果占用随匹配条数增长。未建立持久全文索引，不给其他 Bot、外部服务或 Router 发送查找词。见[查找、分页和恢复实测](audits/proactive-find-2026-12-30.md)。

### 草稿和发送上限

- [输入对比](audits/proactive-input-2026-12-30.md)显示，网页原来的 `maxlength` 在应用收到输入事件前就丢掉长简报的结尾。0.4.6 允许输入全文，在检查可发送状态和实际发送时分别校验。草稿仍然随 Bot 保存在本机。网页存储不可用时显示本页暂存提示。
- `BotArchive.messageLimitUTF16` 和网页 `messageLimit` 均为 4,000。用未修剪的原文计量，Swift 读取 `utf16.count`，JavaScript 读取 `length`。两端均按超出量显示提示。较长的 emoji 可能占用多个单位。无效草稿不追加消息，也不清空输入框。
- Mac 的 `composerAcceptsReturn` 检查当前编辑器的标记文字和修饰键。网页的 `isSendKey` 排除输入法组合期、键码 229、已被处理的按键和修饰键，按住回车不重复提交。iOS 原生端保持原有多行编辑与点击发送。

### 重开后接着输入

- Mac 的 `Composer` 只在首次获得焦点时检查当前 Bot 的编辑器。若系统全选了恢复的草稿，`resumeDraft` 将插入位置移到 UTF-16 文末。保留输入法标记、部分选区和之后的手动选择。
- 手机网页的 `draftStore` 用 `proactive:phone:draft:v1:<id>` 单独保存文字与版本。空字符串也能覆盖旧草稿。旧的 v1 内联草稿保留到该 Bot 开始编辑。正文输入不序列化主历史。支持 `field-sizing: content` 的浏览器自行调整高度，旧版保留测量方式。
- 不同标签页修改同一份草稿，或共享存储空间不足时，优先把本页副本写入 `sessionStorage` 并提示。该副本可跨刷新，关闭标签页会丢失。运行中两处都写不进去时，保留本页输入与最后一次成功写入的版本，并提示保持页面打开。此时刷新可能丢失还没写入的文字。如果启动时完全无法使用存储，演示会提示仅在本页运行。
- 发送前先对候选状态追加两条消息。主历史成功写入后，才发布这轮消息并按版本清理草稿。新用户消息的 `sentDraft` 和可选 `replacedDraft` 标记已消费的草稿版本。每份草稿带有编辑时的消息总数，只需检查此后追加的消息。后台标签页错过多次发送，也不会因最新版本已改变而恢复早先发过的草稿。写入失败保留输入。写入结束后清理已有的草稿副本，清理失败也可依靠发送回执识别已消费的版本。

### 网页主记录的写入顺序

- `changeHistory` 让初始化、创建、改名和发送共用一条同源写入队列。在回调里重新读取主记录，比对草稿版本和输入，随后同步生成回复和写入。等待期间改写内容、切到别的 Bot 或同一草稿已在别处发送时，原请求失效。另一页先改了名字时，保留输入并要求再次保存。创建时跳过已占用的 Bot ID。
- 优先使用 [Web Locks](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API)。局域网普通 HTTP 下可使用 [IndexedDB 同作用域读写事务](https://www.w3.org/TR/IndexedDB-3/#transaction-scheduling)。`proactive:phone:bots:v1:coordination` 中的 `writers` 是空对象库。只用一次 `count()` 的成功回调按序执行同步操作。对话仍保存在 `localStorage`。没有把两种存储合并成一个事务。
- 两种机制都不可用时仍在序列化后检查主记录是否改变。旧版网页或没有协调机制的页面同时写入仍有丢失更新的风险，见 [HTML 存储规范](https://html.spec.whatwg.org/multipage/webstorage.html#introduction)。输入草稿和阅读位置单独写入。另一个 Bot 的变动不应触发当前时间线重建，`retainConversation` 核对每条消息并保留原来的对象，供引用精确返回。

### 项目交接后核对负责人

[0.4.5 的实测](audits/proactive-owners-2026-12-30.md)覆盖同名事项的日期、负责人和工作交接。先用 Bot ID 限定消息范围，再用记录类型和规范化的事项名匹配。例如 “Who owns the release date?” 与 “When is the release date?” 读取两个独立值。

- `BotReply.MemoryKey` 区分 `owner` 与 `date`。网页的 `memoryQuestion` 做相同区分。支持单个名字加 “owns” 或 “is responsible for”。姓名格式、事项名和英文问句都受本地规则限制。系统不从审批、审核或模糊指代推断负责人。
- `Remember that` 确立记录。已有记录可通过 “Actually, …” 或 “Correction: …” 更正，重复明确保存也能更新。新的值占用原摘要位置，来源改为最新被采纳的那条用户消息。交接前的回答仍指向旧记录。
- 在 Apple 端，成功更正仍用现有笔记索引。网页为成功的负责人更正追加 `ownerCorrection: true`，已有 `dateCorrection` 继续有效。旧版普通聊天不会在升级后变成更正。未增加数据库表、用户入口或外部写入。

### 同一 Bot 内更正已记下的日期

[0.4.3 的实测](audits/proactive-corrections-2026-12-30.md)区分两个问题。问发布日期时返回最新有效值，问第一条消息时返回原文。两项查询都使用当前 Bot 的稳定 ID。

- `BotArchive.send` 复用 `messages(bot, seq) WHERE note = 1` 索引。只有明确的记忆指令和已匹配的更正进入索引。更正和回复随当前事务追加，无需新表或迁移。网页在用户消息上添加可选的 `dateCorrection: true`，旧版普通对话不会被当成新指令。
- `BotReply` 和网页按追加顺序读取记录。首次出现的日期名称决定它在摘要中的位置，后续同名值只替换该位置的内容。名称忽略大小写、重复空格和前置 the。其他笔记仍按原顺序列出。无需先加载旧消息页。
- 明确记下日期后，用户可以用 “Actually, …” 或 “Correction: …” 指定同名日期。只处理英文月份全称和日，可带四位年份。缺少原记录会提示先明确保存。规则不推断代词、相对日期或跨项目同义词，也不会自动理解任意事实。

### 从引用查看上下文并返回

- [156 条消息的往返测试](audits/proactive-context-2026-12-30.md)验证了原话早于首屏、引用它的回答之后又有新消息的情况。选择 **View in chat** 后，原消息出现描边，输入框上方显示 **Back to answer**。返回时保留已展开的引用及草稿，不改变消息顺序或保存内容。
- Apple 的 `BotStore.viewInChat` 先核对当前 Bot、展开的回答及来源。若原话超出已加载范围，`messagePage(for:around:limit:)` 直接读取目标附近至多 60 条。确认目标存在后再替换窗口。返回时若回答已不在窗口内，同样直接定位。临时 `SourceVisit` 绑定来源与回答的序号，并区分重复点击。SwiftUI 按序号定位，陈旧的返回请求不生效。
- 网页 `readingPositions` 在点击时核对来源对象在本 Bot 消息数组中的位置，保留原话与回答的绝对下标。即便已移除旧气泡，也可重新渲染对应区间，回到原回答并展开引用。改变视口时保留仍在看的原话，用户主动滚走后不强制拉回。重复内容或同一秒内的多次写入不靠文字和时间戳区分。网页支持在输入框、弹窗与选词状态之外按 Escape 返回。
- 切换 Bot、收起或改看另一条引用、发送消息会结束这次跳转。临时返回目标不写入 SQLite 或网页存储。重启或刷新只恢复阅读位置，不重建引用跳转。

### 不离开当前消息核对来源

[0.4.4 的实测](audits/proactive-sources-2026-12-30.md)覆盖旧来源跨页、同值再次更正和 Bot 改名后重开。检索单位是一次提问和紧接着的回答。只显示能够用当时的记录重新得到相同回答的来源。

1. `BotArchive.messages` 多读前一条消息，以便识别恰好在页首的回答。有日期、负责人或项目笔记问题的页最多额外查询一次同一 Bot 的早期笔记，按序号依次处理到每次提问之前。返回页的条数不变。没有新增数据库字段或复制聊天记录。
2. 新回答由 `BotReply.response` 同时返回正文与本次使用的笔记下标，`send` 直接映射为来源。读取旧回答时依照原先的时序重建。每次重放中复用一次编译的语法规则，缺少必要词组的普通笔记跳过完整匹配。
3. `BotReply.Memory` 将笔记在摘要中的位置与最后一次写入的位置分开保存。重算的答案与已存文本一致时，`BotMessage.sources` 依回答次序提供相应用户消息的序号、原文和时间。使用当时的记录，避免事后更正改写旧回答的引用。
4. 网页 `memorySources` 先检查当前区间有没有需要引用的回答，有才重放同一 Bot 在此之前的记录。页首回答可以读取上一页的提问。显示引用不重写历史。Apple 端的 `BotStore` 记录当前展开的回答 ID。两端切换 Bot 或发送新消息时都会收起引用。
5. 普通聊天、无匹配项的问答和无主题的总览不显示来源。单条引用显示 **Show source**，多条引用显示数量，每次只展开一条回答。仅查询本 Bot 明确保存或确认更正过的记录。

### 恢复阅读位置

[0.4.2 的实测](audits/proactive-reading-2026-12-30.md)覆盖了切换 Bot。[0.4.9 的复测](audits/proactive-resume-2026-12-30.md)覆盖 144 条消息、两次 Mac 进程启动和网页刷新。距底部超过 48 pt（网页为 48 CSS px）时保留位置。两端都合并 180 毫秒内的滚动变化，不复制原文。

- **Apple**　`BotArchive` 在首次保存有效位置时给原有 v1 SQLite 增加可选的 `reading_positions(bot, seq)` 表。保存和读取均核对序号属于该 Bot。仅打开旧存档不需要建表。位置更新不改变活动时间、草稿或历史。
- **恢复与清除**　`BotStore` 启动时按当前 Bot 读到对应消息所在页，用现有 SwiftUI 顶部定位恢复。切换、离开活跃状态和 Mac 正常退出时提交待保存的位置。回到底部会立即清除，成功发送在同一事务里清除该 Bot 的位置和草稿，并取消延迟写入。
- **手机网页**　`readingPositions` 用二分查找定位首个可见气泡。每个 Bot 用独立的 `proactive:phone:reading:v1:<id>` 键保存下标、相对偏移和消息总数。回到列表、页面隐藏或离开时保存。展开的长引文占满屏幕时，重开定位到所属回答。写入前比对当前对话版本，避免用旧标签页的数据覆盖新记录。无法读取、数量不符或无效下标会回到末尾。网页与 Apple 存储彼此独立。
- **网页切换**　同源存储里的 `proactive:phone:selection:v1` 只保存 Bot 标识及当时的 `historyRevision`。切换时仍核对主记录，避免覆盖其他标签页的更新。重开时检查版本和 Bot 是否存在。旧记录的版本按空值处理。创建、改名或发送一旦写入成功，主记录换用新版本与当时的选择，旧选择自动失效。上一版网页仍能读到主记录中的历史。
- **原生分页**　SQLite 使用现有 `(bot, seq)` 索引找出锚点后的局部上界，再逆序读取一页和少量边界行。查询不从对话末尾一路回溯。每次最多取 60 行，正反向翻页都只保留最近加载的 180 行。丢弃远端行时更新边界标志。跳至最新或成功发送后至多保留末尾 60 行。引用或回答离开窗口后也能凭序号重新定位。
- **网页渲染**　`historyRange` 计算至多 180 条的区间。接近边缘时补入缺少的消息并移除远端节点。保留重叠节点、当前气泡的屏幕位置和原始下标。只有到达整段对话末尾才清掉阅读位置。
- **限制**　Apple 恢复到同一条消息，网页还会尝试还原偏移。强制终止可能丢失尚未写入的滚动。网页启动仍解析完整 JSON，发送、创建、改名、变更约定或处理到期事项时仍保存主记录。包含记忆问题的页可能需要重放早期笔记。见[一万条消息的实测](audits/proactive-scale-2026-12-30.md)。

### 只变更显示名

聊天顶部以当前 Bot 的固定 ID 打开名称表单。保存时 `BotStore` 拒绝已切换的目标，`BotArchive.rename` 在写事务里校验占用情况，只更新 `bots.name` 和 `name_key`。允许仅改变大小写。选中项、活动时间、消息、草稿和记忆查询的键保持原值。SwiftUI 使用同一 ID 继续展示已加载的消息，网页直接更新标题、头像和辅助功能标签。系统的初始问候按当前名称展示，存档里的原文不被重写。见[验证记录](audits/proactive-rename-2026-12-30.md)。

### 持久化和迁移

`bots-v1.sqlite` 中 `bots` 保存标识、名称、草稿和更新时间，`messages` 按 Bot 标识与序号检索，`focus` 是一行设备本地选择。不同 Bot 共享数据库文件，隔离发生在查询和界面层。它不提供独立账号或加密边界。

首次建库只读 `office-v1.json`。有真实互动时按原顺序导入主聊天，纯脚本演示从简短问候开始。没有导入旧版工作线程、权限、后台任务或定时器。原文件保留。网页单独使用 `proactive:phone:bots:v1`。详情见[验证记录](audits/proactive-bots-2026-12-29.md)。

原 [Router Agent 与 Harness 样例](../proactive-router/README.md)保留独立测试。该样例不读取当前客户端 Bot 存档。

## 历史提案 · 2026-12-28 个人助理

在现有 `go/assistant` 中实现持续跟进。宿主掌握工作线程、工具权限与数据库事务，两个内部包分别负责纯规则和客户端协议。iOS 与 macOS 共享一个含五个模块的 Swift 包，网页保留离线演示并增加可替换的数据接口。三端用同一组样例验证改价、补查、同步和审阅。

本文按代码落点组织，配合[产品与运行时设计](PROACTIVE_AGENT_DESIGN.md)、[双端原型](proactive/index.html)和[当前系统架构](../README.md#architecture)阅读。审阅基线为 2026-12-28 的 `ac24087`。下文未标为“现有”的文件、签名、表、命令和测试均为规划。现有仓库还没有 Apple 工程、设备 API 或机票服务。

[交互式代码依赖图](proactive/modules.html) · [高清图](proactive/modules.png) · [运行时流程图](proactive/agent.html) · [跨端测试样例](proactive/examples/fare-v1.json)

![实线指向主要代码依赖，虚线表示协议样例的测试依赖。](proactive/modules.png)

## 1. 目录和依赖方向

```text
mini-loop/
├── go/
│   ├── cmd/miniloop-assistant/        现有，启动本机或 fleet
│   ├── assistant/                     现有，按用户装配 App、执行和持久化
│   │   ├── internal/
│   │   │   ├── proactive/             约定、时间、证据、决策，无 I/O
│   │   │   └── wirev1/                v1 请求、响应、错误和解码
│   │   ├── *_test.go                  宿主集成测试，与实现同包
│   │   └── web/                       现有的模拟信道页面
│   ├── agent/                         现有，会话、模型回合与 ToolGate
│   ├── mcp/                           现有，集成协议与传输
│   ├── memory/                        现有，用户记忆文件
│   └── sqlitestate/                   现有，会话持久化
├── apple/
│   ├── Proactive.xcodeproj/           iOS、macOS 两个应用目标
│   ├── Apps/{iOS,macOS,Shared}/        平台入口、窗口、系统能力
│   └── Packages/ProactiveKit/
│       ├── Package.swift
│       ├── Sources/{ProactiveDomain,AssistantClient,LocalStore,SyncEngine,ProactiveUI}/
│       └── Tests/                     每个目标对应一个测试目标
└── docs/proactive/
    ├── index.html、app.js、session.js  现有的离线交互原型
    ├── adapters/                      同一视图的演示与在线实现
    └── examples/                      跨语言协议样例，随协议版本维护
```

**包的选择。** Go 保留同一 `go.mod` 和同一助理进程。`cmd/miniloop-assistant → assistant → {internal/proactive, internal/wirev1}`。两个内部包只依赖标准库，不互相引用，也不导入宿主。Go 的 `internal` 目录限制外部调用，宿主对启动器暴露自己的配置和装配接口。客户端与 Go 不共享源码。

**状态所有权。** 约定、证据、成果、问题、设备回执和变更批次属于 `assistant.db`。会话、动作日志与租约继续由 `agent.db` 管理。用户确认的长期记忆由 `memory/` 管理。设备只持有可重建的投影和本机待提交操作。Rust 观察器、Python 工作区任务、独立 Temporal 服务不参与同一份约定的调度。首版不新增服务或第三方依赖。

### 开发时先找哪个文件

| 要改的行为 | 规则或协议入口 | 宿主入口 | 客户端入口 |
| --- | --- | --- | --- |
| 把“低于”改成可选的“低于或等于” | `proactive/fare.go`、`wirev1/commands.go` | `commitments.go`、`command_map.go` | `Commitments/PlanEditor.swift` 与网页表单 |
| 会议改期时撤下旧问题 | `proactive/meeting.go` | `source_events.go`、`check_settle.go` | `Conversation/QuestionCard.swift` |
| 调整静音、免打扰和延期通知 | `proactive/attention_policy.go` | `checks.go`、`check_settle.go` | `Settings/NotificationSettings.swift` |
| 加一个新的只读来源 | `proactive/observation.go` | `evidence.go`、对应来源适配器、`app.go` | 仅在需要新增展示类型时改卡片 |
| 改行程导出 | `wirev1/views.go` | `artifacts.go` | `Artifacts/ArtifactDetail.swift`、`ArtifactExporter.swift` |
| 修复重连时漏消息 | `wirev1/changes.go` | `client_sync.go`、`fleet_vault.go` | `SyncCoordinator.swift`、`ProjectionStore.swift` |

## 2. Go 代码怎么拆

### 2.1 纯规则包 `go/assistant/internal/proactive`

这里的函数接收不可变输入和显式时间，返回新值或拒绝原因。禁止读取当前全局用户、网络、模型、数据库和系统时钟。相同输入可以在测试中重放。

| 文件 | 主要类型或函数 | 行为 |
| --- | --- | --- |
| `ids.go`、`commitment.go` | `CommitmentID`、`Revision`、`Generation`、`Commitment`、`ApplyEdit` | 业务标识、可编辑版本、状态转换、终态保护。改条件推进 revision，暂停或恢复推进 generation |
| `plan.go` | `PlanDraft`、`SourceScope`、`ValidatePlan` | 检查目标、可读范围、触发方式、停止条件、必填项及授权上限。候选无执行权 |
| `schedule.go` | `Schedule`、`SlotKey`、`NextDue`、`CatchUp` | 显式时区、当地时段、截止及补查。每日晨报以当地日期去重，机票允许一天多个时段 |
| `observation.go` | `CheckRequest`、`Observation`、`Provenance` | 区分有效、无匹配、缺数据、失败。来源账号、来源事件、观测时间与有效期随事实传递 |
| `fare.go`、`meeting.go`、`brief.go`、`clue.go` | `EvaluateFare`、`EvaluateMeeting`、`BuildBrief`、`ConsumeClue` | 比较同口径含税价，核对会议版本，汇总已验证材料，按稳定线索 ID 去重 |
| `budget.go`、`attention_policy.go` | `BudgetView`、`History`、`Evaluate`、`Decision` | 先算成果与进度，再独立决定静默、延后、通知、提问或审阅。只计算额度需求，实际扣减在事务里 |

金额用币种和整数最小单位表示。使用命名类型区分约定、检查、尝试和来源 ID。`Observation` 的证据为明确的类型变体，仅允许当前类型对应的有效内容。模型输出缺字段、数据时间倒退或币种不匹配时不能产生新低价。

### 2.2 协议包 `go/assistant/internal/wirev1`

| 文件 | 公开给宿主的能力 |
| --- | --- |
| `commands.go`、`decode.go` | `DecodeCommand` 按 `kind` 解为具体命令，如 `ChangeLimit`、`ConfirmPlan`。拒绝未知命令、重复关键字段、未知写字段、超限请求和尾随 JSON |
| `views.go`、`changes.go` | 定义 `Snapshot`、`Card`、`ArtifactVersion`、`ChangeBatch`、`Tombstone` 与分页响应。只含已允许展示的数据 |
| `receipts.go`、`errors.go` | `CommandReceipt`、`Conflict`、`ResetRequired`、`APIError`。稳定错误码与用户可读说明分开 |

`assistant/command_map.go` 和 `assistant/view_map.go` 完成两种类型间的显式转换。数据库记录不直接序列化到客户端。解码层不接受来自正文的用户身份、审批人、权限或工作线程。禁止把 `any`、通用字典或未解码的 JSON 传到执行层。新的命令必须同时补解码、权限、映射、结果和反例测试。

### 2.3 宿主包 `go/assistant`

保留 [NewApp](../go/assistant/app.go) 为每个用户的装配入口。[App.Start](../go/assistant/app.go) 已启动 Router、Scheduler、Poller、Outbox 和 Preparer。把新能力挂在这些循环上。时间由现有时钟注入，取消由 App 上下文传播。停机先停止接收新工作，再等待已有执行退出，最后关闭存储。

| 模块与拟新增文件 | 现有接入点 | 谁负责什么 |
| --- | --- | --- |
| 装配 `proactive_config.go` | [main.go](../go/cmd/miniloop-assistant/main.go)、[fleet.go](../go/cmd/miniloop-assistant/fleet.go)、[app.go](../go/assistant/app.go) | 显式开关、读来源、成本限制、设备入口。本机和 fleet 共用校验。关闭时保持原有入口和默认行为 |
| 设备入口 `device_api.go`、`devices.go` | [server.go](../go/assistant/server.go)、[fleet_http.go](../go/assistant/fleet_http.go) | 认证、配对、撤销、范围检查、请求大小和错误映射。传入已核验的 `DevicePrincipal` |
| 理解与建议 `plan_drafts.go` | [rules.go](../go/assistant/rules.go)、[triage.go](../go/assistant/triage.go) | 明确指令先解析，歧义时提问。读模型提取的候选，验证来源，保存用户看到的确切版本。不可直接激活 |
| 命令与约定 `device_commands.go`、`commitments.go` | [store.go](../go/assistant/store.go)、[control.go](../go/assistant/control.go) | 幂等回执、确认草案、改价、改节奏、静音、暂停、恢复、终止和手动检查。确认时绑定独立线程 |
| 时间与事件 `checks.go`、`source_events.go` | [routines.go](../go/assistant/routines.go)、[poller.go](../go/assistant/poller.go)、[standby.go](../go/assistant/standby.go) | 到期、人工、来源事件汇入同一个领取入口。事件去重、来源游标、到期扫描、在途排他、下次唤醒 |
| 执行 `check_runner.go`、`check_jobs.go` | [router.go](../go/assistant/router.go)、[jobs.go](../go/assistant/jobs.go) | 专用分派，构造只读执行范围。简单检查直读，复杂准备经受限会话。子作业绑定检查、条件版本与尝试 |
| 取证 `evidence.go`、`fare_source.go`、`mock_fares.go` | [connector.go](../go/assistant/connector.go)、[tools.go](../go/assistant/tools.go) | 首版注入模拟查价源，区分模拟和真实来源。按来源分别定义窄读取接口。外部原文按数据处理 |
| 上下文 `memory_context.go`、`memory_edits.go` | [retrieval.go](../go/assistant/retrieval.go)、[facts.go](../go/assistant/facts.go)、[nightly.go](../go/assistant/nightly.go) | 读取相关且仍有效的偏好，记录依赖版本。文件写入有意图和对账步骤，更新或删除后清理派生索引 |
| 结算 `check_settle.go`、`check_recovery.go` | [settle.go](../go/assistant/settle.go)、[store.go](../go/assistant/store.go) | 提交前复核执行资格。成功、过期、失败、重排、恢复统一校验尝试号。Router 决定发布，Store 负责原子落库 |
| 成果与审阅 `artifacts.go`、`local_drafts.go` | [report.go](../go/assistant/report.go)、[outbox.go](../go/assistant/outbox.go) | 版本化成果、待回答问题、草稿保存或放弃。外部 Proposal 仍由人工另行批准，只有 Outbox 执行 |
| 读模型与同步 `client_views.go`、`client_sync.go`、`client_changes.go` | [changes.go](../go/assistant/changes.go)、[remote.go](../go/assistant/remote.go) | 生成有权查看的视图、历史分页、快照、增量与删除标记。订阅通知只唤醒读取，数据库持有真实进度 |
| 迁移与运行状况 `proactive_schema.go`、`proactive_health.go` | [store.go](../go/assistant/store.go)、[health.go](../go/assistant/health.go) | 版本化迁移、约束、启动检查和脱敏指标。持久异常写业务状态，内存健康面板只作汇总 |

名称是文件建议。首版用具体的 Store、Router 和 Scheduler。只在需要替换的来源、模型准备与客户端传输边界引入接口，避免为每张表再造一套接口和实现。

## 3. 接口、事务和故障路径

### 3.1 编排接口草案

以下是 Go 包内接口草案，类型名和签名供实现对齐，省略结构体定义。`DevicePrincipal` 由认证入口创建。`command` 是在宿主内完成协议转换后的有限命令集合。`fareReader` 只提供报价读取，执行者拿不到发送或购买能力。

```go
// package assistant
type fareReader interface {
    Quote(context.Context, proactive.FareQuery) (proactive.FareQuote, error)
}

type commandHandler interface {
    ApplyCommand(context.Context, DevicePrincipal, command) (commandReceipt, error)
}

type checkQueue interface {
    ClaimCheck(context.Context, checkOrigin, time.Time) (claimResult, error)
    BeginAttempt(context.Context, Trigger, time.Time) (attempt, error)
    FinishAttempt(context.Context, attempt, checkOutcome, time.Time) error
}

type clientReader interface {
    Snapshot(context.Context, DevicePrincipal) (clientSnapshot, error)
    Changes(context.Context, DevicePrincipal, cursor, int) (changePage, error)
}
```

接口由使用者定义。`commandHandler` 与 `clientReader` 由每用户应用提供，`checkQueue` 可直接由 `*Store` 实现。`ClaimCheck` 只做时段领取与触发器入队，`ClaimBatch` 才负责派工。`BeginAttempt` 绑定已领取的触发器及其尝试号，不再增加一次领取计数。`FinishAttempt` 内部调用事务助手，不能嵌套已开启事务的公开方法。

### 3.2 三条写入路径

[openSQLite](../go/assistant/store.go) 使用 `SetMaxOpenConns(1)`。每次提交只由最外层调用 `Store.inTx`，内部助手接受同一个 `*sql.Tx` 或 `queryer`。若在事务内再经 `s.db` 查询，可能等待自己正在占用的连接。网络、模型、文件和推送均在事务外执行。提交成功后才通过 `changes.signal()` 唤醒等待者。

| 入口和建议调用顺序 | 同一事务内的写入 | 提交之后 |
| --- | --- | --- |
| `device_api.go → ApplyCommand → applyCommandTx` | 再验设备及权限，检查回执、期望版本，写业务变更、账本、客户端变更和命令回执 | 返回已提交的版本，必要时唤醒 Scheduler 或 Router。异步只承诺已持久入队 |
| `Scheduler.Tick / 来源入站 / 手动请求 → claimCheckTx` | 比较状态和时段，写检查、在途占用、预算预留、下一到期及触发器。事件入口同时推进来源游标 | 唤醒 Router。若有在途检查，持久保存尚未消费的新事件，禁止只前移游标 |
| `Router.dispatch → runCheck → FinishAttempt → settleCheckTx` | 校验尝试，保存证据，按最新条件决定成果、消息和下一步。调用共用 `settleTx` 写触发器终态和账本，再追加变更批次 | 客户端拉取。若有新资料需补做准备，消费事务中已登记的作业 |

将 [Store.Settle](../go/assistant/settle.go) 的事务体抽成 `settleTx`。原入口继续包装 `inTx`，新增入口在同一事务复用其必要部分。提问、成果版次、受众、消息关联必须能取得真实插入 ID。私有结果不走旧公开消息写入分支。任一约束失败，连同触发器终态一起回滚。

### 3.3 表的写入者和查询键

下表是逻辑分组。一个用户的数据目录是隔离边界。新增迁移在 `OpenStore` 内执行，启动恢复和后台循环之前检查版本。只为助理库增加表，不能借共用的 `openSQLite` 顺手改造模拟世界数据库。

| 在 `assistant.db` 中新增 | 负责写入的文件 | 关键约束和索引 |
| --- | --- | --- |
| `plan_drafts`、`commitments`、`commitment_revisions` | `plan_drafts.go`、`commitments.go` | 草案版次只确认一次。约定历史唯一键为 ID 与 revision，活跃约定按 `status, next_due_at` 扫描 |
| `checks`、`check_attempts`、`budget_reservations` | `checks.go`、`check_settle.go` | 时段键按约定、条件版本、触发种类和来源键唯一。每个约定至多一个在途检查。预算预留按尝试和资源种类去重 |
| `source_offsets`、`source_events`、`observations` | `source_events.go`、`check_settle.go` | 外部事件按账号和来源事件 ID 去重。样本绑定检查与观测时间，活动按约定、时间、ID 稳定分页 |
| `artifacts`、`artifact_versions`、`local_drafts` | `artifacts.go`、`local_drafts.go` | 成果 ID 与版次唯一。保存输入来源与偏好版本。已审阅内容不可原地替换 |
| `contact_decisions`、`message_links`、`client_messages` | `check_settle.go`、`client_views.go` | 记录静默原因与联系键。私有消息按联系键去重，关联成果版本。与原 `channel` 使用不同的 ID 命名空间 |
| `devices`、`device_commands`、`client_changes` | `devices.go`、`device_commands.go`、`client_changes.go` | 设备与命令 ID 唯一。每次业务提交关联一个不可拆分的变更批次，按序号取增量。按授权版本校验游标 |
| `memory_edit_intents`、`artifact_inputs` | `memory_edits.go`、`artifacts.go` | 按操作 ID 幂等，按偏好 ID 反查依赖的成果。文件写前持久登记，启动时核对未完成写入 |

新页面将可见的旧消息和私有消息映射成一条时间线。新约定从既有聊天创建时可保留 `channel.id`，来自设备专用入口时保留私有源消息 ID。设备专用问题、草稿及失败摘要只进入受众受限的投影，触发器与账本仅存脱敏引用。旧网页、远程桥、搜索、夜间整理和诊断接口都要检查，不能通过另一条读取路径重新暴露正文。

### 3.4 复用现有代码时必须一起改的路径

| 现有行为 | 拟改动与测试断言 |
| --- | --- |
| [ClaimBatch](../go/assistant/store.go) 会合并同线程触发器 | 新检查作为首项时单独执行，普通首项也不能带走检查。`Runnable` 与领取条件一致。聊天保留槽只给用户对话 |
| [Router.dispatch](../go/assistant/router.go) 会执行普通规则、画像预取和会话选择 | 在 `prepare` 前识别专用检查及其回调。未命中条件走确定性分支。受限会话禁止复用权限更宽的旧会话。缺少 report 时不走普通通知兜底 |
| [settleTrigger](../go/assistant/settle.go) 校验运行中状态，`RetryTrigger` 按 ID 更新 | 专用路径同时比较触发器 ID、尝试号、检查 ID、执行代次和当前占用者。旧尝试不能完成或重排新尝试。旧条件下的合法返回只关闭自己的检查并记录历史 |
| [ReprocessTrigger](../go/assistant/control.go) 可重置失败任务尝试次数 | 屏蔽旧接口对专用检查的重试。`RequeueInterrupted` 耗尽时解除占用、记失败并交还，不能遗留永久占用或向旧渠道发敏感错误 |
| [FinishJob](../go/assistant/jobs.go) 入队 `job.done`，[answerQuestion](../go/assistant/report.go) 入队 `user.answer` | 通过关联记录找回旧版次和线程，核对作业、问题、截止与取消。旧路由禁止处理设备专用问题。回答没有外部批准权 |
| [RemotePending](../go/assistant/remote.go) 扫描旧信道非用户消息 | 私有输出先用独立 `client_messages`。对成功、失败、重试耗尽、取消、恢复分别断言零远程副本 |
| [Fleet.open](../go/assistant/fleet.go) 直接使用 `app.routes()` | 设备路由自身强制认证，不能只在本机 `App.Handler` 外层检查。设备入口只暴露 v1 子路由，不能凭设备身份访问旧模拟器或提案批准。`chat.post` 复用原有租户配额检查 |
| [serveStored](../go/assistant/fleet_vault.go) 对 GET 直接放行 | 有远程存储时，新增读取先生成同一快照的响应，确认对应检查点和写入者仍有效后才放行。若无法证明已持久化则返回可重试失败。仅过滤 seq 再读取较新的业务行仍会泄露未确认结果 |

[standby.go](../go/assistant/standby.go) 还要纳入约定下次检查、延期提醒、草稿到期和重试时间。启动时先按数据实例恢复，再启动调度。新能力关闭时，旧的未完成专用触发器不得落入普通 worker。回退前关闭新入口、停止领取并排空或隔离专用触发器。

## 4. 客户端协议和共享样例

`/api/proactive/v1` 的六条业务路由沿用[接入合同](PROACTIVE_AGENT_DESIGN.md)。下表补充原型动作的落点，便于拆分 `device_api.go` 的处理器。客户端读取 `Snapshot.capabilities` 决定可见操作，服务端在执行时独立校验。客户端不能自选生产数据源或授予权限。

| 原型行为 | v1 请求或命令 | 必要的保护 |
| --- | --- | --- |
| 首屏、刷新、增量、活动、导出 | `GET /snapshot`、`/changes`、`/commitments/{id}/activity`、`/artifacts/{id}/versions/{n}` | 活动稳定分页。导出指定版次，不混用较新的报价或偏好 |
| 发送文字、确认或忽略建议 | `POST /commands` 的 `chat.post`、`plan.confirm`、`plan.dismiss` | 消息和草案使用永久 ID。确认携带草案版次和选定来源，缺必填项时仅回到编辑 |
| 改价、改时间、立即检查、补线索 | `commitment.change_limit`、`commitment.edit_schedule`、`commitment.check_now`、`clue.add` | 对照目标 ID 与版本。立即检查也遵守在途占用和额度。线索带独立 ID |
| 暂停、恢复、单项静音、全局静音和结束 | `commitment.pause`、`commitment.resume`、`commitment.mute`、`settings.mute_all`、`commitment.end` | 静音写明确布尔值，防止重试翻转。恢复不续期已截止约定 |
| 编辑偏好与重算 | `memory.add`、`memory.edit`、`memory.delete`、`artifact.regenerate` | 绑定偏好 ID、所见版次和来源。新成果另建版次 |
| 回答问题、保存或放弃开场白 | `question.answer`，另用 `POST /local-drafts/{id}/review` | 回答携带问题 ID，审阅另验草稿版本、权限和时限。只接受 `save_local` 或 `discard`，没有外发选项 |
| 推进演示、重置、导航、外观 | 无在线写入 | 模拟时钟与重置只存在于演示适配器。选中项、滚动位置和外观留在当前窗口 |

### 一条改价命令怎样穿过模块

[可解析的场景样例](proactive/examples/fare-v1.json)包含请求、回执、冲突、检查结果和增量响应。它是拟议合同的测试输入。`initial`、`checks` 和 `expect` 是测试数据，只有相应的请求与响应对象会进入 HTTP。时间统一用带时区的时间串，价格按分传递，业务 ID 为不透明字符串。序号在协议允许的安全整数范围内比较，游标本身不由客户端拼接。

1. iPhone 的 `FareCard` 绑定 C7 的版本 4、条件版本 1。`CommandQueue` 为改价 1,700 元生成 K9，先保存待提交操作。Mac 继续显示尚未刷新的旧卡。
2. `AssistantClient` 编码请求，`wirev1.DecodeCommand` 解析，`command_map.go` 转换业务类型。`ApplyCommand` 先查回执，再比较版本，提交新条件和批次。K9 重发返回首次结果，旧版本的 K10 返回 409。
3. 回执中的 `committed_seq=41` 仅标识这次写入。若设备还在 39，须从已有游标取回 40、41，不能直接推进。`Changes` 先通过 `changeFeed.next()` 订阅再查持久变更，无结果才等待。权限变更、超时或唤醒后重新校验身份。
4. `EvaluateFare` 排除旧版迟到的 1,600 元。1,930 元只写活动，1,660 元写行程 v2 和一条主动消息。`ProjectionStore` 在一个本地事务中安装同一批次的所有变化和游标，失败时两者都回滚。
5. Mac 刷新后旧卡只读，当前卡打开行程 v2。重复投递同一批次不会增加消息数。下一次重算产生 v3 时，已经打开的 v2 仍按 v2 导出。

样例中 40 是另一件事的晨报，41 是改价。44 模拟当前设备不可见的提交，服务端没有返回它的内容。客户端检查 `from_cursor` 是否等于本地游标，并核对批次严格递增。序号不要求连续。`next_cursor` 只在本页所有完整批次成功落库后保存，失败可从旧游标重读。已应用的整页重复到达时直接忽略。客户端不主动索取被过滤的序号。

## 5. iOS 与 macOS 的工程边界

建议建一个本地 Swift Package，五个库目标各有独立测试。两个应用目标负责装配和系统入口，导入共享包的必要产品。下表列出库目标间完整的直接依赖，图里只画主路径。

| 目标 | 直接依赖 | 主要文件与职责 |
| --- | --- | --- |
| `ProactiveDomain` | 无其他包内依赖 | `IDs.swift`、`Commitment.swift`、`Observation.swift`、`Message.swift`、`Artifact.swift`、`LocalDraft.swift`、`Memory.swift`、`ClientCommand.swift`、`ChangeBatch.swift`。值类型、展示状态和命令，不复制宿主的主动联系规则 |
| `AssistantClient` | `ProactiveDomain` | `Transport.swift`、`WireDTO.swift`、`CommandCodec.swift`、`APIError.swift`、`DeviceSession.swift`。认证请求、解码和域类型转换。凭据由应用注入 |
| `LocalStore` | `ProactiveDomain` | `ProjectionStore.swift`、`ChangeReducer.swift`、`PendingCommandStore.swift`、`Migration.swift`。设备私有缓存、更新与删除、待提交命令、实例及游标。首选本机 SQLite，不打开宿主数据库 |
| `SyncEngine` | `ProactiveDomain`、`AssistantClient`、`LocalStore` | `SyncCoordinator.swift`、`CommandQueue.swift`、`SessionScope.swift`、`AssistantSession.swift`。协调登录实例、快照、增量、前后台和冲突。为界面提供订阅与命令接口 |
| `ProactiveUI` | `ProactiveDomain`、`SyncEngine` | `Features/`、`Components/`、`Navigation/`。从共享会话读取状态，发出用户意图，不直接访问网络、数据库或密钥 |

### 视图与平台装配

| 路径 | 组件 | 管理的状态 |
| --- | --- | --- |
| `Apps/Shared/` | `AppContainer`、`CredentialStore`、`NotificationRouter`、`ArtifactExporter` | 每登录实例装配一次依赖。凭据存 Keychain。通知只提供定位信息，先同步再打开。导出按成果 ID 与版次 |
| `Apps/iOS/` | `ProactivePhoneApp`、`PhoneRoot`、`TaskSheet` | 导航栈、头像入口、单列详情、底部操作表单 |
| `Apps/macOS/` | `ProactiveMacApp`、`MacRoot`、`TaskInspector`、`MenuCommands` | 侧栏、对话、检查记录、多窗口选中项与快捷键。窗口不启动第二套调度 |
| `Features/Conversation/` | `ConversationView`、`Composer`、`FareCard`、`QuestionCard` | 消息 ID、所见条件版本、未发送输入和发送进度 |
| `Features/Commitments/`、`Features/Activity/` | `TaskList`、`PlanEditor`、`TaskDetail`、`ActivityTimeline` | 目标、下次检查、数据时效、静默原因、历史分页与冲突选择 |
| `Features/Artifacts/`、`Features/DraftReview/` | `ArtifactLibrary`、`ArtifactDetail`、`DraftReview` | 指定成果版次、来源、审阅过期与本地回执 |
| `Features/Memory/`、`Features/Settings/`、`Features/Search/` | `PreferenceEditor`、`NotificationSettings`、`DeviceList`、`SearchView` | 偏好来源、设备权限、静音、删除确认和有权查看的结果 |

### 并发与离线规则

- 用 `@MainActor` 隔离界面可观察状态和导航。`SyncCoordinator` 作为 actor 协调每个登录实例的一条同步循环。`ProjectionStore` 串行执行本地事务。跨隔离边界传递不可变的 `Sendable` 值，不能传数据库连接或 SwiftUI 对象。
- 每次异步返回先核对用户、数据实例、登录代次与授权版本。登出、切换用户或撤销配对时取消旧请求，拒收迟到响应。Mac 关闭一个窗口不影响其他窗口的共享同步。
- 待提交操作按实体排队。断网或 503 用同一命令 ID 重试。409 暂停该实体的后续写入，给用户显示差异。旧游标失效时重建缓存，保留并重新校验未完成命令。审批和恢复授权不进入离线重放队列。
- 数据保留按用户和实例分区。收到删除标记后同步删除搜索项、预览和可重建的文件缓存。撤权后不展示旧缓存。系统通知只触发补拉，不携带敏感正文或当成执行成功的依据。

## 6. 网页原型如何迁移

[docs/proactive](proactive/README.md) 是设计原型，[go/assistant/web](../go/assistant/web/index.html) 是现有助理模拟信道。保留两个入口的职责。第一步在网页视图和当前内存状态之间加窄接口，先用现有测试固定行为，再换数据源。

| 现有代码 | 拟拆文件 | 迁移规则 |
| --- | --- | --- |
| [app.js](proactive/app.js) 的 `render`、`conversation`、`rail`、`listPage` | `views.js`、`view-state.js` | 只消费投影。选中任务、导航和输入焦点独立于宿主状态 |
| `post`、`act`、`submit` | `commands.js` | 明确动作生成类型化命令。自然语言交给宿主理解。用实体 ID 和版本替代数组下标、焦点推断及按钮翻转 |
| `options`、`flightSheet`、`docSheet`、`exportTrip` | `cards.js`、`artifacts.js` | 历史卡只读，按指定版本取回成果。在线导出不能用当前偏好临时重算已打开的旧行程 |
| [session.js](proactive/session.js) 的 `newSession`、`wake`、`checkFare`、`reviewDraft` | `adapters/demo.js` | 封装现有内存、模拟时钟和本地存储。模拟报价、固定晨报及行程生成器仅在演示模式加载 |
| 新增真实宿主入口 | `adapters/http.js`、`sync.js` | 实现 `snapshot()`、`changes(cursor)`、`submit(command)`、`review(id, decision)` 和版本化查询。鉴权失败显示断开，不自动切到演示数据 |

离线入口继续支持直接打开 `index.html`，以经典脚本加载本地资源。在线走宿主同源、受限的开发入口，不能为了让 `file://` 直连而放宽跨域或回环防护。两种模式使用不同的存储命名空间。原型的“推进演示”和“重置”不可映射为线上命令。

## 7. 按提交拆分的实施计划

先交付一条完全可测试的路径，再逐步增加来源和设备。每个步骤都包含对应的失败用例。新逻辑在现有入口默认关闭。

| 顺序 | 首批文件或改动 | 完成条件与建议测试 |
| --- | --- | --- |
| 1. 固定合同和规则 | `internal/proactive/{commitment,fare,schedule,attention_policy}.go`、`internal/wirev1/{commands,decode,changes}.go` | `fare_test.go`、`schedule_test.go`、`codec_test.go`。使用固定时间重放样例。等于限价不提醒，改价后清空旧基线，未知写命令拒绝。规则包不导入宿主 |
| 2. 持久接纳 | `proactive_schema.go`、`commitments.go`、`device_commands.go`、`client_changes.go` | `command_store_test.go`、`migration_test.go`。升级旧库后原任务可用，同键同文返回相同回执，异文拒绝。两个设备只能成功改价一次 |
| 3. 查价与恢复 | `checks.go`、`check_runner.go`、`mock_fares.go`、`check_settle.go`，接入 Router 与 Scheduler | `check_recovery_test.go`、`check_settle_test.go`。覆盖 13 次检查，领取、读完、结算各处中断。旧结果不影响最新条件。静默路径不调用模型、不产生远端消息 |
| 4. 宿主到网页 | `device_api.go`、`client_sync.go`、网页适配器 | `device_api_test.go`、`sync.test.js`。从 39 恢复到 45，晨报和降价消息各出现一次。覆盖无权限、撤销、旧游标、重复页、提交失败和离线演示 |
| 5. 会议、晨报、线索与偏好 | `check_jobs.go`、`artifacts.go`、`local_drafts.go`、`memory_edits.go` | `meeting_test.go`、`draft_test.go`、`memory_edits_test.go`。会议改期撤销旧问题。每日只发一期。删除偏好不再被重建。保存草稿绝不调用 Outbox |
| 6. 原生应用 | `ProactiveKit` 五个目标、两个平台装配根 | `CommandCodecTests`、`ProjectionStoreTests`、`SyncCoordinatorTests`、双端界面测试。覆盖两窗口共享会话、切换账号时迟到响应、旧卡导出、离线冲突和推送丢失 |
| 7. 常在线部署 | `standby.go`、`fleet_http.go`、`fleet_vault.go`、真实只读适配器 | `fleet_proactive_test.go`。验证休眠唤醒、写入者更替、旧节点拒绝提交、未确认检查点不可见、设备范围和额度不被绕过 |

### 测试数据如何共享

- 把 [fare-v1.json](proactive/examples/fare-v1.json) 当作语言无关的场景数据。Go 对照请求和回执、JS 重放变更页、Swift 同时测试解码和本地状态。测试读取同一个仓库文件或在测试构建时复制，禁止在生产包中嵌入测试报价。
- 后续按同一格式补充 `meeting-expired-v1.json`、`revoked-device-v1.json`、`cursor-reset-v1.json`、`delete-memory-v1.json`。兼容新增的只读展示字段，无法理解的状态变更不能静默跳过并推进游标。破坏性变更另起协议版本。
- 将结构检查放在测试中。Go 用导入关系检查两个内部包无反向依赖，Swift 用包目标依赖检查界面不直接触达数据库。旧版合同、数据库迁移及回退测试要和新实现同批提交。

[设计审阅与验证记录](audits/proactive-modules-2026-12-28.md)标明本次实际运行的检查。上表是后续编码的验收计划。
