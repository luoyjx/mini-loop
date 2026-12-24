# mini-loop Rust port 设计方案

## 结论先行

建议先用 Rust 做一个 Linux 命令隔离程序，再决定是否移植核心运行时。不建议把 Python 或 Go 版本逐行翻译成 Rust。

- **第一步独立有用。** Python 和 Go 目前只有 macOS Seatbelt 后端，在 Linux 上返回 `UnavailableSandbox`。两边的 `Sandbox` 接口都只要求返回一条 argv，所以一个 Rust 程序可以同时补上两边的缺口，不改任何执行路径。
- **核心移植有明确收益，也有明确上限。** 收益是把几条现在靠扫描、变异测试和人工纪律维持的规则交给编译器，并得到单一静态二进制。吞吐不是理由：一轮的耗时主要在模型调用上，本方案没有测量，也不承诺性能提升。
- **范围必须比 Go port 窄。** Go port 的教训是：对齐 CPython 的细节会吃掉大量代码。本方案把现有 271 份 Python 合同样本分成三类，只有第一类要求逐字节一致，第三类明确不移植。
- **每一阶段都有停止条件。** 达不到就停在上一阶段，已交付的部分仍可单独使用。

本文只是设计。仓库里没有 Rust 代码，本机也没有安装 Rust 工具链，文中的 Rust 片段没有编译过。

## 评估范围和版本

| 对象 | 基线 |
| --- | --- |
| mini-loop | `531106a` 加本轮 R8–R12 改动，见 [Codex 对齐计划](CODEX_PARITY_PLAN.md) |
| Codex | `f70b6e7ccc663fff004ce597cfd863d7c40590d1`（2026-12-24），只读源码，未构建、未运行 |
| 规模数据 | `wc -l`，含注释和空行；Codex 的数字含测试 |

事实、判断和建议分开写：带文件路径或数字的是核对过的事实；“建议”“应当”是判断。

## 现状：要移植的是什么

| 部分 | 行数 | 说明 |
| --- | --- | --- |
| `python/mini_loop/` | 36,507 | 行为的权威来源 |
| 其中本方案 P0–P3 涉及的模块 | 16,385 | P0：blocks、events、run_context、permissions、tool_policy、compaction、project_instructions、caching、prompts、secrets；P1：agent、registry、tools、builtins、token_budget、stuck、spill、invariants；P2：storage、actions、session、manager、server、auth、config、trajectory；P3：providers、recovery、subagents、approvals、guardian、metering |
| Go 非测试代码 | 108,486 | 其中 `assistant/` 11,265 行是 Go 新增，不是移植 |
| Go 中为重现 Python 文本语义而生成的数据表 | 14,555 | `internal/pytext` 的三张表和 `provider/idna_tables.go` |
| Go 测试 | 111,334 | |
| 共享合同样本 | 271 份 `python-*.json` | Python 导出，Go 回放 |

去掉 assistant 和生成的表，Go 仍有约 83,000 行，是 Python 的 2.3 倍。多出来的部分里有相当一块在重现 CPython 的偶然行为：`str.strip` 认哪些空白、`int()` 接受哪些写法、`json.dumps` 如何输出 NaN 和孤立代理项、IDNA 和 NFC 的版本差异。Go port 的目标是完整对齐，这么做是合理的；Rust port 不应该继承这个目标。

## 方案比较

| 方案 | 得到什么 | 代价 | 判断 |
| --- | --- | --- | --- |
| A. 只做隔离程序 | Linux 上的命令隔离，Python 和 Go 同时可用 | 一个小 crate 和 Linux CI | **先做** |
| B. A 加核心运行时 | 单一二进制；规则由类型保证；可嵌入 | 第三套实现的长期维护 | A 交付后按需决定 |
| C. 全量对齐 Python | 功能齐全 | 参考 Go port 的规模 | 不建议 |

