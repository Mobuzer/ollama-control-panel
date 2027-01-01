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

/// 把底层错误（网络、磁盘、显存、GitHub 限流、校验失败等）翻译成「可能原因 + 下一步建议」。
/// 命中已知规律时返回「建议〔原始信息：…〕」；规律不命中时原样返回，不臆测原因。
pub fn explain_error(en: bool, raw: &str) -> String {
    let s = raw.to_ascii_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| s.contains(k));
    let hint = if has(&["connection refused", "connectionrefused", "10061", "actively refused", "10065"]) {
        Some(l(
            en,
            "连不上 Ollama（确认服务已启动，并在设置里核对地址与端口）",
            "cannot reach Ollama (make sure the service is running and the host/port in Settings is correct)",
        ))
    } else if has(&["out of memory", "insufficient memory", "cuda error", "cudamalloc", "paging file", "os error 1455", "code: 1455"]) {
        Some(l(
            en,
            "显存或内存不足（把上下文调小，或换更小的模型 / 量化档位）",
            "not enough GPU/RAM memory (lower the context size, or use a smaller model/quantization)",
        ))
    } else if has(&["no space left", "not enough disk", "disk full", "os error 112", "code: 112", "空间不足"]) {
        Some(l(
            en,
            "磁盘空间不足（清理磁盘，或在设置里换一个空间更大的模型目录 / 下载位置）",
            "not enough disk space (free some space, or pick a folder with more room in Settings)",
        ))
    } else if has(&["rate limit", "too many requests", "http 403", "http 401", "status 403", "status 401", "status code: 403"]) {
        Some(l(
            en,
            "GitHub 访问被限流或拒绝（稍后再试，或检查系统代理）",
            "GitHub rate limit or access denied (try again later, or check your proxy)",
        ))
    } else if has(&["sha256", "sha-256", "checksum", "digest", "校验"]) {
        Some(l(
            en,
            "下载文件校验不通过（传输中损坏或被替换，请重试）",
            "downloaded file failed checksum verification (corrupted in transit; retry)",
        ))
    } else if has(&[
        "timed out",
        "timeout",
        "connection reset",
        "connection aborted",
        "forcibly closed",
        "unexpected eof",
        "incomplete message",
        "tls handshake",
        "tls error",
        "ssl error",
        "dns error",
        "failed to lookup",
        "no such host",
        "broken pipe",
        "network is unreachable",
        "code: 10054",
        "code: 10060",
        "code: 10053",
        "os error 10054",
        "os error 10060",
        "os error 10053",
    ]) {
        Some(l(
            en,
            "网络中断或被重置（访问 GitHub 较慢时检查代理 / 加速器后重试）",
            "network connection was reset or timed out (check proxy/VPN if GitHub is slow, then retry)",
        ))
    } else {
        None
    };
    match hint {
        Some(h) => {
            let short: String = raw.chars().take(160).collect();
            if en {
                format!("{h} [raw: {short}]")
            } else {
                format!("{h}〔原始信息：{short}〕")
            }
        }
        None => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explain_error_maps_common_failures() {
        let refused = explain_error(false, "error sending request: Os { code: 10061, kind: ConnectionRefused }");
        assert!(refused.contains("连不上 Ollama"), "{refused}");
        assert!(refused.contains("原始信息"), "{refused}");
        let disk = explain_error(true, "No space left on device (os error 112)");
        assert!(disk.contains("not enough disk space"), "{disk}");
        let net = explain_error(false, "下载失败: Connection reset by peer");
        assert!(net.contains("网络中断"), "{net}");
        let mem = explain_error(false, "CUDA error: out of memory");
        assert!(mem.contains("显存或内存不足"), "{mem}");
        let sha = explain_error(false, "SHA-256 mismatch: expected abc");
        assert!(sha.contains("校验不通过"), "{sha}");
        let rate = explain_error(true, "GitHub API HTTP 403 rate limit exceeded");
        assert!(rate.contains("rate limit"), "{rate}");
    }

    #[test]
    fn explain_error_passes_unknown_through() {
        // 不认识的错误原样返回，不加猜测性提示
        assert_eq!(explain_error(false, "模型的什么奇怪错误 xyz"), "模型的什么奇怪错误 xyz");
        // 很长且不认识的错误原样返回（不截断、不改写）
        let long = "x".repeat(300);
        assert_eq!(explain_error(true, &long), long);
        // 命中规律时原始信息最多保留 160 字符
        let raw = format!("Connection reset by peer {}", "y".repeat(300));
        let out = explain_error(false, &raw);
        assert!(out.contains("网络中断"));
        assert!(out.len() < raw.len());
    }
}