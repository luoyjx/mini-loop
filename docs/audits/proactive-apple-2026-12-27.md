# Proactive 双端网页原型验收

基于 `337123a` 复核 [README 架构图](../../README.md#architecture) 中的 Rust 主动观察和本地助理之间的关系。[设计方案](../proactive/README.md)和[离线原型](../proactive/index.html)只演示所有者视角。两端共用同一页的内存。没有引入依赖、接口、权限、进程或新的运行时默认值。现有 Mermaid、交互图和通用底图保持原样。

[本轮高亮图](proactive-apple-2026-12-27.png)由内置图像生成工具根据[完整提示词](proactive-apple-2026-12-27.prompt.txt)编辑[分层底图](../mini-loop-layered-architecture.png)。金色 Web UI 框指本轮使用的演示媒介，右侧金色框指参照的人工审阅流程。原型独立打开，没有挂载到服务器 Web UI。首页的湖景插画也由内置图像生成工具生成，仓库保存为 WebP。

## 浏览器走查

在 macOS 上通过本机已有 Playwright 分别打开 Chromium 和 WebKit，使用文件路径加载页面。两个引擎均通过下列检查，未观察到页面脚本错误或外部请求。[双端首页](proactive-apple-overview-2026-12-27.png)和[建议详情](proactive-apple-detail-2026-12-27.png)为 Chromium 实际截图。

- 从 iPhone 转为草稿，Mac 批准后两端都显示本地结果，第二次审批入口消失。拒绝草稿不进入发件箱。
- 通过浏览器测试时钟推进 61 分钟，验证暂停期间保留推迟的提醒，恢复后返回今日。忽略建议保留观察项。
- 观察项新增、重复主题与格式检查、纯文本显示、停用确认与取消、重启用、删除。验证 UTC 静默起止不能相同。
- 同一卡片在另一端转为草稿后，原详情需要进入草稿才能批准。被搜索页遮住的推迟页不能恢复已批准的卡片。两个设置表单依次提交时，旧版本提示重新打开。
- 搜索、快捷键、筛选、侧栏收起与展开、设计说明、外观切换、重置、单端和双端切换。
- 检查 1440×900、1366×768、1280×720、1100×720、1024×768、768×1024、600×720、430×932、390×844、375×667、320×568 的默认视图无横向溢出。窄屏另走查建议详情、添加观察和研判设置。

## 其他检查与范围

- `node --check docs/proactive/app.js`、`node --check docs/proactive/icons.js`、`ast-outline README.md`、`ast-outline docs/proactive/README.md`、`git diff --check` 和 `git diff --cached --check`。
- 根目录 `.venv/bin/python -m pytest -q` 通过 2564 项，跳过 28 项，104 条警告，含依赖弃用和 Pydantic 序列化提示。
- 重型验证使用 `nice -n 10` 串行运行。64 GiB 主机使用 5 GiB 进程树 RSS 预算和系统空闲 25% 的停止阈值。采样峰值低于 1.1 GiB，未触发停止。临时验证脚本和日志保存在本机 `/tmp/proactive-review/`。
- 未修改 Python 包与守卫、Go、Rust 或研究索引的报告源，未运行专项守卫、端口构建或研究站点生成。没有测试原生 App、真机、真实同步、通知或服务端投递。
