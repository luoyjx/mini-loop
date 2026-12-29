# Proactive 0.4.1 · 在原对话里给 Bot 改名

本轮根据 [8 张产品原图与资料](../PROACTIVE_PRODUCT_REFERENCES.md) 选择先解决一个问题。临时项目定下正式名称时，用户可以改名并接着原来的讨论，不用手动迁移历史。基线为 `2fd235a`，未改 mini-loop 运行时、数据库结构或 Router 的接入状态。

## 用户可以怎样操作

点击聊天顶部头像或名字，原名会出现在 **Rename bot** 的输入框。输入名称后选择 **Save**。原名不变时保存按钮禁用，与其他 Bot 重名时显示提示。可单独调整大小写。按 **Cancel** 或 Mac 的 Esc 放弃编辑。下次打开仍是同一个 Bot。若要隔离新主题，请用 **New bot**。

以下截图均使用独立测试数据。示例把 Product launch 改为 October launch，保留了发布日、负责人和未发送的问题。Proactive 的会议草稿独立保存。

| 平台 | 编辑前 | 编辑中 | 保存后 |
| --- | --- | --- | --- |
| macOS 调试版 | [改名前](proactive-rename-mac-bots-2026-12-30.png) | [名称表单](proactive-rename-mac-rename-2026-12-30.png) | [同一段历史](proactive-rename-mac-renamed-2026-12-30.png) |
| WebKit 手机网页 | 表单后方可见原对话 | [底部表单](proactive-rename-phone-rename-2026-12-30.png) | [草稿保留](proactive-rename-phone-renamed-2026-12-30.png) |

## 持久化与范围

SwiftUI 按稳定的 ID 识别当前 Bot。编辑时验证选中对象，SQLite 事务只改显示名及规范化查重键。重命名不修改活动时间或选中 ID。头像更换首字母，颜色跟随标识。系统问候按当前名称展示，数据库中的历史正文保持原样。网页仍使用浏览器本地存储。原图图册单独保存在研究目录，未打包进应用。

当前客户端只通过本地规则回复。独立 Router 样例不读取客户端的档案。没有云同步、远程推送或生产模型。本轮未连接用户的办公服务，未发送消息。自动评估使用本机 Codex 的小时任务，需设备和 Codex 可用。

## 验证记录

采用 `nice -n 10` 串行执行重型验证，64 GiB 主机的任务进程树 RSS 预算为 5 GiB，系统可用内存低于 25% 时停止。沿用 `GOMAXPROCS=2`、`GOFLAGS=-p=1` 和 `GOMEMLIMIT=2GiB`。没有资源中止。未修改 Python 包、扫描器、守卫或 Go 代码。

| 检查 | 结果 |
| --- | --- |
| 原图与来源 | 用浏览器打开全部 8 张原图和图册，核对图片、来源链接、图注和切换。包含两个媒体实测场景、官方指南截图、演示图与商店图，未对第三方产品做登录测试 |
| `apple/scripts/test-domain.sh` | 42 项通过，含重启、查重、大小写、非法输入、历史、记忆与稳定 ID。SwiftPM 提示原有 native 构建参数已弃用 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 31 项通过 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>`、`node apple/scripts/test-bots.mjs <调试应用>` | 临时档案改名、已切换 Bot 的过期改名请求、加载 96 条后的状态、草稿恢复和隔离通过。WebKit 有沙箱扩展提示，回环预览静态资源 7 项、私有文件隔离和 POST 拒绝通过 |
| 手机 WebKit | 402 × 874 和 375 × 667。验证名称预填、重名、取消、保存、重载、原始问候、当前身份、笔记、阅读位置和草稿。无脚本异常和水平溢出 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | 发布版 0.4.1（构建 5）和本机签名、工程文件通过。安装后实际点开改名，验证预填、编辑、保存按钮可用和取消。⌘N 新建表单可用。升级前后核对 SQLite 主文件及两份旧 JSON 的 SHA-256 一致 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 共享源语法通过，有 macOS sysroot 警告。当前只有 Command Line Tools，无法定位 iPhoneOS SDK。原生 iOS 未类型检查、构建、签名或在手机上运行 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告 |
| 架构 | README 大纲已复核。Archify 对 JSON 执行 validate 和 deliver（showcase），各 9/9，零错误或警告。复核哈希、渲染的明暗两种界面与说明卡，检查搜索和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 研究站与差异 | `cd research-site && npm run content && npm test` 收录 29 篇，5 项通过。`git diff --check` 和 `git diff --cached --check` 通过 |

## 架构标注

[本轮标注图](proactive-rename-map-2026-12-30.png)与[完整编辑提示](proactive-rename-map-2026-12-30.prompt.txt)保留了图像生成记录。仅标注底部 Proactive 客户端的改名与对话延续。该图用于说明本项目变化，和四款产品的截图来源分开。以 [README 架构图](../../README.md#architecture)为准。
