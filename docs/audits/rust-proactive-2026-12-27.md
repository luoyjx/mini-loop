# Rust 主动观察验收记录

## 交付范围

2026-12-27 在 `a4370a5` 基线上核对 README 架构。实现范围、证据来源与故障边界见[主动智能体设计](../RUST_PROACTIVE_AGENT.md)。本次只改 Rust 运行时、HTTP 助理、测试与文档。未新增依赖，没有修改 SQLite 版本、Python 或 Go 运行时。功能由 `MINILOOP_ASSISTANT=1` 启用，所有者仍须创建订阅。

[本轮架构图](rust-proactive-2026-12-27.png)由内置图像生成工具编辑[上轮底图](rust-extensions-2026-12-27.png)生成，作为本轮高亮图和更新后的通用底图。[完整提示词](rust-proactive-2026-12-27.prompt.txt)与底图提示词相同。右栏金色底框表现只读研判和人工审阅，L5 金色框表示复用现有扩展事务。具体模块连接以 [README](../../README.md#architecture) 和[交互图](../architecture/rust-core.html)为准。界面截图来自临时测试数据，可查看[桌面](rust-proactive-ui-2026-12-27.png)和[窄屏](rust-proactive-mobile-2026-12-27.png)。

## 验证方法

本机 macOS。使用 `nice -n 10` 和共享排他锁串行运行构建、测试、浏览器及审计，`CARGO_BUILD_JOBS=2`、`RUST_TEST_THREADS=2`。系统有 64 GiB 内存，监视进程树合计 RSS，6 GiB 或系统空闲低于 25% 时停止。使用独立临时数据库、工作目录与本地测试端点。没有资源中止。下列 Cargo 命令在 `rust/` 执行。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` 与 `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | 通过 |
| `cargo test --locked --offline --workspace --no-fail-fast` | 548 项通过、0 失败、4 默认忽略。3 个为父测试调用的子进程辅助用例，另 1 个安装版 AST 工具测试单跑 |
| `MINILOOP_AST_OUTLINE_BINARY="$(command -v ast-outline)" cargo test --offline --locked -p ml-runtime --test workflows installed_ast_outline_maps_reads_and_searches_private_snapshots -- --ignored --exact` | 通过 |
| `cargo build --release --workspace --locked --offline` | 发布版构建通过 |
| `../.venv/bin/python -I crates/ml-cli/tests/extensions.py target/release/mini-loop` | 本机命令隔离、13 个既有会话路由、重启、草稿和提醒通过 |
| `../.venv/bin/python tools/verify_guards.py` | 已有 5 项变异检查通过，覆盖只读权限、动作幂等、模型预算、压缩与工作树 |
| 根目录 `.venv/bin/python -m pytest -q` | 2564 通过、28 跳过、104 条警告，包含 Pydantic 序列化提示 |
| Chromium 本地测试 | 认证与归属隔离、CSP、输入安全渲染、静默起止、暂停、合并、预算、0 字节、无上报、补报、忽略、稍后提醒、批准、持久化和 1300 / 375 / 320 像素布局通过 |
| Archify | 两份 JSON 均运行 `validate architecture` 和 `deliver architecture`，showcase 9/9，无警告。检查 README 提纲，浏览器渲染并目检整体图与 Rust 图 |
| 研究索引 | 在 `research-site/` 执行 `npm run content`、`npm run content:check` 和 `npm test`，生成与校验通过，5 项渲染测试通过 |
| 交付检查 | `git diff --check` 和 `git diff --cached --check` |

## 可靠性证据

发布版在回环地址执行了设计文档中的空文件示例。测试将截止时间缩短到 3 秒，保留 3 秒宽限期，14 秒后检查到一次条件失败、一张卡片和一次预算预留。

- [来源测试](../../rust/crates/ml-runtime/tests/observations.rs)走真实任务解阻、失败的后台子进程、工作流验证及未完成运行恢复。已验证空订阅、跨会话隔离和正文排除。
- [调度测试](../../rust/crates/ml-runtime/tests/proactive.rs)让多个线程同时领取同一批，随后并发转为草稿。只占一批研判额度，只有一份草稿。跨午夜静默和 24 小时窗口分别用注入的时钟推进，心跳静默也占一批。草稿在研判前已处理时丢弃对应观察，不扣额度。
- 强杀测试在模拟提供方收到请求后提交第二条事件，真正对测试子进程执行 `SIGKILL` 并检查退出信号。为缩短测试，父进程在专用数据库内显式释放死进程租约。重启只标记前一批中断，保留额度和后来那条事件。独立用例确认存活实例的有效租约不会被抢占。
- [私有请求测试](../../rust/crates/ml-runtime/src/proactive/review.rs)检查输入、工具、历史、脱敏、格式、截断、取消及本地模拟。未连接商业模型，没有测量实际提示词误报率或外部供应商费用。
- [HTTP 测试](../../rust/crates/ml-server/tests/proactive.rs)通过环回套接字检查默认关闭、认证、来源限制、策略、截止、幂等和两次人工决定。浏览器测试的脚本及监测日志保存在本机临时验收目录。仓库内的 Rust 用例可独立重跑。

## 未覆盖范围

本轮未运行 Go 测试、Linux 隔离验收和远端连接器测试。Python 包、扫描器和 Python 守卫均未变更，未另跑 Python 的专用扫描及变异脚本。后台生产者与观察接收是先后两个提交，主机离线时无外部探活。上报大小由所有者提供，不能证明文件存在或内容完整。批准只发布至本地发件箱。
