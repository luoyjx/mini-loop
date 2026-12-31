# Proactive · 在同一个 Bot 里继续推进项目

2026-12-31，开发基线 `9affd8a`。Mac 与[网页](../proactive/phone.html)可以记录用户交代的进展，判断当前笔记引用是否变化，保留两次起草的对照，支持结束和重开跟进。提醒按需设置。没有接入用户的邮箱、日历或真实同事。

## 用两次对话验证

**第一次**　从[跟进新项目](proactive-project-start-mac-2026-12-31.png)进入，输入项目 Atlas、联系人小陈和当前背景“等待法务确认合同”。选中文并起草。核对内容，再选择编辑与复制。这里可以直接停止。只有用户亲自选择“我已发出”，状态才会进入等待回复。这个标记只记录用户陈述。

**下次回来**　打开原来的 Bot，输入 `记住：Atlas 的排期调整到周五。`，再问 `你在跟进什么？`。打开[项目列表](proactive-projects-mac-2026-12-31.png)查看[哪些依据变了](proactive-project-changed-mac-2026-12-31.png)。根据笔记更新草稿，问题会转到排期。记录“法务已通过，小陈准备交接”后，[下一稿](proactive-project-detail-mac-2026-12-31.png)会询问接手人与交接时间。展开“对照上一版”能检查当前稿是否还在追问先前的问题。

也可以继续交代另一个项目。试试 `帮我跟进 Harbor，问问林静`。[网页概览](proactive-projects-overview-2026-12-31.png)会列出两件事。选择其中一件结束跟进，再重新开启，另一件的状态不会变化。网页还可查看[变更与提醒](proactive-projects-changed-2026-12-31.png)和[连接模式的两版正文](proactive-projects-connected-detail-2026-12-31.png)。

## 关键决定

| 用户动作 | 结果和边界 |
| --- | --- |
| 交代一次项目 | 同一 Bot、项目名、联系人对应一条跟进。英文大小写和多余空格不影响匹配。每个名称最多 64 字，项目请求连同进展受 4,000 个 UTF-16 码元的消息上限约束。兼容上版已有的有效跟进稿。 |
| 保存进展 | 进展进入当前对话。连接模式下，有权读取这个 Bot 的设备也能看到。不会把进展当通用笔记或执行其中的指令。 |
| 核对变化 | 对比最近三条匹配笔记的消息编号和上次草稿的引用。新笔记、有效更正、连接模式下的编辑或忘记都可能改变结果。即使文字相同，重新保存也可能产生变化标记。旧稿保留当时引用。 |
| 选择起草 | 依据新增进展或最新匹配笔记选择阻碍、交接、时间、一般更新或无背景的提问。只使用有限关键词，不会把原始进展或笔记句子贴进正文。复杂否定、复合句和隐含日期仍需核对。两次措辞有可能相同。 |
| 看项目概览 | 可以问“你在跟进什么？”或 “What are my projects?”。当前 Bot 已结束的项目不参与排序，最多显示十项。变化项优先，原始进展和笔记正文留在详情。 |
| 更新、完成、重开 | 替换草稿或结束跟进时，同一份草稿的提醒会一并撤下。标记“我已发出”保留原提醒。重复起草若碰到已预约的提醒，会保留原提醒并提示从项目继续。重开时使用当前匹配笔记，上一稿仍可查。 |
| 复制或用模型改稿 | 对照的是两次本地起草的版本。复制窗口的临时改动和独立的模型回复不会覆盖项目草稿。模型改稿沿用单独的笔记预览和一次授权。没有自动发信、自动识别回复或外部后台监控。 |

## 保存与恢复

