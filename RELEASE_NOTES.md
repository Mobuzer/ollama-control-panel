# Ollama 控制面板 v1.0.0

首个正式版本。原生 Rust + Slint 的 Windows Ollama 桌面控制面板，程序、官方 Ollama 引擎、模型与设置都在同一个文件夹内。

## 下载

三版均提供 **安装程序（推荐）** 与 **便携包（免安装）**：

| 版本 | 安装程序 | 便携包 |
| --- | --- | --- |
| CPU 版（CPU + Vulkan，约 42 MB） | `OllamaControlPanel-v1.0.0-CPU-installer.exe` | `OllamaControlPanel-v1.0.0-CPU-portable.zip` |
| NVIDIA 版（CPU + Vulkan + CUDA 12/13，约 1.73 GB） | `OllamaControlPanel-v1.0.0-NVIDIA-installer.exe` | `OllamaControlPanel-v1.0.0-NVIDIA-portable.zip` |
| AMD 版（CPU + Vulkan + ROCm 7.1，约 389 MB） | `OllamaControlPanel-v1.0.0-AMD-installer.exe` | `OllamaControlPanel-v1.0.0-AMD-portable.zip` |

校验值见 `SHA256SUMS.txt`。

## 本次内容

- **首次发布 v1.0.0**：CPU / NVIDIA / AMD 三版；每版都有安装程序 exe 与免安装便携 zip。
- **面板自身更新渠道**：在「引擎 → 面板更新」中检查本仓库的 GitHub Releases；按当前版本（CPU / NVIDIA / AMD）匹配安装程序，下载并校验 SHA-256 后启动安装向导。GitHub API 匿名限流时自动回退读取公开发布页与 `SHA256SUMS.txt`。与 Ollama 官方引擎更新互相独立。
- **内置官方 Ollama 引擎 v0.40.24**：
  - CPU 版：CPU + Vulkan 精简引擎（约 97 MB）；
  - NVIDIA 版：CPU + Vulkan + CUDA 12 + CUDA 13（约 2.25 GB）；
  - AMD 版：CPU + Vulkan + ROCm 7.1（`rocm_v7_1`，约 1.47 GB）；更新内置引擎时会同时合并官方 ROCm overlay。
- **模型与参数**：模型库管理、Pull 下载、GGUF 导入、扫描磁盘导入；单模型独立参数、单项 / 全部还原、三档参数推荐、能力标记开 / 关两态。
- **对话与服务**：本地流式对话、随时停止、模型切换；后台无窗口拉起 Ollama、服务控制、开机自启、全局设置、日志查看 / 导出。
- **默认模型目录固定在程序目录下的 `models\`**，不读取、不修改用户本机已有的 `D:\A1\models` 等模型目录。
- **安装 / 卸载**：三版使用各自的安装目录、快捷方式名与卸载注册表键，可共存；卸载默认保留 `models\` 与 `data\`，取消勾选彻底删除。

## 验证与已知说明

- NVIDIA 版在 RTX 5060 Ti 实机验证 `qwen3:0.6b` 全层 CUDA 推理成功。
- AMD 版本机无 AMD 显卡，仅验证引擎启动到 API 0.40.24、面板拉起引擎及回退 Vulkan / CPU；未做 ROCm 实机推理验证。
- 安装程序未做商业代码签名，Windows SmartScreen 可能提示“未知发布者”；请以本页 Release 资产和 `SHA256SUMS.txt` 为准。
- 仅支持 Windows 10 / 11 x64；暂未提供 Linux / macOS 版本。

## 许可

整体发行包按 GPL-3.0-only 分发；原创源码同时保留 MIT 许可。内置 Ollama 引擎为官方 v0.40.24（MIT），各运行时组件遵循各自许可。