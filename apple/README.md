# Proactive · Apple 客户端第一版

Mac 上的 Milo 会按约定检查本地样例，留下检查记录，有进展时回到对话。可以修改条件、审阅草稿、导出成果、关闭应用后再继续。Mac 版已在 Apple Silicon 上构建和运行。原生 iPhone 工程与 Mac 共用 SwiftUI 和跟进逻辑，本轮没有可用的 iOS SDK 或真机签名。手机交互可先通过内置 WebKit 或 iPhone Safari 体验。

![Mac 主对话、悬停中的航班卡片和跟进记录](../docs/audits/proactive-mac-hover-2026-12-29.png)

## Mac 交互

整张航班卡都可以点。指针移入时图片会放大，边框和「查看航班」一起变色。按住时卡片下沉，移出卡片再松开可以取消。侧栏、列表和快捷操作也会响应悬停与按下。系统开启「减弱动态效果」后仍保留颜色反馈。

在右侧票价曲线上移动指针就能看到每次检查的时间、报价和与提醒价的差额。单击固定，点另一个位置改选，再点已固定的位置或按 Esc 取消。用左右方向键也能逐次查看，空格切换固定。点「最近活动」里的一条记录可以在完整历史中定位它。

⌘F 搜索后选中消息，原文会短暂高亮。修改提醒价时可输入「¥1,700」，按 ⌘Return 保存。更多操作示例见[交互截图与验证记录](../docs/audits/proactive-mac-interactions-2026-12-29.md)。

## 试一次跨天跟进

1. 在主对话点「等到 ¥1,700 再说」。旧卡片保留当时的报价，调整条件后标记为历史。
2. 点「推进演示」，选择「东京机票追踪」。演示时钟跳到当天晚上，¥1,930 只进入跟进记录。
3. 再推进一次同一任务。第二天上午出现 ¥1,660 的直飞往返价。点「查看航班」，核对已更新的行程。跨过晨报时间时，晨报也会更新。
4. 在主对话输入「每天 9 点帮我跟进客户验收」，确认任务并补充一条线索。推进到下次检查，验证新线索只提醒一次。
5. 推进「设计评审准备」，选择讨论顺序，审阅开场说明。确认后只存入「成果库」里的本地发件箱。推进到开会时刻会撤下仍待处理的请求。

「记忆」允许显式增删和修改。试着保存「旅行时每天一个景点」，再看东京行程的变化。静音只关闭主动消息，暂停会停止检查。「设置与演示说明」能重置本机示例。Mac 快捷键为 ⌘N 新建、⌘F 搜索、⌘1 主对话和 ⌘J 推进演示。

## 在 iPhone 16 Pro 上体验

Mac 侧栏的「在 iPhone 上预览」会先加载随应用打包的手机页面。这个 402 点宽的 WebKit 视图可以直接操作，默认不监听网络。[查看预览截图](../docs/audits/proactive-apple-v1-preview-2026-12-29.png) · [查看 402 × 874 网站截图](../docs/audits/proactive-apple-v1-phone-2026-12-29.png)

在可信局域网内点「开启扫码预览」，用同一子网的 iPhone 扫码，在 Safari 中打开。Mac 防火墙需要允许 Proactive 接收传入连接。如果系统拦截连接，Mac 内置预览仍可离线使用。手机可通过 Safari 分享菜单添加到主屏幕。通过局域网 HTTP 访问时，重新加载页面需要 Mac 保持运行、网络地址不变且预览开启。关闭预览面板还会保留服务，点「停止预览」或退出应用可关闭。

扫码服务只向同一 IPv4 子网提供打包的公开示例文件，使用端口 48577，仅支持 GET 和 HEAD。它没有账号验证、TLS、上传接口或读取原生数据的接口。手机、Mac 内置网页和原生应用各自保存进度。浏览器数据按来源区分，清除网站数据、换地址或换浏览器后可能看不到原进度。请只使用演示内容。

## 构建和验证

