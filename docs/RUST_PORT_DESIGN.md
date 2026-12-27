# mini-loop Rust port 设计方案

## 结论先行

仓库已有可独立运行的 [Rust 核心版](../rust/README.md) 和 Linux 命令隔离程序 `ml-confine`。核心版提供命令行、HTTP/SSE、Web UI、会话和工具循环。Python 与 Go 也可以单独接入隔离程序。三套运行时仍分别构建、分别发布。

2026-12-27 的扩展迭代以 `910570a` 为基线。下文保留立项时的规模比较、阶段目标和约束，实际运行方式以 [Rust 使用说明](../rust/README.md) 为准。具体检查及限制见[交付记录](audits/rust-port-2026-12-27.md)。本轮只用脚本模型及本地协议测试，未验证真实模型质量或吞吐提升。

原方案中的 B 已实施。可执行文件使用系统 SQLite，HTTPS 请求使用系统 curl。集成采用线程、同步事务及协作取消。Linux 隔离程序直接调用内核接口。扩展通过 `ml-runtime` 的 `Harness` 和 `Extension` 注册，共享会话、模型计量、权限门和动作日志。下文的阶段划分保留原始设计语境。

## 2026-12-27 扩展实现

默认工具增加 `load_skill` 和内置 `code_review`。`MINILOOP_FEATURES=all` 启用任务图、后台命令、UTC 定时任务、团队、工作树、记忆、目标和计划。MCP 进程、工作流、验收、改进提案、模型决策、AST、请求优化和本地助理受部署配置控制。独立服务与实际开关见[架构图](architecture/rust-core.html)和[使用说明](../rust/README.md#extensions)。

配置状态数据库时，扩展按会话在版本 7 旁表 `ml_features` 保存脱敏记录，写入受租约约束。后台进程不恢复，cron 重启后需要重新授权。工作流按拓扑顺序串行执行，团队复用有预算的同步子代理。个人助理以只读轮次处理提醒，草稿需人工审阅，发件箱仅在本地可见。Go 的外部通信和集群服务仍独立运行。验证范围及差异见[扩展验收记录](audits/rust-extensions-2026-12-27.md)。

## 评估范围和版本

| 对象 | 基线 |
| --- | --- |
| mini-loop | `531106a` 加本轮 R8–R12 改动，见 [Codex 对齐计划](CODEX_PARITY_PLAN.md) |
| Codex | `f70b6e7ccc663fff004ce597cfd863d7c40590d1`（2026-12-24），只读源码，未构建、未运行 |
| 规模数据 | `wc -l`，含注释和空行；Codex 的数字含测试 |

事实、判断和建议分开写：带文件路径或数字的是核对过的事实；“建议”“应当”是判断。

## 立项时的规模

| 部分 | 行数 | 说明 |
| --- | --- | --- |
| `python/mini_loop/` | 36,507 | 行为的权威来源 |
| 其中本方案 P0–P3 涉及的模块 | 16,385 | P0：blocks、events、run_context、permissions、tool_policy、compaction、project_instructions、caching、prompts、secrets；P1：agent、registry、tools、builtins、token_budget、stuck、spill、invariants；P2：storage、actions、session、manager、server、auth、config、trajectory；P3：providers、recovery、subagents、approvals、guardian、metering |
| Go 非测试代码 | 108,486 | 其中 `assistant/` 11,265 行是 Go 新增，不是移植 |
| Go 中为重现 Python 文本语义而生成的数据表 | 14,555 | `internal/pytext` 的三张表和 `provider/idna_tables.go` |
| Go 测试 | 111,334 | |
| 共享合同样本 | 271 份 `python-*.json` | Python 导出，Go 回放 |

去掉 assistant 和生成的表，Go 仍有约 83,000 行，是 Python 的 2.3 倍。多出来的部分里有相当一块在重现 CPython 的偶然行为：`str.strip` 认哪些空白、`int()` 接受哪些写法、`json.dumps` 如何输出 NaN 和孤立代理项、IDNA 和 NFC 的版本差异。Go port 的目标是完整对齐，这么做是合理的；Rust port 不应该继承这个目标。

## 立项时的方案比较

| 方案 | 得到什么 | 代价 | 判断 |
| --- | --- | --- | --- |
| A. 只做隔离程序 | Linux 上的命令隔离，Python 和 Go 同时可用 | 一个小 crate 和 Linux CI | **先做** |
| B. A 加核心运行时 | 单一二进制；规则由类型保证；可嵌入 | 第三套实现的长期维护 | A 交付后按需决定 |
| C. 全量对齐 Python | 功能齐全 | 参考 Go port 的规模 | 不建议 |

实现按核心版的范围交付。扩展功能仍按需评估。

## 合同分三类

[样本清单](../rust/contracts.toml)列出每份样本的处理方式和测试路径。自动检查覆盖新增、删除、重复及缺少测试源文件。A、B 只承诺测试实际比较的字段和用例。C 也包含不在核心版范围内的功能。尚未逐份直接回放的样本单列为 `open`，不能计入对齐证据。

| 类别 | 要求 | 例子 |
| --- | --- | --- |
| **甲：逐字节一致** | 别的进程会读到它，或模型会看到它 | SQLite 行、动作指纹、HTTP/SSE JSON、发给模型的消息和工具 schema、拒绝文案、压缩后的转录 |
| **乙：行为一致** | 次数、顺序、上限、状态转换一致，文案可以不同 | 重试次数、并发分组、审批超时、预算停止点、诊断日志 |
| **丙：不移植** | 在边界上明确拒绝，不模仿 | NaN/Infinity、孤立代理项、CPython 数字写法、非对象的工具参数根、旧存档的投影 |

对于无法解码的存档，先在副本上执行 `mini-loop inspect DATABASE`。检查只输出各表计数和拒绝原因。Rust 拒绝不支持的记录，不自动迁移或清理原始数据。

### 甲类里最容易错的一处

动作日志里有两个哈希，作用不同，不能混用：

- **`action_id` 是幂等键**，决定“这个调用是否已经执行过”。它是会话 id、消息 id、`tool_use` id 和工具名用 NUL 连接后的 SHA-256；没有 `tool_use` id 时是随机值（`python/mini_loop/agent.py` 的 `_tool_action_id`）。它不含输入：改完代码后再跑一次同样的 `pytest` 是新动作。
- **`input_hash` 只检查不可变性。** 输入先经 `json.dumps(sort_keys=True, …)` 编码再取 SHA-256（`python/mini_loop/actions.py` 的 `_payload_hash`）。同一个 `action_id` 配上不同的 `input_hash` 会报冲突，工具不会执行。

容易错的是第二个。Python 写 `1e+16` 和 `1e-05`，而 Rust 常用的最短浮点格式写 `1e16` 和 `1e-5`。格式差一个字符，哈希就不同。换运行时恢复会话时不会重复执行，但已记录的结果取不回来，模型只会看到一条冲突错误。

因此输入编码要单独实现并用样本锁定，不能直接用 `serde_json::to_string`。还要保留大整数：`serde_json` 默认会把超出 64 位的整数变成浮点数。`action_id` 的推导同样要有样本。

## 架构

```mermaid
flowchart TB
    cli["ml-cli<br/>装配、信号、退出码"]
    server["ml-server<br/>HTTP / SSE / 认证"]
    runtime["ml-runtime<br/>会话、轮次、子代理、审批"]
    context["ml-context<br/>压缩、保留、缓存断点、项目指令"]
    policy["ml-policy<br/>权限判定、能力、动作指纹"]
    provider["ml-provider<br/>模型传输、流式解析、预算、恢复"]
    store["ml-store<br/>SQLite、租约、轨迹、溢出文件"]
    exec["ml-exec<br/>文件、Shell、进程组"]
    confine["ml-confine<br/>独立隔离程序"]
    protocol["ml-protocol<br/>消息、事件、标识、用量"]

    cli --> server --> runtime
    cli --> runtime
    runtime --> context & policy & provider & store & exec
    context --> protocol
    policy --> protocol
    provider --> protocol
    store --> protocol
    exec --> policy
    exec --> protocol
    exec -. "argv" .-> confine
```

规则：

- `ml-protocol`、`ml-policy`、`ml-context` 共享同步接口。`ml-contracts` 提供测试读取器。
- 五个中间 crate 之间只允许一条依赖：`ml-exec` 依赖 `ml-policy`，因为执行入口的参数类型 `Admitted` 必须定义在有权构造它的 crate 里。其余由 `ml-runtime` 接起来。一个测试读取 `cargo metadata`，出现第二条就失败。
- 另外两个凭证类型放在使用方：`ModelPermit` 定义在 `ml-provider`，只能由那里的预算对象发放；`Masked<T>` 定义在 `ml-protocol`，只能由同一处的脱敏器产生，这样 `ml-store` 不必依赖 `ml-policy`。
- `ml-confine` 不依赖其他 crate，Python 和 Go 可以单独使用它。

Codex 是反面参照：它的工作区有一百多个 crate，但 `core` 一个就有约 60 万行（含测试）。拆出 crate 不会自动让核心变小，所以这里给 `ml-runtime` 设行数上限，见“阶段”。

## 让类型承担规则

下面每一条今天都有测试或扫描在守，Rust 可以把其中一部分变成编译错误。

| 规则 | 今天靠什么 | Rust 里靠什么 |
| --- | --- | --- |
| 工具只能经过唯一的执行闸门 | 源码扫描 | `exec` 只接受 `Admitted<ToolCall>`，该类型的构造函数是 `ml-policy` 私有的 |
| 每个工具调用都有结果 | 中断时修复转录 | `OpenBatch` 的 `Drop` 补上“结果未知” |
| 子代理有开始就有且只有一个结束 | `finally` / `defer` | `SubagentRun` 的 `Drop` 发出 `cancelled` |
| 事件序号不等于存储行号 | Go 有两个类型，Python 靠纪律 | `EventSeq` 与 `RowOrdinal` 是两个类型 |
| 存档内容不授予权限 | 解码后重新构造 | `Authority` 不实现 `Deserialize` |
| 写盘和发事件前先脱敏 | 源码扫描 | 存储、事件、轨迹的入参类型是 `Masked<T>` |
| 预算用完后不再发起模型调用 | 调用点检查 | `Provider::complete` 要求传入 `ModelPermit` |

第四行有直接证据。本轮在 Python 里发现续传代码把 `seq` 当 `ordinal` 用，探针显示 260 条已存事件里漏掉 60 条；Go 版本因为两者类型不同，没有这个错误。

核心片段：

```rust
/// An assistant message whose tool calls have no results yet.
#[must_use]
pub struct OpenBatch<'t> {
    transcript: &'t mut Transcript,
    calls: Vec<ToolCallId>,
    results: Vec<ToolResult>,
}

impl Drop for OpenBatch<'_> {
    // Synchronous on purpose: a turn can be dropped at any await point.
    fn drop(&mut self) {
        let mut done = std::mem::take(&mut self.results);
        // Walk the calls, not the results: the order is part of the contract.
        let results = self.calls.iter().map(|id| {
            match done.iter().position(|result| result.id == *id) {
                Some(at) => done.swap_remove(at),
                None => ToolResult::unknown(id.clone()),
            }
        });
        self.transcript.push_results(results.collect());
    }
}
```

这里有一处与 Python 的有意差异：一批调用被中断时，Python 把整批都记为“结果未知”，因为结果要等整批完成才写回；这份设计保留已经完成的那些。两种转录都合法，两边都能读。它要作为例外写进 `rust/contracts.toml`，不能让样本回放时才发现。

这带来两个约束：

- 发布配置必须保留 `panic = "unwind"`，否则崩溃时 `Drop` 不执行。
- 进程被杀时 `Drop` 也不执行，所以恢复会话时的转录修复仍然要有。类型减少出错机会，不替代恢复路径。

类型也管不了文案、顺序和时序，这些继续靠样本和变异测试。

## 并发与取消

会话按轮次串行执行，使用线程和 `CancelToken`。等待模型、工具、审批和并发许可时要能响应取消。只读调用可以并行执行，结果按输入顺序写回。打开的工具批次由 `Drop` 收尾。子进程使用独立进程组，取消和超时时会清理该组。主动脱离进程组的程序超出这项保证。

## 各部分的具体选择

### 存储

`ml-store` 通过系统 SQLite 接口管理第 7 版表结构，可以创建新库。旧库先用原运行时升级。打开前先备份，再使用 `inspect`。会话写入受租约保护，重新接管时先检查存档中的动作。已开始但无结果的动作要先核对效果，不能直接重做。自动化测试在临时数据库中验证 Python → Rust → Python 交接。

### 模型调用

- 只支持 Anthropic 兼容接口，第一版只支持 API key 和自定义 `base_url`。OAuth、联合身份和配置文件发现留在 Python 和 Go。
- 流式增量只用于显示，最终消息才写入转录。
- 恢复策略与现有合同一致：重试、扩大输出上限、两段式上下文收缩、后备模型。预算许可在每次实际请求前获取，成功后按用量结算；没有报告用量时按估算结算。

### 上下文

- 压缩、用户消息保留、缓存断点、项目指令都是纯函数：输入消息和字节，输出消息。文件读取由 `ml-runtime` 完成后传入。
- 直接回放 `python-context.json` 和 `python-codex-parity.json`。

### 错误

- 工具失败是数据，写回给模型；只有让轮次无法继续的问题才是 `Err`。Codex 的 `FunctionCallError` 做了同样的区分（`RespondToModel` 与 `Fatal`）。
- 每个 crate 一个错误枚举，`ml-cli` 负责翻译成退出码和文案。

## 第一步：Linux 隔离程序

### 接口

```text
ml-confine --policy '<json>' -- /bin/sh -c '<command>'
ml-confine --check
```

策略字段与 `SeatbeltSandbox` 的现有参数一一对应：

| 字段 | 含义 |
| --- | --- |
| `version` | 不认识的版本直接拒绝 |
| `writable_roots` | 可写目录，包含会话工作区和链接工作树的共享 `.git` |
| `unreadable_roots` | 不可读的凭证路径 |
| `allow_network` | 默认 `false` |

Python 和 Go 都提供 `ConfineSandbox`。默认工厂查找受信任的绝对路径并运行 `--check`。只给工厂传入工作区并不会自动给已有的运行时安装沙箱。

### 机制

`ml-confine` 在 Linux 上直接创建隔离的用户、挂载和 PID 命名空间，重建受限的文件系统视图。默认再隔离网络。Landlock 约束写入权限，seccomp 过滤系统调用。要求内核支持 Landlock ABI 2 或更高版本，并允许创建所需的命名空间。拒读列表只保护已有路径和识别到的挂载别名。要防止之后创建的敏感文件被读取，应保护上层目录。额外副本或其他硬链接需单独考虑。

标准输出与错误应使用管道、终端或空设备。作为输入的普通文件需要能在受限视图内重新打开。调用方仍负责凭证清理、资源限额与工作区可信性。

### 失败时必须拒绝

`--check` 通过真实隔离路径执行探测。受容器或主机策略限制时，探测会报错。隔离程序遇到无效策略或无法隔离时拒绝执行命令。已选择的后端失败时不会重试宿主执行。

Python、Go 仍需显式注入后端，要求强制隔离时设置 `require=True` 或 `Require`。Rust 默认必须具备可用的后端，可信部署可显式设置 `MINILOOP_SANDBOX=off`。

### 验收

以下用例在真实 Linux 上运行，不用模拟：

- 工作区内可写，工作区外、兄弟工作树和共享 `.git` 以外的路径不可写；
- 链接工作树里 `git commit` 成功；
- 凭证文件读不到，复制也读不到，经符号链接也读不到；
- 默认无法连接本机和外部端口，打开网络后可以；
- 默认无法连接工作区外正在监听的 Unix 套接字，也无法向数据报套接字的路径发送；
- 默认配置下 `asyncio.run(asyncio.to_thread(time.sleep, 0))` 能正常结束；
- `echo x > /dev/null` 成功，`/proc` 里只有隔离环境自己的进程；
- 在 x86-64 上用 x32 调用号发起 `socket(AF_INET)` 和 `connect()` 被拒绝；
- 超时和取消后没有残留进程，包括脱离进程组的后代；
- 上面每种不可用情况都拒绝执行。

## 立项阶段目标

以下为原始验收目标。已交付功能、实际行数及未验项目请以[验证记录](audits/rust-port-2026-12-27.md)为准。

行数上限是控制范围的决定，不是工作量预测。不含测试和生成文件。

| 阶段 | 交付 | 通过条件 | 停止条件 |
| --- | --- | --- | --- |
| **P-1** 隔离程序 | `ml-confine`；Python 和 Go 后端 | 上节全部验收用例；两边现有测试不变 | 目标部署环境大多不允许用户命名空间 |
| **P0** 合同与协议 | `contracts.toml`、`ml-protocol`、`ml-policy`、`ml-context`、存量数据检查命令；≤ 6,000 行 | 相关甲类样本全部通过；指纹样本逐字节一致 | 真实数据库里丙类行很常见 |
| **P1** 离线循环 | `ml-exec`、轮次、并行分组、取消；最小的 `ml-provider`：`Provider` 接口、`ModelPermit`、预算对象、脚本化模型、预算用完时截断回复的处理；累计 ≤ 12,000 行 | 循环、权限、压缩、预算样本通过；随机取消点测试下转录始终合法 | 超过行数上限，或甲类样本需要大量例外 |
| **P2** 持久与服务 | `ml-store`、恢复、HTTP/SSE、现有 Web UI；累计 ≤ 18,000 行 | Python 与 Rust 轮流接管同一会话；续传样本通过；UI 资源原样可用 | 无法与 Python 共用数据库文件 |
| **P3** 真实模型 | `ml-provider` 的 HTTP 传输和其余恢复策略、子代理、审批；累计 ≤ 25,000 行 | 线协议样本通过；按现有预算授权做一次小规模真实运行 | 没有确定的使用方 |
| **P4** 按需扩展 | 后台任务、cron、任务图、团队、MCP，逐项加入 | 每项有使用方和对应样本 | — |

不移植：`go/assistant`、`deepagents-server`、AST 适配、token 效率管线、工作流、自改进、验证循环、开发热重载、CPython 诊断。需要这些功能时使用 Python 或 Go 版本。

## 验证方法

- **样本回放。** 直接读取 `go/testdata`，不复制。Python 仍是唯一的导出方。
- **跨运行时测试。** 同一个数据库文件，Python 跑一轮，Rust 跑一轮，再回到 Python，比较转录、事件序号、动作状态和租约。
- **随机取消。** 在每个 `await` 边界注入取消，检查三件事：转录配对合法、子代理事件成对、没有残留进程。
- **变异测试。** 复用 `verify_guards.py` 的锚点做法，让每条变异可以指定用 `cargo test` 验证。已经由编译器保证的规则改为“应当编译失败”的用例。
- **资源控制。** 沿用仓库规则：构建和测试串行，`CARGO_BUILD_JOBS=2`，测试线程为 2，`nice -n 10`，监控进程树内存。调试信息只保留行号表，减小产物。

## 实际依赖

沿用工作区锁定的 Rust 1.101.0 和 `Cargo.lock`。直接依赖为 `libc`、`seccompiler` 和 `serde_json`。系统 SQLite 和 curl 由部署环境提供。运行时用标准库线程及同步 I/O。构建和复核过程中没有添加新的第三方包。

## 风险

| 风险 | 影响 | 应对 |
| --- | --- | --- |
| 三套实现同时维护 | 每个行为改动要做三次 | 只承诺甲类；没有使用方就停在 P-1 |
| 输入哈希编码有偏差 | 恢复时报冲突，已记录的结果取不回来 | P0 先做 `action_id` 和 `input_hash` 样本；跨运行时测试覆盖恢复 |
| 取消丢失清理 | 残留进程或不配对的转录 | 同步 `Drop`、进程组、随机取消测试 |
| 范围逐步扩大 | 重复 Go port 的规模 | 行数上限和逐份样本归类 |
| 用户命名空间不可用 | 隔离程序在部分环境无效 | `--check` 如实报告，拒绝降级执行 |
| 不可信数据触发严格解码失败 | 旧会话部分行不可见 | 隔离行保留原始字节并计数上报 |

## 证据边界

- Codex 部分来自对固定版本的源码分析。
- Rust 已交付核心运行时、隔离程序及上文列出的可选扩展，尚未覆盖全部 Python 行为。逐项差异见[样本清单](../rust/contracts.toml)。
- 在目标 Linux 主机上运行 `ml-confine --check` 和 [验收脚本](../rust/tools/confine-acceptance.sh) 后再部署。容器内的测试结果只适用于测试时的环境。
