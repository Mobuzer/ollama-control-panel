# Ollama Control Panel

**A lightweight, portable, native Windows GUI for Ollama — written in Rust + Slint.** No Node.js, no browser shell, and no separate Ollama installation required: the official Ollama engine is bundled and stays inside the app folder.

[**Download v1.3.0 — NVIDIA installer (recommended)**](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-NVIDIA-installer.exe) · [All releases](../../releases) · [中文说明](#ollama-控制面板)

![Ollama Control Panel main window](assets/screenshot-main.png)

**Why this one:** native desktop UI (not an Electron/browser wrapper), portable folder layout, built-in official Ollama engine, model library, per-model parameter recommendations with hard memory limits, local chat, logs, and both panel and engine update channels — for Windows 10 / 11 x64. The NVIDIA installer is currently unsigned, so Windows SmartScreen may show “Unknown publisher”: click **More info → Run anyway**, and verify the download against `SHA256SUMS.txt` on the release page with `(Get-FileHash .\OllamaControlPanel-v1.3.0-NVIDIA-installer.exe -Algorithm SHA256).Hash`.

---

# Ollama 控制面板

轻量、便携的 Windows **Ollama 图形化管理面板**，使用 **Rust + Slint** 原生界面编写，不依赖浏览器 / Edge 外壳、Node.js 或系统安装的 Ollama。程序、内置官方 Ollama 引擎、模型与设置都放在同一个文件夹里；默认模型目录为程序目录下的 `models\`，删除文件夹即清理干净。

> 当前发布版本：**v1.3.0**（2027-01-01）· Windows 10 / 11 x64

## 参数推荐界面

![参数推荐（内存硬钳制）](assets/screenshot-recommendation.png)

## 下载

每个版本都同时提供 **安装程序（推荐普通用户）** 与 **便携包（解压即用）**。两者内容一致；安装程序仅多出安装向导、快捷方式和系统卸载项。

| 版本 | 适合的机器 | 下载 |
| --- | --- | --- |
| **NVIDIA 版（v1.3.0，最新）** | NVIDIA 显卡；CPU + Vulkan + CUDA 12 / CUDA 13 | [安装程序](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-NVIDIA-installer.exe) · [便携包](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-NVIDIA-portable.zip) |
| **CPU 版（v1.3.0，最新）** | 所有 Windows x64 电脑；CPU + Vulkan 通用，体积最小 | [安装程序](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-CPU-installer.exe) · [便携包](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-CPU-portable.zip) |
| **AMD 版（v1.3.0，最新）** | 受支持的 AMD 显卡；CPU + Vulkan + ROCm 7.1 | [安装程序](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-AMD-installer.exe) · [便携包](../../releases/download/v1.3.0/OllamaControlPanel-v1.3.0-AMD-portable.zip) |

> v1.3.0 三版齐发：每版同时提供 **安装程序 exe** 与 **便携包 zip**（均内含面板 exe、对应版本的 Ollama v0.40.26 引擎、说明与许可）。

体积参考：CPU 版约 43 MB（解压后约 114 MB）；AMD 版约 384 MB（解压后约 1.6 GB，引擎含 ROCm 7.1）；NVIDIA 版约 1.7 GB（解压后约 2.5 GB，引擎含 CUDA 12 / 13）。

- 不确定选哪个时，优先选 **NVIDIA 版**：主流 NVIDIA 显卡可直接使用 CUDA / Vulkan，CUDA 不可用时自动回退 CPU；没有 NVIDIA 显卡或只需要最小体积时，选 **CPU 版**（兼容性最好、体积最小）。
- **NVIDIA 版**包含 CUDA 12 与 CUDA 13 两套运行时，需要较新的 NVIDIA 驱动；CUDA 不可用时自动回退 Vulkan / CPU。
- **AMD 版**包含官方 ROCm 7.1（`rocm_v7_1`）运行时；不被 ROCm 支持的显卡会自动回退 Vulkan / CPU。⚠️ AMD 版已验证引擎可启动到 API 0.40.26、面板可拉起引擎并回退 Vulkan / CPU，**尚未在 AMD 实机完成 ROCm 推理验证**。
- 三个版本可以安装到不同目录共存（安装程序使用各自的目录、快捷方式与卸载项）。

### 安装前必读：SmartScreen 拦截与 SHA-256 校验

安装程序**没有做商业代码签名**（个人项目没有购买证书），所以 Windows 10 / 11 第一次运行几乎一定会拦一下：

1. 双击安装程序 → 出现「已保护你的电脑 / Windows protected your PC」→ 点 **「更多信息」** → **「仍要运行」**。
2. 如果不放心，先核对指纹：打开 PowerShell，把下面这一行复制进去回车（把文件名换成你实际下载的那个），
   ```powershell
   (Get-FileHash .\OllamaControlPanel-v1.3.0-NVIDIA-installer.exe -Algorithm SHA256).Hash
   ```
   输出的 64 位十六进制串，应该和该 Release 页面附件 `SHA256SUMS.txt` 里**同一个文件名**后面那串完全一致；对不上就别装，重新下载。
3. 校验无误后再点「仍要运行」即可，之后系统会记住。

> 这一步没有技术手段能绕过（除非买代码签名证书）；把校验做得「复制一行就能对」是目前最省事的做法。

## 安装程序与便携包的区别

- **安装程序 exe**：选择安装目录 → 写入文件 → 创建桌面 / 开始菜单快捷方式 → 在系统「应用和卸载」中注册 → 可选装完即启动。默认安装到 `%LocalAppData%\Programs\Ollama 控制面板 <NVIDIA/AMD/CPU> 版`；若已装过同版本类型（v1.0 – v1.2.2），安装程序会自动识别原安装目录并原位升级。卸载默认保留 `models\` 与 `data\`，取消勾选可彻底删除。支持 `/S` 静默安装与 `/D=目录` 指定安装路径。
- **便携包 zip**：解压后直接运行文件夹里的 `Ollama控制面板.exe`，不写注册表、不创建快捷方式；移动整个文件夹即可迁移，删除文件夹即可清理。

## 特性

- **原生界面**：Rust + Slint 自绘无边框窗口，支持中 / EN 一键切换（模型名不翻译），无浏览器内核依赖。
- **首次启动引导**：第一次打开时显示 3 步上手卡片（服务 → 模型库 → 对话），可直接「先看看模型库」或「知道了，开始使用」；看完写入 `onboarded`，之后不再弹出。
- **AMD 版 ROCm 提示**：AMD 版首次启动会弹一次「ROCm 推理尚未在 AMD 实机验证，失败会自动回退 Vulkan / CPU」提示，点「我知道了」写入 `rocm_notice_ack`，之后不再出现。
- **首次关闭窗口的托盘提示**：第一次点窗口关闭（默认「关闭 = 最小化到托盘」）不会直接消失，而是先弹窗口内确认条说明「关闭后仍在托盘运行、怎么恢复、怎么彻底退出」；点「确认并最小化到托盘」写入 `tray_close_hint_ack`，之后关闭直接最小化不再提示。
- **拉取中断可续**：拉取模型时断网或服务端报错**不会清空下载队列**，对话框会填回「失败模型 + 队列剩余」，点「确认」即从断点继续（Ollama 会复用已下载的分片，队列里剩下的接着下）；只有手动「取消」才清空队列。
- **自带引擎，开箱可用**：内置官方 Ollama v0.40.26 引擎（CPU 版 CPU + Vulkan；NVIDIA 版加 CUDA 12 / 13；AMD 版加 ROCm 7.1），后台静默拉起 `ollama serve`，无控制台黑框；若本机同端口已有服务则直接复用。
- **模型库**：列表与搜索、详情、载入 / 卸下、复制、改名、删除、Pull 下载（进度条、取消、已用时与剩余时间 ETA）、排序（默认 / 名称 / 大小 / 修改时间 / 已加载优先 / 自定义，选择会存盘）、导入本地 GGUF、**扫描磁盘导入**（查找本机已有 Ollama 模型库和 GGUF 文件，复制到本程序 `models\`，源文件保持不变；导入前按目标盘 1.1 倍所需空间预检，空间不足会直接拦住并提示需释放多少）。
- **单模型参数**：每个模型独立保存参数；修改行标记原值并可单项还原、全部还原；参数推荐只针对当前模型（省显存 / 均衡·推荐 / 满血三档），并按可用内存、提交额度、模型 KV 参数、KV 精度与并发数硬钳制，显示预计占用 / 可用内存，超限档位标红不可应用，手动填写超限也无法保存。
- **本地对话**：直接与所选模型流式聊天、随时停止、保留已生成内容、清空会话、切换模型；请求使用该模型的参数。
- **服务**：服务状态（状态 / 版本 / 接口地址 / Ollama 程序 / PID），启动、重启、停止；**已加载模型**卡片（列出显存里的模型与占用，可逐个卸下或「全部卸载」）；启动方式与自启（「打开面板时自动启动 Ollama」「关闭面板时关闭 Ollama 服务」「开机自启」，以及开启开机自启后出现的「启动时最小化到托盘」，会持久化到 `settings.json`；后者会让快捷方式带 `--minimized` 启动）；连接与端口（端口修改与失败回滚）；局域网访问（默认关闭；开启前确认本机 IP 与网段；Windows 防火墙仅放行本机所在网段，需管理员批准，关闭或卸载时清理规则）。
- **全局设置**：只保留 Ollama 的模型与服务参数——模型目录统计 / 迁移 / 仅改路径、KV cache（f16 / q8_0 / q4_0）、Flash Attention、并发数、驻留模型数、服务环境变量（保存并重启 / 重启 Ollama）。
- **日志与排错**：引擎 stdout/stderr 实时落盘到 `data\logs\engine.log`（超过 10 MB 自动滚到 `engine.prev.log`），面板自身动作写到 `panel.log`；日志页分文件展示、可刷新/导出/打开目录，并提供「引擎详细日志（OLLAMA_DEBUG=1）」开关。全局崩溃兜底：任何 panic 都会写 `data\logs\crash-*.log`，下次启动时提示。端口被其它程序占用时直接提示占用进程名与 PID，并引导到「服务」页换端口。
- **面板**：窗口与外观（「关闭窗口时最小化到系统托盘」、**窗口位置与大小记忆**——打开时回到上次位置和尺寸；深色 / 浅色主题在标题栏右上角切换）、下载位置、面板自身更新、配置导出 / 导入（`settings.json`，导入后自动重启引擎，失败回滚）。
- **两条更新链路**：
  1. **面板自身更新渠道**：在「面板 → 面板更新」中检查本仓库的 GitHub Releases；按当前运行版本（CPU / NVIDIA / AMD）匹配对应的安装程序资产，下载并校验 SHA-256 后启动安装向导完成更新。GitHub API 匿名额度受限时会自动回退读取公开发布页与 `SHA256SUMS.txt`。不会不提示就替换文件。网络中断时自动重试（最多 3 次），并从已下载的部分文件断点续传。
  2. **内置 Ollama 引擎更新**：在「引擎」中跟随官方 `ollama/ollama` 发布更新内置引擎，带 SHA-256 校验、保留当前版本的 CUDA / ROCm 运行时、原子切换与失败回滚；「引擎程序位置」可指定其它 `ollama.exe`。下载中断自动重试（最多 3 次）并从断点续传。

## 使用

### 安装程序

双击对应版本的安装程序 exe，确认安装位置（默认位置已按版本区分），勾选是否创建桌面 / 开始菜单快捷方式及是否装完即启动，点击「安装」。

### 便携包

1. 将 zip 解压到任意可写目录。
2. 双击 `Ollama控制面板.exe`。首次启动自动创建 `data\`、`models\`，并在后台拉起内置引擎。
3. 关闭面板后引擎继续在后台运行；下次启动面板会自动复用或重新拉起。

### 数据位置

所有内容都在程序目录内：

| 路径 | 说明 |
| --- | --- |
| `Ollama控制面板.exe` | 主程序 |
| `engine\` | 内置官方 Ollama 引擎与 `engine.json` |
| `models\` | 模型目录（默认）；可在全局设置中修改，删除文件夹前请先备份模型 |
| `downloads\` | 引擎 / 面板更新下载目录 |
| `data\` | 设置（`settings.json`，带 `schema_version` 迁移与旧版备份）、配置导出、临时数据 |
| `data\logs\` | 运行日志：`engine.log`（Ollama 引擎输出，10 MB 滚动）、`panel.log`（面板动作）、`crash-*.log`（崩溃报告） |
| `source\` | 随包附带的可复现源码快照 |

## 从源码构建

需要 Rust 1.100+ 与 MSVC Build Tools（Windows 10/11 x64）。

```powershell
cargo build --release --offline   # 依赖已在本地 Cargo 缓存时
cargo build --release             # 可联网时
```

产物为 `target\release\ollama-control-panel.exe`，与 `engine\` 放在同一目录即可运行。

发布构建时可通过环境变量指定面板自身更新渠道所用的仓库（`owner/repo`）：

```powershell
$env:PANEL_UPDATE_REPO = 'your-name/ollama-control-panel'
cargo build --release --offline
```

运行期也可以在程序目录的 `data\update-channel.txt` 写入 `owner/repo` 或仓库地址临时覆盖更新渠道，便于测试。

## 项目结构

```text
src\        Rust 后端：main.rs（主状态机与渲染）、params.rs（参数/上下文/能力纯计算）、scan.rs（磁盘扫描导入与空间预检）、events\（按页拆分的 UI 回调）、winpos.rs（窗口几何记忆）、Ollama API、内置引擎更新、面板自更新、系统信息、设置
ui\         Slint 界面：widgets.slint（Palette/结构体/通用组件）+ page_*.slint（模型库/对话/服务/全局设置/日志/引擎/面板 7 个页面）+ app.slint（窗口骨架与浮层）
assets\     图标等资源
licenses\   Slint 许可文本
```

## 验证情况

- **CPU 版**：v1.3.0 在 Windows 10 x64 环境通过 40 项单元测试（0 告警）并验证内置 Ollama 0.40.26 引擎、模型下载/取消、模型载入/卸下与对话真实回复；v1.2.2 已验证 CPU + Vulkan 引擎可被面板拉起（API 0.40.26）；v1.1.0 已验证安装程序 / 卸载程序、静默安装与卸载流程及本地推理。
- **NVIDIA 版**：在 NVIDIA GeForce RTX 5060 Ti（16 GB，驱动 621.47）实机验证 `qwen3:0.6b` 全层 offload 到 CUDA 推理（日志显示 `library=CUDA compute=12.0 libdirs=ollama,cuda_v13`）。
- **AMD 版**：本机无 AMD 显卡；v1.3.0 已验证引擎可启动到 API 0.40.26、面板可拉起自带引擎并正确回退 Vulkan / CPU，并增加首次启动说明；仍未做 ROCm 实机推理验证。
- **升级验证（v1.2.0 / v1.2.1）**：实测 v1.0.0 与 v1.1.0 的 CPU 版安装 → 用 v1.2.0 安装程序覆盖升级（含不带 `/dir` 自动识别原目录）→ 注册表显示版本更新为 1.2.0、`models\` / `data\` 保留、旧 `settings.json` 自动迁移到 schema v2 并生成 `settings.v0.bak.json` 备份、卸载后程序文件与卸载注册表项清理干净。
- v1.3.0 安装程序与便携包均未做商业代码签名；Windows SmartScreen 可能显示“未知发布者”，请核对 Release 资产与 `SHA256SUMS.txt`。

## 许可

- **原创源码**采用 **MIT** 许可，见 `LICENSE-MIT`。
- **二进制发行包**（安装程序与便携包）按 **GPL-3.0-only** 分发，见 `LICENSE`；本仓库公开的源码即对应源码获取来源。
- 内置 Ollama 引擎归 Ollama 项目所有，遵循其 MIT 许可；CUDA / Vulkan / ROCm 运行时组件遵循各自许可，详见各发行包 `engine\lib\ollama\` 内的许可文件与 `THIRD-PARTY-NOTICES.txt`。
- 界面使用 Slint 框架（GPL / 免版税 / 商业多许可），当前发行包按 GPL 兼容方式使用，许可文本见 `licenses\Slint\`。如将来改为闭源分发或上架应用商店，需要切换到 Slint 相应的免版税或商业许可。

## 更新日志

### v1.3.0（2027-01-01）

**体验加固与稳定性**

- AMD 版首次启动弹一次 ROCm 未实机验证说明（回退 Vulkan → CPU），确认后不再提示。
- 首次关闭窗口先在窗口内确认一次（说明托盘运行、恢复与彻底退出方式），确认后不再提示。
- 拉取模型中断不清空下载队列，可点确认从断点续跑；下载中「取消」按钮保持可用。
- 对话框自动聚焦输入框并支持 Enter 确认；复制 / 改名后按 `name:latest` 规范化回填，能力与参数一并迁移。
- 局域网访问确认框写明本机 IP 与放行网段。
- 引擎更新与面板安装包下载最多重试 3 次并断点续传；常见底层错误翻译为可操作提示。
- 界面卡顿治理：轮询缓存与增量更新、冷启动首帧不阻塞、后台批量操作；编译告警清零，单元测试扩到 40 项。
- README 增加「安装前必读」SmartScreen 放行步骤与 SHA-256 校验命令；详见 `RELEASE_NOTES.md`。

### v1.2.2（2026-12-27）

**验收整改与对话体验**

- 服务页 PID 显示真实 Ollama 引擎进程号，未运行时显示 `—`。
- 输入框获得焦点时隐藏 placeholder，修复中文输入法预输入文字与占位提示重叠。
- 模型参数区改为固定行高，滚动停止后自动吸附到参数行边界，不再露出上一条说明的半截文字。
- 引擎页按当前版本显示引擎组成（NVIDIA / AMD / CPU 各自文案）。
- 显存 / 内存资源卡片内边距调整为 `8px 14px 10px`。
- 对话消息列表自动滚到底部：发送新消息及流式回复增长时持续跟随最新内容。
- 对话输入快捷键改为 Enter 发送、Ctrl+Enter 换行，并同步更新中英文底部提示。
- 版本号升至 **1.2.2**；三版安装程序与便携包仍完整保留 v1.2.1 修复的 `llama-server.exe` / `llama-quantize.exe`。

### v1.2.1（2026-12-27）

**紧急修复：模型载入失败（缺少 llama-server 服务）**

- 修正引擎复制规则：`copy_engine_slim` 保留引擎内全部 `.exe`，不再过滤掉官方 Ollama v0.40.26 Windows 包 `lib\ollama\` 下的 `llama-server.exe` 与 `llama-quantize.exe`（v1.2.0 因只保留 `ollama.exe` / `*.dll` / 许可文件，导致模型一载入就报 `llama-server binary not found`）。
- 三版安装程序与三版便携包（NVIDIA / AMD / CPU）全部用修复后的引擎重新打包，`engine\lib\ollama\` 内含完整的 `llama-server.exe` 与 `llama-quantize.exe`。
- 本机 NVIDIA 版实测：重启引擎后 `qwen3:0.6b` 成功载入并全层 offload 到 GPU（`size_vram` = 928,304,332），`/api/generate` 正常返回。
- 补充单元测试断言 `llama-server.exe` / `llama-quantize.exe` 在引擎精简复制后保留；全部 28 个单测通过。
- 版本号升至 **1.2.1**；建议所有 v1.2.0 用户直接用同版本类型的 v1.2.1 安装程序原位覆盖升级（保留模型、设置与数据）。

### v1.2.0（2026-12-26）

**稳定性与排错**

- 引擎输出落盘：`ollama serve` 的 stdout / stderr 写入 `data\logs\engine.log`（超过 10 MB 滚动到 `engine.prev.log`），面板自身的启停、切端口、导入导出、检查更新等动作写入 `data\logs\panel.log`；日志页改为读取这两个文件（旧版 `%LOCALAPPDATA%\Ollama\*.log` 若存在仍会附带显示）。
- 全局崩溃兜底：安装 panic hook，写 `data\logs\crash-时间.log`（时间、版本、线程、位置、信息 + 出错线程调用栈 Backtrace）并记标记；下次启动时在界面提示上一次异常退出及报告路径，不再“窗口直接消失”。
- 端口占用明确提示：启动引擎 / 换端口 / 自动启动时，若端口被其它程序占用，直接显示占用进程名与 PID（`netstat -ano` + `tasklist`），并引导到「全局设置」换端口，不再白等 45 秒超时。
- 配置 schema 版本：`settings.json` 增加 `schema_version`（当前为 2）；读取旧版配置时自动迁移（例如 host 补全 `http://`），迁移前把原始文件备份为 `data\settings.v0.bak.json`。
- 配置导出 / 导入：全局设置新增「配置备份」卡片，导出 `settings.json` 为 JSON；导入时先校验是本程序配置再应用，立即重启 Ollama，失败自动回滚原配置（界面语言不随配置文件跳变）。

**界面与工程**

- 新增「引擎详细日志（OLLAMA_DEBUG=1）」开关，切换后自动重启引擎生效（不覆盖你在环境变量里手写的 `OLLAMA_DEBUG`）。
- 去掉重复入口：服务页的「版本检查」卡片删除，统一由「引擎」页的「检查官方最新版」承担（检查期间显示进度文案并禁用相关按钮）。
- 模型批量操作：模型列表搜索栏新增「批量」开关，开启后点行即勾选，列表标题行出现「卸下 N」「删除 N」，勾选多个可一次卸下或删除（删除会同步清掉该模型的参数、能力、自定义顺序等配置）。
- 自定义排序：排序按钮循环 默认 → 名称 → 大小 → 自定义；自定义模式下每行右侧出现 ▲▼ 用来上下移动，顺序存进 settings.json 的 model_order，重启后保留。
- 下载队列：下载对话框可一次填多个模型名（逗号、分号、空格或换行分隔），下完一个自动开始下一个，进度区提示队首，非取消类失败会清空队列。
- 资源占用走势：侧栏「资源占用」卡片在内存 / 显存进度条下各加一条近 90 秒（每 3 秒采样）的迷你柱状走势图。
- 日志降噪：Ollama 每次轮询产生的 [GIN] ... /api/ps 访问日志行默认折叠（日志末尾提示折叠了多少行），打开「引擎详细日志」后显示全部。
- 导出配置提醒：导出时若环境变量里含疑似凭据（名称带 KEY / TOKEN / SECRET / PASSWORD / AUTH，或 URL 带 user@host），在提示里点明这些变量名，提醒分享前脱敏。
- 单实例更稳：第二个实例改为按“同一 exe 名的进程所拥有的可见窗口”查找已有面板（不再依赖窗口标题），并对最小化窗口还原、置前。
- i18n 漏翻清理：日志页兜底文案、崩溃提示等改为随界面语言切换（英文界面不再出现中文兜底文案）。
- 源码拆分：`window_icon`、`single_instance`、`logging` 拆为独立模块文件，`main.rs` 体积下降。
- 单元测试：从 5 个增加到 22 个（settings 迁移 / 导入校验 / 敏感环境变量识别 / port / service_env、update 版本比较与仓库解析、参数布尔归一化、模型名校验、引擎访问日志折叠、崩溃报告落盘）。
- 版本号升至 **1.2.0**（Cargo.toml / exe 资源版本 / 面板版本展示）。
- 新增单测 4 个（日志 [GIN] 折叠 2 个、敏感环境变量识别 2 个），后续再补 2 个（能力过滤、已安装名 :latest 归一化），共 22 个单测全部通过。

**系统托盘与窗口行为**

- 关闭窗口时最小化到系统托盘（默认开，全局设置 → 缓存与加速里可关）：右上角关闭只隐藏窗口，进程常驻；托盘图标左键双击唤出面板，右键菜单提供「显示面板 / 启动 Ollama / 停止 Ollama / 退出」。系统托盘图标用程序自身图标（16×16），资源管理器重启后自动补回图标。

**外观**

- 深色主题：标题栏语言切换左边新增深/浅色按钮（☽ / ☀），点一下换配色；界面全部颜色收进 `Palette` 调色板（浅色 / 深色两套），立即生效并存进 `settings.json`（字段 `dark`），全局设置里不再放外观项。

**模型页**

- 能力标记只显示模型实际具备的能力：Ollama 没报告的能力（例如没有看图能力）整块不显示，只对具备的能力保留开 / 关；如果模型一项扩展能力都没有，直接显示「纯文本对话」提示。已保存的人工覆盖按原能力键映射，不会错位。
- 本地磁盘扫描导入：识别已导入改为大小写不敏感、并让 `:latest` 同时匹配不带标签的名字（磁盘上的 `qwen3-8b.gguf` 能对上库里的 `qwen3-8b:latest`）；扫描结果全部列出，已导入的条目右侧按钮直接显示「已导入」，概览显示「找到 N 项 · X 项待导入 / 均已导入」。

**更新与发布**

- 面板自更新渠道内嵌：`build.rs` 编译时写入 `PANEL_UPDATE_REPO=Mobuzer/ollama-control-panel`，修复此前显示「尚未配置面板更新渠道 / 更新渠道 —」的问题。
- 引擎更新下载：GitHub 直连被中断（TLS close notify / peer closed connection）时自动重试最多 3 次，全部失败才报错并提示检查网络或代理。

**工程收尾**

- i18n 模块：语言出口 l(en, 中文, English) 与对话状态译文集中到 src/i18n.rs，语言切换里的状态翻译表合并为一个函数。
- 单元测试增至 22 个（新增：能力可见性过滤、已安装集合的 :latest 短名归一化）。

**页面重新分配（侧栏 7 项）**

- 侧栏在「系统」组末尾新增「面板」页，专门放面板自身的东西：窗口与外观（关闭窗口最小化到托盘、标题栏主题切换提示）、下载位置、面板更新、配置备份（导出 / 导入）。
- 全局设置只保留 Ollama 模型与服务参数：模型存放、缓存与加速（KV cache / Flash Attention / 并发 / 驻留模型）、服务环境变量；配置备份移到面板页，Ollama 路径移到引擎页。
- 服务页接管「连接与端口」和「局域网访问」；引擎页专注内置 Ollama 引擎与「引擎程序位置」；「引擎详细日志（OLLAMA_DEBUG=1）」开关移到日志页顶部。
- 各页面提示文案（端口占用、日志折叠提示等）同步改为指向新页面。
- 托盘常驻修复：关闭窗口最小化到托盘后不再退出进程（事件循环改为直到主动退出才结束），托盘图标保留；左键单击托盘图标即可恢复面板，首次隐藏会弹出气泡提示图标在右下角 ^ 里。