- Apple 离线使用 SQLite 的 `bot_projects` 保存状态和原消息指针。新增消息、草稿、项目引用和旧提醒状态在同一事务提交。浏览器离线在既有历史记录内保存 `projects`。网页与原生客户端的本地数据分别保存。
- 连接时 Router 在共享工作区处理命令并提供当前笔记编号。客户端用合并后的记录检查引用。项目操作携带所见的项目版本，过期操作不会替换新的项目进展。对话中仍可看到尝试的请求。共享服务要运行本次代码才提供 `projects` 能力。
- [架构说明](../../README.md#architecture)和[交互图](../mini-loop-system.architecture.html)记录数据流。使用内置 ImageGen 在既有底图标注 Proactive、Apple 和网页客户端、Router 及记忆和定时所在位置。参见[示意图](proactive-projects-map-2026-12-31.png)与[完整提示词](proactive-projects-map-2026-12-31.prompt.txt)。没有增加服务、模型供应商或新权限。

## 验证

- Node 22.24 执行 `node --test --test-concurrency=1 docs/proactive/*.test.js docs/proactive/*.test.mjs proactive-router/*.test.mjs`，261 项通过。覆盖确认发出、保存失败、重复操作、旧记录、两个联系人、结束重开、提醒撤销、当前笔记和跨 Bot 隔离。
- `apple/scripts/test-domain.sh --no-parallel`，Swift 113 项通过。使用临时目录额外验证真实 Router 工作区生成的快照能被 Swift 客户端读取，Swift 生成的标记发出、记录进展、结束命令能由 Router 连续接受。
- 通过 `apple/scripts/build-mac.sh` 构建 arm64 Release 应用，`codesign --verify --deep --strict` 与 `plutil -lint` 通过。包内八份网页资源逐一比对通过。没有安装到系统应用目录。
- 独立的 Debug 流程 `Proactive --ui-check --projects-only` 在临时 SQLite 里跑通，检查双项目、旧版本操作、保护未提交输入、变化标记、两次改稿、旧提醒撤销、完成和重开。使用 Command Line Tools 分批串行编译，保留 DEBUG 条件并关闭调试符号。测试截图使用虚构数据。
- Chromium 与 WebKit 通过离线浏览器流程，Chromium 另连本机临时 Router，从新建、复制、记录已发出、页面重载、改稿到关闭和重开。输入框已有草稿时不会替换它。核对 320、375、768、1152 像素宽度和深浅模式。剪贴板与模型接口使用测试替身，项目流程模型调用数为零。
- Archify 生成 `architecture` 交互图，9 项检查通过，无诊断错误或警告。规范和 HTML 的 SHA-256 分别为 `2ebef630effdc864dcb89d012ba59aa4ff5e4baf328034566c6ca3d0d4aeb676` 和 `38fc6dc76b6ed90358cc5ed069a3d54a329282da2a12c25f4fa11412e9dccc83`。
- `apple/scripts/test-long-chat.sh` 通过，覆盖临时 SQLite 和 WebKit 中的 1,000 与 10,000 条消息、检索、分页、引用、草稿保护、定时和重载。旧流程另在 Chromium 与 WebKit 复测编辑、复制、选时及取消，Chromium 在临时 Router 复测单次笔记授权，确认前零调用，确认后一次模拟调用。
- `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` 检查修改的共享界面文件，通过并有 macOS sysroot 警告。这台机器仅有 Command Line Tools，缺完整 Xcode 和 iOS SDK，未在 iPhone 或模拟器上构建运行。
- 64 GiB 主机上采用 3 GiB 进程树 RSS 预算，重型验证低优先级串行运行。系统内存压力升高时停止当前验证，保留日志，待压力恢复后重跑。未更改 Python 或 Go 代码，未合并或推送。未做真实用户留存、邮箱或付费模型测试。
- **未跑完的检查**　`node apple/scripts/test-bots.mjs <Debug 应用>` 覆盖整个 Mac 应用。多次运行中主机内存压力升高，按仓库资源要求停止，未取得一次完整通过的记录。上述项目专项流程和长对话检查均独立跑完。项目新增场景使用与全量脚本相同的检查函数。
- 检查了交互架构图的入口和 Proactive 所在区域。验收记录及工作区计划里的本地链接均存在。`git diff --check` 和 `git diff --cached --check` 通过。
