# mini-loop 对照 Grok Bot 的 Agent Runtime 与 Harness 架构评估

## 结论先行

mini-loop 已具备 Agent 循环、工具权限、子代理、上下文压缩、动作日志、会话恢复和可观测性，不需要照搬 Grok Bot 重建一套 runtime。值得优先改进的是：压缩后关键约束的保留、各执行路径的能力与恢复边界、长任务的审批和外部副作用闭环。远程执行环境、全局配额及多提供商能力契约属于下一阶段的集成工作，应按实际业务启用。

Grok Bot 最有参考价值的是桌面控制面、Coordinator、Host 和两类执行 daemon 的职责拆分，以及每轮上下文与工具的装配方式。它是混合重建工程，不能被当作已经证明安全、持久或完整的标准答案。我们已有的单调权限、未知动作禁止盲重试、owner 隔离和恢复证据应继续保留。

本次识别出 **8 个可行动项**：1 项直接可定位的上下文质量风险、4 项按部署或业务条件成立的集成缺口、3 项产品契约和维护优化。没有把源码中已存在但默认关闭的模块算作缺失，也没有把静态发现称为已发生的生产故障。

**后续状态（2026-12-25）：**G1、G6 的终态事件部分和 G7 已在 Python 与 Go 落地；G4 只完成了单轮共享的 token 预算（默认关闭），全局和按 owner 的配额仍未实现。其余各项未动。实现与证据见 [Codex 对齐计划 R8–R12](CODEX_PARITY_PLAN.md)。下文保留评估当时的描述。

## 评估范围和版本

| 对象 | 固定基线与证据边界 |
| --- | --- |
| mini-loop | `99c5721f5dc28a6b44d3c2dbe349989fe974021b`，2026-11-12 工作开始时工作树干净 |
| 对照工程 | 用户附件 `grok-bot-0.18-reconstructed-main.zip`；ZIP comment 为 `a9f633e09d49a85829b8236331b9e21f7e612634`，仅作为附件自带标识，不表示已核对远端提交 |
| 附件摘要 | SHA-256 `1ca6144f71973056e83deb5b65f18a8ff01fb646359c4c9c9b2e59dd9b9234df` |
| 阅读方法 | 核对启动、装配和关键函数体；已有测试用于确认合同意图；本轮执行记录另见交付证据 |
| 结论限度 | 未运行 Grok Bot、未连接真实模型或外部工具；性能收益、生产 HA 和模型质量不能从模块名称推出 |

本文将 runtime 定义为运行模型与工具的执行引擎，将 harness 定义为上下文、权限、资源、状态和生命周期的装配及约束。两者有重叠，不要求源码也按这两个名称分包。

mini-loop 必须分开看四条路径：

| 路径 | 当前能力 | 不能外推的结论 |
| --- | --- | --- |
| Python 核心及 Go 实现 | Session/Manager、ToolGate、可选 SQLite、审批、子代理、事件与轨迹 | 默认 Null 边界不等于配置了持久性或 OS 隔离；恢复会话不等于自动续跑原 turn |
| 标准 Deep Agents Server | 原生 Thread/Run、API/Worker 分离、虚拟文件、owner Store | 没有移植核心 ToolGate/审批；虚拟文件 backend 不提供宿主 Shell；生产恢复仍有单独验收边界 |
| Temporal Task Server | 单一 TaskWorkflow、History、模型 Activity、分段续跑和恢复证据 | 不自动拥有核心审批、远程 Shell、Memory 或集群/owner 配额 |
| Go assistant demo | 持久触发器、任务、审批 proposal/outbox、模拟 MCP | 模拟邮件/日历的幂等回执不等于任意真实连接器都有同样保证 |

