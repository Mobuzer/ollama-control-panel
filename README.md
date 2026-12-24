# Ollama 控制面板

轻量、便携的 Windows **Ollama 图形化管理面板**，使用 **Rust + Slint** 原生界面编写，不依赖浏览器 / Edge 外壳、Node.js 或系统安装的 Ollama。程序、内置官方 Ollama 引擎、模型与设置都放在同一个文件夹里；默认模型目录为程序目录下的 `models\`，删除文件夹即清理干净。

> 当前发布版本：**v1.1.0**（2026-12-24）· Windows 10 / 11 x64

## 界面截图

![Ollama 控制面板主界面](assets/screenshot-main.png)

![参数推荐（内存硬钳制）](assets/screenshot-recommendation.png)

## 下载

每个版本都同时提供 **安装程序（推荐普通用户）** 与 **便携包（解压即用）**。两者内容一致；安装程序仅多出安装向导、快捷方式和系统卸载项。

| 版本 | 适合的机器 | 安装程序（推荐） | 便携包（免安装） |
| --- | --- | --- | --- |
| **CPU 版** | 所有 Windows x64 电脑；CPU + Vulkan 通用，体积最小 | [OllamaControlPanel-v1.1.0-CPU-installer.exe](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-CPU-installer.exe) | [OllamaControlPanel-v1.1.0-CPU-portable.zip](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-CPU-portable.zip) |
| **NVIDIA 版** | NVIDIA 显卡；CPU + Vulkan + CUDA 12 / CUDA 13 | [OllamaControlPanel-v1.1.0-NVIDIA-installer.exe](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-NVIDIA-installer.exe) | [OllamaControlPanel-v1.1.0-NVIDIA-portable.zip](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-NVIDIA-portable.zip) |
| **AMD 版** | 受支持的 AMD 显卡；CPU + Vulkan + ROCm 7.1 | [OllamaControlPanel-v1.1.0-AMD-installer.exe](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-AMD-installer.exe) | [OllamaControlPanel-v1.1.0-AMD-portable.zip](../../releases/download/v1.1.0/OllamaControlPanel-v1.1.0-AMD-portable.zip) |

体积参考：CPU 版约 42 MB；AMD 版约 389 MB（解压后约 1.47 GB 引擎）；NVIDIA 版约 1.73 GB（解压后约 2.25 GB 引擎）。

- 不确定选哪个时，选 **CPU 版**：兼容性最好、体积最小；它也能在 NVIDIA / AMD 机器上通过 Vulkan 或 CPU 运行。
- **NVIDIA 版**包含 CUDA 12 与 CUDA 13 两套运行时，需要较新的 NVIDIA 驱动；CUDA 不可用时自动回退 Vulkan / CPU。
- **AMD 版**包含官方 ROCm 7.1（`rocm_v7_1`）运行时；不被 ROCm 支持的显卡会自动回退 Vulkan / CPU。⚠️ AMD 版目前仅验证了引擎可启动到 API 0.40.24、面板可拉起引擎并回退 Vulkan / CPU，**尚未在 AMD 实机完成 ROCm 推理验证**。
- 三个版本可以安装到不同目录共存（安装程序使用各自的目录、快捷方式与卸载项）。

## 安装程序与便携包的区别

- **安装程序 exe**：选择安装目录 → 写入文件 → 创建桌面 / 开始菜单快捷方式 → 在系统「应用和卸载」中注册 → 可选装完即启动。默认安装到 `%LocalAppData%\Programs\Ollama 控制面板 <版本> 版`。卸载默认保留 `models\` 与 `data\`，取消勾选可彻底删除。
- **便携包 zip**：解压后直接运行文件夹里的 `Ollama控制面板.exe`，不写注册表、不创建快捷方式；移动整个文件夹即可迁移，删除文件夹即可清理。

## 特性

- **原生界面**：Rust + Slint 自绘无边框窗口，支持中 / EN 一键切换（模型名不翻译），无浏览器内核依赖。
- **自带引擎，开箱可用**：内置官方 Ollama v0.40.24 引擎（CPU 版 CPU + Vulkan；NVIDIA 版加 CUDA 12 / 13；AMD 版加 ROCm 7.1），后台静默拉起 `ollama serve`，无控制台黑框；若本机同端口已有服务则直接复用。
- **模型库**：列表与搜索、详情、载入 / 卸下、复制、改名、删除、Pull 下载（进度条与取消）、导入本地 GGUF、**扫描磁盘导入**（查找本机已有 Ollama 模型库和 GGUF 文件，复制到本程序 `models\`，源文件保持不变；导入前按目标盘 1.1 倍所需空间预检，空间不足会直接拦住并提示需释放多少）。
- **单模型参数**：每个模型独立保存参数；修改行标记原值并可单项还原、全部还原；参数推荐只针对当前模型（省显存 / 均衡·推荐 / 满血三档），并按可用内存、提交额度、模型 KV 参数、KV 精度与并发数硬钳制，显示预计占用 / 可用内存，超限档位标红不可应用，手动填写超限也无法保存。
- **本地对话**：直接与所选模型流式聊天、随时停止、保留已生成内容、清空会话、切换模型；请求使用该模型的参数。
- **服务控制**：状态 / 版本 / 地址 / PID 展示，启动、重启、停止，开机自启，检查官方最新版。
- **全局设置**：端口修改与失败回滚、Ollama 路径、模型目录统计 / 迁移 / 仅改路径、局域网访问（默认关闭；开启前确认本机 IP 与网段；Windows 防火墙仅放行本机所在网段，需管理员批准，关闭或卸载时清理规则）、KV cache（f16 / q8_0 / q4_0）、Flash Attention、并发数、驻留模型数、环境变量、下载目录。
- **日志**：查看 Ollama 日志、刷新、导出、打开日志目录。
- **两条更新链路**：
  1. **面板自身更新渠道**：在「引擎 → 面板更新」中检查本仓库的 GitHub Releases；按当前运行版本（CPU / NVIDIA / AMD）匹配对应的安装程序资产，下载并校验 SHA-256 后启动安装向导完成更新。GitHub API 匿名额度受限时会自动回退读取公开发布页与 `SHA256SUMS.txt`。不会不提示就替换文件。
  2. **内置 Ollama 引擎更新**：在「引擎」中跟随官方 `ollama/ollama` 发布更新内置引擎，带 SHA-256 校验、保留当前版本的 CUDA / ROCm 运行时、原子切换与失败回滚。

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
| `data\` | 设置（`settings.json`）、日志与临时数据 |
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
src\        Rust 后端：主状态机与事件、Ollama API、内置引擎更新、面板自更新、系统信息、设置
ui\         Slint 界面（app.slint）
assets\     图标等资源
licenses\   Slint 许可文本
```