选 B 之前应先回答一个业务问题：谁会用 Rust 版本，而 Go 版本为什么不能满足。如果没有具体使用方，停在 A 是正确结果。

## 合同分三类

合同样本是跨语言对齐的唯一依据。每一份样本都要归类，规则写在 `rust/contracts.toml`，由测试检查：目录里出现未归类的样本就失败。

| 类别 | 要求 | 例子 |
| --- | --- | --- |
| **甲：逐字节一致** | 别的进程会读到它，或模型会看到它 | SQLite 行、动作指纹、HTTP/SSE JSON、发给模型的消息和工具 schema、拒绝文案、压缩后的转录 |
| **乙：行为一致** | 次数、顺序、上限、状态转换一致，文案可以不同 | 重试次数、并发分组、审批超时、预算停止点、诊断日志 |
| **丙：不移植** | 在边界上明确拒绝，不模仿 | NaN/Infinity、孤立代理项、CPython 数字写法、非对象的工具参数根、旧存档的投影 |

丙类的处理方式统一：解码失败就返回带类型的错误；如果来自已存的行，就把原始字节保留为隔离行，跳过它，不改写。P0 要附带一个只读检查命令，扫描现有数据库里有多少行落入丙类。如果真实数据里很常见，就要重新归类。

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

- `ml-protocol`、`ml-policy`、`ml-context` 不做 I/O，不依赖异步运行时。它们最容易用样本回放，也最值得先做。
- 五个中间 crate 之间只允许一条依赖：`ml-exec` 依赖 `ml-policy`，因为执行入口的参数类型 `Admitted<ToolCall>` 必须定义在有权构造它的 crate 里。其余由 `ml-runtime` 接起来。一个测试读取 `cargo metadata`，出现第二条就失败。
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

**会话是一个任务，状态归它所有。** 转录、待办、计量等可变状态由运行中的轮次以 `&mut` 持有。外部只能通过句柄发命令：提交、插话、切换模式、取消。工具拿到的是转录快照，不是活动转录。这样“谁能改历史”由借用检查器回答，不需要会话锁。

**并行工具沿用现有分组。** 连续的可并行调用组成一组并发执行，其他调用是屏障，结果按调用顺序写回。Codex 用一把读写锁区分并行和独占调用（`core/src/tools/parallel.rs`），它保证互斥，但执行先后取决于谁先拿到锁；mini-loop 的合同要求顺序，所以不照搬。

**取消分三步。**

1. 触发取消令牌。令牌按会话、轮次、工具、子代理成树。
2. 轮次在下一个检查点自行收尾：结束进程、写回结果、发出事件。
3. 超过宽限期，会话任务丢弃**这一轮的 future**，自己继续运行。转录归会话任务所有，如果连它一起丢弃，`Drop` 刚补好的结果也会随之消失。丢弃之后由会话任务依次记录中断、写盘，最后才发出 `cancelled`。

Rust 的特有风险是**丢弃一个 future 就等于在任意 `await` 处停住**，而 `Drop` 里不能再 `await`。对应规则：

- `Drop` 只做同步工作：补结果、发信号、入队事件。等待子进程退出交给后台回收任务。
- 数据库写入发给专用线程执行，调用方被取消不会把事务切成两半。
- 子进程用独立进程组启动，取消时向整组发信号。Tokio 的 `kill_on_drop` 只处理直接子进程，不够用。
- 打开 Clippy 的 `await_holding_lock` 并设为错误。Codex 的工作区同样这样配置。

**事件分发。** 分配序号、写入 200 条回放环、投递给订阅者在同一把锁内完成；订阅时在同一把锁内取快照，避免两者之间有缝。Tokio 的广播通道在接收方落后时返回丢弃条数，正好对应本轮加入的 `slow_consumer` 通知。

## 各部分的具体选择

### 存储

