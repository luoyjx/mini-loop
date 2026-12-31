# Proactive 0.11.0 云电脑、远程浏览器与 VNC 验收

2026-12-31，基线 `e401e90`，Apple 构建号 22。Mac、iOS 共享 SwiftUI 和手机网页接入当前 Bot 的远程电脑入口。已在 Mac 和手机尺寸浏览器中连接隔离的 VNC 测试桌面并验证实际画面和输入。未部署云主机、连接生产桌面或登录外部账号。iOS 原生构建仍受开发环境限制。

[连接配置与授权](../../proactive-router/COMPUTERS.md) · [原有任务派发](../../proactive-router/TASKS.md) · [交互架构图](../mini-loop-system.architecture.html)

## 用户可见行为

- 从对话的时钟菜单或任务详情选择 **Remote computer**。配置和权限决定可见目标。Bot 历史、输入草稿与屏幕内容分开。
- 云电脑或远程浏览器可以指向指定的 HTTPS 门户。Router 核对目标和权限，客户端只打开刚才展示的地址。登录、会话选择和退出由服务商处理。测试仅核对链接，没有打开真实服务商网站。
- 受管 VNC 在应用内显示。手机或 Mac 先选查看或控制，不能在已打开的查看连接内升级。限权设备可以只看。电脑的显示画面、点击和输入不会进入聊天、模型上下文、数据库或自动重试队列。
- 普通 chat、read、worker 及原有 cloud 任务权限不附带桌面权限。设备与 Bot 授权相交，相同目标同时只允许一个控制者。未收到请求 45 秒或连接满 15 分钟后失效。前台持续取帧属于活动。

## 界面与实测

下图是本机 Debug 客户端截图。Atlas 是临时 RFB 服务绘制的测试桌面。它通过私有 Unix socket 和真实 RFB 3.8 握手传递像素，接到点击后返回局部更新。另有独立的回环双向 TLS 传输测试。未把测试桌面当作第三方云厂商实机。

[选择目标](proactive-computers-picker-2026-12-31.png) · [核对网页入口](proactive-computers-web-2026-12-31.png) · [默认查看](proactive-computers-review-2026-12-31.png) · [只读画面](proactive-computers-view-2026-12-31.png) · [操作后的画面](proactive-computers-control-2026-12-31.png)

1. Mac 连接验收先验证两个外部目标，再打开只读画面。重新以控制模式连接，向 800 × 480 桌面点击 (706, 32)，核对更新后的像素。输入 A 和回车，测试服务核对鼠标按下和释放、四个键盘事件。断开后保留原草稿。
2. 手机网页在 402 × 874 视口先只看，再断开并重新选择控制。点击屏幕 (345, 326) 后，服务收到源坐标 (706, 32)，Save 变为 Saved。切换至 320 × 568，输入 Test，核对八个键盘事件。断开重开恢复默认查看。两类网页目标各自通过权限检查，地址与配置吻合。
3. 服务端测试覆盖错误工作区和 Bot、只读输入、并发控制、重复端点、撤权时尚未返回的帧、证书更换、超时、重启和异常 RFB 数据。对外只支持固定尺寸 Raw 真彩色、受保护通道内的单一 None 握手。未实现公网无保护 VNC、密码握手、文件传输或剪贴板同步。

## 串行回归

Apple Silicon、Swift 6.4.2、Node 22.24。主机 64 GiB，验证任务使用 `nice -n 10`，进程树 RSS 预算 5 GiB，系统可用比例下限 25%。测试目录均隔离，未替换用户正在运行的应用和 Router。下表中的 `$D` 为临时目录。

| 检查 | 结果 |
| --- | --- |
| `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/*.test.js docs/proactive/*.test.mjs` | 252 项通过，0 跳过。涵盖 6 项远程电脑集成、6 项 RFB 和 8 项网页远控检查。 |
| `apple/scripts/test-domain.sh` | 105 项通过。 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh "$D/debug"` | 通过。 |
| `node apple/scripts/test-connected.mjs "$D/debug/Proactive.app"` | 18 组通过。 |
| `node apple/scripts/test-bots.mjs "$D/debug/Proactive.app"` | 17 组通过。两项 Mac 界面验收均有沙盒扩展启动提示，退出码为 0。 |
| `apple/scripts/test-long-chat.sh` | 第一次编译漏引入 ComputerPanel，已修正脚本，重跑 23 项通过。 |
| `apple/scripts/build-mac.sh apple/.build/0.11.0` | 通过。正式版通过本地签名校验 `codesign --verify --deep --strict`，应用 Info.plist 和工程文件通过 `plutil -lint`。未公证。 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0 apple/Apps/Shared/*.swift` | 语法解析通过，提示使用 macOS SDK。 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，105 条警告，耗时 122.75 秒。 |
| README 架构复查、交互图、`git diff --check` | Archify validate 和 deliver 各 9/9 通过，浏览器核对明暗主题与节点关系。 |

以下命令因当前开发目录为 `/Library/Developer/CommandLineTools` 而在编译前退出。尚无 iOS SDK 编译、模拟器或 iPhone 16 Pro 真机验收，浏览器尺寸验证不能替代这些检查。

```sh
xcodebuild -project apple/Proactive.xcodeproj -scheme Proactive-iOS \
  -destination 'generic/platform=iOS Simulator' -derivedDataPath "$D/iOSBuild" \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build
```

完成发布验收还需在有完整 Xcode 的环境构建 iOS，在授权的真实云电脑和手机上核对门户登录、画面刷新、后台清屏、网络中断和撤权。验证外部网页时需要在服务商处结束会话。外网性能和第三方服务兼容性未经验证。

## 架构记录

README Mermaid 与[交互定义](../mini-loop-system.architecture.json)同步新增电脑访问、托管门户与 VNC 查看器。任务执行器和远程屏幕分开授权。[底图](../mini-loop-layered-architecture.png)与[底图提示](../mini-loop-layered-architecture.prompt.txt)保留结构，[本轮标注](proactive-computers-map-2026-12-31.png)与[标注提示](proactive-computers-map-2026-12-31.prompt.txt)突出新增边界。两张架构示意图使用图像生成工具编辑，界面证据使用实际客户端截图。
