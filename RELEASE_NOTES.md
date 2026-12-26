# Ollama 控制面板 v1.2.0（NVIDIA 版）— 更新说明

发布时间：2026-12-26 · 适用：Windows 10 / 11 x64

本次是**稳定性与排错**为主的更新：引擎日志终于落盘、崩溃不再静默消失、端口被占会告诉你被谁占了；同时补上配置版本号与导出/导入，工程侧补了单元测试并拆分了源码。

## 一、稳定性与排错（P0）

- **引擎日志落盘**：`ollama serve` 的 stdout / stderr 实时写入 `data\logs\engine.log`；单文件超过 10 MB 自动滚动为 `engine.prev.log`。面板自身的启停、切端口、导入导出配置、检查更新等动作写入 `data\logs\panel.log`。
- **日志页重做**：改为读取 `data\logs\`（`engine.log` → `engine.prev.log` → `panel.log` → `crash-*.log`），旧版 `%LOCALAPPDATA%\Ollama\*.log` 若存在仍会附带显示；「打开目录」直接打开 `data\logs\`。
- **崩溃兜底**：安装全局 panic hook。任何线程 panic 都会写 `data\logs\crash-时间.log`（时间、版本、线程、位置、信息），并留下标记；**下次启动时界面直接提示**上一次异常退出及报告路径，不再“窗口直接消失”。
- **端口占用明确提示**：自动启动 / 手动启动 / 切换端口时，如果端口被其它程序占着，直接显示 `占用进程名 + PID`（`netstat -ano` + `tasklist`），提示到「全局设置」换端口，不再白白等 45 秒超时。

## 二、配置管理（P1）

- **`schema_version`**：`settings.json` 增加 `schema_version` 字段（当前 = 2）。读取 1.1.0 及更早的配置时自动迁移（host 统一补 `http://` 等），迁移前把原始文件备份为 `data\settings.v0.bak.json`。
- **导出 / 导入配置**：全局设置 → 底部新增「配置备份」卡片。
  - 导出：把 `settings.json`（端口、路径、每个模型的参数、环境变量等）存成 JSON 文件。
  - 导入：先校验确实是本程序配置，再应用并自动重启 Ollama；失败自动回滚到原配置。界面语言不随配置文件跳变。

## 三、界面与体验

- 新增「**引擎详细日志（OLLAMA_DEBUG=1）**」开关（全局设置 → 缓存与加速）：切换后自动重启 Ollama 生效；不会覆盖你手动写在环境变量里的 `OLLAMA_DEBUG`。
- i18n 漏翻清理：日志页兜底文案、崩溃提示等全部随界面语言切换，英文界面不再冒出中文。
- 去重：服务页与引擎页原本各有一个「版本检查」，调用同一个接口却各存一份提示（互相不同步）。已删除服务页的重复卡片，只保留引擎页的「检查官方最新版 / 下载并更新引擎」，检查期间按钮自动禁用并显示“正在检查…”。

## 四、工程

- 源码拆分：`window_icon`、`single_instance`、`logging` 从 `main.rs` 拆为独立模块文件。
- 单元测试：5 → 17 个，新增 settings 迁移 / 导入校验 / port / service_env、update 版本比较与仓库解析、参数布尔归一化、模型名校验。
- 版本号 1.2.0：Cargo.toml、exe 资源版本、面板版本展示同步。

## 五、升级方式