- 直接使用现有 SQLite 文件和第 7 版表结构。Python 和 Go 打开旧库时都会按同样的增量步骤升级；Rust 不做迁移，遇到其他版本就拒绝打开。
- 用 `rusqlite` 加一个专用线程，不用 `sqlx`。会话写入本来就是串行的，不需要连接池和编译期 SQL 检查。
- 租约语义不变：没有租约就不能开始一轮；持有期间在每次转录写盘之前续租。续租失败时先重新认领：认领成功且期间没有别的进程改动过转录就继续，否则停止当前这一轮，并且不再写入。只有创建会话行不受租约限制：行还不存在，无法先取得租约，照搬时不要给它加检查。恢复时必须先取得租约，再重新读取会话，然后才修复转录；拿不到租约时只展示已有记录，不写入任何内容，因为另一个进程正在运行的工具调用和崩溃留下的看起来一样。给空闲会话追加指令之前也要先取得租约，拿不到就拒绝。派生会话之前同样先尝试取得租约；拿不到时仍可派生，但复制的是本进程最近一次读到的转录，只在副本里收尾未完成的一轮，不向源会话写入任何内容。验收方式是让 Python 和 Rust 轮流接管同一个会话。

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

Python 侧新增 `BubblewrapSandbox`，Go 侧新增同名后端，各自只负责拼 argv 和重新绑定工作区。

### 机制

1. 用 `bwrap` 建立新的用户、挂载和 PID 命名空间，并挂上新的 `/proc` 和最小的 `/dev`（`--unshare-user`、`--proc /proc`、`--dev /dev`）：根目录只读，可写目录单独绑定，不可读的路径用空目录或 `/dev/null` 盖住。没有新的 `/dev`，只读绑定的根目录下连 `/dev/null` 都写不了。只有 `allow_network=false` 时才另建网络命名空间，否则命令连本机端口都访问不到。
2. 在里面重新执行自己，设置 `no_new_privs` 和 seccomp 过滤，再执行 `--` 后面的命令。现有后端都用 `/bin/sh -c`，这里不能换成 Bash：在 `/bin/sh` 是 dash 的系统上，那样会让同一条命令在隔离前后含义不同。
3. `allow_network=false` 时，过滤器还要挡住 Unix 套接字。网络命名空间只隔离抽象套接字，不隔离带路径的套接字，只读挂载也拦不住 `connect()`。漏掉这一条，被隔离的命令就能连上 `/var/run/docker.sock` 并逃出去。具体规则：
   - `socket()` 和 `socketpair()` 只允许 `AF_UNIX`，并拒绝数据报和原始类型。数据报套接字不用 `connect()` 就能按路径发送，所以要在创建时拦下。
   - 拒绝 `connect`、`bind`、`listen`、`accept`、`accept4` 和 io_uring 的三个调用。
   - 在 x86-64 上，每条规则还要覆盖带 x32 标志位（`0x40000000`）的调用号。只检查架构拦不住 x32 调用，见 Codex `linux-sandbox/src/seccomp.rs` 的 `add_syscall_rules`。

   发送调用的规则不照搬 Codex。它的过滤器拒绝 `sendto`，而 x86-64 和 arm64 的 Linux 没有单独的 `send` 系统调用，libc 的 `send()` 就是不带地址的 `sendto`。拒绝它会让 `asyncio` 无法唤醒自己的事件循环，普通命令会一直挂起。这条过滤规则是推导出来的，还没有在 Linux 上运行过。Seatbelt 默认已经挡住对外的 Unix 套接字连接。

   `allow_network=true` 时不安装这些套接字规则，`/var/run/docker.sock` 这类路径随之可达。要继续挡住，只能把路径列为不可读。

没有选 Landlock 作为主要机制，因为它只能声明允许的范围，不能在允许的目录里挖掉一块。我们的策略恰好是“除凭证目录外都可读”。Codex 的 Linux 实现同样用 bubblewrap 加 seccomp，并把 Landlock 归为旧模式（`linux-sandbox/README.md`）。

