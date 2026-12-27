# Proactive 持续跟进原型验收

基于 `c4d045d` 复核了 [README 架构图](../../README.md#architecture)。[设计方案](../proactive/README.md)记录了四个产品的交互参考和客户端接入顺序。[网页原型](../proactive/index.html)可以离线打开，用预设数据和浏览器本地存储演示跨天跟进。同一页面的两个视图共享进度。关闭页面后没有后台执行，重新打开会模拟补查。

## 体验路径

1. 在 [Mac 主对话](proactive-continuity-mac-2026-12-28.png)核对六天前的委托和今天的主动更新，打开活动记录查看静默检查。
2. 切到[双端预览](proactive-continuity-both-2026-12-28.png)，在 [iPhone](proactive-continuity-ios-2026-12-28.png) 点「等到 ¥1,700 再说」。用「推进演示」连续两次选择「东京机票追踪」。第一次的 1,930 元只进入记录，第二次的 1,660 元触发新消息。
3. 回到 Mac，打开[更新后的行程](proactive-continuity-itinerary-2026-12-28.png)并导出。把记忆改为「旅行时每天只安排一个景点」，检查行程的变化。
4. 输入「每天 9 点帮我跟进客户验收进度」，确认计划，补充线索并推进演示。比较静音和暂停，前者仍查，后者停止检查。

## 浏览器与自动化检查

macOS 上使用已有的 Playwright，以文件地址分别在 Chromium 和 WebKit 走查。未观察到外部请求或脚本异常。手机截图来自 WebKit，其他截图来自 Chromium。

- 两个引擎均通过改价、静默检查、主动回访、导出、刷新恢复和模拟离开 13 小时后只补查一次的流程。另验证了会议决策、本地审阅回执、晨报、文本委托与确认、线索转义、偏好修改、搜索和窄屏导航。
- 默认视图在 1440×900、1366×768、1280×720、1100×720、1024×768、768×1024、600×720、430×932、390×844、375×667、320×568 均无横向溢出。
- 分别对 `docs/proactive/` 下的 `app.js`、`icons.js`、`session.js` 执行 `node --check`。`node --test docs/proactive/session.test.js` 通过 5 项，覆盖历史报价、补查去重、静音与暂停、草稿过期、手动线索和旧页面写入。
- 根目录运行 `.venv/bin/python -m pytest -q`，通过 2,563 项，跳过 28 项，105 条警告，1 项失败。`python/tests/test_memory_scaling.py::test_write_cost_does_not_grow_with_the_store` 的写入耗时从 1.66 ms 增至 6.74 ms，超过四倍。用相同命令分别指定该用例和所在文件重跑，先后通过 1 项和 11 项。未改动 Python 代码，全量结果仍记录为一次失败。
- 用 `ast-outline` 复核根目录 README、设计方案和本记录，核对相对链接并运行 `git diff --check` 和 `git diff --cached --check`。重型验证以 `nice -n 10` 串行运行，64 GiB 主机上监测进程树 RSS 和系统空闲比例，未触发 5 GiB 上限或 25% 空闲停止阈值。

## 架构与边界

[高亮图](proactive-continuity-2026-12-28.png)由内置图像工具按[完整提示词](proactive-continuity-2026-12-28.prompt.txt)编辑[分层底图](../mini-loop-layered-architecture.png)。金色框分别标出网页展示形式、Rust 主动观察与人工审阅、Go 个人助理的持久任务。Milo 头像和东京插图也由内置图像工具生成。

页面独立于服务器 Web UI 和两个运行时。没有新增依赖、接口、存储服务、权限或运行时默认值，架构拓扑、交互图和通用底图沿用现有版本。未运行 Go、Rust、Python 专项守卫或研究站点构建。原型没有接入模型、真实报价、购买、消息发送、系统通知或设备间同步，尚未做原生和真机验证。