1. 关闭正在运行的面板（托盘/任务管理器结束 `Ollama控制面板.exe`）。
2. 用新版 `Ollama控制面板.exe` 覆盖程序目录里的旧文件（`models\`、`data\`、`engine\` 保持不变；`data\settings.json` 会在首次启动时自动迁移到 schema v2）。
3. 启动后用「日志」页确认 `data\logs\engine.log` 已有输出。

## 六、本版补齐项（原计划的剩余条目已全部完成）

- 系统托盘：关闭窗口默认最小化到托盘（可关），托盘图标左键双击显示面板，右键菜单「显示面板 / 启动 Ollama / 停止 Ollama / 退出」；资源管理器重启后自动补图标。
- 深色主题：标题栏语言切换左侧的 ☽ / ☀ 按钮一键切换，全部界面颜色走 `Palette` 调色板（浅色 / 深色两套），即时生效并存盘（不放在全局设置里）。
- 能力标记只显示模型真实具备的能力：没有的能力（如无看图）整块不显示；一项都没有时显示「纯文本对话」提示。
- 本地磁盘扫描导入：已导入模型判定修正（大小写不敏感、`:latest` 匹配短名）；扫描结果全部列出，已导入项右侧按钮显示「已导入」，概览显示「找到 N 项 · X 项待导入 / 均已导入」。
- i18n：语言出口与状态译文集中到 `src/i18n.rs`；文案仍与调用处同行（避免大键表丢上下文）。
- 面板自更新渠道内嵌（`build.rs` 写入 `PANEL_UPDATE_REPO`），修复「尚未配置面板更新渠道」；引擎更新下载被 TLS 中断时自动重试 3 次并给出网络/代理提示。
- 单元测试 22 个全部通过；源码顺序与重复代码做了一轮梳理（新增 `visible_cap_indices`、`chat_status`、扫描过滤前置）。
## 七、校验

见同目录 `SHA256SUMS.txt`。
## 发布包说明

- 本版三版齐发，每版均提供 **安装程序 exe** 与 **便携包 zip**（均含面板 exe、对应版本的 Ollama v0.40.26 引擎、说明与许可）：
  - `OllamaControlPanel-v1.2.0-NVIDIA-installer.exe` / `OllamaControlPanel-v1.2.0-NVIDIA-portable.zip`（CPU + Vulkan + CUDA 12 / 13）
  - `OllamaControlPanel-v1.2.0-AMD-installer.exe` / `OllamaControlPanel-v1.2.0-AMD-portable.zip`（CPU + Vulkan + ROCm v7_1）
  - `OllamaControlPanel-v1.2.0-CPU-installer.exe` / `OllamaControlPanel-v1.2.0-CPU-portable.zip`（CPU + Vulkan）
- 安装程序按版本类型使用独立的安装目录、快捷方式与卸载注册表项（`OllamaControlPanel_NVIDIA` / `_AMD` / `_CPU`），三版可共存；同类型旧版（v1.0 / v1.1）会被自动识别安装目录并原位升级。
- 校验：`SHA256SUMS.txt`（列出三个安装程序 exe、三个便携包 zip 与面板 exe 的 SHA-256）。
- **升级验证（实测）**：v1.0.0 CPU 安装 → v1.2.0 CPU 覆盖升级；v1.1.0 CPU 安装 → v1.2.0 CPU 不带 `/dir` 自动识别原目录覆盖升级。两项均确认：注册表 `OllamaControlPanel_CPU` 的 `DisplayVersion` 更新为 1.2.0、`models\` 与 `data\` 原样保留、旧 `settings.json` 启动后自动迁移到 schema v2（保留原值并生成 `settings.v0.bak.json`）、`uninstall.exe` 替换为 1.2.0 版本；卸载测试（保留数据与彻底卸载）均通过。
- 资源占用走势：侧栏「资源占用」卡片增加内存 / 显存近 90 秒（3 秒采样）迷你柱状走势图。
- 模型批量操作（批量开关 + 勾选 + 批量卸下/删除）、自定义排序（默认→名称→大小→自定义，▲▼ 调整并存盘）、下载队列（一次填多个模型名顺序拉取）。
- 同版补充：日志页默认折叠 `[GIN]` 轮询访问行（「引擎详细日志」打开后全量显示）；导出配置时提示疑似含凭据的环境变量名；崩溃报告附带 Backtrace；第二实例按同 exe 进程枚举窗口唤出已有面板；单测增至 22 个。

## 八、同版补充：可观察性 / 体验 / 结构（第 3、4、5 项）

- **服务页可观察性**：新增「已加载模型」卡片——列出当前占着显存 / 内存的模型与占用，可逐个卸下或「全部卸载」（逐个调 Ollama 卸载接口，`keep_alive=0`）；没有已加载模型时给出明确提示。
- **模型列表排序扩展**：排序在 默认 / 名称 / 大小 / 自定义 基础上增加「修改时间」和「已加载优先」；上次选的排序方式写入 `settings.json` 的 `model_sort`，重启后保持。
- **Pull 进度 ETA**：拉取模型时进度文案追加「剩余 m:ss」/「ETA m:ss」，根据已完成字节数与耗时估算。
- **窗口位置与大小记忆**：关闭窗口 / 退出前把窗口的外框位置与尺寸（物理像素）写入 `settings.json`（`win_x / win_y / win_w / win_h`），下次打开按原位置恢复；尺寸下限 800×560，若保存的位置不在当前显示器范围内则只恢复尺寸。
- **开机自启「启动时最小化到托盘」**：开启开机自启后，服务页多出这一行开关；打开时启动文件夹快捷方式会自动带上 `--minimized` 参数，登录后只在托盘静默运行、不弹窗口（与「关闭窗口时最小化到系统托盘」配合；若后者关闭则忽略该参数以免没有入口）。托盘「显示面板」恢复上次位置。
- **首次启动引导**：首次打开（`onboarded=false`）弹出 3 步说明卡；「先看看模型库」跳到模型库，「知道了，开始使用」回到对话页；任一选择后写入 `onboarded=true`。
- **代码结构整理**：`main.rs` 从约 5100 行降到约 1740 行——参数/上下文/能力纯计算移到 `params.rs`，磁盘扫描导入移到 `scan.rs`，79 个 UI 回调按页拆到 `events\{nav,models,chat,service,settings,system}.rs`；Slint 从单文件 `app.slint`（约 5200 行）拆为 `widgets.slint` + 7 个 `page_*.slint` + `app.slint`（约 1080 行，保留窗口骨架与浮层）。
- **单测**：28 个全部通过（新增扫描空间预检 / 文件名清洗 / 分片识别 / 重名、KV cache 计算、上下文与布尔参数原值归一、版本比较边界、发布资产链接解析）。
- **顺手修复**：GitHub API 限流时的 HTML 回退更新路径，`find_release_asset` 拼出的下载链接缺少 `owner/repo` 前缀（`https://github.com/releases/download/...`），会导致下载 404；现已修正并由单测覆盖。