在仓库根目录执行以下命令。Mac 路径使用 Swift 6 与 macOS SDK，最低系统版本为 macOS 14，支持用独立 Command Line Tools 构建。项目没有第三方包依赖。

```sh
apple/scripts/build-mac.sh
open apple/.build/Proactive.app
apple/scripts/test-domain.sh
node --test docs/proactive/session.test.js
```

如需安装到当前用户目录，可将 `"$HOME/Applications"` 作为构建脚本的输出目录。产物按本机架构编译，使用临时签名，未做公证。调试构建可执行带临时存档的界面检查。该检查在有图形会话的 Mac 上截图并退出。下列组合只绑定回环地址。

```sh
CONFIGURATION=Debug apple/scripts/build-mac.sh apple/.build/Debug
apple/.build/Debug/Proactive.app/Contents/MacOS/Proactive --ui-check --phone-preview
```

完整 Xcode 可打开 [Proactive.xcodeproj](Proactive.xcodeproj/project.pbxproj)。共享方案为 `Proactive-iOS` 和 `Proactive-macOS`。iOS 目标为 iPhone、iOS 17 及以上，真机安装还需要有效的开发团队、签名和设备信任。安装 iOS 模拟器 SDK 后可以用以下命令验证原生构建。本轮只做了 iOS 条件分支的语法解析和工程文件校验。

```sh
xcodebuild -project apple/Proactive.xcodeproj -scheme Proactive-iOS \
  -destination 'generic/platform=iOS Simulator' -jobs 2 CODE_SIGNING_ALLOWED=NO build
```

## 本版代码与数据

| 位置 | 职责 |
| --- | --- |
| [ProactiveDomain](Packages/ProactiveKit/Sources/ProactiveDomain/) | Foundation 模型、演示时钟、条件版本、报价、静默记录、明确确认、草稿过期和成果更新 |
| [ProactiveApp.swift](Apps/Shared/ProactiveApp.swift) | 单一工作区、场景激活、定时检查、保存和恢复 |
| [WorkspaceView.swift](Apps/Shared/WorkspaceView.swift) 与 [ConversationView.swift](Apps/Shared/ConversationView.swift) | 桌面三栏、窄窗折叠、iPhone 单栏、消息卡片和按任务保留的输入草稿 |
| [LibraryView.swift](Apps/Shared/LibraryView.swift)、[PanelView.swift](Apps/Shared/PanelView.swift) 和 [InputForm.swift](Apps/Shared/InputForm.swift) | 跟进、搜索、活动、记忆、成果导出与审阅 |
| [PhonePreview.swift](Apps/Shared/PhonePreview.swift) 与 [资源清单](Assets/Phone.xcfilelist) | Mac 专用 WebKit、二维码和按文件名限制的静态网页服务 |
| [phone.html](../docs/proactive/phone.html) | 独立手机网页，复用现有演示的 JavaScript，进度单独保存 |

原生演示从设备所在时区的 2027 年 3 月 19 日 09:41 开始，按真实经过时间推进。窗口运行时约每 30 秒检查一次，重新打开时每个到期任务至多补查一次。应用关闭期间没有常驻服务。Mac 存档为 `~/Library/Application Support/dev.miniloop.proactive/workspace-v1.json`，使用原子替换，读取失败时保留原文件并在界面提示。文件是本地明文，未发送的输入只在当前进程中按对话保存。

首版使用预设规则、样例报价和手工线索，未接入真实模型、Go 助理、航班、邮箱、日历、系统推送或跨设备同步，不能订票或发信。后续服务端和模块拆分见[代码模块规划](../docs/PROACTIVE_CODE_ARCHITECTURE.md)。本轮实测范围见[验收记录](../docs/audits/proactive-apple-v1-2026-12-29.md)。当前 Mac、手机网页和原生 iOS 源码的设计判断见[客户端设计审阅](../docs/audits/proactive-apple-client-design-2026-12-29.md)。
