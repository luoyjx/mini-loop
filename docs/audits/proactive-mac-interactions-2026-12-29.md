# Proactive for Mac 交互验证

2026-12-29 在 Apple Silicon、macOS 27.0 上验证，代码基线为 `e44c301`。本轮保留原型的本机样例和跟进逻辑。文中截图使用临时工作区，未包含已安装应用的个人存档。

## 从悬停到打开行程

把指针移到航班图上，整张卡片出现暖色边框，图片轻微放大，「查看航班」变为橙色。按住时卡片收缩、底色加深，松开后打开行程。点击区域覆盖图片、票价和按钮。图标、侧栏、任务行和快捷按钮沿用同一套状态，各自使用不同的缩放幅度。

| 悬停 | 按住 |
| --- | --- |
| ![航班卡悬停](proactive-mac-hover-2026-12-29.png) | ![航班卡按下](proactive-mac-press-2026-12-29.png) |

在独立调试副本中向测试窗口发送 AppKit 的 `mouseMoved`、`leftMouseDown` 和 `leftMouseUp` 事件，分别截图并检查松开后出现行程面板。事件只进入测试窗口，未移动系统指针。测试副本的事件记录代码未打包到发布版本中。

## 读懂一次跟进

| 操作 | 可见结果 |
| --- | --- |
| 移入票价图，点击一个历史点 | 吸附到最近的检查，展示日期、时刻和与提醒价的差额。固定后出现橙色标记和虚线。 |
| 点击另一个点、按方向键、按 Esc | 改选报价，逐次切换，再回到最新报价。图表也提供辅助功能值和增减操作。 |
| 点击「最近活动」中的记录 | 打开完整记录，定位并标出所选检查。 |
| 点击暂停，再在原位置点击恢复 | 状态、正在跟进的数量和最近活动同步更新。静音与暂停各有独立操作和提示。 |
| 输入 `¥12,34`，再改为 `¥1,700` | 先显示错误并禁用保存，改正后可以用 ⌘Return 保存。 |
| 发送问题，或用 ⌘F 搜索并选择消息 | 发送后可看到回复末尾。搜索会跳到对应任务，原文高亮约 2.5 秒。 |

| 点击固定报价 | 暂停后的反馈 |
| --- | --- |
| ![固定历史价格](proactive-mac-pin-2026-12-29.png) | ![暂停、数量与活动同步变化](proactive-mac-paused-2026-12-29.png) |

窄窗会收起常驻详情栏，仍能从右上角打开任务详情。短窗口压缩对话间距和图片高度，保留完整的航班卡和三项快捷操作。

![860 点宽的深色窗口](proactive-mac-narrow-2026-12-29.png)

## 代码边界

[Interaction.swift](../../apple/Apps/Shared/Interaction.swift) 负责控件样式、输入焦点和提示。原生 Button 保留键盘激活与拖出取消行为。禁用时不显示可操作的高亮，开启减弱动态效果时保留颜色提示并关闭缩放与位移。

[PriceHistory.swift](../../apple/Apps/Shared/PriceHistory.swift) 用同一组间距绘制曲线和定位指针，按报价 ID 保持选中项。悬停、固定、选中记录和消息高亮都只存在于视图或当前工作区内存中。[Workspace](../../apple/Apps/Shared/ProactiveApp.swift) 仍通过现有领域动作更新跟进状态，依据实际结果显示提示。读写异常时提示仅保留于内存。

复核了 [README 架构图](../../README.md#architecture)。系统边界、存档格式、默认网络行为与后端入口保持不变。用内置图像工具在[基础图](../mini-loop-layered-architecture.png)底部的原型区域标出本轮 Mac 操作范围，保留架构源文件。[本轮高亮图](proactive-mac-interactions-2026-12-29.png)及[原始提示词](proactive-mac-interactions-2026-12-29.prompt.txt)仅用于说明变更范围。

## 验证记录

- `apple/scripts/test-domain.sh` 通过 8 项，`node --test docs/proactive/session.test.js` 通过 6 项。
- `.venv/bin/python -m pytest -q` 串行运行 192.66 秒，通过 2,564 项，跳过 28 项，报告 104 条警告，无失败。
- `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和临时包的 `Contents/MacOS/Proactive --ui-check` 通过。检查完成 13 次截图，覆盖发送、选中任务、暂停、静音、历史记录、折叠、深色与窄窗、表单、报价更新、审阅及成果。还验证了本地存档恢复和异常存档保护。临时目录运行时系统打印了一条 sandbox extension 警告，检查正常退出。
- `apple/scripts/build-mac.sh` 构建发布包，`codesign --verify --deep --strict` 验证构建产物和安装包。安装在用户的 Applications 下，使用本机临时签名。重启后在已安装版复测活动跳转、Esc、⌘F 定位高亮和 ⌘1 返回。更新前后原存档的 SHA-256 一致。
- `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` 对共享视图和领域代码做语法检查。当前 Command Line Tools 只提供 macOS SDK，编译器提示目标与 SDK 不匹配。本轮没有原生 iOS 构建或真机验证。
- 重型验证以较低优先级串行执行，监控任务进程树内存，预算为 5 GiB，系统可用内存下限为 25%。未修改 Go、Python 模块、项目依赖或扫描规则。
- 已复核 README 目录，运行 `git diff --check` 和 `git diff --cached --check`。
