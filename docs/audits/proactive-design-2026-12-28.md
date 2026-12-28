# Proactive Agent 架构设计审阅

## 摘要

在 `86b53fb` 上按 [README 架构图](../../README.md#architecture) 核对 [客户端](../proactive/README.md)、[Go 个人助理](../../go/assistant/README.md)和 [Rust 可选观察](../RUST_PROACTIVE_AGENT.md)。[设计文档](../PROACTIVE_AGENT_DESIGN.md)提出在 Go 助理内区分长期约定、单次检查和有界任务。它还区分了原型的本地审阅与现有 Go 发件箱的外部效果权限。本轮只提交设计、图和研究索引，无运行时改动。

## 图与证据

- [目标交互图](../proactive/agent.html)从[独立 JSON](../proactive/agent.architecture.json)生成。[PNG](../proactive/agent.png)由图中导出功能生成。图按改价、取证、回访、审阅提供四条阅读路径。默认缩放可能隐藏状态标签，放大或查看 PNG 可见原型、复用、扩展与新增的区分。
- [本轮高亮图](proactive-design-2026-12-28.png)由内置图像工具根据[原始提示词](proactive-design-2026-12-28.prompt.txt)编辑[分层底图](../mini-loop-layered-architecture.png)。金色标出 Go 个人助理、身份、工具审批、SQLite 和动作日志。高亮只表示设计涉及的边界，不能据此推断已开放远程设备认证。
- 现有系统未增删组件或改变默认值。用 Archify 对 [全局规范](../mini-loop-system.architecture.json) 执行 `validate architecture` 与 `deliver architecture`，参数为 `--quality showcase --json`。9 项通过，0 个错误和警告。临时输出和[仓库系统图](../mini-loop-system.architecture.html)逐字节一致，SHA-256 为 `c11e84fc6f0e1d4c25ac477a1f1c5bf187a5f63df8e7378e8554a8738e7135e6`。在 Chromium 中检查了 Go 个人助理所在区域。
- 目标图首次校验发现三条竖线的标签碰到节点，调整后重新通过上述校验和交付。在 Chromium 中查看明暗主题、连线、卡片和导出图，操作章节切换及节点查找。下列回执仅对应本轮提案图。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/proactive/agent.html
specification_sha256: fe302df0ea88b13b5d9bdc6b34685a1feab823e0307185f30c8401e409164c42
specification_bytes: 4781
artifact_sha256: 365a6ef97c588ae1f933e0c7814d38f2e75edc5a5e97f6e088348b1701a3fd9b
artifact_bytes: 618518
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 1
```

## 已验证的现有行为

- `node --test docs/proactive/session.test.js` 通过 5 项。覆盖改价后历史、补查去重、暂停与静音、本地审阅和过期、线索与旧页面写入。
- 在 `go/` 运行以下命令，通过 17 项。覆盖现有任务预算、领取与恢复、线程权限、候选处理、问答、暂停、长轮询、审批、回环入口和事务结算。

```sh
GOPROXY=off GOMAXPROCS=2 GOMEMLIMIT=2GiB GOFLAGS="${GOFLAGS:-} -p=1" nice -n 10 go test -parallel=2 -count=1 -v -run '^Test(TaskChecksAgainUntilItsBudgetRunsOut|TaskStoreClaimsChecksExactlyOnce|WorkersOnlyChangeTasksOnTheirThread|UpcomingEventIsRemindedOnce|StateLongPollAnswersWhenSomethingChanges|TurnOutcomeCommitsAsOne|BatchClaimKeepsOneThreadAndOneTrustClass|WorkerQuestionWaitsForTheUserAndTheAnswerReturnsToItsThread|TurnWithoutAReportIsDeliveredAsNotify|PauseHoldsProcessingAcrossARestartAndResumeCatchesUp|TriageObservesInferredCandidatesUntilTheUserHandsThemOver|JobsCanBeStoppedAndSurviveARestart|ProactiveFlowDraftsButNeverSendsWithoutApproval|RoutineSlotFiresOnceAndCatchesUpAfterDowntime|RestartRoutesFollowUpToRestoredWorker|InterruptedTriggersRequeueAndProposalsDedupe|HandlerRefusesForeignHostsAndFormPosts)$' ./assistant
```

## 文档检查与范围

- 在 `research-site/` 使用已有的 Node 22.24.0 运行 `npm run content`、`npm test`，索引 27 篇，构建和 5 项测试通过。额外调用本地构建的 Worker 渲染新详情页，核对 HTTP 200、正文、8 张表和链接。索引由脚本生成，文档提交后再次生成以固定来源提交号。
- 使用 `ast-outline` 复核两个 README、方案和本记录。检查相对链接、两个 JSON 示例、图的哈希、`git diff --check` 和 `git diff --cached --check`。
- 验证串行运行，以 `nice -n 10` 降低优先级。64 GiB 主机使用 5 GiB 的进程树 RSS 预算和系统空闲 25% 的停止阈值。未触发资源停止。
- 未改动 Python、Go、Rust 运行时代码或工具护栏，未运行全仓 pytest、专项守卫、全量 Go 测试及 vet、race 或 Rust 构建。未部署服务。设计中的检查表、双端同步、后台恢复、真实连接器和系统通知仍需实施后验收。
