# Codex 追齐计划:可补齐点队列与进度

目标(/loop,每小时一轮):按 [OPENAI_CODEX_CORE_DEEP_DIVE.md](OPENAI_CODEX_CORE_DEEP_DIVE.md)
§8 的建议清单,先补齐可补齐的点,再参考其架构重构对应模块,直到能力与架构追齐。

规则:每项落地 = 实现 + 指名测试 + 突变守卫(如适用);每轮结束跑全量套件;
提交需用户显式授权。§8 编号在此展开为可执行队列。

## 队列(完成一项勾一项)

### R1(本轮完成)
- [x] 打断标记补全(§8.2):`_record_interruption` 在有存活后台任务时追加
      "N 个后台任务仍在运行、可能已改文件、用 check_background 查看"——
      仅在为真时说(无后台工作的会话保持裸标记,精确相等测试钉死)。
      守卫 interruption-marker-hides-surviving-background-work(r253)。
- [x] 压缩摘要交接框架(§8.5):COMPACTION_PROMPT 四要素(进度与决策/约束与
      偏好/下一步/必要数据)+ SUMMARY_PREFIX 把摘要框定为"上一个实例的交接、
      别重复已完成的工作"。守卫 compaction-summary-loses-its-handoff-framing(r253)。
- [x] 文档修正:§8.4(head/tail 截断)核对后 mini-loop 已具备
      (tools.py `capped(keep_tail=True)`),改标"无行动项"。

### R2(本轮完成)
- [x] 姿态变更的模型可见语义(§8.1):`change_permission_mode` 队一条
      old -> new 附含义注释的通告,`posture_injector` 下一轮以
      `<posture_update>` 注入(刻意不穿 `<user_interjection>`——规则变更是
      harness 事实,不是用户话语);HTTP /mode 边走通告路径,创建期与
      直接赋值保持静默(所有权规则)。事件 posture_update 进账本。
      守卫 posture-changes-happen-behind-the-models-back(r254)。
      plan_mode 在 main 上只有模型自己的 enter/exit 工具(模型天然知情),
      无人为切换边,无需覆盖。
- [x] flush 顺序注释化(§8.8):cancel 路径(事件是"转录已定,重读"的信号,
      flush 必须先行)与 restore 崩溃标记(标记为下一次崩溃而存在,推迟到
      首轮 flush 就什么都保护不了)两处补上协议注释;其余三处原有注释已足。

### R3(本轮完成)
- [x] 审批即学习(§8.3):`resolve(remember=True)` 把 pending 的
      grant_candidate 记入会话级授权表——shell 恰取前两 token
      (`git reset --hard X` 至多泛化成"允许 `git reset`"),其余工具取
      工具名;后续同候选调用在 ask 前命中直接放行(事件
      approval_grant_used)。硬边界:黑名单头(rm/sudo/解释器/curl…)
      **允许本次、拒记规则**并发 approval_grant_refused;deny 上的
      remember 无效;授权表 runtime-only(重启即重新问,与
      permission_mode 同一 doctrine);会话删除连带清表;候选在审批
      snapshot 里前置展示(知情的 yes)。HTTP ApprovalReq 加 `remember`。
      守卫 grants-never-actually-skip-the-ask、
      banned-heads-get-remembered-anyway(r255)。
      **与 Codex 的差异(有意)**:Codex 由模型经 `prefix_rule` 参数提议、
      黑名单挡过宽提议;本轮把泛化的话语权给人(resolve 侧),更安全也
      免动工具 schema。模型提议参数留作 R4 评估项。

