use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn http_json_timeout(
    base: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(timeout_secs))
        .timeout_write(Duration::from_secs(5))
        .build();
    let req = agent.request(method, &url);
    let resp = match body {
        Some(v) => req.send_json(v.clone()),
        None => req.call(),
    };
    match resp {
        Ok(r) => {
            let text = r.into_string().map_err(|e| e.to_string())?;
            if text.trim().is_empty() {
                return Ok(json!({}));
            }
            serde_json::from_str::<Value>(&text).map_err(|e| format!("返回不是 JSON: {e}"))
        }
        Err(ureq::Error::Status(code, r)) => {
            let t = r.into_string().unwrap_or_default();
            Err(format!("HTTP {code} {}", t.chars().take(240).collect::<String>()))
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn http_json(base: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    http_json_timeout(base, method, path, body, 10)
}

pub fn get_version(base: &str) -> Result<String, String> {
    let v = http_json_timeout(base, "GET", "/api/version", None, 2)?;
    Ok(v.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    pub size: u64,
    pub parameter_size: String,
    pub quantization: String,
    pub family: String,
    pub modified_at: String,
}

impl ModelInfo {
    pub fn size_text(&self) -> String {
        fmt_bytes(self.size)
    }
    pub fn meta_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.parameter_size.is_empty() {
            parts.push(self.parameter_size.clone());
        }
        if !self.quantization.is_empty() {
            parts.push(self.quantization.clone());
        }
        if !self.family.is_empty() {
            parts.push(self.family.clone());
        }
        parts.join(" · ")
    }
}

pub fn list_models(base: &str) -> Result<Vec<ModelInfo>, String> {
    let j = http_json_timeout(base, "GET", "/api/tags", None, 8)?;
    let mut out = Vec::new();
    if let Some(arr) = j.get("models").and_then(|x| x.as_array()) {
        for m in arr {
            let d = m.get("details").cloned().unwrap_or(Value::Null);
            out.push(ModelInfo {
                name: m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                size: m.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                parameter_size: d.get("parameter_size").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                quantization: d.get("quantization_level").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                family: d.get("family").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                modified_at: m.get("modified_at").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            });
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct RunningInfo {
    pub name: String,
    pub size: u64,
    pub vram: u64,
    pub until: String,
}

pub fn list_running(base: &str) -> Result<Vec<RunningInfo>, String> {
    let j = http_json_timeout(base, "GET", "/api/ps", None, 8)?;
    let mut out = Vec::new();
    if let Some(arr) = j.get("models").and_then(|x| x.as_array()) {
        for m in arr {
            out.push(RunningInfo {
                name: m.get("name").or_else(|| m.get("model")).and_then(|x| x.as_str()).unwrap_or("").to_string(),
                size: m.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                vram: m.get("size_vram").and_then(|x| x.as_u64()).unwrap_or(0),
                until: m.get("expires_at").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            });
        }
    }
    Ok(out)
}

pub fn show_model(base: &str, name: &str) -> Result<Value, String> {
    http_json_timeout(base, "POST", "/api/show", Some(&json!({"model": name})), 20)
}

pub fn load_model(base: &str, name: &str, keep: &str) -> Result<(), String> {
    let _ = http_json_timeout(
        base,
        "POST",
        "/api/generate",
        Some(&json!({"model": name, "prompt": "", "keep_alive": keep})),
        180,
    )?;
    Ok(())
}

pub fn unload_model(base: &str, name: &str) -> Result<(), String> {
    let _ = http_json_timeout(
        base,
        "POST",
        "/api/generate",
        Some(&json!({"model": name, "keep_alive": 0})),
        30,
    )?;
    Ok(())
}

pub fn delete_model(base: &str, name: &str) -> Result<(), String> {
    let _ = http_json_timeout(
        base,
        "DELETE",
        "/api/delete",
        Some(&json!({"model": name})),
        60,
    )?;
    Ok(())
}

pub fn copy_model(base: &str, from: &str, to: &str) -> Result<(), String> {
    let _ = http_json_timeout(
        base,
        "POST",
        "/api/copy",
        Some(&json!({"source": from, "destination": to})),
        120,
    )?;
    Ok(())
}

pub fn rename_model(base: &str, from: &str, to: &str, en: bool) -> Result<(), String> {
    if from == to {
        return Err(if en { "Name unchanged".into() } else { "名称未变更".into() });
    }
    if to.is_empty() {
        return Err(if en { "No model name given".into() } else { "未填写模型名称".into() });
    }
    if !to.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c)) {
        return Err(if en { "Only letters, digits and . _ - / : are allowed".into() } else { "仅允许字母、数字与 . _ - / :".into() });
    }
    copy_model(base, from, to).map_err(|e| if en { format!("Copy failed: {e}") } else { format!("复制失败：{e}") })?;
    delete_model(base, from).map_err(|e| {
        if en { format!("New name created, but old model was not removed: {e}") } else { format!("新名称已创建，但原模型未删除：{e}") }
    })?;
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct PullProgress {
    pub status: String,
    pub digest: String,
    pub total: u64,
    pub completed: u64,
    pub speed: f64,
    pub done: bool,
    pub error: String,
}

pub fn pull_model(
    base: &str,
    name: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(PullProgress),
) -> Result<(), String> {
    let url = format!("{}/api/pull", base.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(120))
        .build();
    let resp = agent
        .post(&url)
        .send_json(json!({"name": name, "stream": true}));
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let t = r.into_string().unwrap_or_default();
            return Err(format!("HTTP {code} {}", t.chars().take(200).collect::<String>()));
        }
        Err(e) => return Err(e.to_string()),
    };
    let reader = BufReader::new(resp.into_reader());
    let mut prog = PullProgress::default();
    let mut last_bytes = 0u64;
    let mut last_tick = std::time::Instant::now();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err("已取消".into());
                }
                return Err(e.to_string());
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = v.get("error").and_then(|x| x.as_str()) {
            prog.error = err.to_string();
            on_progress(prog.clone());
            return Err(err.to_string());
        }
        if let Some(s) = v.get("status").and_then(|x| x.as_str()) {
            prog.status = s.to_string();
        }
        if let Some(d) = v.get("digest").and_then(|x| x.as_str()) {
            prog.digest = d.chars().take(12).collect();
        }
        if let Some(t) = v.get("total").and_then(|x| x.as_u64()) {
            prog.total = t;
        }
        if let Some(c) = v.get("completed").and_then(|x| x.as_u64()) {
            prog.completed = c;
        }
        let now = std::time::Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f64();
        if dt >= 0.4 {
            let db = prog.completed.saturating_sub(last_bytes) as f64;
            prog.speed = db / dt;
            last_bytes = prog.completed;
            last_tick = now;
        }
        if v.get("status").and_then(|x| x.as_str()) == Some("success") {
            prog.done = true;
            prog.completed = prog.total.max(prog.completed);
        }
        on_progress(prog.clone());
    }
    Ok(())
}

