# Ollama 控制面板 v1.1.0

原生 Rust + Slint 的 Windows Ollama 桌面控制面板升级版：程序、官方 Ollama 引擎、模型与设置都在同一个文件夹内。

![Ollama 控制面板主界面](https://github.com/Mobuzer/ollama-control-panel/releases/download/v1.1.0/screenshot-main.png)

![参数推荐（内存硬钳制）](https://github.com/Mobuzer/ollama-control-panel/releases/download/v1.1.0/screenshot-recommendation.png)

## 下载

三版均提供 **安装程序（推荐）** 与 **便携包（免安装）**：

| 版本 | 安装程序 | 便携包 |
| --- | --- | --- |
| CPU 版（CPU + Vulkan，约 42 MB） | `OllamaControlPanel-v1.1.0-CPU-installer.exe` | `OllamaControlPanel-v1.1.0-CPU-portable.zip` |
| NVIDIA 版（CPU + Vulkan + CUDA 12/13，约 1.73 GB） | `OllamaControlPanel-v1.1.0-NVIDIA-installer.exe` | `OllamaControlPanel-v1.1.0-NVIDIA-portable.zip` |
| AMD 版（CPU + Vulkan + ROCm 7.1，约 389 MB） | `OllamaControlPanel-v1.1.0-AMD-installer.exe` | `OllamaControlPanel-v1.1.0-AMD-portable.zip` |

校验值见 `SHA256SUMS.txt`。

## 本次更新

- **参数推荐：内存硬钳制**
  - 读取空闲物理内存、系统提交上限与可用提交额度。
  - 按模型 `model_info` 中的 `block_count`、`full_attention_interval`、`head_count_kv`、`key_length/value_length` 等字段估算 KV 缓存，计入 KV 精度（f16 / q8_0 / q4_0）和当前并发数。
  - 三档推荐（省显存 / 均衡·推荐 / 满血）均受可用内存上限约束，并显示「预计占用 X GB / 可用 Y GB」。
  - 满血档因内存受限被截断时说明原因（如「受内存限制，满血档已降至 32K」）；不可用的档位标红且无法应用。
  - 手动填写超过硬件上限的 `num_ctx` 时拒绝保存并说明原因；并发数改变后推荐自动重算。
  - 推荐弹窗说明区会提示模型自带的 `num_ctx` 默认值。
- **局域网访问加固**
  - 默认仍为关闭；开启前弹出确认框，显示本机局域网 IP、当前网段和「同网段任何设备都能使用你的模型」的风险。
  - Windows 防火墙规则改为仅放行本机所在网段（`LocalSubnet`），不再对所有网段放行。
  - 创建/更新防火墙规则需要管理员权限（UAC）；未获批准或失败时保持关闭并明确提示。
  - 关闭时不确认、立即切回 `127.0.0.1` 并删除规则；卸载程序也会清理该防火墙规则。
  - 从旧版本升级且原本已开启局域网时，启动后按新规则重建。
- **扫描导入空间预检**
  - 开始导入前按「所需空间 × 1.1」检查目标 `models\` 所在磁盘的可用空间；不足时禁用导入按钮并显示需要释放多少空间。
- **许可证说明**
  - 明确源码 MIT（`LICENSE-MIT`）与二进制发行包 GPL-3.0-only（`LICENSE`）的关系，本仓库即对应源码获取来源。
  - 补充 Slint 多许可说明：将来改为闭源分发或上架商店时需切换到 Slint 对应许可。
- **内置官方 Ollama 引擎保持 v0.40.24**：CPU / NVIDIA / AMD 三版仍可共存，模型目录仍默认在程序目录 `models\`。

## 验证与已知说明

- 推荐估算与内存钳制已在本机验证；推荐值仍为估算，实际提交内存以 `llama-server.exe` 运行情况为准。
- AMD 版本机无 AMD 显卡，仅验证引擎启动到 API 0.40.24、面板拉起引擎及回退 Vulkan / CPU；未做 ROCm 实机推理验证，显存未知时不按显存硬猜。
- 安装程序未做商业代码签名，Windows SmartScreen 可能提示“未知发布者”；请以本页 Release 资产和 `SHA256SUMS.txt` 为准。
- 仅支持 Windows 10 / 11 x64；暂未提供 Linux / macOS 版本。

## 许可

- **原创源码**采用 **MIT** 许可，见 `LICENSE-MIT`。
- **二进制发行包**按 **GPL-3.0-only** 分发，见 `LICENSE`；本仓库公开的源码即对应源码获取来源。
- 内置 Ollama 引擎为官方 v0.40.24（MIT）；CUDA / Vulkan / ROCm 运行时组件遵循各自许可，详见 `THIRD-PARTY-NOTICES.txt` 与包内 `engine\lib\ollama\`。
- Slint 采用 GPL / 免版税 / 商业多许可，许可见 `licenses\Slint\`；将来改为闭源分发或上架应用商店需切换 Slint 相应许可。