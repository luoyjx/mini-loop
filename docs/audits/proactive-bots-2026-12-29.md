# Proactive 0.4.0 · 一个 Bot，一条历史

以 2026-12-29 的 `833ea8f` 为复核基线。这一版只保留 Bot 列表、创建与对话。一个 Bot 始终对应一条历史，切换和关闭应用后都能继续。要开始独立的主题，创建另一个 Bot 就够了。

## 验证情境

- 在 Proactive 中写下固定的每周例会时间，留下未发送的议程草稿。
- 创建 Product launch，确认没有之前的内容。告诉它发布时间和负责人，再问 “What do you remember?”。回答只有当前 Bot 的两条记录。
- 切回 Proactive，议程草稿仍在。询问同样的问题，只得到例会时间。两个 Bot 的草稿与聊天内容在重开后仍分开。
- 旧版可恢复的本机主对话在首次建库时按序导入。只包含预设发布例子的旧版从单句问候开始。原始文件保留。旧版已丢弃或只保存在已结束服务进程中的消息无法恢复。

![Mac 的 Bot 列表、草稿和当前对话](proactive-bots-mac-2026-12-29.png)

![在 Mac 上按名称创建 Bot](proactive-bots-create-2026-12-29.png)

## 手机网页原型

移动 WebKit 的 402 × 874 视口截图。手机网页独立保存本机内容，未连接原生数据库。

| 切换 Bot | 新建 Bot | 接着上次对话 |
| --- | --- | --- |
| ![列表](proactive-bots-list-2026-12-29.png) | ![创建](proactive-bots-new-2026-12-29.png) | ![对话](proactive-bots-phone-2026-12-29.png) |

## 本轮边界

原生客户端在应用支持目录的 `bots-v1.sqlite` 持久化 Bot、当前选择、草稿和消息。按稳定标识隔离查询，首屏取最近 60 条，按序号向前读取。106 条交错分页测试覆盖了此前的 80 条限制。SQLite 由系统提供，无新增第三方依赖。隔离用于防止不同主题互相引用，同一设备上的数据仍由同一个账户持有。

网页使用当前浏览器来源的 localStorage，容量和持久性受浏览器限制。原生端和网页均使用有限的本地规则，支持明确记录与历史追问，没有连接语言模型、外部账号、系统推送或独立的 Router 样例。没有把其他面板放进 Bot 对话。

## 验证记录

逐项以 `nice -n 10` 运行重型检查，进程树 RSS 预算 5 GiB，系统可用内存阈值 25%，`GOMAXPROCS=2`、`GOFLAGS=-p=1`、`GOMEMLIMIT=2GiB`。没有 Go 或 Python 实现、扫描器和保护逻辑改动。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 40 项通过，包括 8 项存档和 4 项本地回复测试 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 29 项通过，包含新网页的 8 项测试和独立实验回归 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 与 `node apple/scripts/test-bots.mjs <调试应用>` | 临时存档验证创建、切换、草稿、迟到输入、上下文隔离、分页与重开。预览验证 7 个公开资源、私有文件隔离和 POST 拒绝。WebKit 报告一条沙箱扩展诊断，资源检查通过 |
| 移动 WebKit | 402 × 874 与 375 × 667，重复名称、创建、提问、草稿、切换及重载通过，无脚本异常或水平溢出 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict` 和 `plutil -lint` | 0.4.0 构建、工程检查及本地签名通过。安装后打开检查了问候、⌘N、名称重复提示、有效名称和取消返回，两份旧数据文件的 SHA-256 均未改变 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 共享源码语法检查通过，解析器提示 sysroot 和目标平台不同。当前只有 Command Line Tools 和 macOS SDK，原生 iOS 未类型检查、构建、签名或安装 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| README 与交互架构图 | Archify validate、deliver 各通过 9/9，0 错误、0 警告。复核生成图和哈希。单独的 Router 样例与当前客户端无连接 |
| 研究站与差异 | 研究站执行 `npm run content` 和 `npm test`，收录 28 篇，5 项测试通过。`git diff --check`、`git diff --cached --check` 通过 |

## 交付图

底部金色区域突出本机持久化及 Bot 与对话的一对一关系。底图和本次交付图使用同一份 ImageGen 输出。系统拓扑见 [README](../../README.md#architecture) 与[交互图](../mini-loop-system.architecture.html)。

![Bot 对话与 SQLite](proactive-bots-2026-12-29.png)

[本轮提示词](proactive-bots-2026-12-29.prompt.txt) · [底图提示词](../mini-loop-layered-architecture.prompt.txt) · [设计说明](../PROACTIVE_AGENT_DESIGN.md) · [代码入口](../PROACTIVE_CODE_ARCHITECTURE.md) · [构建说明](../../apple/README.md)
