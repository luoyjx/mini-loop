# Proactive · 在对话里准备一次项目跟进

2026-12-31，基线 `ca5b773`。目标是让人打开原来的 Bot 就能拿到下一条可用的消息。提醒保留为可选能力，未导入 Remind Lite 的代码、账户或任务数据。

## 从用户目标开始

1. 打开 [Proactive 网页](../proactive/phone.html)或 [Apple 客户端](../../apple/README.md)。欢迎页的 **Draft a check-in** 只填入一条能改的示例。已经有对话时可用输入框旁的时钟菜单。
2. 同一 Bot 里先发 `记住：Atlas 项目在等待法务确认。`，再发 `帮我跟进 Atlas，问问小陈`。也可直接发 `Check in with Maya about Atlas`。名字和项目可替换，各自长度上限为 64。中文支持全角或半角逗号，两个句式都允许末尾句号。
3. 打开来源核对笔记。点“编辑与复制”可以改写正文，复制到剪贴板。关闭后保留会话原稿，临时修改不会写回。
4. 展开“需要稍后提醒吗？”才能选择时间。一小时后或明早触发的是会话提醒，可改期或取消。到期后可回看原稿。静态网页关闭期间需要等到重新打开，连接模式下由运行中的 Router 负责。
5. 已连接并选择模型、拥有写权限且草稿有来源时，可以选择“用模型重写”。它只准备一次单独的请求。提交请求后会展示当前匹配笔记，用户可以拒绝，或选择 **Send once** 把展示的输入交给模型。这里的确认不授权向联系人发信。

## 能力边界

- 首次跟进稿由本地规则生成。Swift 读取当前 Bot 的简报来源，手机网页和 Router 共享 `phone.js` 的规则。最多用三条当前匹配的显式笔记，优先询问阻碍，再看排期，然后是一般进展。没有匹配记录时只询问下一步。草稿不会直接拼接笔记全文。
- 这是有限句式和关键词选择。它不判断对方实际是否回复，不提供任意语言意图识别，不会在未来自动重写，也没有后台读取邮件。否定、反语和语义变化仍需本人核对。连接工作区中其他有同一 Bot 读取权限的设备仍能看见会话和来源。
- 沿用既有跟进记录、来源索引、模型预算与一次性笔记授权。没有新增队列、任务类型、数据库字段或第三方服务。草稿不触发远程 Worker。点编辑、复制或查看来源都不会创建定时任务。
- 下一轮先看实际使用者会不会回到同一个 Bot 继续推进，是否愿意交付第二个项目。此次没有采集用户行为或真实留存数据。

## 界面证据

| 使用场景 | 本机隔离环境画面 |
| --- | --- |
| Mac 原生对话 | [中文项目跟进](proactive-check-in-mac-2026-12-31.png) |
| 新对话 | [欢迎页](proactive-check-in-home-2026-12-31.png) |
| 当前项目上下文 | [中文跟进稿和可选提醒](proactive-check-in-draft-2026-12-31.png) · [临时编辑](proactive-check-in-edit-2026-12-31.png) |
| 连接工作区 | [英文跟进稿](proactive-check-in-connected-2026-12-31.png) · [一次性笔记预览](proactive-check-in-consent-2026-12-31.png) |

## 验证

- Node 22.24，`node --test --test-concurrency=1 docs/proactive/*.test.js docs/proactive/*.test.mjs proactive-router/*.test.mjs` 共 255 项通过。新增覆盖笔记上限、更正和忘记、不同 Bot、确认前后模型调用、一次性分享与重启后定时交付。
- `apple/scripts/test-domain.sh --no-parallel` 共 108 项通过。`apple/scripts/test-long-chat.sh` 检查临时 SQLite 和 WebKit 的欢迎示例、检索与长对话分页。独立 macOS 构建使用 `apple/scripts/build-mac.sh`，本机签名通过 `codesign --verify --strict`。未安装或替换正式版本。
- `node apple/scripts/test-bots.mjs <Debug 应用路径>` 通过，在独立的临时 SQLite 工作区里确认新稿件的来源、正文、提醒初始状态，以及忽略提醒后没有定时任务。Debug 构建遇到系统内存压力时停止，恢复后使用同一脚本的低内存副本串行构建，改为 `-j 1 -D DEBUG -gnone`。交付的 Release 构建使用原脚本。各次重型检查按顺序低优先级运行，进程树 RSS 预算为 3 GiB。
- Chromium 与 WebKit 使用隔离存储检查离线输入、来源、编辑、模拟剪贴板、改期入口、重载和取消。编辑器检查 320、375、768、1180 像素宽度。Chromium 另通过本机回环连接临时 Router，单独确认前模拟模型请求数为零，确认后为一。没有真实邮箱、云模型或外网交付。
- iOS 仅用 Swift 前端检查改动的共享界面文件，有 macOS sysroot 警告。本机缺完整 Xcode 与 iOS SDK，未在 iPhone 或模拟器上构建运行。
- [架构说明](../../README.md#architecture)与[交互图](../mini-loop-system.architecture.html)同步更新。Archify 生成检查 9 项通过。使用内置 ImageGen 在现有底图上标出会话和可选定时所在层，见[标注图](proactive-check-in-map-2026-12-31.png)与[提示词](proactive-check-in-map-2026-12-31.prompt.txt)。标注图仅用于说明变更范围。