## 验证情况

- **CPU 版**：已验证三版安装程序 / 卸载程序、静默安装与卸载流程；CPU + Vulkan 引擎可被面板拉起并本地推理。
- **NVIDIA 版**：在 NVIDIA GeForce RTX 5060 Ti（16 GB，驱动 621.47）实机验证 `qwen3:0.6b` 全层 offload 到 CUDA 推理（日志显示 `library=CUDA compute=12.0 libdirs=ollama,cuda_v13`）。
- **AMD 版**：本机无 AMD 显卡；已验证引擎可启动到 API 0.40.24、面板可拉起引擎并正确回退 Vulkan / CPU，未做 ROCm 实机推理验证。
- 三版安装程序均未做商业代码签名；Windows SmartScreen 可能显示“未知发布者”，请核对 Release 资产与 `SHA256SUMS.txt`。

## 许可

- **原创源码**采用 **MIT** 许可，见 `LICENSE-MIT`。
- **二进制发行包**（安装程序与便携包）按 **GPL-3.0-only** 分发，见 `LICENSE`；本仓库公开的源码即对应源码获取来源。
- 内置 Ollama 引擎归 Ollama 项目所有，遵循其 MIT 许可；CUDA / Vulkan / ROCm 运行时组件遵循各自许可，详见各发行包 `engine\lib\ollama\` 内的许可文件与 `THIRD-PARTY-NOTICES.txt`。
- 界面使用 Slint 框架（GPL / 免版税 / 商业多许可），当前发行包按 GPL 兼容方式使用，许可文本见 `licenses\Slint\`。如将来改为闭源分发或上架应用商店，需要切换到 Slint 相应的免版税或商业许可。