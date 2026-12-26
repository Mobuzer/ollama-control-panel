//! 语言层（中 / 英双语）。
//!
//! 界面、日志、托盘的所有文案统一通过 `l(en, 中文, English)` 输出；
//! 文案就地写在调用处（带上下文，改文案时不会对错键），本模块负责统一的翻译出口
//! 与少量跨页面复用的固定译文（如对话状态）。

/// 按当前语言取文案：`l(en, "中文", "English")`。
pub fn l(en: bool, zh: &str, en_s: &str) -> String {
    if en {
        en_s.to_string()
    } else {
        zh.to_string()
    }
}

/// 把对话状态的中文/英文原文翻译成当前语言（切换语言时刷新界面状态用，未知状态原样返回）。
pub fn chat_status(en: bool, status: &str) -> String {
    match status {
        "完成" | "Done" => l(en, "完成", "Done"),
        "已停止" | "Stopped" => l(en, "已停止", "Stopped"),
        "请求中…" | "Requesting…" => l(en, "请求中…", "Requesting…"),
        "生成中…" | "Generating…" => l(en, "生成中…", "Generating…"),
        "正在停止…" | "Stopping…" => l(en, "正在停止…", "Stopping…"),
        "没有可用模型，先下载一个本地模型" | "No model available; pull a local model first" => {
            l(en, "没有可用模型，先下载一个本地模型", "No model available; pull a local model first")
        }
        "模型没有返回内容" | "Model returned no content" => l(en, "模型没有返回内容", "Model returned no content"),
        other => other.to_string(),
    }
}