选 Rust 而不是 Go，是因为这一步要在 `exec` 之前修改当前线程的权限和过滤器。Go 运行时在 `main` 之前就有多个线程，需要额外处理；Rust 的单线程程序没有这个问题，也便于静态链接。

### 失败时必须拒绝

- `--check` 要真的在隔离环境里跑一条命令，不能只看文件是否存在。
- 缺少 `bwrap`、内核禁用非特权用户命名空间、策略版本不认识，都返回专用退出码并说明原因，绝不退回到不隔离执行。
- 默认配置不变：不注入 sandbox 时仍在宿主机上执行，姿态报告照实显示。

已知限制：Docker 默认的 seccomp 配置和部分发行版的 AppArmor 策略会禁止非特权用户命名空间。那些环境里容器本身才是边界，`--check` 应当如实报告不可用。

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

## 阶段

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

## 依赖

仓库规则要求新增依赖必须先得到批准。下表是申请清单，不是已采用的依赖。

| 依赖 | 用途 | 阶段 | 不用它的代价 |
| --- | --- | --- | --- |
| `libc`、`seccompiler` | 系统调用与过滤器 | P-1 | 手写 BPF |
| `serde`、`serde_json` | 编解码 | P-1 | 手写解析器 |
| `sha2`、`thiserror` | 指纹、错误定义 | P0 | 自行实现 |
| `tokio`、`tokio-util` | 异步、取消令牌 | P1 | 无合理替代 |
| `rusqlite`（内置 SQLite） | 存储 | P2 | 依赖系统 SQLite 版本 |
| `axum` | HTTP/SSE | P2 | 直接使用 `hyper` |
| `reqwest`（rustls） | 模型请求 | P3 | 直接使用 `hyper` 加 TLS |
| `proptest`（仅测试） | 随机取消和转录性质 | P1 | 手写生成器 |

`rusqlite` 内置 SQLite 时需要 C 编译器，所以“纯 Rust 构建”不成立；成立的是交付物为单个文件。

## 风险

| 风险 | 影响 | 应对 |
| --- | --- | --- |
| 三套实现同时维护 | 每个行为改动要做三次 | 只承诺甲类；没有使用方就停在 P-1 |
| 输入哈希编码有偏差 | 恢复时报冲突，已记录的结果取不回来 | P0 先做 `action_id` 和 `input_hash` 样本；跨运行时测试覆盖恢复 |
| 取消丢失清理 | 残留进程或不配对的转录 | 同步 `Drop`、进程组、随机取消测试 |
| 范围逐步扩大 | 重复 Go port 的规模 | 行数上限和逐份样本归类 |
| 用户命名空间不可用 | 隔离程序在部分环境无效 | `--check` 如实报告，拒绝降级执行 |
| 不可信数据触发严格解码失败 | 旧会话部分行不可见 | 隔离行保留原始字节并计数上报 |

## 需要决定的事

1. **是否批准 P-1**，以及目标 Linux 发行版、内核和是否运行在容器里。这决定隔离机制是否可用。
2. **是否允许安装 Rust 工具链和 P-1 的四个依赖。** 版本在开工时锁定到 `rust-toolchain.toml` 和 `Cargo.lock`。
3. **P0 之后是否有具体使用方。** 没有就停在 P-1。
4. **丙类输入可以拒绝吗。** 如果必须读取所有旧存档，Rust 的字符串类型不能直接表示孤立代理项，协议层要改用原始字节，成本会明显上升。

## 证据边界

- 没有编写、编译或运行任何 Rust 代码；类型设计和依赖选择没有经过原型验证。
- 没有测量 Python、Go 和 Rust 之间的性能差异。
- Codex 的结论来自阅读固定版本的源码，没有运行它的测试或沙箱。
- Linux 行为描述需要在目标主机上由 `--check` 和 P-1 验收用例确认。