pub fn create_model(
    base: &str,
    name: &str,
    modelfile: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(String),
) -> Result<(), String> {
    let url = format!("{}/api/create", base.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(180))
        .build();
    let resp = agent
        .post(&url)
        .send_json(json!({"name": name, "modelfile": modelfile, "stream": true}));
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let t = r.into_string().unwrap_or_default();
            return Err(format!("HTTP {code} {}", t.chars().take(200).collect::<String>()));
        }
        Err(e) => return Err(e.to_string()),
    };
    let reader = BufReader::new(resp.into_reader());
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = v.get("error").and_then(|x| x.as_str()) {
            return Err(err.to_string());
        }
        if let Some(s) = v.get("status").and_then(|x| x.as_str()) {
            on_progress(s.to_string());
        }
        if v.get("done").and_then(|x| x.as_bool()) == Some(true) {
            break;
        }
    }
    Ok(())
}

pub fn chat_stream(
    base: &str,
    model: &str,
    messages: &[Value],
    options: &serde_json::Map<String, Value>,
    cancel: &AtomicBool,
    mut on_delta: impl FnMut(&str),
) -> Result<String, String> {
    let url = format!("{}/api/chat", base.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(600))
        .build();
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
    });
    let mut opts = options.clone();
    if let Some(k) = opts.remove("keep_alive") {
        let keep = match k {
            Value::String(s) => match s.trim().parse::<i64>() {
                Ok(i) => json!(i),
                Err(_) => Value::String(s),
            },
            other => other,
        };
        body["keep_alive"] = keep;
    }
    if !opts.is_empty() {
        body["options"] = Value::Object(opts);
    }
    let resp = agent.post(&url).send_json(body);
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let t = r.into_string().unwrap_or_default();
            return Err(format!("HTTP {code} {}", t.chars().take(240).collect::<String>()));
        }
        Err(e) => return Err(e.to_string()),
    };
    let reader = BufReader::new(resp.into_reader());
    let mut full = String::new();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = match line {
            Ok(l) => l,
            Err(e) => return Err(e.to_string()),
        };
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = v.get("error").and_then(|x| x.as_str()) {
            return Err(err.to_string());
        }
        if let Some(content) = v.pointer("/message/content").and_then(|x| x.as_str()) {
            if !content.is_empty() {
                full.push_str(content);
                on_delta(content);
            }
        }
        if v.get("done").and_then(|x| x.as_bool()) == Some(true) {
            break;
        }
    }
    Ok(full)
}

