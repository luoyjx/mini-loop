# Proactive 0.7.0 与 0.8.0 的基础能力验收

## 结论先行

在 0.6.0 的共享工作区上，用户现在可以按 Bot 选择六家服务商之一，保留原来的历史，随时切回本地。0.8.0 的第一部分随 0.7.0（18）交付。明确的办公请求在本地执行，普通问题可以使用选定模型，模型给出的行动建议需在原对话中确认。独立 Router 保留调度和委派权。没有新增第三方依赖。

2026-12-30 在 Mac 上用隔离目录、合成密钥及模拟上游验证了六种请求、响应和中断路径。下文客户端截图来自实际运行的应用，回复、费用和延迟均为测试数据。没有用付费账号向供应商发送消息。不能据此推断账号可用性、首字延迟、真实账单或文本质量。

## 复现与验收

| 目标 | 做法与结果 |
| --- | --- |
| 六家协议 | [适配器测试](../../proactive-router/providers.test.mjs)使用生产请求构造和流解析，覆盖 OpenAI、Anthropic、Google Gemini、DeepSeek、阿里云 Qwen、Z.ai GLM。验证目标、认证头、输出上限、分块、用量、截断、格式错误和取消。模型 ID、部署区域、价格及各厂商官方出处见[协议清单](../../proactive-router/providers/README.md)。 |
| Bot 隔离 | 先存记录，再提普通问题，连续切换六家后切回原服务商。每次切换后首次请求只带当前问题和系统指令。固定已继承的同一服务商不打断生成。旧客户端和选择过期的发送不会被转发给别家。 |
| 成本与恢复 | 按 UTC 日跨 Bot 预留，最终用量和正式回复一起入库。试验跨午夜、用量缺失、撤销密钥、停止后迟到的结果及进程重启。单次和连续三次本地结算写入失败均只调用一次模型。没有成功写回时保守保留估算并提示中断。见[故障用例](../../proactive-router/model-runtime.test.mjs)。 |
| 轻量判断 | 发送 `Could you remind me to call Legal in 10 minutes?`、`20分钟后提醒我确认日程`、`We’re still waiting on Finance.`、`Remember that Maya owns Atlas.` 和 `Can you put together a short brief for Atlas?`。得到两个提醒、一项待确认跟进、一条记录和一份异步简报，模型请求数保持为零。 |
| 建议边界 | 仅允许与用户原文匹配的简报或跟进提议。拒绝凭空添加的项目、否定句以及用 Atlas 匹配 AtlasX 的情况。模型返回 `Watch Atlas` 只能显示正文，不能创建跟踪。 |
| 连续聊天 | 原生与手机连接页都能观察片段、停止生成并查看费用。生成时问 `Who owns Atlas?`，先收到本地回答。稍后的模型回答标出原问题。草稿仍在当前设备，切换 Bot 后不会串入另一段对话。 |

## 在客户端找到它