### R4(本轮完成)
- [x] 模型提议免批前缀(§8.3 后半):bash/background_run schema 增加可选
      `approval_prefix`(描述即提示词:说明"须是命令自己的前导词、至少两个、
      解释器/删除器头永不记住");`proposed_candidate` 只采信**诚实前缀**
      (必须逐词等于命令开头,2-6 个 token,头不在黑名单)——说谎/过宽/
      单 token 提议一律回退默认候选,pending 以 `grant_proposed` 标注
      泛化出处;`granted()` 改为变长前缀匹配(模型提议可比默认两 token 长,
      更窄)。Web UI 审批面板加 "Allow + remember: <前缀>(model-proposed)"
      控件,DOM 桩测试补 remember 用例。守卫 a-lying-prefix-is-taken-at-its-word
      (r256)+ r255/r100 锚点随代码同步复验。

### R5(本轮完成:WEBUI_PLAN R8-1 + R8-2 的 agent/helper 侧)
- [x] Activity 事件契约(R8-1):`activity_update` 事件(activity_id/title/
      source/provisional)+ `tool_use` 显式携带 `activity_id`(分组是记录
      的关联,不是"最新标题"猜测);标题取自完整公开 commentary 首行首句,
      单行 80 封顶、mask、不可用不发不阻断。
- [x] 工具语义投影(R8-2):新模块 `mini_loop/activity.py`,`tool_label`
      产出 {verb, object},bash 只认单一用途简单形态、任一元字符即退回
      run 预览,时态留给消费方;`tool_use` 事件新增 `display` 字段。
      守卫 labels-classify-past-a-pipe(r257);r21 锚点同步。
      详情与验收记录以 [WEBUI_PLAN.md R8](WEBUI_PLAN.md) 为唯一维护处。

### R6(本轮完成:WEBUI_PLAN R8-3 + R8-4,R8 全部收口)
- [x] Activity UI 分组与回放:折叠组按显式 activity_id 归组(不猜最新
      标题)、动词只在真实成功时转过去式(denied 不得写成 Ran)、无
      display 的旧事件降级为工具名、重放按 id 幂等、会话切换清态;
      3 个 DOM 桩用例 + py 接线扫描;真浏览器端到端验收(375/1440,
      控制台零错误)。落地细节记录在 WEBUI_PLAN R8-3/R8-4 附注。

### R7(本轮完成:两项评估,均以代码证据收口)
- [x] Stop hook 泛化评估(§8.7)——**结论:已泛化,无需重构**。核对:
      `Hook.on_stop` 本就是基类上的通用挂点(registry.py:444/470,
      "return a continuation prompt to keep the loop running"),
      `Hooks.stop`(registry.py:565-570)按注册顺序组合、首个非 None
      续跑;GoalContinuation(goals.py:101)只是唯一的内置注册者,不是
      特例实现。与 Codex 的 Stop hooks(turn.rs:363-407,should_block +
      prompt 注入)功能等价:continuation 文本即注入的续跑 prompt
      (agent.py 追加为 user 消息)。第二个消费者出现时直接注册即可,
      不存在需要"抽成通用点"的重构。
- [x] 确定性 id 评估(§8.6)——**结论:对当前 wire 形态不适用,以
      "合成文本字节稳定"承接同一关切**。Codex 需要 UUIDv5 是因为
      Responses 形态的 input item 自带 id、随机 id 会破坏前缀缓存;
      Anthropic Messages 形态的请求消息**没有 item id**,prompt cache
      按内容前缀命中。mini-loop 对应的纪律是合成消息文本必须确定:
      打断标记、UNKNOWN_RESULT、posture 通告均为稳定常量(无时间戳/
      随机量)✓;compaction 替换消息含时间戳路径,但它本就替换整个
      transcript(缓存必然重置),不构成额外破坏。**仅当**未来接入
      Responses 形态 provider 时重启此项。

### R8–R12(2026-12-25 完成:对照新版 Codex 源码的第二轮)

R1–R7 对照的是 2026-08-28 的 `31d338a`。这一轮重读 `f70b6e7`(2026-12-24),
只收录 mini-loop 确实欠缺、且不需要新组件的行为。五项都在 Python 与 Go 两侧
落地,Go 用 Python 导出的样本核对。

| 轮次 | 原来的问题 | 现在的行为 | Codex 参照 |
| --- | --- | --- | --- |
| R8 压缩保留 | 完整摘要只看末尾 80,000 字符,再替换全部历史;早期约束两头都不在 | 用户原话在预算内逐字保留:先保第一条(通常是任务本身),再从最新的往回保,放不下的截中间并注明;摘要负责其余部分。snip 和溢出收缩不写摘要,所以另外保留最近一份旧摘要。snip 等到上下文过半才触发,一次清到低水位。溢出重试分两段收缩。被压缩掉的待办状态重新注入 | `core/src/compact.rs`:`COMPACT_USER_MESSAGE_MAX_TOKENS`、`build_compacted_history` |
| R9 子代理终态 | 失败和取消不发 `subagent_end`,看起来仍在运行 | 每个开始有且只有一个结束(进程被杀时除外),带 `run_id` 和 `completed` / `failed` / `cancelled`;子代理因模型调用出错而结束算 `failed` | 子代理状态与完成事件分离的做法 |
| R10 续传缺口 | 续传把事件序号当存储行号,开启流式后静默漏事件;重启后序号回退 | 两个坐标分开;确有缺口时发不带 id 的 `stream_reset` 帧,说明原因 | 无直接对应,核对 G7 时发现 |
| R11 轮次预算 | 只限制回合数,每个子代理各算各的,委派会成倍放大用量 | 一轮和它委派的一切共用一个 token 预算;在每次真实请求处检查和结算;80% 提醒一次;用完后不再发起新请求,已付费的文字照常返回,但会注明是中途停止;被截断的工具调用不执行 | `core/src/rollout_budget.rs`:`check_start`、`record_usage`、`pending_reminder` |
| R12 项目指令 | 绑定到检出目录的会话读不到该项目的 `AGENTS.md` | 从项目根到工作区逐级加载,共用字节上限,截断、读不了和放不下的文件都注明,指向项目外的链接直接忽略;只作上下文,不给审查者看 | `core/src/agents_md.rs` |

- [x] R8 守卫 r268:compaction-drops-what-the-user-said、summary-reads-only-the-tail、
      snip-fires-without-pressure、overflow-shrink-drops-the-task、runtime-state-lost-to-compaction
- [x] R9 守卫 r269:failed-subagent-looks-alive
- [x] R10 守卫 r270:catch-up-reads-a-seq-as-a-row-number、restart-reissues-sequence-numbers、
      another-processs-rows-read-as-the-future、expired-cursor-is-silent、slow-consumer-hole-is-silent
- [x] R11 守卫 r271:child-opens-its-own-budget、recovery-requests-ride-free、
      budget-refusal-takes-the-paid-part-with-it
- [x] R12 守卫 r272:scratch-workspace-instructs-its-own-agent、instructions-follow-links-out
- [x] 独立审查 守卫 r273(21 条):第一版通过了自己的测试和守卫,但另外的审查者确认了 23 处缺陷,
      又提出 3 处,已在两侧修复。只有一处按已知限制记录:进程崩溃后,未入库的流式片段编号会被重新使用。
      归纳见 [加固记录](HARDENING_NOTES.md)
- [x] 第二次独立审查 守卫 r274(17 条):审查的是修复之后的代码,确认 29 处(两处是同一个缺陷),其中 8 处是上一轮修复自己引入的。
      R11 的守卫 budget-refusal-takes-the-paid-part-with-it 也因此失效过:后来的修复让它的测试在
      去掉被保护的代码后仍能通过,现已改用能区分两者的测试
- [x] 第三次独立审查 守卫 r275(9 条):审查第二轮修复,确认 22 处(两对重复),都已处理。
      主要有:取消委派时仍会无限等待事件接收方;审查者说「DEFER,无法判断是否 ALLOW」会被当成批准;
      唤醒队友的消息在第二次 snip 时丢失;队友会话从不认领租约。Go 侧新增的测试逐条用变异验证过
- [x] 第四次独立审查 守卫 r276(9 条):只审查第三轮修复,确认 10 处,都已处理。最严重的一处是第三轮引入的:
      队友有了租约之后,任何超过 120 秒的单步(例如等待人工批准)都会让它悄悄停下,即使只有一个进程。
      现在租约到期后,只要没有别的进程持有会话或改动过它的转录,就继续执行。其余主要是:模型生成过程中取消仍会等待事件接收方;
      Go 的 HTTP 追加指令在认领期间会被确认却丢失
- [x] 第五次独立审查 守卫 r277(7 条):只审查第四轮修复,确认 10 处(两对重复),没有严重问题,都已处理。
      主要有:会话被别的进程接管后,取消操作报错且客户端收不到结束事件;事件接收方在停机之前就已卡住时,
      停止工作流仍会无限等待

**默认值。** R8–R10 直接生效。R11(`MINILOOP_TURN_TOKEN_BUDGET`)和
R12(`MINILOOP_PROJECT_DOC_MAX_BYTES`)默认 0,即关闭:前者会让长任务提前停下,
后者会让仓库内容进入提示词,都应由部署方决定。

**与 Codex 的有意差异。**
- Codex 的用户消息预算是 20,000 token,从最新的往回填;这里取 20,000 与压缩阈值五分之一中的
  较小值,并先给第一条消息留四分之一。只按新旧填充,长会话里最先丢的正是任务本身。
- 项目指令只对绑定的工作区生效。mini-loop 的临时工作区里全是模型自己写的文件,
  加载它们等于让模型给自己下指令。
- 预算在进程内,重启后重新计算。没有全局或按 owner 的配额,见
  [Grok Bot 对照评估](GROK_BOT_ARCHITECTURE_REVIEW.md) 的 G4。

**看过但没有采纳。**
- 世界状态的分节差分注入:运行时事实有三类(待办、上下文压力档位、记忆索引),合并成一条消息,
  任何一类变化都会整条重发。目前没有测量过重发的开销,需要时再做分节差分。
- 按模型切换的压缩实现、远程压缩:依赖服务端能力,与 §8.9 的结论相同。
- 工具并行的读写锁:现有分组已经保证顺序,换成锁反而会丢掉顺序。
- Linux 沙箱(bubblewrap 加 seccomp):确实欠缺,但需要新的原生程序和 Linux 验收环境,
  放在 [Rust port 设计方案](RUST_PORT_DESIGN.md) 的第一步。

### 明确不做(§8.9)
- remote compaction(依赖服务端能力)、MITM 网络代理(重型,sandbox+
  deny-list 够用)、服务端下发 prompt(单 provider 收益有限)。

## 进度日志
- R1(2026-08-28):两项落地 + 文档修正;全量 1863 passed / 18 skipped;
  新守卫 2 条均 load-bearing。未提交(待授权)。
- R2(2026-08-28):姿态通告 + flush 协议注释;5 个新测试;全量 1868 passed /
  18 skipped;守卫 r254 load-bearing。未提交(待授权)。
- R3(2026-08-28):审批即学习(会话级 remember 授权 + 黑名单);8 个新测试;
  全量 1876 passed / 18 skipped;守卫 r255 ×2 load-bearing,r100 锚点随
  代码同步更新并复验。未提交(待授权)。
- R4(2026-08-29):模型提议免批前缀(诚实性校验 + 变长匹配 + UI remember
  控件);py 3 个新测试 + DOM 桩 1 个,兼容并行会话的 UI 重设计与其
  deepEqual 断言;全量 1880 passed / 18 skipped;守卫 r256 load-bearing。
  未提交(待授权)。
- R5(2026-08-29):Activity R8-1/R8-2 agent+helper 侧(activity_update
  事件契约、显式 activity_id 关联、保守工具投影);9 个新测试;
  invariants 72 模块全过、scans 19 全锚定、diff --check 干净;全量
  1889 passed / 18 skipped;守卫 r257 load-bearing,r21 锚点同步复验。
  未提交(待授权)。
- R6(2026-08-29):Activity R8-3/R8-4 UI 侧收口(分组/时态/降级/幂等);
  DOM 桩 34 全过(+3),py webui +1;真浏览器验收通过;全量 1890 passed /
  18 skipped。R8 四步全部完成。未提交(待授权)。
- R7(2026-08-29):§8.7/§8.6 两项评估以代码证据收口(前者已泛化、
  后者对 Anthropic wire 形态不适用),零代码变更。**队列清空:调研文档
  §8 全部行动项(1-5)+ 使用反馈项(R8 四步)+ 两项评估(6-7)全部
  完成或有据关闭;§8.9 为明确不做。追齐目标在既定范围内达成,循环停止。**