依据：[默认运行姿态](../README.md#runtime-posture)、[独立服务边界](../deepagents-server/README.md#已实现与边界)、[Task 验收边界](../deepagents-server/docs/TASK_ACCEPTANCE.md)、[assistant outbox](../go/assistant/outbox.go)。

## 能力对照

| 能力 | Grok Bot 附件中的对应结构 | mini-loop 现状 | 评估 |
| --- | --- | --- | --- |
| 模型与工具循环 | `AnysphereAgent.runStream`、`SandAgentRunner` | `Agent._loop`、Go Session、独立 Deep Agents graph | 已有，不需替换 |
| 每轮装配 | `production-turn-agent-owner.ts`、`turn-agent-composition.ts` | Harness、Manager、RunContext、工具目录快照 | 已有扩展点，应维护不同入口的接入一致性 |
| 权限与工具治理 | 本机权限、auto-review、MCP 分发 | ToolGate、Guardian、角色工具策略、审批及动作日志 | 已有；保留比文本提示更强的代码约束 |
| 上下文压缩 | summary pipeline 区分待摘要消息、保留尾部、skill blocks | spill、snip、micro、完整摘要、provenance | 已有，完整摘要的保留策略值得改进，见 G1 |
| 子代理 | session/record、状态、活动、取消、后台完成 | 可替换 SubagentProvider、深度/轮次限制、角色权限与共享并发池 | 已有执行能力，独立操作句柄仍可增强，见 G6 |
| 工具执行环境 | 桌面 Local Exec Daemon 与 Box Exec Daemon 分离 | 本地文件/Shell、Seatbelt seam、工作区；Task 为虚拟文件 | 跨环境执行与重连合同未统一，见 G3 |
| 多提供商 | Coordinator Router 加 provider-session | 核心 Anthropic-compatible；独立服务 ChatOpenAI | 已有适配，缺少跨路径能力合同，见 G5 |
| 持久性与恢复 | Host SQLite/Blob；扩展路由另存 JSON | 可选 SQLite、action unknown/reconcile、独立 Temporal History | 不能称为我们缺少持久性；应区分恢复对象，见 G2 |
| 流式观测 | Gateway SSE、Coordinator 转发 | durable event cursor、SSE catch-up、trajectory；Task History 事件 | 已有；有界补发的缺口表达可完善，见 G7 |
| 插件生态与桌面功能 | OAuth、插件目录、VNC、媒体、窗口生命周期 | 核心 MCP stdio/in-process、skills；无同等桌面产品层 | 业务选项，不是通用 harness 的必需缺口 |

## G1 完整摘要可能丢失早期消息约束

**优先级 P1；类型：直接可定位的上下文质量风险；范围：Python/Go 核心的完整摘要路径。**

Python `DefaultCompactor.compact` 将 `json.dumps(agent.messages, default=str)[-80_000:]` 作为摘要材料，成功后用一条摘要消息替换整个活动历史。Go `DefaultCompactor.Compact` 同样截取序列化内容的末尾 80,000 个字符单位，再替换消息。两者已有空摘要拒绝、原文归档、脱敏和 provenance，问题是摘要输入覆盖不足，而不是完全没有恢复材料。

当用户最早提出的约束仅存在于消息正文，且落在这个截取窗口之外时，摘要模型看不到它。自然语言提示词要求“保留重要约束”无法弥补未提供的输入。现有 goal/plan 状态和重新注入的 system/skills 不应误计为一起丢失；风险集中于未单独保存的对话事实和约束。原文可再检索，也不等于下一轮自动保留这些条件。

Grok 的 `agent-summarization/pipeline.ts` 显式区分 `messagesToSummarize`、`preservedTailMessages` 和 `skillBlocks`，提供了更清晰的保留接口；这并不证明其模型摘要永不遗漏。

建议沿用现有 Compactor seam，增加有界的结构化输入：已确认目标/约束、待办与未完成动作引用、可摘要历史、最近完整消息块。摘要只替换选中的历史部分，保留必要尾部；超长历史先分段归纳或从已有摘要演进，避免直接截掉头部。模型提取出的约束属于知识，不能升级为权限。

**验收：**对话超过 80,000 字符，首段放一条必须遵守的条件，中间放已完成事项，尾部放完整工具调用/结果；压缩及重启后仍可定位条件、完成状态和工具配对。失败时保持原状态，摘要和子摘要用量进入现有计量。先测请求结构和状态，不依赖模型输出逐字相等。

源码：[Python compact](../python/mini_loop/compaction.py)，`DefaultCompactor.compact`；[Go compact](../go/agent/compaction.go)，`DefaultCompactor.Compact`。已有合同：[摘要 provenance](../python/tests/test_compaction_provenance.py)、[配对](../python/tests/test_compaction_pairing.py)、[失败保护](../python/tests/test_compaction_failure.py)。

## G2 会话恢复与长任务审批续跑需要不同合同

**优先级 P1，限跨重启等待或外部写入场景；类型：集成缺口。**

核心已经有 DurableActionJournal。已完成动作返回已记录结果；崩溃时仍为 started 的动作成为 unknown，不能盲重试，并提供 reconcile。恢复还区分了“审批中、尚未执行”和“已派发、结果未知”。这是应保留的优势。

但 `AgentSession._expire_parked_approvals` 会将未决审批标成 expired；恢复 goal 时也不会自动重新激活。Go 恢复合同同样声明不启动 turn、不安装历史授权。这符合交互式会话的安全语义，却不提供“周五等待批准，周一服务升级后仍在同一等待点继续”的长任务行为。Temporal Task 当前也没有直接复用核心审批链。

建议只在需要该体验的 Task 路径上增加持久等待状态，绑定 owner、操作 ID、参数摘要、决策版本和期限。审批与取消的竞态由唯一执行权威处理；不要重建旧 Future，也不要从 transcript 恢复授权。外部写工具必须声明幂等键、回执查询或人工核对方式。借鉴 assistant outbox 的稳定 proposal ID，但真实服务的幂等保证需要逐个验证。

**验收：**等待审批时重启、重复批准、参数改变、取消与批准竞争、外部成功但本地回执未保存时崩溃。结果应是继续同一操作、明确拒绝或保持 unknown，不能把连接超时当作“动作没有发生”。等待不长期占用模型或工具执行槽。

源码：[动作日志](../python/mini_loop/actions.py)、[恢复](../python/mini_loop/session.py)、[Go 恢复](../go/agent/restore.go)、[assistant outbox](../go/assistant/outbox.go)。已有测试：[动作恢复](../python/tests/test_actions_durable.py)、[持久审批](../python/tests/test_durable_approvals.py)。此项对应既有 [P4 持久审批与外部副作用](AGENT_SERVER_PRODUCTION_EXECUTION_PLAN.md#持久审批与外部副作用)，不是新增一套调度计划。

## G3 执行环境应拥有可恢复的生命周期

**优先级 P1，限托管代码执行或远程机器场景；类型：集成缺口。纯虚拟文件试点不以此为阻塞。**

Grok 将控制与执行区分为 Electron Main、Coordinator、Host，以及用户电脑和 Box 内两类 daemon。连接、健康检查、进程身份、监督和清理都有独立位置。可借鉴的是职责归属，不是必须采用 Electron 或相同数量的进程。

我们的核心 `Sandbox` 主要将 Shell 命令转换为 argv，并支持随 workspace 重新绑定；Seatbelt 是已有 OS 约束，Null/Unavailable 状态也诚实可见。它并不提供远程环境的 create/attach/health/expire/cleanup 合同。独立 Deep Agents/Task 的虚拟文件又是另一种执行面，应用容器本身不能被解释为每用户代码沙箱。

建议在现有工具执行接口下面引入按需使用的 execution backend 合同：环境 ID、owner、运行代次、能力、资源/网络限制、执行句柄、取消、产物读取与销毁。ToolGate 保留在派发之前；远端再验证能力和代次，拒绝旧 Worker 的迟到命令。初期实现一种环境即可，不为一个本机用途引入容器集群。

**验收：**环境重启后可重新连接；环境已过期时显式失败；取消回收所属子进程；不同 owner 隔离；CPU/内存/磁盘/进程及出口限制可观测；旧代次不能继续写入。现有 workspace 路径检查仍保留。

源码：[Python sandbox](../python/mini_loop/sandbox.py)、[Go sandbox](../go/sandbox/sandbox.go)、[Task graph 装配](../deepagents-server/src/mini_loop_deepagents/task_server/runtime.py)。对应 [P4 代码执行与文件产物](AGENT_SERVER_PRODUCTION_EXECUTION_PLAN.md#代码执行与文件产物)。

## G4 局部并发上限不能替代任务树与集群预算

**优先级 P1，限多副本或明确成本承诺场景；类型：集成缺口。**

Python Manager 已共享模型和工具 semaphore，子代理继承；Go 有共享 ConcurrencyLimiter。另有轮次、深度、超时和 token 输入约束。不能说当前执行“没有限制”。但这些不构成跨 API/Worker 副本的 owner 配额，也不等于汇总父代理、子代理、摘要和重试的任务总成本上限。Task Worker 源码明确注明 slots 只限制本 Worker。

建议先定义两层预算：单任务树的请求/输出/token/时长预算，以及部署范围的 owner/provider 并发与速率预算。对并发调用采用预留与结算，缺失 usage 保持 unknown；取消或崩溃后可核对预留，不能无限占名额。预算服务只负责准入，不承担第二套任务调度。

Task 的 Temporal Activity 与 SDK 重试已有分工，`make_model_provider` 设置 `max_retries=0`。新增提供商时继续声明唯一重试归属，不要为“统一接口”叠加多层自动重试。

**验收：**两个 API/多个 Worker、一个高流量 owner 与一个普通 owner；任务预算计入子代理和摘要；未知用量不会免费放行；429 时总尝试与等待有界；Worker 崩溃后名额可回收。收益用队列年龄、p95 延迟、完成率和总费用衡量，不提前承诺性能百分比。

源码：[Manager](../python/mini_loop/manager.py)、[子代理继承](../python/mini_loop/subagents.py)、[Go limiter](../go/agent/concurrency.go)、[Task Worker](../deepagents-server/src/mini_loop_deepagents/task_server/worker.py)。此项复用既有 [P3 全局配额与容量](AGENT_SERVER_PRODUCTION_EXECUTION_PLAN.md#p3-全局配额与容量)。

## G5 多提供商需要显式能力合同

**优先级 P2，第二种真实 wire 或外部 agent engine 接入前完成；类型：集成缺口。**

核心 `ModelProvider.create_client` 要求 `.messages.create(...)`，内置实现面向 Anthropic-compatible wire；Go provider 同样有对应的原生 HTTP 实现。独立服务则使用部署端 ChatOpenAI。这是已有抽象，但还不是一个覆盖 Responses、Chat Completions 和外部 Agent SDK 的公共能力合同。

Grok 的三条扩展路径尤其说明不能只换模型名：Claude Code 将执行委托给 SDK/CLI；Codex Direct Responses 由本地适配层处理工具回合；OpenRouter 用兼容 API 和工具循环。这些路径的流式粒度、工具所有权、取消、历史转换、审批和用量来源不同。

建议明确区分 `ModelAdapter` 与 `AgentEngineAdapter` 两种角色。前者只完成模型请求，工具仍经过我们的 Gate；后者可自行跑循环，必须声明工具权限如何限制、何处审批、能否取消、如何归集用量与结果。能力字段至少覆盖流式、工具、结构化结果、媒体、上下文/输出限制、usage 可用性和重试归属；不支持时在接收请求阶段拒绝或明确降级。

**验收：**同一套离线合同验证工具参数、断流、取消、工具结果回填、usage 缺失和不支持的媒体输入；外部 engine 不得绕过部署权限。真实 provider 接入沿用既有预算与授权流程，本轮不发真实调用。

源码：[Python provider seam](../python/mini_loop/providers.py)、[Go provider](../go/provider/client.go)、[Task provider](../deepagents-server/src/mini_loop_deepagents/task_server/worker.py)。附件依据：`provider-session.ts`、`codex-direct-responses.ts` 与 `node-agent-coordinator/main.ts`。

## G6 子代理执行可进一步升级为可操作的运行实体

**优先级 P2，限后台子任务、独立取消或跨重启管理场景；类型：产品契约优化。**

核心默认 SubagentProvider 创建新 Agent 并 await 一个 summary。它已有角色工具裁剪、peer authority、只读 Explore、深度/轮次限制、共享资源池和 lineage，不能当作一个裸递归调用。局限在于默认接口没有返回稳定 child run handle，供调用方单独查询、等待、取消或跨重启重新绑定。

Python `_run_subagent` 在正常返回后才发 `subagent_end`；异常路径没有在该函数中给出独立子代理终态。这不代表整个父会话没有错误处理，但会让只看子代理事件的视图难以可靠区分失败、取消与仍在运行。

建议先补稳定的子运行 ID 和且仅一次的终态事件，再按用途增加 status/cancel/await。已有 Teams、Workflow 或 Temporal 子图不要被一并改造成第二个 scheduler；只对需要后台运行的 provider 增加持久句柄。子代理接收的授权继续由父边界缩小，不能复制历史审批。

**验收：**成功、抛异常、父取消、深度拒绝均有一致状态；拒绝不会产生假的 start；同类型并行子代理可区分；真正持久的后台模式另测 Worker 消失和结果重复投递。

源码：[Python provider](../python/mini_loop/subagents.py)、[调用边界](../python/mini_loop/agent.py)，`Agent._run_subagent`；[Go 子代理](../go/agent/subagents.go)。附件依据：`host/runner/subagent-runtime.ts` 的 record、session、running info 和 completion 分工。

## G7 有界事件补发应明确告知客户端缺口

**优先级 P2；类型：产品契约优化；范围：核心 REST/SSE。**

我们已有 Last-Event-ID、持久事件先写后发、订阅先于 catch-up、去重及慢消费者队列上限。Python `/sessions/{id}/events` 只补最新的 `MAX_EVENT_CATCHUP` 窗口；Go `CatchUpEvents` 也限制最新窗口。因此“断线后可补发”不能被客户端解释为任意久之前都能完整恢复。

当 cursor 落在窗口之外，当前这两个读取实现返回可取的较新事件，没有专门的范围缺口结果。应增加 `reset_required` 或范围元数据，让 UI 转而读取权威 session/task snapshot，并保留旧 cursor 与最早可补发位置。临时 token 事件本来就不持久，不能将所有 sequence 不连续一概认定为业务事件丢失。

**验收：**断线跨度超过补发上限、慢消费者溢出、重连期间继续写入、临时事件穿插；客户端可判定是否需要刷新快照，且不因刷新重复触发工具。已有超过 200 条内存 backlog 的测试不能替代超过 2,000 条持久窗口的边界测试。

源码：[Python observe 路由](../python/mini_loop/server.py)、[事件发布](../python/mini_loop/session.py)、[Go catch-up](../go/agent/catchup.go)。已有测试：[SSE 恢复](../python/tests/test_event_stream.py)。Temporal Task 的签名 History cursor 是独立合同，不在本项中统一替换。

## G8 现状文档应与历史证据分离

**优先级 P1；类型：维护优化。**

本次基线的 README 有 4,305 行，EXTENDING 有 5,114 行，Go parity matrix 有 14,070 行，HARDENING_NOTES 有 8,770 行。历史验收、当前状态和各种边界说明混在长文中，使维护者难以快速回答“这个能力在哪条运行路径上已启用”。这是可观测的阅读成本，并不意味着历史证据应删除。

建议保留 README 的 canonical Mermaid 与简短边界表，将实现迭代明细移到有版本的 evidence 文档。对外提供一张小型能力矩阵，每格固定为：入口、默认开关、状态权威、恢复对象、权限来源、当前验收基线。已有 `docs/architecture/` 六个聚焦视图和运行姿态审计可直接复用，不新增另一份事实源。

**验收：**从 README 在两次导航内找到每条运行路径的默认值、恢复语义和当前门禁；旧链接保留；历史通过不被展示为当前 revision 的新测试；Research Atlas 和架构规格仍从既有权威输入生成。

源码与文档：[README](../README.md)、[EXTENDING](../EXTENDING.md)、[parity matrix](../GO_PARITY_MATRIX.md)、[聚焦架构](architecture/README.md)、[运行姿态审计](../python/mini_loop/audit.py)。

## 不应照搬的设计与暂缓项

1. **不将扩展推理路由变成第二个会话权威。** Grok Coordinator 的路由对话独立写入 `inference-router-transcript.json`，并与远端 tail 合并。其按 Agent 排队与整文件 load/modify/rename 组合存在跨 Agent 丢更新的静态风险：atomic rename 只保证替换原子性，不保证整段读改写隔离。本轮没有并发复现，不把它报告为已确认故障。我们应保留已有 SQLite/History 权威，而不是复制这种旁路状态。
2. **不把工具名或描述当权限证据。** Grok MCP bridge 的 `isReadOnly` 根据名称/描述正则判断；mini-loop `register_mcp` 已将远端提示作为 advisory，风险固定为 external。该边界应保留。
3. **不把原版 UI、外部 SDK 或生成适配器当完整自主源码。** Grok 的默认打包保留 checksum-pinned Renderer，Host/Main 的 source activation 又受绑定条件控制。目录存在不等于全部路径已独立启用。
4. **不以增加组件数量证明架构成熟。** 插件市场、OAuth 连接中心、VNC/浏览器/媒体、多终端漫游属于产品选择。先有明确用途，再定义账户撤销、凭据保管、工具版本快照与媒体产物合同。
5. **不重建已经存在的机制。** 新建日志系统、从零重写 compaction、再加任务队列或把 Python/Go/Task 全部合并，均不是这次对照支持的优先方案。

## 建议推进顺序

| 顺序 | 最小交付 | 影响范围与停止条件 |
| --- | --- | --- |
| 1 | 为 G1 增加长历史保留验收；为 G6/G7 补终态与补发范围合同；给四条运行路径建能力表 | 可离线完成；先收敛合同再修改实现，不改部署默认值 |
| 2 | 在现有 Compactor seam 实现保留策略，按 Python/Go 对照纪律交付 | 不重新发明状态日志；验证失败不得发布新压缩状态 |
| 3 | 继续既有 Task 生产计划 P1 真实 provider 证据、P2 持久部署验收及 P3 配额 | 真实调用和消费单独授权；不能用本次静态评估代替其门禁 |
| 4 | 业务要求外部写入时实现 G2；要求远程代码执行时实现 G3 | 与现有 P4 对齐；纯虚拟文件任务不因此扩大范围 |
| 5 | 第二种 provider/engine 接入时实现 G5；有后台子任务产品需求时扩大 G6 | 先证明工具权限、恢复和预算不退化，再考虑 UI 与插件生态 |

本轮只交付评估与证据，不修改 runtime、依赖、默认开关、调度权威或现有安全合同。

## 证据与交付

附件侧的关键阅读点如下，均可在用户提供的 ZIP 中复核。文件 SHA-256 与本地证据索引保存在 [评估证据](audits/grok-bot-architecture-review-2026-11-12.evidence.json)，避免将临时解压路径当成长期来源。

| 附件路径 | 关键符号或用途 |
| --- | --- |
| `source/packages/agent/index.ts` | `AnysphereAgent.runStream`、model/tool step 接口 |
| `source/host/runner/production-turn-agent-owner.ts` | `createProductionTurnAgentOwner`，每轮装配 |
| `source/host/runner/turn-agent-composition.ts` | `getTurnAgentProductionReadiness`，生产装配条件 |
| `source/packages/agent-summarization/pipeline.ts` | `runSummarizationPipeline`，摘要与保留部分 |
| `source/host/runner/subagent-runtime.ts` | `createSubagentRuntime`，子代理状态与完成 |
| `source/node-agent-coordinator/main.ts` | `composeCoordinator`，路由、Gateway 与桌面 MCP 控制面 |
| `source/node-agent-coordinator/inference-router.ts` | `createCoordinatorInferenceRouter`，扩展对话与独立 JSON 存储 |
| `source/node-agent-coordinator/routed-mcp-bridge.ts` | `isReadOnly`，文本启发式元数据 |
| `source/host/extensions/inference/provider-session.ts` | 三类 provider executor |
| `source/electron-main/box/local-docker-host-connector.ts` | `ensureLocalDockerBox`、`createSettingsRoutedHostConnector` |
| `source/host/local-exec/local-exec-provider.ts` | 本机执行连接与请求/结果 |
| `source/box-exec-daemon/main.ts` | Box daemon 启动与停止 |
| `scripts/clean-build.mjs`、`scripts/lib/clean-build.mjs` | production activation 与混合打包 |

本轮基于 canonical 基图生成 [评估重点标注图](audits/grok-bot-architecture-review-2026-11-12.png)，其标记代表建议而非已实现模块；[精确提示词](audits/grok-bot-architecture-review-2026-11-12.prompt.txt)与[验证记录](audits/grok-bot-architecture-review-2026-11-12.md)一并保存。