Mac 选择 **Window → Connect to Router… → This Mac → Connect**，点击顶部 **Router → Models & usage**。在 **API keys on this Mac** 下选择服务商，点 **Add key…**，保存后再用 **Replies** 选择。手机连接页点时钟，选择 **Model & usage…**。静态手机演示独立运行。详细步骤见[原生客户端](../../apple/README.md#use-a-cloud-model-in-070)和[工作区设置](../../proactive-router/README.md#optional-model-replies)。

| Mac 实际界面 | 手机连接页 WebKit |
| --- | --- |
| [设置、密钥状态与预估费用](proactive-models-settings-mac-2026-12-30.png) | [选择服务商](proactive-models-choose-web-2026-12-30.png) · [窄屏深色模式](proactive-models-usage-dark-web-2026-12-30.png) |
| [生成中继续输入](proactive-models-model-stream-mac-2026-12-30.png) | [流式文字与停止](proactive-models-stream-web-2026-12-30.png) |
| [穿插本地问题后的答复](proactive-models-model-answer-mac-2026-12-30.png) | [展开用量与草稿](proactive-models-receipt-web-2026-12-30.png) |

新工作区默认 **Local only**，每日估算限额 1 美元，单次最多输出 512 个 token。预算改为 0 可暂停新付费请求。Mac 截图里把测试限额改到 0.50 美元和 320 个 token。模型密钥只写入本机 Router 私有目录下权限 0600 的明文 `models.json`。连接令牌允许对方切换已配置的模型并使用共享额度。停止生成无法撤销服务商已接受的请求。限额控制请求是否发出，实际费用以服务商为准。

## 验证记录

在 64 GiB Mac 上串行执行重型验证，使用 `nice -n 10`、进程树 RSS 预算 5 GiB、系统可用内存下限 25%。最终检查没有因内存压力中止。

- `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` 在 Node 22.24 与 22.12 下各通过 138 项。22.12 另加 `--experimental-sqlite`。
- `apple/scripts/test-domain.sh` 通过 83 项。`apple/scripts/test-long-chat.sh` 通过 22 项，包括 1,000 和 10,000 条记录的本地 SQLite 与 WebKit。未将本机数据推算成网络工作区性能。
- `CONFIGURATION=Debug apple/scripts/build-mac.sh` 生成隔离测试应用。`node apple/scripts/test-bots.mjs <app>` 的 17 项和 `node apple/scripts/test-connected.mjs <app>` 的 6 组均通过。图形会话出现沙盒扩展警告，两次均执行至最后一条断言并正常退出。
- 临时 WebKit 脚本用 402 × 874 明色和 320 × 568 深色窗口验证双客户端、提醒、简报、授权变化、草稿、切换模型、用量和停止。空闲后不再请求流片段。网页验证与 iOS 原生验证分开。
- `apple/scripts/build-mac.sh` 完成 Release 构建，`codesign --verify --deep --strict` 和 `plutil -lint` 通过。安装后确认本机工作区标识、消息内容和三个原有本机存档校验一致。正式设置页列出六家服务商，保持本地模式，零模型请求。
- `.venv/bin/python -m pytest -q` 通过 2,564 项，跳过 28 项，104 条警告。没有改动 Go、Python 包、扫描器或守卫实现。
- 当前环境缺少 iPhoneOS SDK。`xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` 通过语法检查，提示使用 macOS sysroot。原生 iPhone 编译、签名、安装及真机验证尚未完成。

## 架构证据

[README 架构图](../../README.md#architecture)将意图、预算与适配层放在可选的 Router 进程内，外部只连接选中的一家模型服务。内置 imagegen 先更新[分层底图](../mini-loop-layered-architecture.png)与[精确提示词](../mini-loop-layered-architecture.prompt.txt)，再生成[本轮高亮图](proactive-models-map-2026-12-30.png)与[精确提示词](proactive-models-map-2026-12-30.prompt.txt)。底部金色区域标明仅发送获准的对话，提议需要用户确认。

复核 `ast-outline README.md`，以 Archify 从[规格](../mini-loop-system.architecture.json)重新生成[交互架构图](../mini-loop-system.architecture.html)。检查明暗模式、查找、聚焦、说明卡和 SVG 导出。

```text
diagram_type: architecture
output: /Users/yanjixiong/github/mini-loop/docs/mini-loop-system.architecture.html
specification_sha256: 4e683375c8b1145cf7363216a6542eeb25de96394c5e99d9348f5ee4e4f0b33b
artifact_sha256: 11c9caff66a512fa3629f9653a806cdf5b8e21e32906164c0af738668d9ac957
validation: 9/9 showcase, 0 errors, 0 warnings
visual_review: passed
correction_rounds: 0
```

## 下一步可复测的边界

用各区域可用的测试账号逐家发送一条无敏感内容的短问题，核对首字、结束原因、计量和实际费用。在具备完整 Xcode 的 Mac 上构建 iPhone 版本，验证可信 HTTPS 连接、切后台后重连和中断时保留草稿。继续保留一个 Bot 一条历史，优先测量长对话工作区整份快照的传输开销。
