# Rust 可选扩展验收

## 结论先行

2026-12-27 从 `910570a` 开始，在原有 Rust 可执行文件内接入扩展。依赖清单与锁文件未变。默认提供内置技能，工作流、验收命令、改进提案、MCP 进程、模型决策和本地助理各有独立启用条件。具体开关与调用样例见 [Rust 使用说明](../../rust/README.md#extensions)。

[分层图](rust-extensions-2026-12-27.png)使用上一轮底图和[本轮原始提示词](rust-extensions-2026-12-27.prompt.txt)生成。橙色右栏表示 `ml-runtime` 接入的各项能力，它们按配置分别安装。状态层新增的 `ml_features` 保留会话扩展数据。[交互图](../architecture/rust-core.html)给出实际连接关系。[助理页面截图](rust-extensions-2026-12-27-web.png)使用本机测试数据。

## 行为和边界

| 部分 | 已验证的行为 | 边界 |
| --- | --- | --- |
| P0 扩展 | 主机注入、原始请求否决、工具结果脱敏、请求策略、会话关闭、状态回滚 | 可信 Rust 代码，使用 `Runtime::with_harness`。扩展不能跳过已有工具权限门。 |
| P1 知识 | 内置技能、个人技能预览和提交、分用户记忆、stdio 初始化和分页、取消及子进程回收 | 个人技能从本进程成功的人类轮次提取，下一会话生效。MCP 运行部署方配置的本地程序。 |
| P2 任务 | 依赖检查、任务持久化、后台命令结果与取消、五栏 UTC cron、计划审批和有限步数目标 | 后台进程不恢复。保存 cron 定义需要 SQLite，重启后须重新授权。 |
| P3 协作 | 任务领取、团队信箱、计划审核、临时 Git 仓库中的工作树绑定、拒绝清理未合并工作 | 队友使用同步子代理。只管理通过配置仓库根目录创建的工作树。 |
| P4 工作流 | 依赖排序、结构化结果、动作重放、运行详情、取消、独占工作区的验收重试 | DAG 按拓扑顺序串行运行。可写验收要求 `auto` 和实际沙箱。 |
| P5 策略与改进 | 临时 Git 克隆和真实提交、验收前后树一致性、请求降噪、决策合同与本机 AST 四项操作 | 提案由人审阅，无自动发布。请求策略保留原始脱敏历史。未使用远程 Jev 或真实计费模型。 |
| P6 本地助理 | 定时及循环提醒、按键去重、只读自动轮次、草稿审批、重启恢复和跨用户拒绝 | 仅本地发件箱。Go 版邮件、外部聊天和多机服务仍独立运行。 |
| 离线基准 | 脚本模型、内存命令模拟、任务判定和对比统计 | 本地功能检查，不代表真实模型质量或吞吐。 |

## 状态与授权

- `ml-store` 使用可选 SQLite 第 7 版数据库。会话扩展采用独立表和删除触发器，事务内核对租约。两个运行时同时打开同一数据库时，后启动的进程不能把正在执行的提醒改为中断。崩溃后由接管者标记未知结果，避免重复执行。
- 不配置 SQLite 时，扩展会话记录留在内存。个人技能和长期记忆另存于部署方指定的文件目录。模型请求中附加的参考材料不写入对话转录。
- 计划模式只允许只读工具。模型提交计划后，所有者仍需明确退出。自动助理轮次及其子代理保持只读，即使所属会话使用 `auto`。
- `MINILOOP_FEATURES=all` 不会单独启动助理、验收、改进或付费决策。`--dump-config` 不启动 MCP 子进程。宿主机的 API 令牌、MCP 启动配置和 Jev 密钥不会注入 Shell。

## 验证记录

本机为 macOS。构建及测试以 `nice -n 10` 串行运行，Cargo 两个构建作业，测试线程数 2，Python 未启用并行测试。外层监控使用 6 GiB 进程树 RSS 上限与 25% 系统空闲内存停止线。运行时测试使用临时文件、独立数据库和本地测试端点。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` 和 `cargo clippy --workspace --all-targets --offline --locked -- -D warnings` | 通过。 |
| `cargo test --locked --offline --workspace --no-fail-fast` | 521 项通过，4 项默认忽略。3 个进程辅助用例由父测试另行启动。 |
| `MINILOOP_AST_OUTLINE_BINARY="$(command -v ast-outline)" cargo test --offline --locked -p ml-runtime --test workflows installed_ast_outline_maps_reads_and_searches_private_snapshots -- --ignored --exact` | 第 4 个默认忽略的用例单独通过，使用本机 0.8.9。 |
| `.venv/bin/python -m pytest -q` | 仓库根目录下 2,564 项通过，28 项跳过，104 条警告。 |
| 实际 HTTP、SQLite 和 Chrome | 本地助理开关、令牌、匿名访问、会话隔离、提醒、草稿审阅与删除、计划展示和退出、重启恢复通过。检查了 320、375 和 1,300 像素布局。页面展示用的计划来自测试数据，模型提出计划和只读门由独立 Rust 测试覆盖。 |
| Archify | 整体图和 Rust 分图均经 `validate` 与 `deliver` 的 `showcase` 验证，重新生成 HTML，并用 Chrome 渲染检查。 |
| `../.venv/bin/python tools/verify_guards.py` | 五项守卫均先通过原始用例，再拦截只读权限、重复动作、预算、摘要增长及 Git 注册变异。 |
| `cargo build --locked --offline --release --workspace` | 发布版构建通过。 |
| `../.venv/bin/python -I crates/ml-cli/tests/handoff.py target/release/mini-loop` | Python → Rust → Python 完成 3 轮、12 条消息、3 个动作及租约交接。 |
| `../.venv/bin/python -I crates/ml-cli/tests/loopback.py target/release/mini-loop` | 3 次本地 HTTP 请求、2 个进程、1 次文件读取。首轮旧断言把临时技能目录算进历史。拆开检查每次请求的目录与 1、3、5 条历史消息，并确认数据库中只有 6 条会话消息。调试版和发布版复测均通过。 |
| `../.venv/bin/python -I crates/ml-cli/tests/extensions.py target/release/mini-loop` | 实际 Seatbelt 沙箱，临时数据库重启、13 个会话接口、两个所有者、脱敏配置预览、不启动 MCP、只读提醒和本地发件箱通过。 |
| `.venv/bin/python python/tools/verify_scans.py` | 19 项扫描守卫通过。 |
| 研究站点 | `npm run content`、`npm run content:check`、`npm run test` 通过，含 5 个渲染测试。 |
| 源码和交付检查 | `git diff --check`、`git diff --cached --check`。 |

## 兼容性范围

[合同清单](../../rust/contracts.toml)仍列出全部 271 个 Python 样本文件。8 项对指定字段精确回放，73 项选择性回放，172 项未纳入回放，18 项待补。新增的 9 项覆盖 cron 解析与 HTTP、任务、团队、工作流校验、决策与 3 个离线基准样本。已有的 HTTP 路由测试检查 168 项，包括 Rust 增加的目标及记忆写入方法。配置回放有 97 组对应行为、1 组显式拒绝及 33 组未使用的可选调优参数。单独的 Rust 集成测试与合同文件计数分开统计。

本轮未修改 Go 和 Python 运行时，未重跑 Go 全套测试、Linux 隔离验收或外部模型调用。[上轮记录](rust-port-2026-12-27.md)中的 Go 原生事件监听和工作树问题不在本次验收范围。主 CLI 从进程环境读取配置，不自动读取 `.env`，不支持运行中热重载。Rust 的本地助理没有连接外部通信服务。
