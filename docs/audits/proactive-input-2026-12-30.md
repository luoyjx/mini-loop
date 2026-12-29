# Proactive 0.4.6 · 完整保留长草稿，选词时避免误发

2026-12-30，基线 `6437dcd`。在手机网页插入 4,052 个英文字符，0.4.5 只留下前 4,000 个，恰好丢失末尾的内部使用要求。现在整段内容留在当前 Bot 的草稿里，输入框下方显示超出量。用户缩短之后可正常发送。Mac 和网页也增加了对输入法确认键的检查。

## 产品资料与判断

- **公开画面**　2026-12-30 在 Meta 于 2026-09-08 发表的 [How We Designed Muse](https://muse.ai/blog/how-we-designed-muse#work-title) 中打开后台工作配图。Veda 头像下方显示 Checking price，下方列出雨衣库存、尺码和校历记录。可以在发布页的 Background work and transparency 小节直接看图。独立图片地址在本次浏览环境中被拦截，故在[对照图册](../proactive/product-gallery.html#3)补充原文定位链接，保留原有九张图片的顺序和编号。沿用[此前实测图](../proactive/product-gallery.html#4)里的底部输入框作为交互参考。
- **官方说明**　[Meta 入门指南](https://www.meta.com/help/superintelligence/1331373868832401/)在本次查看时标为四周前更新。它支持不等回复继续追问，主聊天和旁聊之间能延续上下文。我们未登录竞品，画面和文档均未展示超长草稿或候选词处理。
- **本项目的选择**　让用户随时可以继续输入，并区分编辑和真正的发送。新主题仍用独立 Bot，不共享草稿或历史。不引入活动页，也没有添加后台执行能力。

## 隔离复现

使用同样的项目简报分别测试两版。前 4,000 个字符为销售团队的发布简报和检查项，随后换行并加上 “Important: Keep this internal until Maya signs off.”。WebKit 使用独立浏览器上下文的文本插入操作，不读取系统剪贴板。Mac 用 `--ui-check` 的临时 SQLite，旧版只在临时副本增加相同的输入样本和截图步骤。所有消息仅进入测试对话。

| 检查 | 0.4.5 | 0.4.6 |
| --- | --- | --- |
| 手机网页，402 × 874 | [末句消失，按钮仍可发送](proactive-input-web-before-2026-12-30.png)。回车后本地历史仅有前 4,000 个字符 | [末句保留，超出 52，不能发送](proactive-input-web-after-2026-12-30.png)。回车和表单提交都不会新增消息 |
| 选词结束的回车 | [模拟确认键后产生一问一答](proactive-input-ime-before-2026-12-30.png) | [原文仍在输入框](proactive-input-ime-after-2026-12-30.png)。接着按普通回车只提交一次 |
| Mac 原生调试版 | [已保留草稿，仅显示总上限](proactive-input-mac-before-2026-12-30.png) | [显示还超出多少](proactive-input-mac-after-2026-12-30.png)。存储层拒绝超长消息，原稿和历史不变 |
| 深色手机网页，375 × 667 | 输入时就已截断 | [换 Bot、改名并重载后仍可修改全文](proactive-input-web-dark-2026-12-30.png)。另一 Bot 的短草稿不受影响 |

## 实现和限制

- [手机网页](../proactive/phone.html)移除会在输入时截断文字的长度属性。[输入逻辑](../proactive/phone.js)按原文长度提示超出量并停用发送，实际提交时再次检查。提示通过 `aria-describedby` 关联输入框。若浏览器报告存储已满，新内容只能保留在当前页面。没有迁移数据库，旧版曾经丢弃的文字无法补回。
- [SwiftUI 输入框](../../apple/Apps/Shared/ChatView.swift)和[存储](../../apple/Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift)共用 4,000 个 UTF-16 单元的发送上限。网页遵循相同计算方式，例如 📅 占两个单元。保留未发送全文和原有的按 Bot 隔离方式。
- [MDN 的键盘事件说明](https://developer.mozilla.org/en-US/docs/Web/API/Element/keydown_event#keydown_events_with_ime)指出，选词结束有可能早于最后一次按键。网页用合成事件验证 `isComposing=false` 且键码为 229 的情况。Mac 检查 [AppKit 标记文字](https://developer.apple.com/documentation/appkit/nstextinputclient/hasmarkedtext%28%29)，通过实际 `NSTextView` 设置和解除标记验证条件。两项检查都没有操作系统输入法候选窗口。尚未验证在切换 Bot 的同一瞬间提交候选词的真实键盘时序。

## 验证

所有构建和重型测试以低优先级串行运行。执行时进程树 RSS 预算为 5 GiB，主机可用内存阈值为 25%。

| 检查 | 结果 |
| --- | --- |
| `apple/scripts/test-domain.sh` | 50 项通过，含超长草稿、改名重开、原 Bot 隔离和带 emoji 的临界长度 |
| `node --test --test-concurrency=1 proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` | 41 项通过，含选词键、修饰键、完整草稿和存储恢复 |
| `CONFIGURATION=Debug apple/scripts/build-mac.sh <临时目录>` 和 `node apple/scripts/test-bots.mjs <调试应用>` | 新旧客户端对照，含草稿、标记文字、新旧负责人出处、改名、分页、阅读位置和回环预览。WebKit 打印沙箱扩展提示，检查通过 |
| WebKit | 402 × 874、375 × 667，浅色、深色、减少动态效果。逐项复查长文、换行、组合键、选词、4,001 和 4,000 边界、短草稿、改名、日期、负责人、引用和阅读位置 |
| `apple/scripts/build-mac.sh`、`codesign --verify --deep --strict`、`plutil -lint` | Mac 0.4.6 构建 10 已安装并启动。打包的网页文件与源码一致。主 SQLite 文件和两份旧 JSON 的 SHA-256 在升级前后相同 |
| `xcrun swiftc -frontend -parse -target arm64-apple-ios17.0` | 语法通过，提示使用 macOS sysroot。`xcrun --sdk iphoneos --show-sdk-path` 找不到 SDK。iOS 原生目标未做类型检查、构建或 iPhone 16 Pro 真机测试 |
| `.venv/bin/python -m pytest -q` | 2,564 项通过，28 项跳过，104 条警告，耗时 134.99 秒 |
| 架构 | 复核 README 大纲与 Mermaid。Archify validate 和 deliver 均为 9/9，无错误和警告。检查交互图说明卡、深浅色、查找、聚焦和 SVG 导出。visual_review: passed，correction_rounds: 0 |
| 图册和文档 | 验证 4 个产品、9 张原图的链接和说明、左右键、首尾切换、产品导航与定位。研究站运行 `npm run content` 与 `npm test`，29 份文档，5 项测试通过。提交后用 `npm run content:check` 校验索引。 |
| Git | `git diff --check`、`git diff --cached --check` 通过 |

[迭代标注图](proactive-input-map-2026-12-30.png)和[编辑提示原文](proactive-input-map-2026-12-30.prompt.txt)在既有底图上强调保留完整草稿、超限禁发和选词保护。生成图只用于说明本项目架构。前后对照取自实际运行的客户端，竞品图均指向发布方。

下一轮对照 Grok Bot 的长期对话，检查同一 Bot 中能否迅速找回很早以前保存的工作细节，尤其是已经翻出当前 60 条消息的记录。