/// Fetch the latest Ollama release tag from GitHub. Falls back to the redirect URL of
/// https://github.com/ollama/ollama/releases/latest if the API is rate-limited.
pub fn latest_ollama_version() -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(10))
        .build();
    if let Ok(resp) = agent
        .get("https://api.github.com/repos/ollama/ollama/releases/latest")
        .set("User-Agent", "OllamaControlPanel-Native")
        .set("Accept", "application/vnd.github+json")
        .call()
    {
        if let Ok(v) = resp.into_json::<Value>() {
            if let Some(tag) = v.get("tag_name").and_then(|x| x.as_str()) {
                return Ok(tag.trim_start_matches('v').to_string());
            }
        }
    }
    if let Ok(resp) = agent
        .get("https://github.com/ollama/ollama/releases/latest")
        .set("User-Agent", "OllamaControlPanel-Native")
        .call()
    {
        let url = resp.get_url().to_string();
        if let Some(ver) = url.rsplit('/').next() {
            return Ok(ver.trim_start_matches('v').to_string());
        }
    }
    Err("查询官方最新版本失败".into())
}

pub fn fmt_bytes(n: u64) -> String {
    if n == 0 {
        return "—".into();
    }
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let f = n as f64;
    if f >= GB {
        format!("{:.2} GB", f / GB)
    } else if f >= MB {
        format!("{:.1} MB", f / MB)
    } else if f >= KB {
        format!("{:.0} KB", f / KB)
    } else {
        format!("{n} B")
    }
}

pub fn param_map_to_json(params: &std::collections::BTreeMap<String, String>) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (k, raw) in params {
        let v = raw.trim();
        if v.is_empty() {
            continue;
        }
        if k == "stop" {
            let arr: Vec<Value> = v
                .split('|')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_string()))
                .collect();
            if !arr.is_empty() {
                out.insert(k.clone(), Value::Array(arr));
            }
            continue;
        }
        if matches!(k.as_str(), "keep_alive" | "temperature" | "top_p" | "top_k" | "min_p" | "typical_p" | "tfs_z" | "repeat_penalty" | "repeat_last_n" | "presence_penalty" | "frequency_penalty" | "mirostat" | "mirostat_tau" | "mirostat_eta" | "seed" | "num_predict" | "num_ctx" | "num_thread" | "num_batch" | "num_keep" | "penalize_newline" | "num_gpu" | "main_gpu" | "low_vram" | "use_mlock" | "use_mmap" | "numa") {
            if k == "keep_alive" {
                out.insert(k.clone(), Value::String(v.to_string()));
            } else if let Ok(i) = v.parse::<i64>() {
                if matches!(k.as_str(), "top_k" | "repeat_last_n" | "mirostat" | "seed" | "num_predict" | "num_ctx" | "num_thread" | "num_batch" | "num_keep" | "penalize_newline" | "num_gpu" | "main_gpu" | "low_vram" | "use_mlock" | "use_mmap" | "numa") {
                    out.insert(k.clone(), json!(i));
                } else if let Ok(f) = v.parse::<f64>() {
                    out.insert(k.clone(), json!(f));
                }
            } else if let Ok(f) = v.parse::<f64>() {
                out.insert(k.clone(), json!(f));
            }
        }
    }
    out
}