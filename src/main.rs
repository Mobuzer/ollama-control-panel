#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod engine;
mod i18n;
mod ollama;
mod settings;
mod sysinfo;
mod update;

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

use i18n::{chat_status, l};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "windows")]
mod single_instance;
#[cfg(target_os = "windows")]
mod window_icon;
#[cfg(target_os = "windows")]
mod tray;
mod logging;

struct Snap {
    online: bool,
    version: String,
    error: String,
    models: Vec<ollama::ModelInfo>,
    running: Vec<ollama::RunningInfo>,
    stat: sysinfo::SystemStat,
}

#[derive(Clone)]
struct RecData {
    key: String,
    name_zh: String,
    name_en: String,
    detail_zh: String,
    detail_en: String,
    values: Vec<(String, String)>,
    blocked: bool,
}

#[derive(Clone)]
struct ScanEntry {
    name: String,
    kind: String, // "ollama" | "gguf"
    size: u64,
    source: String,
    store_root: PathBuf,
    manifest_v2_rel: Option<PathBuf>,
    manifest_v1_rel: Option<PathBuf>,
    blob_dir: PathBuf,
    digests: Vec<String>,
    gguf_path: PathBuf,
    state: String, // ready | busy | done | exists | error
    note: String,
}

struct AppState {
    settings: settings::Settings,
    refreshing: bool,
    online: bool,
    version: String,
    last_error: String,
    models: Vec<ollama::ModelInfo>,
    running: Vec<ollama::RunningInfo>,
    models_dir_info: String,
    selected: String,
    show: Option<Value>,
    show_req: u64,
    show_error: String,
    busy: bool,
    sort_mode: i32,
    show_param_desc: bool,
    recs: Vec<RecData>,
    chat: Vec<(String, String)>,
    chat_model_idx: usize,
    chat_busy: bool,
    chat_buf: Arc<Mutex<String>>,
    chat_cancel: Arc<AtomicBool>,
    dialog_cancel: Arc<AtomicBool>,
    dialog_busy: bool,
    scan_items: Vec<ScanEntry>,
    scan_scanning: bool,
    svc_busy: bool,
    svc_task: String,
    set_busy: bool,
    set_task: String,
    latest_version: String,
    engine_busy: bool,
    engine_checking: bool,
    engine_progress: f32,
    engine_msg: String,
    engine_cancel: Arc<AtomicBool>,
    panel_checking: bool,
    panel_busy: bool,
    panel_progress: f32,
    panel_msg: String,
    panel_latest: String,
    panel_url: String,
    panel_has_update: bool,
    panel_asset: Option<update::Asset>,
    panel_cancel: Arc<AtomicBool>,
    ram_hist: Vec<f32>,
    gpu_hist: Vec<f32>,
    last_hist_sample: std::time::Instant,
    batch_mode: bool,
    checked: std::collections::BTreeSet<String>,
    rows: Vec<String>,
    pull_queue: Vec<String>,
}

impl AppState {
    fn new(s: settings::Settings) -> Self {
        Self {
            settings: s,
            refreshing: false,
            online: false,
            version: String::new(),
            last_error: String::new(),
            models: Vec::new(),
            running: Vec::new(),
            models_dir_info: String::new(),
            selected: String::new(),
            show: None,
            show_req: 0,
            show_error: String::new(),
            busy: false,
            sort_mode: 0,
            show_param_desc: true,
            recs: Vec::new(),
            chat: Vec::new(),
            chat_model_idx: 0,
            chat_busy: false,
            chat_buf: Arc::new(Mutex::new(String::new())),
            chat_cancel: Arc::new(AtomicBool::new(false)),
            dialog_cancel: Arc::new(AtomicBool::new(false)),
            dialog_busy: false,
            scan_items: Vec::new(),
            scan_scanning: false,
            svc_busy: false,
            svc_task: String::new(),
            set_busy: false,
            set_task: String::new(),
            latest_version: String::new(),
            engine_busy: false,
            engine_checking: false,
            engine_progress: 0.0,
            engine_msg: String::new(),
            engine_cancel: Arc::new(AtomicBool::new(false)),
            panel_checking: false,
            panel_busy: false,
            panel_progress: 0.0,
            panel_msg: String::new(),
            panel_latest: String::new(),
            panel_url: String::new(),
            panel_has_update: false,
            panel_asset: None,
            panel_cancel: Arc::new(AtomicBool::new(false)),
            batch_mode: false,
            checked: std::collections::BTreeSet::new(),
            rows: Vec::new(),
            pull_queue: Vec::new(),
            ram_hist: Vec::new(),
            gpu_hist: Vec::new(),
            last_hist_sample: std::time::Instant::now(),
        }
    }
}

struct ParamDef {
    key: &'static str,
    zh: &'static str,
    en: &'static str,
    def: &'static str,
    desc_zh: &'static str,
    desc_en: &'static str,
    reload: bool,
}

#[derive(Clone)]
struct ContextInfo {
    native: Option<u64>,
    modelfile: Option<u64>,
    env: Option<u64>,
    cap: u64,
    source_zh: String,
    source_en: String,
}

fn param_schema() -> Vec<ParamDef> {
    vec![
        ParamDef { key: "temperature", zh: "温度", en: "Temperature", def: "0.8", desc_zh: "越低越稳、越高越发散。0.2 严谨，0.8 日常，1.2 以上容易跑偏", desc_en: "Lower is steadier, higher is more random. 0.2 precise, 0.8 everyday, above 1.2 drifts.", reload: false },
        ParamDef { key: "top_p", zh: "Top P", en: "Top P", def: "0.9", desc_zh: "核采样，只从累计概率前 P 的词里挑。1 等于关闭", desc_en: "Nucleus sampling: pick from the top cumulative probability P. 1 disables it.", reload: false },
        ParamDef { key: "top_k", zh: "Top K", en: "Top K", def: "40", desc_zh: "只保留概率最高的 K 个候选词，0 等于关闭", desc_en: "Keep only the K most likely tokens. 0 disables it.", reload: false },
        ParamDef { key: "min_p", zh: "Min P", en: "Min P", def: "0", desc_zh: "按最高概率的比例过滤，比 Top P 更跟语境，0 关闭", desc_en: "Filter relative to the most likely token; 0 disables it.", reload: false },
        ParamDef { key: "typical_p", zh: "Typical P", en: "Typical P", def: "1", desc_zh: "典型采样，压制意外词，1 关闭", desc_en: "Typical sampling to suppress surprises; 1 disables it.", reload: false },
        ParamDef { key: "tfs_z", zh: "TFS Z", en: "TFS Z", def: "1", desc_zh: "尾部自由采样，按概率尾部形状裁剪，1 关闭", desc_en: "Tail-free sampling; 1 disables it.", reload: false },
        ParamDef { key: "repeat_penalty", zh: "重复惩罚", en: "Repeat penalty", def: "1.1", desc_zh: "越大越不爱重复，1 不惩罚。中文反复念经可以上 1.15", desc_en: "Higher discourages repetition. 1 means no penalty; 1.15 helps for repetitive output.", reload: false },
        ParamDef { key: "repeat_last_n", zh: "惩罚回看", en: "Repeat last N", def: "64", desc_zh: "往回看多少 token 判断重复，0 关闭，-1 看满上下文", desc_en: "How many tokens back to check for repetition; 0 off, -1 full context.", reload: false },
        ParamDef { key: "presence_penalty", zh: "存在惩罚", en: "Presence penalty", def: "0", desc_zh: "提过的词就压一压，负值反过来鼓励重复", desc_en: "Penalize tokens already used; negative values encourage repetition.", reload: false },
        ParamDef { key: "frequency_penalty", zh: "频率惩罚", en: "Frequency penalty", def: "0", desc_zh: "按出现次数递增地压，越常用越不倾向", desc_en: "Penalize tokens by how often they appeared.", reload: false },
        ParamDef { key: "mirostat", zh: "Mirostat", en: "Mirostat", def: "0", desc_zh: "自适应截断，0 关闭、1 v1、2 v2；开了会盖过 Top K / Top P", desc_en: "Adaptive truncation: 0 off, 1 v1, 2 v2; overrides Top K / Top P.", reload: false },
        ParamDef { key: "mirostat_tau", zh: "Mirostat τ", en: "Mirostat τ", def: "5", desc_zh: "目标困惑度，5 左右比较稳", desc_en: "Target perplexity; around 5 is stable.", reload: false },
        ParamDef { key: "mirostat_eta", zh: "Mirostat η", en: "Mirostat η", def: "0.1", desc_zh: "学习率，越大调整越猛", desc_en: "Learning rate; larger adjusts more aggressively.", reload: false },
        ParamDef { key: "seed", zh: "随机种子", en: "Seed", def: "0", desc_zh: "同种子同参数结果可复现，0 表示每次随机", desc_en: "Same seed gives reproducible output; 0 means random each time.", reload: false },
        ParamDef { key: "num_predict", zh: "最大输出", en: "Max output", def: "2048", desc_zh: "单次最多生成多少 token，别设太小，容易说到一半断掉", desc_en: "Maximum tokens to generate; too small cuts answers off.", reload: false },
        ParamDef { key: "num_ctx", zh: "上下文窗口", en: "Context window", def: "8192", desc_zh: "最高只能到 Ollama 侧上限；改了后下次发送会自动重载模型，第一次会慢十几秒", desc_en: "Capped by Ollama's limit; next request reloads the model (~10s).", reload: true },
        ParamDef { key: "num_thread", zh: "CPU 线程", en: "CPU threads", def: "0", desc_zh: "0 表示自动。全在显卡上跑时留 0 就行", desc_en: "0 means automatic. Leave 0 when running fully on GPU.", reload: false },
        ParamDef { key: "num_batch", zh: "批大小", en: "Batch size", def: "512", desc_zh: "越大预填越快，也越吃显存", desc_en: "Larger speeds up prompt prefill but uses more VRAM.", reload: false },
        ParamDef { key: "num_keep", zh: "开头保留", en: "Keep first", def: "0", desc_zh: "强制保住最前面多少 token 不被截断", desc_en: "Keep this many leading tokens from being truncated.", reload: false },
        ParamDef { key: "penalize_newline", zh: "惩罚换行", en: "Penalize newline", def: "0", desc_zh: "压低换行倾向，只在输出被挤成一行时打开（0 关 / 1 开）", desc_en: "Suppress newlines; 0 off / 1 on. Only use if output is squashed to one line.", reload: false },
        ParamDef { key: "stop", zh: "停止词", en: "Stop words", def: "", desc_zh: "命中即停，多个用竖线分隔，例如 ###|</s>", desc_en: "Stop when hit; separate multiple with |, e.g. ###|</s>", reload: false },
        ParamDef { key: "keep_alive", zh: "显存保留", en: "Keep alive", def: "30m", desc_zh: "决定模型在显存里待多久：5m / 30m / 1h / -1 常驻 / 0 立刻卸", desc_en: "How long the model stays in VRAM: 5m / 30m / 1h / -1 forever / 0 unload now.", reload: false },
        ParamDef { key: "num_gpu", zh: "GPU 层数", en: "GPU layers", def: "0", desc_zh: "-1 = 全部层放显卡；0 = 全用 CPU；正数 = 只把这 N 层放显卡。没改过 = 交给 Ollama 自动分配", desc_en: "-1 = all layers on GPU; 0 = CPU only; positive = N layers on GPU. Unchanged = let Ollama decide.", reload: true },
        ParamDef { key: "main_gpu", zh: "主 GPU", en: "Main GPU", def: "0", desc_zh: "多显卡时指定主卡编号，单卡保持 0", desc_en: "Primary GPU index for multi-GPU setups; keep 0 for a single GPU.", reload: false },
        ParamDef { key: "low_vram", zh: "低显存模式", en: "Low VRAM mode", def: "0", desc_zh: "显存吃紧时打开，会明显变慢（0 关 / 1 开）", desc_en: "Enable when VRAM is tight; noticeably slower (0 off / 1 on).", reload: true },
        ParamDef { key: "use_mlock", zh: "锁定内存", en: "Lock memory", def: "0", desc_zh: "防止模型被换到页面文件，内存要够（0 关 / 1 开）", desc_en: "Prevent model from being paged out; needs enough RAM (0 off / 1 on).", reload: true },
        ParamDef { key: "use_mmap", zh: "内存映射", en: "Use mmap", def: "1", desc_zh: "关闭后整份模型读进内存，启动慢且更占内存，一般不必关（1 开 / 0 关）", desc_en: "Disabling loads the whole model into RAM, slower and heavier (1 on / 0 off).", reload: false },
        ParamDef { key: "numa", zh: "NUMA", en: "NUMA", def: "0", desc_zh: "多路 CPU 的机器才用得上（0 关 / 1 开）", desc_en: "Only useful on multi-socket CPU machines (0 off / 1 on).", reload: false },
    ]
}


fn lock(state: &Arc<Mutex<AppState>>) -> MutexGuard<'_, AppState> {
    match state.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

fn post<F>(ui_weak: slint::Weak<AppWindow>, state: Arc<Mutex<AppState>>, f: F)
where
    F: FnOnce(&AppWindow, &mut AppState, &Arc<Mutex<AppState>>) + Send + 'static,
{
    let state_arc = state.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let mut guard = lock(&state);
            f(&ui, &mut guard, &state_arc);
        }
    });
}

fn set_notice(ui: &AppWindow, en: bool, zh: &str, en_s: &str) {
    ui.set_notice(SharedString::from(l(en, zh, en_s)));
}

/// 端口被占时的提示文案：指出占用进程名与 PID，并引导去设置里换端口。
fn port_in_use_msg(en: bool, port: u16, fallback_zh: &str, fallback_en: &str) -> String {
    match settings::port_owner(port) {
        Some((image, pid)) => {
            if image.eq_ignore_ascii_case("unknown") {
                l(en, &format!("端口 {port} 已被占用（PID {pid}），请在「全局设置」换一个端口"), &format!("Port {port} is in use (PID {pid}); choose another port in Settings")).to_string()
            } else {
                l(en, &format!("端口 {port} 被 {image}（PID {pid}）占用，请在「全局设置」换一个端口"), &format!("Port {port} is in use by {image} (PID {pid}); choose another port in Settings")).to_string()
            }
        }
        None => l(en, fallback_zh, fallback_en).to_string(),
    }
}

fn model_name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c))
}

fn short_until(until: &str, en: bool) -> String {
    if until.trim().is_empty() {
        return String::new();
    }
    if until.len() >= 16 && until.as_bytes().get(10) == Some(&b'T') {
        let hm = &until[11..16];
        return if en { format!("until {hm}") } else { format!("释放 {hm}") };
    }
    until.chars().take(16).collect()
}

fn fmt_short_time(s: &str) -> String {
    if s.len() >= 16 && s.as_bytes().get(10) == Some(&b'T') {
        format!("{} {}", &s[5..10], &s[11..16])
    } else {
        s.chars().take(19).collect()
    }
}

fn parse_show_params(show: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(text) = show.get("parameters").and_then(|x| x.as_str()) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (k, v) = match line.split_once(char::is_whitespace) {
                Some((k, v)) => (k.trim(), v.trim()),
                None => continue,
            };
            let mut val = v.trim().to_string();
            if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
                val = val[1..val.len() - 1].to_string();
            }
            if k == "stop" {
                out.entry("stop".to_string())
                    .and_modify(|e: &mut String| {
                        if !e.is_empty() {
                            e.push('|');
                        }
                        e.push_str(&val);
                    })
                    .or_insert(val);
            } else {
                out.insert(k.to_string(), val);
            }
        }
    }
    out
}

fn context_info(show: Option<&Value>, settings: &settings::Settings) -> ContextInfo {
    let mut native: Option<u64> = None;
    if let Some(v) = show {
        if let Some(obj) = v.get("model_info").and_then(|x| x.as_object()) {
            for (k, val) in obj {
                if k.ends_with(".context_length") || k == "general.context_length" || k == "context_length" {
                    if let Some(n) = val.as_u64() {
                        if n > 0 {
                            native = Some(native.map_or(n, |cur| cur.max(n)));
                        }
                    }
                }
            }
        }
        if native.is_none() {
            if let Some(n) = v.pointer("/details/context_length").and_then(|x| x.as_u64()) {
                if n > 0 {
                    native = Some(n);
                }
            }
        }
    }
    let raw = show.map(parse_show_params).unwrap_or_default();
    let modelfile = raw.get("num_ctx").and_then(|s| s.trim().parse::<u64>().ok()).filter(|n| *n > 0);
    let env = settings
        .env
        .get("OLLAMA_CONTEXT_LENGTH")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|n| *n > 0);
    let mut from_zh: Vec<&str> = Vec::new();
    let mut from_en: Vec<&str> = Vec::new();
    let cap = match (env, native) {
        (Some(e), Some(n)) => {
            from_zh.push("环境变量");
            from_zh.push("模型原生");
            from_en.push("env");
            from_en.push("native");
            e.min(n)
        }
        (Some(e), None) => {
            from_zh.push("环境变量");
            from_en.push("env");
            e
        }
        (None, Some(n)) => {
            from_zh.push("模型原生");
            from_en.push("native");
            n
        }
        (None, None) => {
            if let Some(m) = modelfile {
                from_zh.push("Modelfile");
                from_en.push("Modelfile");
                m
            } else {
                from_zh.push("默认");
                from_en.push("默认");
                8192
            }
        }
    };
    ContextInfo {
        native,
        modelfile,
        env,
        cap: cap.max(1),
        source_zh: from_zh.join(" + "),
        source_en: from_en.join(" + "),
    }
}

fn json_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_i64().filter(|x| *x > 0).map(|x| x as u64))
}

fn model_meta_u64(obj: &serde_json::Map<String, Value>, arch: &str, suffix: &str) -> Option<u64> {
    if !arch.is_empty() {
        if let Some(n) = obj.get(&format!("{arch}.{suffix}")).and_then(json_u64) {
            return Some(n);
        }
    }
    let dot = format!(".{suffix}");
    obj.iter()
        .find(|(k, _)| k.as_str() == suffix || k.ends_with(&dot))
        .and_then(|(_, v)| json_u64(v))
}

#[derive(Clone, Copy, Default)]
struct KvSpec {
    blocks: u64,
    layers: u64,
    heads_kv: u64,
    key_dim: u64,
    value_dim: u64,
    per_token_bytes: f64,
}

fn kv_spec(show: Option<&Value>, kv_prec: &str) -> KvSpec {
    let info = show.and_then(|v| v.get("model_info")).and_then(|x| x.as_object());
    let arch = info
        .and_then(|o| o.get("general.architecture"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let blocks = info.and_then(|o| model_meta_u64(o, arch, "block_count")).unwrap_or(32).max(1);
    let interval = info.and_then(|o| model_meta_u64(o, arch, "full_attention_interval")).unwrap_or(0);
    let layers = if interval > 0 {
        (blocks + interval - 1) / interval
    } else {
        blocks
    };
    let head_count = info.and_then(|o| model_meta_u64(o, arch, "attention.head_count")).unwrap_or(0);
    let heads_kv = info
        .and_then(|o| model_meta_u64(o, arch, "attention.head_count_kv"))
        .filter(|n| *n > 0)
        .or(if head_count > 0 { Some(head_count) } else { None })
        .unwrap_or(8);
    let embedding = info.and_then(|o| model_meta_u64(o, arch, "embedding_length")).unwrap_or(0);
    let derived_dim = if embedding > 0 && head_count > 0 {
        ((embedding as f64 / head_count as f64).ceil() as u64).max(1)
    } else {
        128
    };
    let key_dim = info
        .and_then(|o| model_meta_u64(o, arch, "attention.key_length"))
        .filter(|n| *n > 0)
        .unwrap_or(derived_dim);
    let value_dim = info
        .and_then(|o| model_meta_u64(o, arch, "attention.value_length"))
        .filter(|n| *n > 0)
        .unwrap_or(key_dim);
    let bytes_elem = match kv_prec.trim().to_ascii_lowercase().as_str() {
        "q8_0" => 1.0,
        "q4_0" => 0.5,
        _ => 2.0,
    };
    let per_token_bytes = layers as f64 * heads_kv as f64 * (key_dim + value_dim) as f64 * bytes_elem;
    KvSpec { blocks, layers, heads_kv, key_dim, value_dim, per_token_bytes }
}

struct HwLimit {
    usable_gb: f64,
    ram_avail_gb: f64,
    commit_avail_gb: f64,
    weights_gb: f64,
    per_ctx_gb: f64,
    ctx_max: u64,
    model_fits: bool,
    kv: KvSpec,
}

fn hw_ctx_limit(show: Option<&Value>, model_size_bytes: u64, ci: &ContextInfo, settings: &settings::Settings, stat: &sysinfo::SystemStat) -> HwLimit {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let kv_prec = settings.env.get("OLLAMA_KV_CACHE_TYPE").cloned().unwrap_or_else(|| "f16".to_string());
    let kv = kv_spec(show, &kv_prec);
    let parallel = settings
        .env
        .get("OLLAMA_NUM_PARALLEL")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(1)
        .clamp(1, 64) as f64;
    let ram_avail = (stat.ram_total_gb - stat.ram_used_gb).max(0.0);
    let commit_avail = stat.commit_avail_gb.max(0.0);
    let usable = if commit_avail > 0.0 {
        ram_avail.min((commit_avail - 2.0).max(0.0))
    } else {
        ram_avail
    };
    let weights = model_size_bytes as f64 / GB * 1.08;
    let per_ctx_gb = kv.per_token_bytes * parallel / GB;
    let budget = usable - weights - 0.35;
    let raw_ctx = if per_ctx_gb > 0.0 && budget > 0.0 {
        ((budget / per_ctx_gb) / 1024.0).floor() * 1024.0
    } else {
        0.0
    };
    let ctx_max = ci.cap.min(raw_ctx.max(0.0) as u64);
    let model_fits = usable > 0.0 && weights + 0.35 <= usable;
    HwLimit { usable_gb: usable, ram_avail_gb: ram_avail, commit_avail_gb: commit_avail, weights_gb: weights, per_ctx_gb, ctx_max, model_fits, kv }
}

fn ctx_short(n: u64) -> String {
    if n >= 1024 && n % 1024 == 0 {
        format!("{}K", n / 1024)
    } else {
        n.to_string()
    }
}

fn normalize_param_value(key: &str, raw: &str) -> String {
    let v = raw.trim();
    let b = matches!(key, "low_vram" | "use_mlock" | "use_mmap" | "numa" | "penalize_newline");
    if b {
        match v.to_ascii_lowercase().as_str() {
            "true" | "1" => return "1".to_string(),
            "false" | "0" => return "0".to_string(),
            _ => {}
        }
    }
    v.to_string()
}

fn param_original(def: &ParamDef, raw: &BTreeMap<String, String>, ci: &ContextInfo) -> String {
    if def.key == "num_ctx" {
        let n = raw
            .get("num_ctx")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(8192)
            .min(ci.cap);
        return n.to_string();
    }
    let v = raw.get(def.key).cloned().unwrap_or_else(|| def.def.to_string());
    normalize_param_value(def.key, &v)
}

fn auto_caps(show: Option<&Value>, model: Option<&ollama::ModelInfo>) -> [bool; 3] {
    let mut vision = false;
    let mut tools = false;
    let mut thinking = false;
    let mut reported = false;
    if let Some(v) = show {
        if let Some(arr) = v.get("capabilities").and_then(|x| x.as_array()) {
            reported = true;
            for c in arr {
                let s = c.as_str().unwrap_or("").to_ascii_lowercase();
                match s.as_str() {
                    "vision" => vision = true,
                    "tools" => tools = true,
                    "thinking" => thinking = true,
                    _ => {}
                }
            }
        }
        if !reported {
            let mut fams = String::new();
            if let Some(f) = v.pointer("/details/family").and_then(|x| x.as_str()) {
                fams.push_str(f);
                fams.push(' ');
            }
            if let Some(arr) = v.pointer("/details/families").and_then(|x| x.as_array()) {
                for x in arr {
                    if let Some(s) = x.as_str() {
                        fams.push_str(s);
                        fams.push(' ');
                    }
                }
            }
            fams = fams.to_ascii_lowercase();
            let mf = v.get("modelfile").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
            vision = mf.contains("mmproj")
                || ["llava", "vision", "minicpmv", "mllama", "gemma3", "mistral3"].iter().any(|k| fams.contains(k))
                || fams.ends_with("vl")
                || fams.contains("-vl")
                || v.get("model_info")
                    .and_then(|x| x.as_object())
                    .map(|o| o.keys().any(|k| k.starts_with("vision.") || k.starts_with("clip.")))
                    .unwrap_or(false);
        }
    } else if let Some(m) = model {
        let f = m.family.to_ascii_lowercase();
        vision = ["llava", "vision", "minicpmv", "mllama", "gemma3", "mistral3"].iter().any(|k| f.contains(k))
            || f.ends_with("vl")
            || f.contains("-vl");
    }
    [vision, tools, thinking]
}

/// 能力标记只显示模型本身具备（或用户手动开过）的项；返回值是 [vision, tools, thinking] 的下标。
fn visible_cap_indices(base: [bool; 3], overrides: &BTreeMap<String, bool>) -> Vec<usize> {
    const KEYS: [&str; 3] = ["vision", "tools", "thinking"];
    (0..3)
        .filter(|&i| base[i] || overrides.get(KEYS[i]) == Some(&true))
        .collect()
}

fn model_by_name<'a>(models: &'a [ollama::ModelInfo], name: &str) -> Option<&'a ollama::ModelInfo> {
    models.iter().find(|m| m.name == name)
}

fn is_loaded(running: &[ollama::RunningInfo], name: &str) -> bool {
    running.iter().any(|r| r.name == name)
}

fn selected_raw_params(st: &AppState) -> BTreeMap<String, String> {
    st.show.as_ref().map(parse_show_params).unwrap_or_default()
}

fn render_sidebar(ui: &AppWindow, st: &mut AppState) {
    let en = st.settings.en;
    ui.set_en(en);
    ui.set_dark(st.settings.dark);
    ui.global::<Palette>().set_dark(st.settings.dark);
    ui.set_status_online(st.online);
    let title = if st.online {
        l(en, "Ollama 在线", "Ollama online")
    } else if st.last_error.is_empty() && st.version.is_empty() {
        l(en, "读取中…", "Loading…")
    } else {
        l(en, "Ollama 未连接", "Ollama offline")
    };
    let host = st.settings.effective_host();
    let sub = if st.online {
        format!("v{} · {}", if st.version.is_empty() { "?" } else { &st.version }, host)
    } else {
        host
    };
    ui.set_status_title(title.into());
    ui.set_status_sub(sub.into());

    let stat = sysinfo::system_stat();
    let ram_pct = if stat.ram_total_gb > 0.0 { (stat.ram_used_gb / stat.ram_total_gb) as f32 } else { 0.0 };
    let gpu_pct = if stat.gpu_total_mb > 0 { stat.gpu_used_mb as f32 / stat.gpu_total_mb as f32 } else { 0.0 };
    let ram_norm = ram_pct.clamp(0.0, 1.0);
    let gpu_norm = gpu_pct.clamp(0.0, 1.0);
    if st.last_hist_sample.elapsed() >= std::time::Duration::from_secs(3) {
        st.last_hist_sample = std::time::Instant::now();
        if st.ram_hist.len() >= 30 { st.ram_hist.remove(0); }
        if st.gpu_hist.len() >= 30 { st.gpu_hist.remove(0); }
        st.ram_hist.push(ram_norm);
        st.gpu_hist.push(gpu_norm);
    }
    ui.set_ram_hist(slint::ModelRc::new(slint::VecModel::from(st.ram_hist.clone())));
    ui.set_gpu_hist(slint::ModelRc::new(slint::VecModel::from(st.gpu_hist.clone())));
    ui.set_ram_pct(ram_norm);
    ui.set_ram_text(format!("{:.1}/{:.1} GB", stat.ram_used_gb, stat.ram_total_gb).into());
    ui.set_gpu_pct(gpu_pct.clamp(0.0, 1.0));
    ui.set_gpu_text(
        if stat.gpu_total_mb > 0 {
            format!("{:.1}/{:.1} GB", stat.gpu_used_mb as f64 / 1024.0, stat.gpu_total_mb as f64 / 1024.0)
        } else if !stat.gpu_name.is_empty() {
            stat.gpu_name.chars().take(14).collect::<String>()
        } else {
            "—".to_string()
        }
        .into(),
    );

    let q = ui.get_search_text().to_string().trim().to_ascii_lowercase();
    let list = visible_models(st, &q);
    ui.set_sort_label(
        match st.sort_mode {
            1 => l(en, "名称", "Name"),
            2 => l(en, "大小", "Size"),
            3 => l(en, "自定义", "Custom"),
            _ => l(en, "默认", "Default"),
        }
        .into(),
    );
    ui.set_model_count(format!("{}/{}", list.len(), st.models.len()).into());
    ui.set_batch_mode(st.batch_mode);
    ui.set_checked_count(st.checked.len() as i32);
    ui.set_custom_sort(st.sort_mode == 3);
    st.rows = list.iter().map(|m| m.name.clone()).collect();
    let rows: Vec<ModelRow> = list
        .iter()
        .map(|m| ModelRow {
            name: m.name.clone().into(),
            meta: m.meta_text().into(),
            size_text: m.size_text().into(),
            running: is_loaded(&st.running, &m.name),
            selected: m.name == st.selected,
            checked: st.checked.contains(&m.name),
        })
        .collect();
    ui.set_models(ModelRc::new(VecModel::from(rows)));

    let run_rows: Vec<RunRow> = st
        .running
        .iter()
        .map(|r| {
            let vram = if r.vram > 0 { r.vram } else { r.size };
            let u = short_until(&r.until, en);
            let detail = if u.is_empty() {
                format!("VRAM {}", ollama::fmt_bytes(vram))
            } else {
                format!("VRAM {} · {}", ollama::fmt_bytes(vram), u)
            };
            RunRow { name: r.name.clone().into(), detail: detail.into() }
        })
        .collect();
    ui.set_running(ModelRc::new(VecModel::from(run_rows)));
}

/// 开始下载（拉取）一个模型；结束后若状态里有排队中的名字则自动继续。
fn start_pull(ui: &AppWindow, state: &Arc<Mutex<AppState>>, name: String) {
    let (host, cancel, ui_weak, state_t, en) = {
        let mut st = lock(state);
        st.dialog_busy = true;
        st.dialog_cancel = Arc::new(AtomicBool::new(false));
        (st.settings.effective_host(), st.dialog_cancel.clone(), ui.as_weak(), state.clone(), st.settings.en)
    };
    ui.set_dialog_busy(true);
    ui.set_dialog_progress(0.0);
    ui.set_dialog_status(l(en, "正在连接 Ollama…", "Connecting to Ollama…").into());
    let name_for_thread = name.clone();
    thread::spawn(move || {
        let mut last_emit = Instant::now();
        let mut last_done = 0u64;
        let mut last_tick = Instant::now();
        let mut speed = 0.0f64;
        let mut progress_buf = (0.0f32, String::new());
        let ui_weak2 = ui_weak.clone();
        let res = ollama::pull_model(&host, &name_for_thread, &cancel, |p| {
            if p.completed.saturating_sub(last_done) > 0 && last_tick.elapsed().as_secs_f64() > 0.4 {
                let dt = last_tick.elapsed().as_secs_f64();
                speed = p.completed.saturating_sub(last_done) as f64 / dt;
                last_done = p.completed;
                last_tick = Instant::now();
            }
            let ratio = if p.total > 0 { (p.completed as f32 / p.total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let text = format!(
                "{} {}{} · {}{}",
                p.status,
                p.digest,
                if p.total > 0 { format!(" · {:.1}%", ratio * 100.0) } else { String::new() },
                format!("{}/{}", ollama::fmt_bytes(p.completed), ollama::fmt_bytes(p.total)),
                if speed > 0.0 { format!(" · {}/s", ollama::fmt_bytes(speed as u64)) } else { String::new() }
            );
            progress_buf = (ratio, text);
            if last_emit.elapsed() > Duration::from_millis(180) || p.done {
                last_emit = Instant::now();
                let (r, t) = progress_buf.clone();
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_dialog_progress(r);
                        ui.set_dialog_status(t.into());
                    }
                });
            }
        });
        let settings_clone = lock(&state_t).settings.clone();
        let snap = take_snapshot(&settings_clone);
        post(ui_weak, state_t, move |ui, st, state_arc| {
            st.dialog_busy = false;
            ui.set_dialog_busy(false);
            apply_snapshot(ui, st, snap);
            render_all(ui, st);
            let en = st.settings.en;
            match res {
                Ok(()) => {
                    let next = {
                        let mut s2 = lock(&state_arc);
                        if s2.pull_queue.is_empty() {
                            None
                        } else {
                            Some(s2.pull_queue.remove(0))
                        }
                    };
                    match next {
                        Some(nx) => {
                            ui.set_dialog_status(
                                l(en, &format!("下载完成：{name}；队列继续：{nx}"), &format!("Pulled {name}; next in queue: {nx}")).into(),
                            );
                            start_pull(ui, &state_arc.clone(), nx);
                        }
                        None => {
                            ui.set_dialog_kind(0);
                            ui.set_notice(l(en, &format!("下载完成：{name}"), &format!("Pulled {name}")).into());
                        }
                    }
                }
                Err(e) => {
                    if let Ok(mut s2) = state_arc.try_lock() {
                        s2.pull_queue.clear();
                    }
                    if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                        ui.set_dialog_status(l(en, "已取消", "Cancelled").into());
                    } else {
                        ui.set_dialog_status(format!("{}: {e}", l(en, "下载失败", "Pull failed")).into());
                    }
                }
            }
        });
    });
}
/// 过滤 + 排序后的模型列表（界面行序 = 这个顺序，供渲染与批量勾选/移动共用）。
fn visible_models(st: &AppState, q: &str) -> Vec<ollama::ModelInfo> {
    let mut list: Vec<ollama::ModelInfo> = st
        .models
        .iter()
        .filter(|m| q.is_empty() || m.name.to_ascii_lowercase().contains(q) || m.meta_text().to_ascii_lowercase().contains(q))
        .cloned()
        .collect();
    match st.sort_mode {
        1 => list.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        2 => list.sort_by(|a, b| b.size.cmp(&a.size)),
        3 => list.sort_by(|a, b| {
            let ia = st.settings.model_order.iter().position(|x| x == &a.name).unwrap_or(usize::MAX);
            let ib = st.settings.model_order.iter().position(|x| x == &b.name).unwrap_or(usize::MAX);
            ia.cmp(&ib).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        }),
        _ => {}
    }
    list
}

/// 把当前模型名按“现有自定义顺序 + 缺失的按当前显示顺序补上”整理成完整顺序表。
fn normalized_model_order(st: &AppState) -> Vec<String> {
    let mut order: Vec<String> = st.settings.model_order.iter().filter(|x| st.models.iter().any(|m| &m.name == *x)).cloned().collect();
    let mut rest: Vec<String> = st.rows.iter().filter(|r| !order.contains(r)).cloned().collect();
    rest.sort_by_key(|s| s.to_ascii_lowercase());
    order.append(&mut rest);
    order
}

fn render_selected(ui: &AppWindow, st: &mut AppState) {
    let en = st.settings.en;
    let name = st.selected.clone();
    if name.is_empty() {
        ui.set_selected_name(SharedString::default());
        ui.set_selected_loaded(false);
        ui.set_selected_busy(false);
        ui.set_sel_info(ModelRc::new(VecModel::from(Vec::<InfoRow>::new())));
        ui.set_caps(ModelRc::new(VecModel::from(Vec::<CapRow>::new())));
        ui.set_params(ModelRc::new(VecModel::from(Vec::<ParamRow>::new())));
        ui.set_params_changed(0);
        return;
    }
    ui.set_selected_name(name.clone().into());
    let loaded = is_loaded(&st.running, &name);
    ui.set_selected_loaded(loaded);
    ui.set_selected_busy(st.busy);

    let model = model_by_name(&st.models, &name).cloned();
    let show = st.show.clone();
    let raw = show.as_ref().map(parse_show_params).unwrap_or_default();
    let ci = context_info(show.as_ref(), &st.settings);

    let mut info: Vec<InfoRow> = Vec::new();
    let mut push = |k: String, v: String| {
        info.push(InfoRow { k: k.into(), v: v.into() });
    };
    push(l(en, "名字", "Name"), name.clone());
    if let Some(m) = &model {
        push(l(en, "大小", "Size"), m.size_text());
        if !m.parameter_size.is_empty() {
            push(l(en, "参数规模", "Parameters"), m.parameter_size.clone());
        }
        if !m.quantization.is_empty() {
            push(l(en, "量化", "Quantization"), m.quantization.clone());
        }
        if !m.family.is_empty() {
            push(l(en, "家族", "Family"), m.family.clone());
        }
        if !m.modified_at.is_empty() {
            push(l(en, "修改时间", "Modified"), fmt_short_time(&m.modified_at));
        }
    }
    let state_txt = if !st.online {
        l(en, "未连接 Ollama", "Ollama offline")
    } else if loaded {
        l(en, "已载入显存", "Loaded in VRAM")
    } else {
        l(en, "未载入", "Not loaded")
    };
    push(l(en, "状态", "State"), state_txt);
    if let Some(run) = st.running.iter().find(|r| r.name == name) {
        push(l(en, "占用显存", "VRAM"), ollama::fmt_bytes(if run.vram > 0 { run.vram } else { run.size }));
        let u = short_until(&run.until, en);
        if !u.is_empty() {
            push(l(en, "自动释放", "Expires"), u);
        }
    }
    if let Some(s) = show.as_ref() {
        let ctx_txt = if let Some(v) = raw.get("num_ctx") {
            format!("{v} · Modelfile")
        } else {
            format!("{}{}", ci.cap.min(8192), l(en, " · 默认", " · default"))
        };
        push(l(en, "上下文", "Context"), ctx_txt);
        push(
            l(en, "Ollama 上限", "Ollama cap"),
            format!("{} ({}{})", ci.cap, l(en, "来源：", "from "), if en { &ci.source_en } else { &ci.source_zh }),
        );
        push(
            l(en, "模型原生上下文", "Native context"),
            ci.native.map(|x| x.to_string()).unwrap_or_else(|| l(en, "未提供", "not provided")),
        );
        push(
            l(en, "Modelfile num_ctx", "Modelfile num_ctx"),
            ci.modelfile.map(|x| x.to_string()).unwrap_or_else(|| l(en, "未设置", "unset")),
        );
        push(
            "OLLAMA_CONTEXT_LENGTH".to_string(),
            ci.env.map(|x| x.to_string()).unwrap_or_else(|| l(en, "未设置", "unset")),
        );
    } else {
        let msg = if !st.online {
            l(en, "Ollama 离线，无法读取模型详情", "Ollama offline; model details unavailable")
        } else if !st.show_error.is_empty() {
            format!("{}: {}", l(en, "读取详情失败", "Failed to read details"), st.show_error)
        } else if model.is_none() {
            l(en, "模型不在当前列表中，可能已被删除", "Model is not in the list; it may have been removed")
        } else {
            l(en, "正在读取模型详情…", "Loading model details…")
        };
        push(l(en, "详情", "Details"), msg);
    }
    ui.set_sel_info(ModelRc::new(VecModel::from(info)));

    let base = auto_caps(show.as_ref(), model.as_ref());
    let overrides = st.settings.model_caps.get(&name).cloned().unwrap_or_default();
    let cap_defs = [
        ("vision", l(en, "看图", "Vision")),
        ("tools", l(en, "调工具", "Tools")),
        ("thinking", l(en, "思考", "Thinking")),
    ];
    // 只列出模型本身具备（或用户手动打开过）的能力；没有的能力整块不显示
    let mut caps: Vec<CapRow> = Vec::new();
    for i in visible_cap_indices(base, &overrides) {
        let (k, label) = &cap_defs[i];
        let on = overrides.get(*k).copied().unwrap_or(base[i]);
        caps.push(CapRow { name: label.as_str().into(), on, idx: i as i32 });
    }
    ui.set_caps(ModelRc::new(VecModel::from(caps)));

    // params
    let schema = param_schema();
    let saved = st.settings.model_params.get(&name).cloned().unwrap_or_default();
    let mut rows: Vec<ParamRow> = Vec::new();
    let mut changed_count = 0;
    for def in &schema {
        let orig = param_original(def, &raw, &ci);
        let ov = saved.get(def.key);
        let mut val = ov.cloned().unwrap_or_else(|| orig.clone());
        if def.key == "num_ctx" {
            let n = val.trim().parse::<u64>().unwrap_or(ci.cap).clamp(512, ci.cap.max(512));
            val = n.to_string();
        }
        let changed = ov.is_some() && val != orig;
        if changed {
            changed_count += 1;
        }
        let mut dz = def.desc_zh.to_string();
        let mut de = def.desc_en.to_string();
        if def.key == "num_ctx" {
            dz.push_str(&format!("。当前 Ollama 上限：{}（来源：{}）", ci.cap, ci.source_zh));
            de.push_str(&format!(". Current Ollama cap: {} (from {})", ci.cap, ci.source_en));
        }
        rows.push(ParamRow {
            key: def.key.into(),
            label_zh: def.zh.into(),
            label_en: def.en.into(),
            value: val.into(),
            original: orig.into(),
            desc_zh: dz.into(),
            desc_en: de.into(),
            changed,
            reload: def.reload,
        });
    }
    ui.set_params(ModelRc::new(VecModel::from(rows)));
    ui.set_params_changed(changed_count as i32);
    ui.set_show_param_desc(st.show_param_desc);
}

fn render_chat_models(ui: &AppWindow, st: &mut AppState) {
    let names: Vec<String> = st.models.iter().map(|m| m.name.clone()).collect();
    let want = if !st.settings.chat_model.is_empty() {
        st.settings.chat_model.clone()
    } else if !st.selected.is_empty() {
        st.selected.clone()
    } else {
        String::new()
    };
    let idx = names.iter().position(|n| n == &want).unwrap_or(0);
    st.chat_model_idx = idx;
    if names.is_empty() {
        st.settings.chat_model.clear();
    } else if st.settings.chat_model.is_empty() || !names.iter().any(|n| n == &st.settings.chat_model) {
        st.settings.chat_model = names[idx].clone();
    }
    let sh: Vec<SharedString> = names.into_iter().map(|n| n.into()).collect();
    ui.set_chat_models(ModelRc::new(VecModel::from(sh)));
    ui.set_chat_model_index(idx as i32);
    ui.set_chat_busy(st.chat_busy);
    render_chat(ui, st);
}

fn render_chat(ui: &AppWindow, st: &AppState) {
    let rows: Vec<ChatMsg> = st
        .chat
        .iter()
        .map(|(role, content)| ChatMsg {
            role: role.clone().into(),
            content: content.clone().into(),
            chars: content.chars().count() as i32,
        })
        .collect();
    ui.set_chat_msgs(ModelRc::new(VecModel::from(rows)));
}

fn render_service(ui: &AppWindow, st: &mut AppState) {
    let en = st.settings.en;
    let exe = settings::find_engine_exe(&st.settings)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| l(en, "未找到 ollama.exe", "ollama.exe not found"));
    let running = settings::process_running("ollama.exe") || settings::process_running("ollama app.exe");
    ui.set_svc_version((if st.version.is_empty() { "—".to_string() } else { st.version.clone() }).into());
    ui.set_svc_base(st.settings.host.clone().into());
    ui.set_svc_exe(exe.into());
    ui.set_svc_pid(l(en, if running { "运行中" } else { "未运行" }, if running { "running" } else { "not running" }).into());
    ui.set_svc_task(st.svc_task.clone().into());
    ui.set_svc_busy(st.svc_busy);
    ui.set_autostart(st.settings.autostart);
    ui.set_auto_start_open(st.settings.auto_start_open);
    ui.set_stop_engine_on_close(st.settings.stop_engine_on_close);
    ui.set_start_desktop(st.settings.start_desktop_window);
}

const MANAGED_ENV: [&str; 10] = [
    "OLLAMA_HOST",
    "OLLAMA_ORIGINS",
    "OLLAMA_MODELS",
    "OLLAMA_KV_CACHE_TYPE",
    "OLLAMA_FLASH_ATTENTION",
    "OLLAMA_NUM_PARALLEL",
    "OLLAMA_MAX_LOADED_MODELS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
];

fn env_text_of(st: &AppState) -> String {
    let mut lines: Vec<String> = Vec::new();
    for (k, v) in &st.settings.env {
        if MANAGED_ENV.contains(&k.as_str()) {
            continue;
        }
        lines.push(format!("{k}={v}"));
    }
    lines.join("\n")
}

fn lan_url_of(s: &settings::Settings) -> String {
    if !s.lan {
        return String::new();
    }
    let ip = settings::local_ip();
    let port = s.port();
    format!("http://{ip}:{port}\nOpenAI API: http://{ip}:{port}/v1")
}

const LAN_FIREWALL_RULE: &str = "Ollama LAN Panel";

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn ps_utf16_base64(script: &str) -> String {
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.push((u & 0xFF) as u8);
        bytes.push((u >> 8) as u8);
    }
    base64_encode(&bytes)
}

/// Run a PowerShell script elevated (UAC) and wait for it. The script body is
/// UTF-16/Base64 encoded so no quoting or path-encoding issues can creep in.
fn run_elevated_ps(script: &str) -> Result<(), String> {
    let b64 = ps_utf16_base64(script);
    let outer = format!(
        "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile','-NonInteractive','-WindowStyle','Hidden','-EncodedCommand','{b64}' -Verb RunAs -WindowStyle Hidden -PassThru -Wait; if ($p) {{ exit $p.ExitCode }} else {{ exit 1 }}"
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &outer]);
    cmd.creation_flags(CREATE_NO_WINDOW);
    match cmd.output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { format!("exit code {:?}", out.status.code()) } else { err })
        }
        Err(e) => Err(e.to_string()),
    }
}

fn firewall_apply_lan(port: u16) -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue'\r\nnetsh advfirewall firewall delete rule name=\"{LAN_FIREWALL_RULE}\" | Out-Null\r\nnetsh advfirewall firewall add rule name=\"{LAN_FIREWALL_RULE}\" dir=in action=allow protocol=TCP localport={port} remoteip=localsubnet profile=any enable=yes | Out-Null\r\nexit $LASTEXITCODE"
    );
    run_elevated_ps(&script)
}

fn firewall_remove_lan() -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue'\r\nnetsh advfirewall firewall delete rule name=\"{LAN_FIREWALL_RULE}\" | Out-Null\r\nexit 0"
    );
    run_elevated_ps(&script)
}

fn render_settings(ui: &AppWindow, st: &mut AppState) {
    let s = &st.settings;
    ui.set_set_host(s.host.clone().into());
    ui.set_set_port(s.port().to_string().into());
    let exe = if !s.ollama_exe.trim().is_empty() {
        s.ollama_exe.clone()
    } else {
        settings::find_engine_exe(s).map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
    };
    ui.set_set_exe(exe.into());
    let mdir = s.effective_models_dir();
    ui.set_set_models_dir(mdir.clone().into());
    let info = if st.models_dir_info.is_empty() {
        format!("{}: {}", l(s.en, "当前模型目录", "Current models folder"), mdir)
    } else {
        st.models_dir_info.clone()
    };
    ui.set_set_models_info(info.into());
    ui.set_set_download_dir(s.effective_download_dir().to_string_lossy().to_string().into());
    ui.set_set_lan(s.lan);
    ui.set_lan_url(lan_url_of(&st.settings).into());
    let kv = s.env.get("OLLAMA_KV_CACHE_TYPE").cloned().unwrap_or_else(|| "f16".to_string());
    ui.set_set_kv(if matches!(kv.as_str(), "f16" | "q8_0" | "q4_0") { kv } else { "f16".to_string() }.into());
    let fa = s.env.get("OLLAMA_FLASH_ATTENTION").map(|x| x == "1").unwrap_or(false);
    ui.set_set_fa((if fa { "1" } else { "0" }).into());
    ui.set_set_parallel(s.env.get("OLLAMA_NUM_PARALLEL").cloned().unwrap_or_else(|| "1".to_string()).into());
    ui.set_set_maxloaded(s.env.get("OLLAMA_MAX_LOADED_MODELS").cloned().unwrap_or_else(|| "1".to_string()).into());
    ui.set_set_env_text(env_text_of(st).into());
    ui.set_debug_log(s.debug_log);
    ui.set_tray_on_close(s.tray_on_close);
    ui.set_dark(s.dark);
    ui.set_set_task(st.set_task.clone().into());
    ui.set_set_busy(st.set_busy);
}

fn render_engine(ui: &AppWindow, st: &mut AppState) {
    let en = st.settings.en;
    let exe = settings::find_engine_exe(&st.settings);
    let app_dir = settings::app_dir();
    let bundled = exe
        .as_ref()
        .map(|p| p.starts_with(app_dir.join("engine")) || p.parent() == Some(app_dir.as_path()))
        .unwrap_or(false);
    ui.set_engine_bundled(bundled);
    ui.set_engine_version((if st.version.is_empty() { "—".to_string() } else { st.version.clone() }).into());
    ui.set_engine_exe(
        exe.as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| l(en, "未找到", "not found"))
            .into(),
    );
    ui.set_engine_dir(
        exe.as_ref()
            .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
            .unwrap_or_default()
            .into(),
    );
    ui.set_engine_latest((if st.latest_version.is_empty() { "—".to_string() } else { st.latest_version.clone() }).into());
    ui.set_engine_update_msg(st.engine_msg.clone().into());
    ui.set_engine_progress(st.engine_progress);
    ui.set_engine_busy(st.engine_busy);
    ui.set_engine_checking(st.engine_checking);
    let repo = update::repo_slug();
    ui.set_panel_version(format!("v{}", update::PANEL_VERSION).into());
    ui.set_panel_channel(
        (if repo.is_empty() {
            "—".to_string()
        } else {
            format!("github.com/{repo}")
        })
        .into(),
    );
    ui.set_panel_latest(
        (if st.panel_latest.is_empty() {
            "—".to_string()
        } else {
            st.panel_latest.clone()
        })
        .into(),
    );
    ui.set_panel_msg(st.panel_msg.clone().into());
    ui.set_panel_progress(st.panel_progress);
    ui.set_panel_busy(st.panel_busy);
    ui.set_panel_checking(st.panel_checking);
    ui.set_panel_has_update(st.panel_has_update);
    ui.set_panel_has_asset(st.panel_asset.is_some());
}

fn render_scan(ui: &AppWindow, st: &AppState) {
    let en = st.settings.en;
    let target = PathBuf::from(st.settings.effective_models_dir());
    let target_free = free_space_bytes(&target);
    let hidden_exists = st.scan_items.iter().filter(|e| e.state == "exists").count();
    let rows: Vec<ScanRow> = st
        .scan_items
        .iter()
        .enumerate()
        .filter(|(_, e)| e.state != "exists")
        .map(|(i, e)| {
            let kind = if e.kind == "ollama" {
                l(en, "Ollama 模型", "Ollama model")
            } else {
                l(en, "GGUF 文件", "GGUF file")
            };
            let mut meta = format!("{kind} · {}", ollama::fmt_bytes(e.size));
            if !e.note.is_empty() {
                meta.push_str(" · ");
                meta.push_str(&e.note);
            }
            let need = required_space_bytes(e.size);
            let no_space = target_free.map(|f| need > f).unwrap_or(false);
            if no_space && (e.state == "ready" || e.state == "error") {
                if let Some(f) = target_free {
                    meta.push_str(&format!(
                        " · {} {}，{} {}",
                        l(en, "需释放", "release"),
                        ollama::fmt_bytes(need.saturating_sub(f)),
                        l(en, "可用", "free"),
                        ollama::fmt_bytes(f)
                    ));
                }
            }
            let (mut action, mut can_import, busy, done, failed) = match e.state.as_str() {
                "ready" => (l(en, "导入", "Import"), true, false, false, false),
                "busy" => (l(en, "导入中…", "Importing…"), false, true, false, false),
                "done" => (l(en, "已导入", "Imported"), false, false, true, false),
                "exists" => (l(en, "已在库中", "In library"), false, false, true, false),
                "error" => (l(en, "重试", "Retry"), true, false, false, true),
                _ => (l(en, "导入", "Import"), true, false, false, false),
            };
            if no_space && can_import {
                can_import = false;
                action = l(en, "空间不足", "No space");
            }
            ScanRow {
                idx: i as i32,
                name: e.name.clone().into(),
                meta: meta.into(),
                source: e.source.clone().into(),
                action: action.into(),
                can_import,
                busy,
                done,
                failed,
            }
        })
        .collect();
    ui.set_scan_items(ModelRc::new(VecModel::from(rows)));
    let summary = if st.scan_scanning {
        l(en, "正在扫描磁盘…", "Scanning disks…").to_string()
    } else if st.scan_items.is_empty() {
        l(en, "未找到可导入的模型", "No importable models found").to_string()
    } else {
        let ready = st.scan_items.iter().filter(|e| e.state == "ready" || e.state == "error").count();
        if hidden_exists > 0 && ready == 0 {
            if en {
                format!("All {} found items are already in the library (hidden)", hidden_exists)
            } else {
                format!("找到的 {} 项都已在库中（已隐藏）", hidden_exists)
            }
        } else if en {
            format!("Found {} items · {} not in library ({} already in library, hidden)", ready + hidden_exists, ready, hidden_exists)
        } else {
            format!("找到 {} 项 · 其中 {} 项尚未导入（{} 项已在库中，已隐藏）", ready + hidden_exists, ready, hidden_exists)
        }
    };
    ui.set_scan_summary(summary.into());
    ui.set_scan_scanning(st.scan_scanning);
}

fn render_all(ui: &AppWindow, st: &mut AppState) {
    render_sidebar(ui, st);
    render_selected(ui, st);
    render_chat_models(ui, st);
    render_service(ui, st);
    render_settings(ui, st);
    render_engine(ui, st);
    render_scan(ui, st);
}

fn take_snapshot(s: &settings::Settings) -> Snap {
    let host = s.effective_host();
    match ollama::get_version(&host) {
        Ok(version) => {
            let models = ollama::list_models(&host).unwrap_or_default();
            let running = ollama::list_running(&host).unwrap_or_default();
            let stat = sysinfo::system_stat();
            Snap { online: true, version, error: String::new(), models, running, stat }
        }
        Err(e) => Snap {
            online: false,
            version: String::new(),
            error: e,
            models: Vec::new(),
            running: Vec::new(),
            stat: sysinfo::system_stat(),
        },
    }
}

fn apply_snapshot(_ui: &AppWindow, st: &mut AppState, snap: Snap) {
    st.online = snap.online;
    st.version = snap.version;
    st.last_error = snap.error;
    st.models = snap.models;
    st.running = snap.running;
    if st.online && !st.selected.is_empty() && !st.models.iter().any(|m| m.name == st.selected) {
        st.selected.clear();
        st.show = None;
        st.show_error.clear();
    }
}

fn spawn_show_fetch(ui_weak: slint::Weak<AppWindow>, state: Arc<Mutex<AppState>>, host: String, name: String, req: u64) {
    thread::spawn(move || {
        let res = ollama::show_model(&host, &name);
        post(ui_weak, state, move |ui, st, _| {
            if st.show_req == req {
                match res {
                    Ok(v) => {
                        st.show = Some(v);
                        st.show_error.clear();
                    }
                    Err(e) => {
                        st.show = None;
                        st.show_error = e;
                    }
                }
                render_selected(ui, st);
            }
        });
    });
}

fn select_model(ui: &AppWindow, state: &Arc<Mutex<AppState>>, name: String) {
    let (req, host) = {
        let mut st = lock(state);
        st.selected = name.clone();
        st.show = None;
        st.show_error.clear();
        st.show_req += 1;
        st.settings.last_model = name.clone();
        let _ = settings::save_settings(&st.settings);
        let (req, host) = (st.show_req, st.settings.effective_host());
        render_sidebar(ui, &mut st);
        render_selected(ui, &mut st);
        render_chat_models(ui, &mut st);
        (req, host)
    };
    spawn_show_fetch(ui.as_weak(), state.clone(), host, name, req);
}

fn refresh_async_soon(ui: &AppWindow, state: &Arc<Mutex<AppState>>, full: bool) {
    // Safe to call from inside a `post` callback: the state mutex is still held there,
    // so defer the refresh to the next event-loop turn.
    let weak = ui.as_weak();
    let state_c = state.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            refresh_async(&ui, &state_c, full);
        }
    });
}

fn refresh_async(ui: &AppWindow, state: &Arc<Mutex<AppState>>, full: bool) {
    let (settings_clone, ui_weak) = {
        let mut st = lock(state);
        if st.refreshing {
            return;
        }
        st.refreshing = true;
        (st.settings.clone(), ui.as_weak())
    };
    let state_c = state.clone();
    thread::spawn(move || {
        let snap = take_snapshot(&settings_clone);
        let mdir = settings_clone.effective_models_dir();
        let (bytes, files) = settings::dir_stats(Path::new(&mdir));
        let dir_info = format!(
            "{}: {} · {} {} · {}",
            if settings_clone.en { "Models folder" } else { "模型目录" },
            mdir,
            files,
            if settings_clone.en { "files" } else { "个文件" },
            ollama::fmt_bytes(bytes)
        );
        let logs = if full { Some(sysinfo::read_logs(settings_clone.en, settings_clone.debug_log)) } else { None };
        let ui_weak2 = ui_weak.clone();
        let state_c2 = state_c.clone();
        post(ui_weak, state_c, move |ui, st, state_arc| {
            st.refreshing = false;
            apply_snapshot(ui, st, snap);
            st.models_dir_info = dir_info;
            let mut need_show: Option<(String, u64)> = None;
            if st.selected.is_empty() && !st.models.is_empty() {
                let want = if !st.settings.last_model.is_empty() && st.models.iter().any(|m| m.name == st.settings.last_model) {
                    st.settings.last_model.clone()
                } else {
                    st.models[0].name.clone()
                };
                st.selected = want.clone();
                st.show = None;
                st.show_error.clear();
                st.show_req += 1;
                let _ = settings::save_settings(&st.settings);
                need_show = Some((want, st.show_req));
            } else if !st.selected.is_empty() && st.show.is_none() && st.show_error.is_empty() && st.online {
                st.show_req += 1;
                need_show = Some((st.selected.clone(), st.show_req));
            }
            if full {
                if let Some((meta, text)) = logs {
                    ui.set_log_meta(meta.into());
                    ui.set_log_text(text.into());
                }
                render_all(ui, st);
            } else {
                render_sidebar(ui, st);
                render_selected(ui, st);
                render_chat_models(ui, st);
                render_service(ui, st);
                render_engine(ui, st);
            }
            if let Some((name, req)) = need_show {
                let host = st.settings.effective_host();
                spawn_show_fetch(ui_weak2.clone(), state_arc.clone(), host, name, req);
            }
            let _ = state_c2;
        });
    });
}

fn spawn_dialog_open(ui: &AppWindow, state: &Arc<Mutex<AppState>>, kind: i32, title_zh: &str, title_en: &str, hint_zh: &str, hint_en: &str, input: &str, placeholder_zh: &str, placeholder_en: &str, show_input: bool) {
    let en = {
        let mut st = lock(state);
        st.dialog_cancel.store(false, Ordering::Relaxed);
        st.dialog_busy = false;
        st.settings.en
    };
    ui.set_dialog_kind(kind);
    ui.set_dialog_title(l(en, title_zh, title_en).into());
    ui.set_dialog_hint(l(en, hint_zh, hint_en).into());
    ui.set_dialog_input(input.into());
    ui.set_dialog_placeholder(l(en, placeholder_zh, placeholder_en).into());
    ui.set_dialog_show_input(show_input);
    ui.set_dialog_busy(false);
    ui.set_dialog_progress(0.0);
    ui.set_dialog_status(SharedString::default());
    ui.set_import_path(SharedString::default());
}

fn close_dialog(ui: &AppWindow, state: &Arc<Mutex<AppState>>) {
    let mut st = lock(state);
    st.dialog_busy = false;
    st.dialog_cancel.store(false, Ordering::Relaxed);
    drop(st);
    ui.set_dialog_kind(0);
    ui.set_dialog_busy(false);
    ui.set_dialog_progress(0.0);
    ui.set_dialog_status(SharedString::default());
}


fn refresh_after_dialog(ui_weak: slint::Weak<AppWindow>, state: Arc<Mutex<AppState>>, select_after: Option<String>) {
    let settings_clone = { lock(&state).settings.clone() };
    let state_c = state.clone();
    thread::spawn(move || {
        let snap = take_snapshot(&settings_clone);
        let mdir = settings_clone.effective_models_dir();
        let (bytes, files) = settings::dir_stats(Path::new(&mdir));
        let dir_info = format!(
            "{}: {} · {} {} · {}",
            if settings_clone.en { "Models folder" } else { "模型目录" },
            mdir,
            files,
            if settings_clone.en { "files" } else { "个文件" },
            ollama::fmt_bytes(bytes)
        );
        post(ui_weak, state_c, move |ui, st, state_arc| {
            apply_snapshot(ui, st, snap);
            st.models_dir_info = dir_info;
            let mut need_show: Option<(String, u64)> = None;
            if let Some(name) = select_after {
                if st.models.iter().any(|m| m.name == name) {
                    st.selected = name.clone();
                    st.show = None;
                    st.show_error.clear();
                    st.show_req += 1;
                    st.settings.last_model = name.clone();
                    let _ = settings::save_settings(&st.settings);
                    need_show = Some((name, st.show_req));
                }
            }
            if st.selected.is_empty() && !st.models.is_empty() {
                let want = st.models[0].name.clone();
                st.selected = want.clone();
                st.show = None;
                st.show_error.clear();
                st.show_req += 1;
                need_show = Some((want, st.show_req));
            }
            render_all(ui, st);
            if let Some((name, req)) = need_show {
                let host = st.settings.effective_host();
                spawn_show_fetch(ui.as_weak(), state_arc.clone(), host, name, req);
            }
        });
    });
}

fn compute_recs(st: &mut AppState) {
    let name = st.selected.clone();
    let show = st.show.clone();
    let model = model_by_name(&st.models, &name).cloned();
    let raw = show.as_ref().map(parse_show_params).unwrap_or_default();
    let ci = context_info(show.as_ref(), &st.settings);
    let en = st.settings.en;
    let stat = sysinfo::system_stat();
    let vram_gb = stat.gpu_total_mb as f64 / 1024.0;
    let size_bytes = model.as_ref().map(|m| m.size).unwrap_or(0);
    let size_gb = size_bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    let lim = hw_ctx_limit(show.as_ref(), size_bytes, &ci, &st.settings, &stat);
    let blocks = lim.kv.blocks;
    let est_for = |ctx: u64, gpu_layers: i32| -> (f64, i64) {
        let kv = lim.per_ctx_gb * ctx as f64;
        let weights = lim.weights_gb;
        let total = weights + kv + 0.35;
        let layers = if gpu_layers == -1 {
            ((total / weights.max(0.01)) * blocks as f64).ceil() as i64
        } else if gpu_layers == 0 {
            0
        } else {
            gpu_layers as i64
        };
        (total, layers.min(blocks as i64))
    };
    let pick_layers = |ctx: u64, headroom: f64| -> i32 {
        if vram_gb <= 0.0 || size_gb <= 0.0 {
            return 0;
        }
        let kv = lim.per_ctx_gb * ctx as f64;
        let usable = vram_gb * headroom - kv - 0.35;
        let weights = lim.weights_gb;
        if usable >= weights {
            -1
        } else if usable <= 0.0 {
            0
        } else {
            let frac = usable / weights;
            ((frac * blocks as f64).floor() as i32).clamp(0, blocks as i32)
        }
    };
    let base_save = 4096u64.min(ci.cap);
    let base_bal = 8192u64.min(ci.cap);
    let base_full = 32768u64.min(ci.cap);
    let tier_defs = [
        ("saving", base_save, 128u64, 1024u64, "省显存", "VRAM saver", "少占显存，优先保证能跑起来；适合边干别的边用。", "Lowest memory footprint; best while running other apps."),
        ("balanced", base_bal, 256u64, 2048u64, "均衡 · 推荐", "Balanced · Recommended", "日常对话和写作用的推荐档，显存和上下文折中。", "Recommended for daily chat and writing; balanced VRAM and context."),
        ("full", base_full, 512u64, 4096u64, "满血", "Full", "尽量用满上下文和批大小；显存吃紧时会回退到内存，速度变慢。", "Maximizes context and batch size; may spill to RAM and slow down."),
    ];
    let parallel = st.settings.env.get("OLLAMA_NUM_PARALLEL").cloned().unwrap_or_else(|| "1".to_string());
    let kv_prec = st.settings.env.get("OLLAMA_KV_CACHE_TYPE").cloned().unwrap_or_else(|| "f16".to_string());
    let mut note_zh = String::new();
    let mut note_en = String::new();
    if let Some(m) = ci.modelfile {
        note_zh = format!(" · 模型自带 num_ctx = {m}，将作为默认值生效");
        note_en = format!(" · model default num_ctx = {m} applies as default");
    }
    let banner_zh = format!(
        "当前并发 OLLAMA_NUM_PARALLEL = {}（只读，不改环境变量）· KV 精度 {} · 可用内存 {:.1} GB（空闲物理 {:.1} GB / 提交可用 {:.1} GB）· 显存 {:.1} GB · 模型 {:.2} GB · Ollama 上限 {}（来源：{}）{}",
        parallel, kv_prec, lim.usable_gb, lim.ram_avail_gb, lim.commit_avail_gb, vram_gb, size_gb, ci.cap, ci.source_zh, note_zh
    );
    let banner_en = format!(
        "OLLAMA_NUM_PARALLEL = {} (read-only) · KV precision {} · usable RAM {:.1} GB (free physical {:.1} GB / commit available {:.1} GB) · VRAM {:.1} GB · model {:.2} GB · Ollama cap {} (from {}){}",
        parallel, kv_prec, lim.usable_gb, lim.ram_avail_gb, lim.commit_avail_gb, vram_gb, size_gb, ci.cap, ci.source_en, note_en
    );
    let mut recs = Vec::new();
    for (key, base_ctx, num_batch, base_predict, nz, ne, dz, de) in tier_defs {
        let mut ctx = base_ctx.min(lim.ctx_max.max(512));
        let truncated = base_ctx > lim.ctx_max && lim.ctx_max >= 512;
        let mut blocked = !lim.model_fits || lim.ctx_max < 512;
        if ctx < 512 {
            ctx = 512;
            blocked = true;
        }
        let full_layers = pick_layers(ctx, 0.95);
        let gpu_layers_est = if full_layers == -1 { blocks as i32 } else { full_layers.max(0) };
        let num_gpu = match key {
            "saving" => pick_layers(ctx, 0.75),
            "balanced" => pick_layers(ctx, 0.88),
            _ => full_layers,
        };
        let est = est_for(ctx, num_gpu).0;
        if lim.model_fits && est > lim.usable_gb + 0.05 {
            blocked = true;
        }
        let gpu_txt = if num_gpu == -1 {
            l(en, "全部层放显存 (-1)", "all layers on GPU (-1)")
        } else if num_gpu == 0 {
            l(en, "CPU（0 层）", "CPU (0 layers)")
        } else {
            format!("{} {}/{}", l(en, "GPU", "GPU"), num_gpu, blocks)
        };
        let num_predict = base_predict.min(ctx);
        let mut trunc_zh = String::new();
        let mut trunc_en = String::new();
        if truncated {
            trunc_zh = format!("；受内存限制，{}已降至 {}", nz, ctx_short(ctx));
            trunc_en = format!("; memory-limited: {} reduced to {}", ne, ctx_short(ctx));
        }
        let spill_zh = if vram_gb > 0.0 && est > vram_gb { "；超出显存的部分会回退到内存，速度变慢" } else { "" };
        let spill_en = if vram_gb > 0.0 && est > vram_gb { "; overflow spills to RAM and slows down" } else { "" };
        let mut d_zh = format!(
            "上下文 {} · {} · 批 {} · 输出≤{} · 预计占用 {:.1} GB / 可用 {:.1} GB（显存 {:.1} GB，约 {} 层在显存）{}{}",
            ctx, gpu_txt, num_batch, num_predict, est, lim.usable_gb, vram_gb, gpu_layers_est, trunc_zh, spill_zh
        );
        let mut d_en = format!(
            "Context {} · {} · batch {} · max out ≤{} · estimated {:.1} GB / usable {:.1} GB (VRAM {:.1} GB, ~{} layers on GPU){}{}",
            ctx,
            if num_gpu == -1 { "all layers on GPU (-1)".to_string() } else if num_gpu == 0 { "CPU (0 layers)".to_string() } else { format!("GPU {}/{}", num_gpu, blocks) },
            num_batch, num_predict, est, lim.usable_gb, vram_gb, gpu_layers_est, trunc_en, spill_en
        );
        if blocked {
            d_zh = format!("{}{}", l(en, "不可用：可用内存不足，无法安全保存此档 · ", "Unavailable: not enough usable memory to save this tier · "), d_zh);
            d_en = format!("{}{}", l(en, "不可用：可用内存不足，无法安全保存此档 · ", "Unavailable: not enough usable memory to save this tier · "), d_en);
        }
        recs.push(RecData {
            key: key.to_string(),
            name_zh: nz.to_string(),
            name_en: ne.to_string(),
            detail_zh: d_zh,
            detail_en: d_en,
            values: vec![
                ("num_ctx".to_string(), ctx.to_string()),
                ("num_gpu".to_string(), num_gpu.to_string()),
                ("num_batch".to_string(), num_batch.to_string()),
                ("num_predict".to_string(), num_predict.to_string()),
            ],
            blocked,
        });
    }
    st.recs = recs;
    let _ = &raw;
    st.recs.insert(0, RecData {
        key: "__banner__".to_string(),
        name_zh: banner_zh,
        name_en: banner_en,
        detail_zh: String::new(),
        detail_en: String::new(),
        values: Vec::new(),
        blocked: false,
    });
}


fn render_recs(ui: &AppWindow, st: &AppState) {
    let en = st.settings.en;
    let banner = st
        .recs
        .iter()
        .find(|r| r.key == "__banner__")
        .map(|r| if en { r.name_en.clone() } else { r.name_zh.clone() })
        .unwrap_or_default();
    ui.set_rec_banner(banner.into());
    let rows: Vec<RecTier> = st
        .recs
        .iter()
        .filter(|r| r.key != "__banner__")
        .map(|r| RecTier {
            key: r.key.clone().into(),
            name_zh: r.name_zh.clone().into(),
            name_en: r.name_en.clone().into(),
            detail_zh: r.detail_zh.clone().into(),
            detail_en: r.detail_en.clone().into(),
            blocked: r.blocked,
        })
        .collect();
    ui.set_recs(ModelRc::new(VecModel::from(rows)));
}

fn spawn_chat_options(st: &AppState, model: &str) -> serde_json::Map<String, Value> {
    let ci = context_info(st.show.as_ref(), &st.settings);
    let mut opts = st.settings.model_params.get(model).cloned().unwrap_or_default();
    let size_bytes = model_by_name(&st.models, model).map(|m| m.size).unwrap_or(0);
    let stat = sysinfo::system_stat();
    let lim = hw_ctx_limit(st.show.as_ref(), size_bytes, &ci, &st.settings, &stat);
    let ctx_cap = if lim.model_fits && lim.ctx_max >= 512 { ci.cap.min(lim.ctx_max) } else { ci.cap.max(512).min(512) };
    if let Some(v) = opts.get_mut("num_ctx") {
        if let Ok(n) = v.trim().parse::<u64>() {
            *v = n.clamp(512, ctx_cap.max(512)).to_string();
        }
    }
    let eff_ctx = opts
        .get("num_ctx")
        .and_then(|x| x.parse::<u64>().ok())
        .unwrap_or(ctx_cap.min(8192));
    for (k, v) in opts.iter_mut() {
        if k == "num_predict" {
            if let Ok(n) = v.trim().parse::<u64>() {
                let max_out = 8192u64.min(eff_ctx);
                if n > 0 {
                    *v = n.min(max_out).to_string();
                }
            }
        }
    }
    ollama::param_map_to_json(&opts)
}

fn spawn_settings_task(
    ui_weak: slint::Weak<AppWindow>,
    state: Arc<Mutex<AppState>>,
    new_settings: settings::Settings,
    old_settings: settings::Settings,
    rollback: bool,
    success_zh: String,
    success_en: String,
    task_zh: String,
    task_en: String,
) {
    let en = new_settings.en;
    {
        let mut st = lock(&state);
        st.svc_busy = true;
        st.set_busy = true;
        st.svc_task = l(en, &task_zh, &task_en);
        st.set_task = l(en, &task_zh, &task_en);
    }
    if let Some(ui) = ui_weak.upgrade() {
        ui.set_svc_busy(true);
        ui.set_set_busy(true);
        ui.set_svc_task(l(en, &task_zh, &task_en).into());
        ui.set_set_task(l(en, &task_zh, &task_en).into());
    }
    let state_c = state.clone();
    thread::spawn(move || {
        let mut result = settings::restart_ollama(&new_settings);
        let mut active = new_settings.clone();
        if result.is_err() && rollback {
            let _ = settings::save_settings(&old_settings);
            match settings::restart_ollama(&old_settings) {
                Ok(()) => {
                    result = Err(format!(
                        "{}; {}",
                        result.err().unwrap_or_default(),
                        if en { "rolled back to previous settings" } else { "已自动还原为原设置" }
                    ));
                    active = old_settings.clone();
                }
                Err(e2) => {
                    result = Err(format!(
                        "{}; {}: {}",
                        result.err().unwrap_or_default(),
                        if en { "rollback failed" } else { "还原也失败" },
                        e2
                    ));
                    active = old_settings.clone();
                }
            }
        } else if result.is_ok() {
            let _ = settings::save_settings(&new_settings);
        }
        match &result {
            Ok(()) => logging::info("engine task finished: ok"),
            Err(e) => logging::error(&format!("engine task finished with error: {e}")),
        }
        let snap = take_snapshot(&active);
        let msg = match &result {
            Ok(()) => Ok(if en { success_en.clone() } else { success_zh.clone() }),
            Err(e) => Err(e.clone()),
        };
        post(ui_weak, state_c, move |ui, st, _| {
            st.svc_busy = false;
            st.set_busy = false;
            st.svc_task.clear();
            st.set_task.clear();
            st.settings = active.clone();
            apply_snapshot(ui, st, snap);
            render_all(ui, st);
            let en = st.settings.en;
            match msg {
                Ok(m) => {
                    ui.set_notice(m.into());
                }
                Err(e) => {
                    ui.set_notice(format!("{}: {}", l(en, "操作失败", "Failed"), e).into());
                }
            }
        });
    });
}

fn main() {
    // 单实例：已经有面板在跑，就把那个窗口叫到前台，这一份直接退出
    #[cfg(target_os = "windows")]
    let _instance_guard = match single_instance::acquire() {
        Some(g) => g,
        None => {
            single_instance::focus_existing();
            return;
        }
    };

    // 全局崩溃兜底：任何线程 panic 都先把报告写进 data\logs\crash-*.log，下次启动时提示
    logging::install_panic_hook();
    let unclean = logging::session_was_unclean();
    logging::mark_session_started();
    logging::info(&format!(
        "panel {} starting (pid {}, en={})",
        update::PANEL_VERSION,
        std::process::id(),
        settings::load_settings().en
    ));

    let initial = settings::load_settings();
    let state = Arc::new(Mutex::new(AppState::new(initial)));
    let ui = Rc::new(AppWindow::new().expect("failed to create window"));

    // 关闭面板时是否顺带关掉 Ollama 服务（默认保留服务在后台跑）
    {
        let state_c = state.clone();
        ui.window().on_close_requested(move || {
            let (stop, tray_on) = {
                let st = lock(&state_c);
                (st.settings.stop_engine_on_close, st.settings.tray_on_close)
            };
            if tray_on {
                logging::info("close requested -> hidden to tray");
                return slint::CloseRequestResponse::HideWindow;
            }
            logging::info(&format!("close requested (stop_engine_on_close={stop})"));
            if stop {
                settings::stop_ollama();
            }
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
    }

    {
        let mut st = lock(&state);
        render_all(&ui, &mut st);
    }
    ui.set_notice(SharedString::default());

    // 上次异常退出（崩溃 / 被强杀）时的提示
    {
        let en = lock(&state).settings.en;
        let report = logging::take_crash_report();
        if report.is_some() {
            if let Some((path, text)) = report {
                let first_line = text
                    .lines()
                    .find(|l| l.starts_with("Message:") || l.starts_with("Location:"))
                    .unwrap_or("")
                    .to_string();
                let msg = if en {
                    format!(
                        "The panel crashed last time. Report saved: {}  {}",
                        path.display(),
                        first_line
                    )
                } else {
                    format!(
                        "上次运行异常退出，崩溃报告已保存：{}  {}",
                        path.display(),
                        first_line
                    )
                };
                ui.set_notice(msg.into());
                logging::warn(&format!("previous run crashed, report: {}", path.display()));
            }
        } else if unclean {
            let msg = l(en, "上次运行没有正常退出，可在「日志」页查看记录", "The last run did not exit cleanly; see the Logs page");
            logging::warn("previous run did not exit cleanly (process killed or powered off)");
            ui.set_notice(msg.into());
        }
    }

    // 标题栏 / 任务栏缩略图的图标：用 exe 内嵌的应用图标（不是系统默认窗口图标）
    #[cfg(target_os = "windows")]
    window_icon::schedule(Rc::new(std::cell::Cell::new(0u32)));

    // refresh all
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_refresh_all(move || {
            refresh_async(&ui_c, &state_c, true);
        });
    }

    // language toggle
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_lang_toggle(move || {
            let mut st = lock(&state_c);
            st.settings.en = !st.settings.en;
            let en = st.settings.en;
            let _ = settings::save_settings(&st.settings);
            #[cfg(target_os = "windows")]
            tray::set_lang(en);
            let old_status = ui_c.get_chat_status().to_string();
            render_all(&ui_c, &mut st);
            if ui_c.get_page() == 4 {
                let (meta, text) = sysinfo::read_logs(en, st.settings.debug_log);
                ui_c.set_log_meta(meta.into());
                ui_c.set_log_text(text.into());
            }
            let new_status = chat_status(en, &old_status);

            ui_c.set_chat_status(new_status.into());
            let notice = l(en, "已切换为中文界面", "Switched to English");
            ui_c.set_notice(notice.into());
        });
    }

    // tabs
    {
        let state_c = state.clone();
        let ui_c = ui.clone();
        ui.on_set_tab(move |i| {
            ui_c.set_page(i);
            if i == 4 {
                let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
                let (meta, text) = sysinfo::read_logs(en, verbose);
                ui_c.set_log_meta(meta.into());
                ui_c.set_log_text(text.into());
            } else if i == 3 || i == 5 || i == 2 {
                let mut st = lock(&state_c);
                if i == 3 {
                    render_settings(&ui_c, &mut st);
                } else if i == 5 {
                    render_engine(&ui_c, &mut st);
                } else {
                    render_service(&ui_c, &mut st);
                }
            }
        });
    }

    // search / sort
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_search_edited(move || {
            let mut st = lock(&state_c);
            render_sidebar(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_sort_toggle(move || {
            let mut st = lock(&state_c);
            st.sort_mode = (st.sort_mode + 1) % 4;
            if st.sort_mode == 3 {
                let order = normalized_model_order(&st);
                st.settings.model_order = order;
                let _ = settings::save_settings(&st.settings);
            }
            render_sidebar(&ui_c, &mut st);
        });
    }

    // 批量选择 / 批量操作 / 自定义排序移动
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_batch_toggle(move || {
            let mut st = lock(&state_c);
            st.batch_mode = !st.batch_mode;
            if !st.batch_mode {
                st.checked.clear();
            }
            render_sidebar(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_model_check(move |idx| {
            let mut st = lock(&state_c);
            if let Some(n) = st.rows.get(idx as usize).cloned() {
                if !st.checked.remove(&n) {
                    st.checked.insert(n);
                }
            }
            render_sidebar(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_model_move(move |idx, delta| {
            let mut st = lock(&state_c);
            if let Some(n) = st.rows.get(idx as usize).cloned() {
                let mut order = normalized_model_order(&st);
                if let Some(pos) = order.iter().position(|x| x == &n) {
                    let np = pos as i32 + delta;
                    if np >= 0 && (np as usize) < order.len() {
                        order.swap(pos, np as usize);
                    }
                }
                st.settings.model_order = order;
                let _ = settings::save_settings(&st.settings);
            }
            render_sidebar(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_batch_unload(move || {
            let mut st = lock(&state_c);
            let host = st.settings.effective_host();
            let en = st.settings.en;
            let names: Vec<String> = st.checked.iter().cloned().collect();
            if names.is_empty() {
                return;
            }
            let mut ok = 0usize;
            let mut last_err = String::new();
            for n in &names {
                match ollama::unload_model(&host, n) {
                    Ok(()) => ok += 1,
                    Err(e) => last_err = e,
                }
            }
            st.checked.clear();
            let msg = if last_err.is_empty() {
                l(en, &format!("已卸下 {} 个模型", ok), &format!("Unloaded {} model(s)", ok))
            } else {
                format!("{}: {last_err}", l(en, "批量卸下部分失败", "Batch unload failed"))
            };
            ui_c.set_notice(msg.into());
            drop(st);
            refresh_async_soon(&ui_c, &state_c, false);
            render_sidebar(&ui_c, &mut lock(&state_c));
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_batch_delete(move || {
            let mut st = lock(&state_c);
            let host = st.settings.effective_host();
            let en = st.settings.en;
            let names: Vec<String> = st.checked.iter().cloned().collect();
            if names.is_empty() {
                return;
            }
            let mut ok = 0usize;
            let mut last_err = String::new();
            for n in &names {
                match ollama::delete_model(&host, n) {
                    Ok(()) => {
                        ok += 1;
                        st.settings.model_params.remove(n);
                        st.settings.model_caps.remove(n);
                        st.settings.model_order.retain(|x| x != n);
                        if st.settings.last_model == *n {
                            st.settings.last_model.clear();
                        }
                        if st.settings.chat_model == *n {
                            st.settings.chat_model.clear();
                        }
                        if st.selected == *n {
                            st.selected.clear();
                            st.show = None;
                            st.show_error.clear();
                        }
                    }
                    Err(e) => last_err = e,
                }
            }
            let _ = settings::save_settings(&st.settings);
            st.checked.clear();
            let msg = if last_err.is_empty() {
                l(en, &format!("已删除 {} 个模型", ok), &format!("Deleted {} model(s)", ok))
            } else {
                format!("{}: {last_err}", l(en, "批量删除部分失败", "Batch delete failed"))
            };
            ui_c.set_notice(msg.into());
            drop(st);
            refresh_async_soon(&ui_c, &state_c, false);
            render_all(&ui_c, &mut lock(&state_c));
        });
    }

    // select model
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_select_model(move |idx| {
            let name = {
                let st = lock(&state_c);
                let q = ui_c.get_search_text().to_string().trim().to_ascii_lowercase();
                visible_models(&st, &q).get(idx as usize).map(|m| m.name.clone()).unwrap_or_default()
            };
            if !name.is_empty() {
                select_model(&ui_c, &state_c, name);
            }
        });
    }

    // model actions
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_model_load(move || {
            let (name, host, keep, en) = {
                let mut st = lock(&state_c);
                if st.selected.is_empty() || st.busy {
                    return;
                }
                let name = st.selected.clone();
                let keep = st
                    .settings
                    .model_params
                    .get(&name)
                    .and_then(|m| m.get("keep_alive"))
                    .cloned()
                    .unwrap_or_else(|| "30m".to_string());
                let en = st.settings.en;
                st.busy = true;
                render_selected(&ui_c, &mut st);
                (name, st.settings.effective_host(), keep, en)
            };
            set_notice(&ui_c, en, "正在载入模型…", "Loading model…");
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let res = ollama::load_model(&host, &name, &keep);
                let snap = take_snapshot(&lock(&state_t).settings);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.busy = false;
                    apply_snapshot(ui, st, snap);
                    render_all(ui, st);
                    let en = st.settings.en;
                    match res {
                        Ok(()) => {
                            let m = if en { format!("Loaded {name}") } else { format!("已载入 {name}") };
                            ui.set_notice(m.into());
                        }
                        Err(e) => {
                            let m = format!("{}: {e}", l(en, "载入失败", "Load failed"));
                            ui.set_notice(m.into());
                        }
                    }
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_model_unload(move || {
            let (name, host) = {
                let mut st = lock(&state_c);
                if st.selected.is_empty() || st.busy {
                    return;
                }
                let name = st.selected.clone();
                st.busy = true;
                render_selected(&ui_c, &mut st);
                (name, st.settings.effective_host())
            };
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let res = ollama::unload_model(&host, &name);
                let snap = take_snapshot(&lock(&state_t).settings);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.busy = false;
                    apply_snapshot(ui, st, snap);
                    render_all(ui, st);
                    let en = st.settings.en;
                    match res {
                        Ok(()) => ui.set_notice(l(en, &format!("已卸下 {name}"), &format!("Unloaded {name}")).into()),
                        Err(e) => ui.set_notice(format!("{}: {e}", l(en, "卸下失败", "Unload failed")).into()),
                    }
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_running_unload(move |name_sh| {
            let name = name_sh.to_string();
            let host = lock(&state_c).settings.effective_host();
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let res = ollama::unload_model(&host, &name);
                let snap = take_snapshot(&lock(&state_t).settings);
                post(ui_weak, state_t, move |ui, st, _| {
                    apply_snapshot(ui, st, snap);
                    render_all(ui, st);
                    let en = st.settings.en;
                    match res {
                        Ok(()) => ui.set_notice(l(en, &format!("已卸下 {name}"), &format!("Unloaded {name}")).into()),
                        Err(e) => ui.set_notice(format!("{}: {e}", l(en, "卸下失败", "Unload failed")).into()),
                    }
                });
            });
        });
    }

    // dialogs open
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_pull(move || {
            spawn_dialog_open(&ui_c, &state_c, 1, "下载模型", "Pull model", "输入 Ollama 库里的模型名，例如 qwen3:8b、llama3.2:3b。可以用逗号、分号、空格或换行一次填多个名字排成下载队列，下完一个自动开始下一个。", "Enter one or more model names from the Ollama library, e.g. qwen3:8b, llama3.2:3b — separate with commas, semicolons, spaces or newlines to queue them; the next starts automatically.", "", "例如 qwen3:8b", "e.g. qwen3:8b", true);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_copy(move || {
            let name = lock(&state_c).selected.clone();
            let def = if name.is_empty() { String::new() } else { format!("{name}-copy") };
            spawn_dialog_open(&ui_c, &state_c, 2, "复制模型", "Copy model", "会复制当前模型的文件与参数到新名称，不重新下载；仅允许字母、数字与 . _ - / :。", "Copies the model's files and parameters to a new name without re-downloading. Allowed: letters, digits and . _ - / :", &def, "新模型名", "New model name", true);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_rename(move || {
            let name = lock(&state_c).selected.clone();
            spawn_dialog_open(&ui_c, &state_c, 3, "改名模型", "Rename model", "先复制到新名称，验证后再删除旧名称；正在使用的模型请先卸下；仅允许字母、数字与 . _ - / :。", "Copies to the new name, verifies, then removes the old one. Unload a running model first. Allowed: letters, digits and . _ - / :", &name, "新名称", "New name", true);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_delete(move || {
            let name = lock(&state_c).selected.clone();
            if name.is_empty() {
                return;
            }
            let hint = format!(
                "{}{}",
                if lock(&state_c).settings.en { "Delete model permanently? Disk files will be removed; cannot undo:\n" } else { "确定永久删除这个模型？磁盘文件会被删掉，无法恢复：\n" },
                name
            );
            // dialog hint uses bilingual fields; encode both with newline inside helper strings
            let en = lock(&state_c).settings.en;
            if en {
                spawn_dialog_open(&ui_c, &state_c, 4, "删除模型", "Delete model", "", &format!("Delete model permanently? Disk files will be removed; cannot undo:\n{name}"), "", "", "", false);
            } else {
                spawn_dialog_open(&ui_c, &state_c, 4, "删除模型", "Delete model", &format!("确定永久删除这个模型？磁盘文件会被删掉，无法恢复：\n{name}"), "", "", "", "", false);
            }
            let _ = hint;
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_import(move || {
            spawn_dialog_open(&ui_c, &state_c, 5, "导入 GGUF", "Import GGUF", "把本地 .gguf 文件注册成 Ollama 模型：先选文件，再填新模型名（留空则按文件名）。文件不复制，仍留在原位置。", "Register a local .gguf file as an Ollama model: choose the file and enter a new model name (blank = file name). The file stays where it is.", "", "例如 my-model:q4", "e.g. my-model:q4", true);
        });
    }

    // scan disk import
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_scan_import(move || {
            spawn_dialog_open(
                &ui_c,
                &state_c,
                6,
                "扫描磁盘导入",
                "Scan disk to import",
                "扫描本机磁盘里已有的 Ollama 模型和 GGUF 文件；导入只会复制到本程序的 models 文件夹，源文件夹和原文件不会改动。",
                "Scan local disks for existing Ollama models and GGUF files. Importing copies them into this program's models folder; the source folders and files stay untouched.",
                "",
                "",
                "",
                false,
            );
            start_scan_disk(&ui_c, &state_c);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_scan_rescan(move || {
            let ok = {
                let st = lock(&state_c);
                ui_c.get_dialog_kind() == 6 && !st.dialog_busy && !st.scan_scanning
            };
            if ok {
                start_scan_disk(&ui_c, &state_c);
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_scan_import_item(move |idx| {
            start_scan_import(&ui_c, &state_c, idx.max(0) as usize);
        });
    }

    // dialog browse
    {
        let ui_c = ui.clone();
        ui.on_dialog_browse(move || {
            if let Some(p) = rfd::FileDialog::new().add_filter("GGUF", &["gguf"]).pick_file() {
                ui_c.set_import_path(p.to_string_lossy().to_string().into());
            }
        });
    }

    // dialog cancel / confirm
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_dialog_cancel(move || {
            let kind = ui_c.get_dialog_kind();
            let busy = {
                let st = lock(&state_c);
                st.dialog_busy
            };
            if busy {
                lock(&state_c).dialog_cancel.store(true, Ordering::Relaxed);
                ui_c.set_dialog_status(l(lock(&state_c).settings.en, "正在取消…", "Cancelling…").into());
            } else {
                if kind == 7 {
                    ui_c.set_set_lan(false);
                }
                close_dialog(&ui_c, &state_c);
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_dialog_confirm(move || {
            let (kind, selected, en) = {
                let st = lock(&state_c);
                if st.dialog_busy {
                    return;
                }
                (ui_c.get_dialog_kind(), st.selected.clone(), st.settings.en)
            };
            let set_status = |msg: String| {
                ui_c.set_dialog_status(msg.into());
            };
            match kind {
                1 => {
                    let raw = ui_c.get_dialog_input().trim().to_string();
                    let names: Vec<String> = raw
                        .split(|c: char| c == ',' || c == '，' || c == '\n' || c == '\r' || c == ' ' || c == ';' || c == '；')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if names.is_empty() {
                        set_status(l(en, "请填写模型名称", "Please enter a model name"));
                        return;
                    }
                    let mut it = names.into_iter();
                    let first = it.next().unwrap();
                    lock(&state_c).pull_queue = it.collect();
                    start_pull(&ui_c, &state_c, first);
                }
                2 | 3 => {
                    let name = ui_c.get_dialog_input().trim().to_string();
                    if !model_name_ok(&name) || (kind == 3 && name == selected) {
                        set_status(l(en, "名称不合法或与原名相同（仅允许字母、数字与 . _ - / :）", "Invalid or unchanged name (letters, digits and . _ - / : only)"));
                        return;
                    }
                    if kind == 2 && name == selected {
                        set_status(l(en, "新名称不能与原名称相同", "New name must differ from the source"));
                        return;
                    }
                    if kind == 3 && lock(&state_c).running.iter().any(|r| r.name == selected) {
                        set_status(l(en, "模型正在运行，请先卸下再改名", "Model is running; unload it before renaming"));
                        return;
                    }
                    let (host, ui_weak, state_t) = {
                        let mut st = lock(&state_c);
                        st.dialog_busy = true;
                        (st.settings.effective_host(), ui_c.as_weak(), state_c.clone())
                    };
                    ui_c.set_dialog_busy(true);
                    set_status(l(en, if kind == 2 { "正在复制…" } else { "正在改名…" }, if kind == 2 { "Copying…" } else { "Renaming…" }));
                    let from = selected.clone();
                    thread::spawn(move || {
                        let res = if kind == 2 {
                            ollama::copy_model(&host, &from, &name)
                        } else {
                            ollama::rename_model(&host, &from, &name, en)
                        };
                        let snap = take_snapshot(&lock(&state_t).settings);
                        let mut settings_updated = false;
                        if res.is_ok() && kind == 3 {
                            let mut st = lock(&state_t);
                            if let Some(v) = st.settings.model_params.remove(&from) {
                                st.settings.model_params.insert(name.clone(), v);
                                settings_updated = true;
                            }
                            if let Some(v) = st.settings.model_caps.remove(&from) {
                                st.settings.model_caps.insert(name.clone(), v);
                                settings_updated = true;
                            }
                            if st.settings.last_model == from {
                                st.settings.last_model = name.clone();
                                settings_updated = true;
                            }
                            if st.settings.chat_model == from {
                                st.settings.chat_model = name.clone();
                                settings_updated = true;
                            }
                            if settings_updated {
                                let _ = settings::save_settings(&st.settings);
                            }
                        }
                        let want = if res.is_ok() { Some(name.clone()) } else { None };
                        post(ui_weak, state_t, move |ui, st, state_arc| {
                            st.dialog_busy = false;
                            ui.set_dialog_busy(false);
                            apply_snapshot(ui, st, snap);
                            ui.set_dialog_kind(0);
                            let en = st.settings.en;
                            match res {
                                Ok(()) => {
                                    if kind == 2 {
                                        ui.set_notice(l(en, &format!("已复制为 {name}"), &format!("Copied to {name}")).into());
                                    } else {
                                        ui.set_notice(l(en, &format!("已改名为 {name}"), &format!("Renamed to {name}")).into());
                                    }
                                    if let Some(w) = want {
                                        if st.models.iter().any(|m| m.name == w) {
                                            st.selected = w.clone();
                                            st.show = None;
                                            st.show_error.clear();
                                            st.show_req += 1;
                                            st.settings.last_model = w.clone();
                                            let _ = settings::save_settings(&st.settings);
                                            let req = st.show_req;
                                            let host = st.settings.effective_host();
                                            render_all(ui, st);
                                            spawn_show_fetch(ui.as_weak(), state_arc.clone(), host, w, req);
                                            return;
                                        }
                                    }
                                    render_all(ui, st);
                                }
                                Err(e) => {
                                    ui.set_notice(format!("{}: {e}", l(en, "操作失败", "Failed")).into());
                                    render_all(ui, st);
                                }
                            }
                        });
                    });
                }
                4 => {
                    let name = selected.clone();
                    if name.is_empty() {
                        close_dialog(&ui_c, &state_c);
                        return;
                    }
                    let (host, ui_weak, state_t) = {
                        let mut st = lock(&state_c);
                        st.dialog_busy = true;
                        (st.settings.effective_host(), ui_c.as_weak(), state_c.clone())
                    };
                    ui_c.set_dialog_busy(true);
                    set_status(l(en, "正在删除…", "Deleting…"));
                    thread::spawn(move || {
                        let res = ollama::delete_model(&host, &name);
                        if res.is_ok() {
                            let mut st = lock(&state_t);
                            st.settings.model_params.remove(&name);
                            st.settings.model_caps.remove(&name);
                            if st.settings.last_model == name {
                                st.settings.last_model.clear();
                            }
                            if st.settings.chat_model == name {
                                st.settings.chat_model.clear();
                            }
                            let _ = settings::save_settings(&st.settings);
                        }
                        let snap = take_snapshot(&lock(&state_t).settings);
                        post(ui_weak, state_t, move |ui, st, state_arc| {
                            st.dialog_busy = false;
                            ui.set_dialog_busy(false);
                            apply_snapshot(ui, st, snap);
                            if res.is_ok() {
                                if st.selected == name {
                                    st.selected.clear();
                                    st.show = None;
                                    st.show_error.clear();
                                }
                            }
                            ui.set_dialog_kind(0);
                            let en = st.settings.en;
                            let ok = res.is_ok();
                            match res {
                                Ok(()) => ui.set_notice(l(en, &format!("已删除 {name}"), &format!("Deleted {name}")).into()),
                                Err(e) => ui.set_notice(format!("{}: {e}", l(en, "删除失败", "Delete failed")).into()),
                            }
                            render_all(ui, st);
                            if ok {
                                refresh_async_soon(ui, &state_arc, false);
                            }
                        });
                    });
                }
                5 => {
                    let path = ui_c.get_import_path().trim().to_string();
                    let mut name = ui_c.get_dialog_input().trim().to_string();
                    if path.is_empty() {
                        set_status(l(en, "先选择 .gguf 文件", "Choose a .gguf file first"));
                        return;
                    }
                    if !Path::new(&path).is_file() {
                        set_status(l(en, "文件不存在", "File does not exist"));
                        return;
                    }
                    if name.is_empty() {
                        name = Path::new(&path)
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_else(|| "imported".to_string());
                        name = name
                            .chars()
                            .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' })
                            .collect();
                    }
                    if !model_name_ok(&name) {
                        set_status(l(en, "模型名不合法（仅允许字母、数字与 . _ - / :）", "Invalid model name (letters, digits and . _ - / : only)"));
                        return;
                    }
                    let (settings_clone, ui_weak, state_t) = {
                        let mut st = lock(&state_c);
                        st.dialog_busy = true;
                        (st.settings.clone(), ui_c.as_weak(), state_c.clone())
                    };
                    ui_c.set_dialog_busy(true);
                    set_status(l(en, "正在导入…", "Importing…"));
                    thread::spawn(move || {
                        let res = import_gguf(&settings_clone, &name, &path);
                        let snap = take_snapshot(&lock(&state_t).settings);
                        post(ui_weak, state_t, move |ui, st, state_arc| {
                            st.dialog_busy = false;
                            ui.set_dialog_busy(false);
                            apply_snapshot(ui, st, snap);
                            let en = st.settings.en;
                            match res {
                                Ok(()) => {
                                    ui.set_dialog_kind(0);
                                    ui.set_notice(l(en, &format!("导入完成：{name}"), &format!("Imported {name}")).into());
                                    st.selected = name.clone();
                                    st.show = None;
                                    st.show_error.clear();
                                    st.show_req += 1;
                                    st.settings.last_model = name.clone();
                                    let _ = settings::save_settings(&st.settings);
                                    render_all(ui, st);
                                    refresh_async_soon(ui, &state_arc, false);
                                    return;
                                }
                                Err(e) => {
                                    ui.set_dialog_status(format!("{}: {e}", l(en, "导入失败", "Import failed")).into());
                                    render_all(ui, st);
                                }
                            }
                        });
                    });
                }
                7 => {
                    let (old, port, ui_weak, state_t) = {
                        let mut st = lock(&state_c);
                        st.dialog_busy = true;
                        (st.settings.clone(), st.settings.port(), ui_c.as_weak(), state_c.clone())
                    };
                    ui_c.set_dialog_busy(true);
                    set_status(l(en, "正在请求管理员权限并设置防火墙规则…", "Requesting administrator approval and configuring the firewall rule…"));
                    thread::spawn(move || {
                        let res = firewall_apply_lan(port);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_weak.upgrade() {
                                ui.set_dialog_busy(false);
                                let en = lock(&state_t).settings.en;
                                match res {
                                    Ok(()) => {
                                        {
                                            let mut st = lock(&state_t);
                                            st.dialog_busy = false;
                                        }
                                        ui.set_dialog_kind(0);
                                        let mut new_s = old.clone();
                                        new_s.lan = true;
                                        new_s.env.remove("OLLAMA_HOST");
                                        new_s.env.remove("OLLAMA_ORIGINS");
                                        let port = new_s.port();
                                        let task_zh = format!("正在开启局域网访问（仅限本机网段，端口 {port}）…");
                                        let task_en = format!("Enabling LAN access (local subnet only, port {port})…");
                                        let success_zh = format!("局域网访问已开启：{}（仅限本机网段；无密码，用完请关闭）", lan_url_of(&new_s).replace('\n', " · "));
                                        let success_en = format!("LAN access enabled: {} (local subnet only; no password; turn it off after use)", lan_url_of(&new_s).replace('\n', " · "));
                                        spawn_settings_task(ui.as_weak(), state_t.clone(), new_s, old, true, success_zh, success_en, task_zh, task_en);
                                    }
                                    Err(e) => {
                                        {
                                            let mut st = lock(&state_t);
                                            st.dialog_busy = false;
                                        }
                                        ui.set_set_lan(false);
                                        let msg = l(
                                            en,
                                            &format!("未能开启：没有拿到管理员权限，或防火墙规则创建失败（{e}）。局域网仍保持关闭。"),
                                            &format!("Could not enable LAN access: administrator approval was denied or firewall rule creation failed ({e}). LAN access remains off."),
                                        );
                                        ui.set_dialog_status(msg.into());
                                    }
                                }
                            }
                        });
                    });
                }
                _ => {}
            }
        });
    }

    // caps and params
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_cap_toggle(move |idx| {
            let mut st = lock(&state_c);
            if st.selected.is_empty() {
                return;
            }
            let name = st.selected.clone();
            let base = auto_caps(st.show.as_ref(), model_by_name(&st.models, &name));
            let keys = ["vision", "tools", "thinking"];
            let i = idx as usize;
            if i >= keys.len() {
                return;
            }
            let key = keys[i];
            let ov_map = st.settings.model_caps.entry(name.clone()).or_default();
            let cur = ov_map.get(key).copied().unwrap_or(base[i]);
            let next = !cur;
            if next == base[i] {
                ov_map.remove(key);
            } else {
                ov_map.insert(key.to_string(), next);
            }
            if ov_map.is_empty() {
                st.settings.model_caps.remove(&name);
            }
            let _ = settings::save_settings(&st.settings);
            render_selected(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_param_edit(move |key_sh, val_sh| {
            let key = key_sh.to_string();
            let val = val_sh.to_string();
            let mut st = lock(&state_c);
            if st.selected.is_empty() {
                return;
            }
            let name = st.selected.clone();
            let schema = param_schema();
            let Some(def) = schema.iter().find(|d| d.key == key) else { return; };
            let raw = selected_raw_params(&st);
            let ci = context_info(st.show.as_ref(), &st.settings);
            let orig = param_original(def, &raw, &ci);
            let v = val.trim().to_string();
            if key == "num_ctx" {
                if let Ok(n) = v.parse::<u64>() {
                    let stat = sysinfo::system_stat();
                    let size_bytes = model_by_name(&st.models, &name).map(|m| m.size).unwrap_or(0);
                    let lim = hw_ctx_limit(st.show.as_ref(), size_bytes, &ci, &st.settings, &stat);
                    let cap = if lim.model_fits && lim.ctx_max >= 512 { lim.ctx_max } else { 0 };
                    if n < 512 || n > cap {
                        let en = st.settings.en;
                        let msg = if cap == 0 {
                            l(en, "可用内存不足，无法保存这个上下文设置", "Not enough usable memory; this context value was not saved")
                        } else {
                            l(
                                en,
                                &format!("上下文 {} 超过当前硬件允许的上限 {}（可用 {:.1} GB），未保存", n, cap, lim.usable_gb),
                                &format!("Context {} exceeds the hardware limit {} (usable {:.1} GB); not saved", n, cap, lim.usable_gb),
                            )
                        };
                        drop(st);
                        ui_c.set_notice(msg.into());
                        return;
                    }
                }
            }
            let v_ui = val.clone();
            let overlaps = {
                let m = st.settings.model_params.entry(name.clone()).or_default();
                if v == orig {
                    m.remove(&key);
                } else {
                    m.insert(key.clone(), v.clone());
                }
                m.is_empty()
            };
            if overlaps {
                st.settings.model_params.remove(&name);
            }
            let _ = settings::save_settings(&st.settings);
            let changed = st
                .settings
                .model_params
                .get(&name)
                .and_then(|m| m.get(&key))
                .map(|cur| cur != &orig)
                .unwrap_or(false);
            drop(st);
            // Update only the edited row in place so the TextInput keeps focus and caret.
            let params = ui_c.get_params();
            let count = params.row_count();
            let mut target: Option<(usize, ParamRow)> = None;
            let mut changed_count = 0i32;
            for i in 0..count {
                if let Some(mut row) = params.row_data(i) {
                    if row.key == key {
                        row.value = v_ui.clone().into();
                        row.changed = changed;
                        row.original = orig.clone().into();
                        target = Some((i, row));
                    } else if row.changed {
                        changed_count += 1;
                    }
                }
            }
            if let Some((i, row)) = target {
                if row.changed {
                    changed_count += 1;
                }
                if let Some(vm) = params.as_any().downcast_ref::<VecModel<ParamRow>>() {
                    vm.set_row_data(i, row);
                } else {
                    let mut st = lock(&state_c);
                    render_selected(&ui_c, &mut st);
                    return;
                }
            }
            ui_c.set_params_changed(changed_count);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_param_revert(move |key_sh| {
            let key = key_sh.to_string();
            let mut st = lock(&state_c);
            if st.selected.is_empty() {
                return;
            }
            let name = st.selected.clone();
            if let Some(m) = st.settings.model_params.get_mut(&name) {
                m.remove(&key);
                if m.is_empty() {
                    st.settings.model_params.remove(&name);
                }
            }
            let _ = settings::save_settings(&st.settings);
            render_selected(&ui_c, &mut st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_params_revert_all(move || {
            let mut st = lock(&state_c);
            let selected = st.selected.clone();
            if !selected.is_empty() {
                st.settings.model_params.remove(&selected);
                let _ = settings::save_settings(&st.settings);
                render_selected(&ui_c, &mut st);
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_param_desc_toggle(move |v| {
            let mut st = lock(&state_c);
            st.show_param_desc = v;
            ui_c.set_show_param_desc(v);
            render_selected(&ui_c, &mut st);
        });
    }

    // recommendation
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_open_recommend(move || {
            let mut st = lock(&state_c);
            if st.selected.is_empty() {
                let en = st.settings.en;
                ui_c.set_notice(l(en, "先选择一个本地模型", "Select a local model first").into());
                return;
            }
            compute_recs(&mut st);
            ui_c.set_show_recommend(true);
            render_recs(&ui_c, &st);
        });
    }
    {
        let ui_c = ui.clone();
        ui.on_close_recommend(move || {
            ui_c.set_show_recommend(false);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_recalc_recommend(move || {
            let mut st = lock(&state_c);
            compute_recs(&mut st);
            render_recs(&ui_c, &st);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_apply_rec(move |key_sh| {
            let key = key_sh.to_string();
            let mut st = lock(&state_c);
            if st.selected.is_empty() {
                return;
            }
            let name = st.selected.clone();
            let Some(rec) = st.recs.iter().find(|r| r.key == key).cloned() else { return; };
            if rec.blocked {
                let en = st.settings.en;
                ui_c.set_notice(l(en, "该档位超出当前可用内存，无法应用", "This tier exceeds usable memory and cannot be applied").into());
                return;
            }
            {
                let m = st.settings.model_params.entry(name.clone()).or_default();
                for (k, v) in &rec.values {
                    m.insert(k.clone(), v.clone());
                }
            }
            let _ = settings::save_settings(&st.settings);
            render_selected(&ui_c, &mut st);
            let en = st.settings.en;
            let tier_name = if en { rec.name_en.clone() } else { rec.name_zh.clone() };
            ui_c.set_notice(
                l(
                    en,
                    &format!("已应用「{}」到 {}，下次发送会自动重载模型（约十几秒）", tier_name, name),
                    &format!("Applied \"{}\" to {}. Next request reloads the model (~10s).", tier_name, name),
                )
                .into(),
            );
        });
    }

    // chat
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_chat_model_select(move |val| {
            let mut st = lock(&state_c);
            let names: Vec<String> = st.models.iter().map(|m| m.name.clone()).collect();
            let val_s = val.as_str();
            if let Some(i) = names.iter().position(|n| n == val_s) {
                st.chat_model_idx = i;
                st.settings.chat_model = names[i].clone();
                let _ = settings::save_settings(&st.settings);
                ui_c.set_chat_model_index(i as i32);
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_chat_clear(move || {
            let mut st = lock(&state_c);
            if st.chat_busy {
                return;
            }
            st.chat.clear();
            render_chat(&ui_c, &st);
            ui_c.set_chat_status(SharedString::default());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_chat_stop(move || {
            let st = lock(&state_c);
            if st.chat_busy {
                st.chat_cancel.store(true, Ordering::Relaxed);
                let en = st.settings.en;
                drop(st);
                ui_c.set_chat_status(l(en, "正在停止…", "Stopping…").into());
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_chat_send(move || {
            let input = ui_c.get_chat_input().trim().to_string();
            if input.is_empty() {
                return;
            }
            let (model, host, messages, options, cancel, buf, en) = {
                let mut st = lock(&state_c);
                if st.chat_busy {
                    return;
                }
                let names: Vec<String> = st.models.iter().map(|m| m.name.clone()).collect();
                if names.is_empty() {
                    let en = st.settings.en;
                    drop(st);
                    ui_c.set_chat_status(l(en, "没有可用模型，先下载一个本地模型", "No model available; pull a local model first").into());
                    return;
                }
                let idx = (ui_c.get_chat_model_index().max(0) as usize).min(names.len() - 1);
                let model = names[idx].clone();
                st.chat_model_idx = idx;
                st.settings.chat_model = model.clone();
                let _ = settings::save_settings(&st.settings);
                st.chat.push(("user".to_string(), input.clone()));
                st.chat.push(("assistant".to_string(), String::new()));
                let messages: Vec<Value> = st.chat[..st.chat.len() - 1]
                    .iter()
                    .filter(|(_, c)| !c.is_empty())
                    .map(|(role, content)| json!({"role": role, "content": content}))
                    .collect();
                let options = spawn_chat_options(&st, &model);
                let cancel = Arc::new(AtomicBool::new(false));
                let buf = Arc::new(Mutex::new(String::new()));
                st.chat_cancel = cancel.clone();
                st.chat_buf = buf.clone();
                st.chat_busy = true;
                let en = st.settings.en;
                ui_c.set_chat_input(SharedString::default());
                ui_c.set_chat_busy(true);
                ui_c.set_chat_status(l(en, "请求中…", "Requesting…").into());
                render_chat(&ui_c, &st);
                (model, st.settings.effective_host(), messages, options, cancel, buf, en)
            };
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let buf_cb = buf.clone();
                let res = ollama::chat_stream(&host, &model, &messages, &options, &cancel, |delta| {
                    if let Ok(mut b) = buf_cb.lock() {
                        b.push_str(delta);
                    }
                });
                post(ui_weak, state_t, move |ui, st, _| {
                    if let Ok(mut b) = st.chat_buf.lock() {
                        let rest = std::mem::take(&mut *b);
                        if !rest.is_empty() {
                            if let Some(last) = st.chat.last_mut() {
                                last.1.push_str(&rest);
                            }
                        }
                    }
                    st.chat_busy = false;
                    ui.set_chat_busy(false);
                    let en = st.settings.en;
                    let stopped = st.chat_cancel.load(Ordering::Relaxed);
                    if stopped {
                        ui.set_chat_status(l(en, "已停止", "Stopped").into());
                    } else {
                        match res {
                            Ok(_) => {
                                ui.set_chat_status(l(en, "完成", "Done").into());
                                if let Some(last) = st.chat.last() {
                                    if last.1.trim().is_empty() {
                                        ui.set_chat_status(l(en, "模型没有返回内容", "Model returned no content").into());
                                    }
                                }
                            }
                            Err(e) => {
                                ui.set_chat_status(format!("{}: {e}", l(en, "出错", "Error")).into());
                                if let Some(last) = st.chat.last_mut() {
                                    if last.1.trim().is_empty() {
                                        last.1 = format!("{}: {e}", l(en, "请求失败", "Request failed"));
                                    }
                                }
                            }
                        }
                    }
                    render_chat(ui, st);
                    let _ = en;
                });
            });
        });
    }

    // service
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_svc_start(move || {
            let (settings_clone, en) = {
                let st = lock(&state_c);
                (st.settings.clone(), st.settings.en)
            };
            // 服务还不在线、端口又被别的程序占着：直接说清楚是谁占的，不白白等 45 秒超时
            let host = settings_clone.effective_host();
            let port = settings_clone.port();
            if ollama::http_json(&host, "GET", "/api/version", None).is_err() && !settings::port_free(port) {
                if let Some((image, pid)) = settings::port_owner(port) {
                    let is_ollama = image.eq_ignore_ascii_case("ollama.exe") || image.eq_ignore_ascii_case("ollama app.exe");
                    if !is_ollama {
                        let msg = if en {
                            format!("Port {port} is in use by {image} (PID {pid}); choose another port in Settings")
                        } else {
                            format!("端口 {port} 被 {image}（PID {pid}）占用，请在「全局设置」换一个端口")
                        };
                        logging::warn(&msg);
                        ui_c.set_notice(msg.into());
                        return;
                    }
                }
            }
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            spawn_settings_task(ui_weak, state_t, settings_clone.clone(), settings_clone, false, "Ollama 已启动".into(), "Ollama started".into(), "正在启动 Ollama…".into(), "Starting Ollama…".into());
            let _ = en;
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_svc_restart(move || {
            let settings_clone = lock(&state_c).settings.clone();
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            spawn_settings_task(ui_weak, state_t, settings_clone.clone(), settings_clone, true, "Ollama 已重启".into(), "Ollama restarted".into(), "正在重启 Ollama…".into(), "Restarting Ollama…".into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_svc_stop(move || {
            let en = lock(&state_c).settings.en;
            {
                let mut st = lock(&state_c);
                st.svc_busy = true;
                st.svc_task = l(en, "正在停止 Ollama…", "Stopping Ollama…");
            }
            ui_c.set_svc_busy(true);
            ui_c.set_svc_task(l(en, "正在停止 Ollama…", "Stopping Ollama…").into());
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                settings::stop_ollama();
                let snap = take_snapshot(&lock(&state_t).settings);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.svc_busy = false;
                    st.svc_task.clear();
                    apply_snapshot(ui, st, snap);
                    render_all(ui, st);
                    let en = st.settings.en;
                    ui.set_notice(l(en, "已停止 Ollama", "Ollama stopped").into());
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_svc_autostart_toggle(move |v| {
            let (mut st, en) = {
                let mut st = lock(&state_c);
                let en = st.settings.en;
                st.settings.autostart = v;
                (st, en)
            };
            let res = settings::set_autostart(&st.settings);
            if let Err(e) = &res {
                st.settings.autostart = !v;
                ui_c.set_autostart(!v);
                ui_c.set_notice(format!("{}: {e}", l(en, "设置开机自启失败", "Failed to update autostart")).into());
            } else {
                let _ = settings::save_settings(&st.settings);
                ui_c.set_autostart(v);
                ui_c.set_notice(
                    l(
                        en,
                        if v { "已开启开机自启（启动文件夹快捷方式）" } else { "已关闭开机自启" },
                        if v { "Autostart enabled (Startup folder shortcut)" } else { "Autostart disabled" },
                    )
                    .into(),
                );
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_svc_startmode_toggle(move |v| {
            let mut st = lock(&state_c);
            st.settings.start_desktop_window = v;
            let _ = settings::save_settings(&st.settings);
            let en = st.settings.en;
            ui_c.set_start_desktop(v);
            ui_c.set_notice(
                l(
                    en,
                    if v { "启动方式：桌面窗口（重启 Ollama 后生效）" } else { "启动方式：后台 ollama serve（重启 Ollama 后生效）" },
                    if v { "Start mode: desktop window (takes effect after restarting Ollama)" } else { "Start mode: background ollama serve (takes effect after restarting Ollama)" },
                )
                .into(),
            );
        });
    }

    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_auto_start_open_toggle(move |v| {
            let mut st = lock(&state_c);
            st.settings.auto_start_open = v;
            let _ = settings::save_settings(&st.settings);
            let en = st.settings.en;
            ui_c.set_notice(
                l(
                    en,
                    if v { "打开面板时会自动启动 Ollama" } else { "打开面板时不再自动启动 Ollama" },
                    if v { "Ollama will start automatically when the panel opens" } else { "Ollama will no longer start automatically when the panel opens" },
                )
                .into(),
            );
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_stop_on_close_toggle(move |v| {
            let mut st = lock(&state_c);
            st.settings.stop_engine_on_close = v;
            let _ = settings::save_settings(&st.settings);
            let en = st.settings.en;
            ui_c.set_notice(
                l(
                    en,
                    if v { "关闭面板时会同时关闭 Ollama 服务" } else { "关闭面板时保留 Ollama 服务在后台运行" },
                    if v { "Closing the panel will also stop the Ollama service" } else { "Closing the panel will keep the Ollama service running in the background" },
                )
                .into(),
            );
        });
    }

    // settings: port/exe/dir/lan/env
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_save_port(move || {
            let (old, en) = {
                let st = lock(&state_c);
                (st.settings.clone(), st.settings.en)
            };
            let port_txt = ui_c.get_set_port().trim().to_string();
            let port = match port_txt.parse::<u16>() {
                Ok(p) if (1025..=65535).contains(&p) => p,
                _ => {
                    ui_c.set_notice(l(en, "端口必须是 1025–65535 的整数", "Port must be an integer from 1025 to 65535").into());
                    return;
                }
            };
            if port == old.port() {
                ui_c.set_notice(l(en, "端口没有变化", "Port unchanged").into());
                return;
            }
            if !settings::port_free(port) {
                let msg = port_in_use_msg(en, port, &format!("端口 {port} 已被占用，换一个"), &format!("Port {port} is in use; choose another"));
                logging::warn(&msg);
                ui_c.set_notice(msg.into());
                return;
            }
            let mut new_s = old.clone();
            new_s.set_port(port);
            let ui_weak = ui_c.as_weak();
            spawn_settings_task(ui_weak, state_c.clone(), new_s, old, true, format!("端口已切换为 {port}"), format!("Port switched to {port}"), format!("正在切换端口到 {port}…"), format!("Switching port to {port}…"));
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_browse_exe(move || {
            if let Some(p) = rfd::FileDialog::new().add_filter("Ollama", &["exe"]).pick_file() {
                ui_c.set_set_exe(p.to_string_lossy().to_string().into());
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_save_exe(move || {
            let mut st = lock(&state_c);
            let en = st.settings.en;
            let p = ui_c.get_set_exe().trim().to_string();
            if !p.is_empty() && !Path::new(&p).is_file() {
                drop(st);
                ui_c.set_notice(l(en, "找不到这个 ollama.exe 文件", "Cannot find this ollama.exe file").into());
                return;
            }
            st.settings.ollama_exe = p;
            let _ = settings::save_settings(&st.settings);
            render_settings(&ui_c, &mut st);
            render_service(&ui_c, &mut st);
            render_engine(&ui_c, &mut st);
            ui_c.set_notice(l(en, "已记住 Ollama 程序位置", "Ollama executable path saved").into());
        });
    }
    {
        let ui_c = ui.clone();
        ui.on_settings_browse_dir(move || {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                ui_c.set_set_models_dir(p.to_string_lossy().to_string().into());
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_download_dir_browse(move || {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                let s = p.to_string_lossy().to_string();
                let _ = std::fs::create_dir_all(&p);
                ui_c.set_set_download_dir(s.clone().into());
                let mut st = lock(&state_c);
                st.settings.download_dir = s;
                let _ = settings::save_settings(&st.settings);
                let en = st.settings.en;
                drop(st);
                ui_c.set_notice(l(en, "已设置下载目录（引擎更新包、导出的日志保存到这里）", "Download folder set (engine updates and log exports are saved here)").into());
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_open_dir(move || {
            let dir = lock(&state_c).settings.effective_models_dir();
            let _ = std::fs::create_dir_all(&dir);
            sysinfo::open_folder(&dir);
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_apply_dir(move |move_models| {
            let (old, en) = {
                let st = lock(&state_c);
                (st.settings.clone(), st.settings.en)
            };
            let new_dir = ui_c.get_set_models_dir().trim().to_string();
            if new_dir.is_empty() {
                ui_c.set_notice(l(en, "请填写模型目录", "Enter a models folder").into());
                return;
            }
            if Path::new(&new_dir) == Path::new(&old.effective_models_dir()) {
                ui_c.set_notice(l(en, "模型目录没有变化", "Models folder unchanged").into());
                return;
            }
            let old_dir = old.effective_models_dir();
            let mut new_s = old.clone();
            new_s.models_dir = new_dir.clone();
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            {
                let mut st = lock(&state_c);
                st.svc_busy = true;
                st.set_busy = true;
                st.svc_task = l(en, if move_models { "正在复制模型文件…" } else { "正在切换模型目录…" }, if move_models { "Copying models…" } else { "Switching models folder…" });
                st.set_task = st.svc_task.clone();
            }
            ui_c.set_svc_busy(true);
            ui_c.set_set_busy(true);
            let task = l(en, if move_models { "正在复制模型文件…" } else { "正在切换模型目录…" }, if move_models { "Copying models…" } else { "Switching models folder…" });
            ui_c.set_svc_task(task.clone().into());
            ui_c.set_set_task(task.into());
            thread::spawn(move || {
                let mut copy_err: Option<String> = None;
                let mut copied_info = String::new();
                if move_models {
                    let src = Path::new(&old_dir);
                    let dst = Path::new(&new_dir);
                    let (sb, sf) = settings::dir_stats(src);
                    if sf > 0 {
                        if let Err(e) = settings::copy_dir_recursive(src, dst) {
                            copy_err = Some(e);
                        } else {
                            let (db, df) = settings::dir_stats(dst);
                            if df < sf {
                                copy_err = Some(format!(
                                    "{}: {} {} < {} {}",
                                    if en { "file count mismatch" } else { "复制后文件数不一致" },
                                    df,
                                    if en { "files" } else { "个" },
                                    sf,
                                    if en { "source files" } else { "个原文件" }
                                ));
                            } else {
                                copied_info = format!(
                                    "{} {} · {} {} → {:.1}%",
                                    sf,
                                    if en { "files copied" } else { "个文件已复制" },
                                    ollama::fmt_bytes(db),
                                    if en { "total" } else { "合计" },
                                    if sb > 0 { db as f64 / sb as f64 * 100.0 } else { 100.0 }
                                );
                            }
                        }
                    } else {
                        copied_info = l(en, "原模型目录为空，无需复制", "Source folder empty; nothing to copy");
                    }
                }
                let mut res: Result<(), String> = match copy_err {
                    Some(e) => Err(format!("{}: {e}", if en { "Copy failed" } else { "复制失败" })),
                    None => {
                        let r = settings::restart_ollama(&new_s);
                        if r.is_ok() {
                            let _ = settings::save_settings(&new_s);
                        }
                        r
                    }
                };
                let mut active = new_s.clone();
                if res.is_err() {
                    let _ = settings::save_settings(&old);
                    match settings::restart_ollama(&old) {
                        Ok(()) => {
                            res = Err(format!("{}; {}", res.err().unwrap_or_default(), if en { "rolled back to previous folder" } else { "已还原为原模型目录" }));
                        }
                        Err(e2) => {
                            res = Err(format!("{}; {}: {e2}", res.err().unwrap_or_default(), if en { "rollback failed" } else { "还原也失败" }));
                        }
                    }
                    active = old.clone();
                }
                let snap = take_snapshot(&active);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.svc_busy = false;
                    st.set_busy = false;
                    st.svc_task.clear();
                    st.set_task.clear();
                    if res.is_ok() {
                        st.settings = active.clone();
                        st.models_dir_info = format!(
                            "{}: {} · {}",
                            if en { "Models folder" } else { "模型目录" },
                            active.effective_models_dir(),
                            copied_info
                        );
                    }
                    apply_snapshot(ui, st, snap);
                    render_all(ui, st);
                    let en = st.settings.en;
                    match res {
                        Ok(()) => {
                            let msg = l(en, &format!("模型目录已切换到 {}（{}）", active.effective_models_dir(), copied_info), &format!("Models folder switched to {} ({})", active.effective_models_dir(), copied_info));
                            ui.set_notice(msg.into());
                        }
                        Err(e) => {
                            ui.set_notice(format!("{}: {e}", l(en, "切换模型目录失败", "Failed to switch models folder")).into());
                        }
                    }
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_lan_toggle(move |v| {
            if v {
                // Never turn LAN on directly: ask for confirmation first.
                ui_c.set_set_lan(false);
                let ui_weak = ui_c.as_weak();
                let state_w = state_c.clone();
                let port = { lock(&state_c).settings.port() };
                thread::spawn(move || {
                    let (ip, prefix) = settings::local_lan_info();
                    let subnet = settings::ipv4_network(&ip, prefix);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            let en = lock(&state_w).settings.en;
                            let hint_zh = format!(
                                "本机局域网 IP：{ip}\n当前网段：{subnet}\n\n开启后，同网段任何设备都能使用你的模型（无密码），也能下载或删除模型。Windows 防火墙只放行该网段访问端口 {port}；需要管理员批准，关闭或卸载时会删除规则。"
                            );
                            let hint_en = format!(
                                "Local LAN IP: {ip}\nCurrent subnet: {subnet}\n\nOnce enabled, any device on this subnet can use your models (no password) and pull or delete models. Windows Firewall will only allow this subnet to reach port {port}; administrator approval is required, and the rule is removed when disabled or uninstalled."
                            );
                            spawn_dialog_open(&ui, &state_w, 7, "开启局域网访问？", "Enable LAN access?", &hint_zh, &hint_en, "", "", "", false);
                            ui.set_set_lan(false);
                        }
                    });
                });
            } else {
                // Closing never asks for confirmation: restore 127.0.0.1 right away,
                // then try to remove the firewall rule (may prompt for elevation).
                let old = { lock(&state_c).settings.clone() };
                let mut new_s = old.clone();
                new_s.lan = false;
                new_s.env.remove("OLLAMA_HOST");
                new_s.env.remove("OLLAMA_ORIGINS");
                let success_zh = "局域网访问已关闭，已还原为 127.0.0.1".to_string();
                let success_en = "LAN access disabled; restored to 127.0.0.1".to_string();
                let task_zh = "正在关闭局域网访问…".to_string();
                let task_en = "Disabling LAN access…".to_string();
                spawn_settings_task(ui_c.as_weak(), state_c.clone(), new_s, old, true, success_zh, success_en, task_zh, task_en);
                let fw_ui = ui_c.as_weak();
                let fw_state = state_c.clone();
                thread::spawn(move || {
                    if let Err(e) = firewall_remove_lan() {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = fw_ui.upgrade() {
                                let en = lock(&fw_state).settings.en;
                                ui.set_notice(l(en, &format!("局域网已关闭，但删除防火墙规则失败：{e}"), &format!("LAN disabled, but removing the firewall rule failed: {e}")).into());
                            }
                        });
                    }
                });
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_kv_select(move |v_sh| {
            let v = v_sh.to_string();
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.env.insert("OLLAMA_KV_CACHE_TYPE".into(), v.clone());
            let fa = if v == "f16" { "0" } else { "1" };
            st.settings.env.insert("OLLAMA_FLASH_ATTENTION".into(), fa.into());
            let _ = settings::save_settings(&st.settings);
            render_settings(&ui_c, &mut st);
            ui_c.set_notice(l(en, "已保存 KV cache / Flash Attention 设置，重启 Ollama 后生效", "KV cache / Flash Attention saved; restart Ollama to apply").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_fa_select(move |v_sh| {
            let v = v_sh.to_string();
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.env.insert("OLLAMA_FLASH_ATTENTION".into(), v);
            let _ = settings::save_settings(&st.settings);
            render_settings(&ui_c, &mut st);
            ui_c.set_notice(l(en, "已保存 Flash Attention 设置，重启 Ollama 后生效", "Flash Attention saved; restart Ollama to apply").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_parallel_select(move |v_sh| {
            let v = v_sh.to_string();
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.env.insert("OLLAMA_NUM_PARALLEL".into(), v);
            let _ = settings::save_settings(&st.settings);
            render_settings(&ui_c, &mut st);
            ui_c.set_notice(l(en, "已保存并发设置，重启 Ollama 后生效", "Parallel setting saved; restart Ollama to apply").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_maxloaded_select(move |v_sh| {
            let v = v_sh.to_string();
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.env.insert("OLLAMA_MAX_LOADED_MODELS".into(), v);
            let _ = settings::save_settings(&st.settings);
            render_settings(&ui_c, &mut st);
            ui_c.set_notice(l(en, "已保存同时驻留模型数，重启 Ollama 后生效", "Max loaded models saved; restart Ollama to apply").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_env_save(move || {
            let (old, en) = {
                let st = lock(&state_c);
                (st.settings.clone(), st.settings.en)
            };
            let text = ui_c.get_set_env_text().to_string();
            let mut new_env = BTreeMap::new();
            for k in [
                "OLLAMA_KV_CACHE_TYPE",
                "OLLAMA_FLASH_ATTENTION",
                "OLLAMA_NUM_PARALLEL",
                "OLLAMA_MAX_LOADED_MODELS",
            ] {
                if let Some(v) = old.env.get(k) {
                    new_env.insert(k.to_string(), v.clone());
                }
            }
            for (ln, raw) in text.lines().enumerate() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else {
                    ui_c.set_notice(l(en, &format!("第 {} 行缺少 = ：{line}", ln + 1), &format!("Line {} is missing =: {line}", ln + 1)).into());
                    return;
                };
                let k = k.trim();
                let v = v.trim();
                if k.is_empty() || !k.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                    ui_c.set_notice(l(en, &format!("第 {} 行变量名不合法：{k}", ln + 1), &format!("Invalid variable name on line {}: {k}", ln + 1)).into());
                    return;
                }
                if MANAGED_ENV.contains(&k) {
                    ui_c.set_notice(l(en, &format!("{k} 由面板自动管理（端口/局域网/模型目录/KV/并发），无需手写"), &format!("{k} is managed by the panel (port/LAN/models folder/KV/parallel); no need to type it")).into());
                    return;
                }
                new_env.insert(k.to_string(), v.to_string());
            }
            let mut new_s = old.clone();
            new_s.env = new_env;
            let ui_weak = ui_c.as_weak();
            spawn_settings_task(ui_weak, state_c.clone(), new_s, old, true, "环境变量已保存，Ollama 已重启".into(), "Environment saved; Ollama restarted".into(), "正在保存环境变量并重启 Ollama…".into(), "Saving environment and restarting Ollama…".into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_restart(move || {
            let old = lock(&state_c).settings.clone();
            let en = old.en;
            let ui_weak = ui_c.as_weak();
            spawn_settings_task(ui_weak, state_c.clone(), old.clone(), old, true, "Ollama 已重启".into(), "Ollama restarted".into(), "正在重启 Ollama…".into(), "Restarting Ollama…".into());
            let _ = en;
        });
    }

    // settings: engine debug log switch
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_debug_log_toggle(move |v| {
            let old = lock(&state_c).settings.clone();
            let en = old.en;
            let mut new_s = old.clone();
            new_s.debug_log = v;
            logging::info(&format!("debug_log toggled -> {v}, restarting engine"));
            let ui_weak = ui_c.as_weak();
            spawn_settings_task(
                ui_weak,
                state_c.clone(),
                new_s,
                old,
                true,
                if v { "已开启引擎详细日志，Ollama 已重启".into() } else { "已关闭引擎详细日志，Ollama 已重启".into() },
                if v { "Detailed engine log enabled; Ollama restarted".into() } else { "Detailed engine log disabled; Ollama restarted".into() },
                "正在应用日志级别并重启 Ollama…".into(),
                "Applying log level and restarting Ollama…".into(),
            );
            let _ = en;
        });
    }

    // settings: minimize to tray on close
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_tray_on_close_toggle(move |v| {
            let mut st = lock(&state_c);
            st.settings.tray_on_close = v;
            let en = st.settings.en;
            let _ = settings::save_settings(&st.settings);
            logging::info(&format!("tray_on_close toggled -> {v}"));
            ui_c.set_notice(
                l(
                    en,
                    if v { "关闭窗口时最小化到托盘：已开启" } else { "关闭窗口时最小化到托盘：已关闭（关闭即退出）" },
                    if v { "Minimize to tray on close: on" } else { "Minimize to tray on close: off (close quits)" },
                )
                .into(),
            );
        });
    }

    // settings: dark theme
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_dark_toggle(move |v| {
            let mut st = lock(&state_c);
            st.settings.dark = v;
            let en = st.settings.en;
            let _ = settings::save_settings(&st.settings);
            logging::info(&format!("dark theme toggled -> {v}"));
            ui_c.set_dark(v);
            ui_c.global::<Palette>().set_dark(v);
            ui_c.set_notice(
                l(
                    en,
                    if v { "已切换到深色主题" } else { "已切换到浅色主题" },
                    if v { "Switched to dark theme" } else { "Switched to light theme" },
                )
                .into(),
            );
        });
    }

    // settings: export / import configuration
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_export_config(move || {
            let en = lock(&state_c).settings.en;
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let dl_dir = lock(&state_c).settings.effective_download_dir();
            let _ = std::fs::create_dir_all(&dl_dir);
            let mut dlg = rfd::FileDialog::new()
                .set_file_name(format!("ollama-panel-settings-{stamp}.json"))
                .add_filter("JSON", &["json"]);
            if dl_dir.is_dir() {
                dlg = dlg.set_directory(&dl_dir);
            }
            if let Some(path) = dlg.save_file() {
                match settings::export_settings(&path) {
                    Ok(()) => {
                        let keys = settings::secret_env_keys(&lock(&state_c).settings);
                        let msg = if keys.is_empty() {
                            l(en, &format!("配置已导出：{}", path.display()), &format!("Settings exported: {}", path.display()))
                        } else {
                            let joined = keys.join(", ");
                            l(en,
                                &format!("配置已导出：{}（注意：文件里明文包含环境变量 {joined}，可能含凭据，分享前请先删掉）", path.display()),
                                &format!("Settings exported: {} (note: plaintext env {joined} may contain credentials — remove them before sharing)", path.display()))
                        };
                        ui_c.set_notice(msg.into());
                    }
                    Err(e) => ui_c.set_notice(format!("{}: {e}", l(en, "导出配置失败", "Export failed")).into()),
                }
            }
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_settings_import_config(move || {
            let old = lock(&state_c).settings.clone();
            let en = old.en;
            let dl_dir = old.effective_download_dir();
            let mut dlg = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .add_filter("All files", &["*"]);
            if dl_dir.is_dir() {
                dlg = dlg.set_directory(&dl_dir);
            }
            let Some(path) = dlg.pick_file() else {
                return;
            };
            match settings::import_settings_file(&path) {
                Ok(mut new_s) => {
                    // 界面语言不跟着配置跳变，导入后仍然是当前语言
                    new_s.en = old.en;
                    logging::info(&format!("importing settings from {}; restarting engine", path.display()));
                    let ui_weak = ui_c.as_weak();
                    spawn_settings_task(
                        ui_weak,
                        state_c.clone(),
                        new_s,
                        old,
                        true,
                        "配置已导入并应用".into(),
                        "Settings imported and applied".into(),
                        "正在导入配置并重启 Ollama…".into(),
                        "Importing settings and restarting Ollama…".into(),
                    );
                }
                Err(e) => {
                    logging::warn(&format!("import settings failed: {e}"));
                    ui_c.set_notice(format!("{}: {e}", l(en, "导入配置失败", "Import failed")).into());
                }
            }
        });
    }

    // logs
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_logs_refresh(move || {
            let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
            let (meta, text) = sysinfo::read_logs(en, verbose);
            ui_c.set_log_meta(meta.into());
            ui_c.set_log_text(text.into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_logs_open_dir(move || {
            let dir = logging::log_dir();
            let _ = std::fs::create_dir_all(&dir);
            sysinfo::open_folder(&dir.to_string_lossy());
            let en = lock(&state_c).settings.en;
            ui_c.set_notice(l(en, "已打开日志目录（data\\logs）", "Opened log folder (data\\logs)").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_logs_export(move || {
            let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
            let (meta, text) = sysinfo::read_logs(en, verbose);
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let default_name = format!("ollama-logs-{stamp}.txt");
            let dl_dir = lock(&state_c).settings.effective_download_dir();
            let _ = std::fs::create_dir_all(&dl_dir);
            let mut dlg = rfd::FileDialog::new().set_file_name(&default_name).add_filter("Text", &["txt", "log"]);
            if dl_dir.is_dir() {
                dlg = dlg.set_directory(&dl_dir);
            }
            if let Some(path) = dlg.save_file() {
                let body = format!("# {meta}\n\n{text}");
                match std::fs::write(&path, body) {
                    Ok(()) => ui_c.set_notice(l(en, &format!("日志已导出：{}", path.display()), &format!("Logs exported: {}", path.display())).into()),
                    Err(e) => ui_c.set_notice(format!("{}: {e}", l(en, "导出失败", "Export failed")).into()),
                }
            }
        });
    }

    // engine
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_engine_open_release(move || {
            sysinfo::open_url("https://github.com/ollama/ollama/releases/latest");
            let en = lock(&state_c).settings.en;
            ui_c.set_notice(l(en, "已在浏览器打开发布页", "Opened release page in browser").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_engine_check(move || {
            // 唯一的“检查官方最新版”入口（服务页的重复入口已合并到这里）
            let en = {
                let mut st = lock(&state_c);
                let en = st.settings.en;
                st.engine_checking = true;
                st.engine_msg = l(en, "正在检查官方最新版本…", "Checking latest release…");
                en
            };
            ui_c.set_engine_checking(true);
            ui_c.set_engine_update_msg(l(en, "正在检查官方最新版本…", "Checking latest release…").into());
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let res = ollama::latest_ollama_version();
                post(ui_weak, state_t, move |ui, st, _| {
                    st.engine_checking = false;
                    let en = st.settings.en;
                    match res {
                        Ok(v) => {
                            st.latest_version = v.clone();
                            let cur = st.version.trim_start_matches('v').to_string();
                            let latest = v.trim_start_matches('v');
                            st.engine_msg = if cur == latest {
                                l(en, "已是最新版本", "Already on the latest version")
                            } else if cur.is_empty() {
                                l(en, "未能读取本机版本，请确认 Ollama 在线", "Cannot read local version; check Ollama is online")
                            } else {
                                l(en, &format!("官方最新：{latest}（当前 {cur}）。可使用下方按钮更新内置引擎。"), &format!("Official latest: {latest} (current {cur}). Use the button below to update the bundled engine."))
                            };
                        }
                        Err(_) => st.engine_msg = l(en, "检查更新失败（网络或 GitHub 限制）", "Update check failed (network or GitHub rate limit)"),
                    }
                    logging::info(&format!("engine update check finished: {}", if st.engine_msg.is_empty() { "-" } else { &st.engine_msg }));
                    render_service(ui, st);
                    render_engine(ui, st);
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_engine_update_cancel(move || {
            let st = lock(&state_c);
            st.engine_cancel.store(true, Ordering::Relaxed);
            let en = st.settings.en;
            drop(st);
            ui_c.set_engine_update_msg(l(en, "正在取消更新…", "Cancelling update…").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_engine_update_start(move || {
            let (settings_clone, cancel, en, busy) = {
                let mut st = lock(&state_c);
                if st.engine_busy {
                    return;
                }
                st.engine_busy = true;
                st.engine_progress = 0.0;
                st.engine_cancel = Arc::new(AtomicBool::new(false));
                st.engine_msg = l(st.settings.en, "准备更新内置引擎…", "Preparing engine update…");
                (st.settings.clone(), st.engine_cancel.clone(), st.settings.en, true)
            };
            ui_c.set_engine_busy(busy);
            ui_c.set_engine_progress(0.0);
            ui_c.set_engine_update_msg(l(en, "准备更新内置引擎…", "Preparing engine update…").into());
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let ui_p = ui_weak.clone();
                let res = engine::update_engine(&settings_clone, &cancel, |msg, ratio| {
                    let uw = ui_p.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            ui.set_engine_progress(ratio.clamp(0.0, 1.0));
                            ui.set_engine_update_msg(msg.clone().into());
                        }
                    });
                });
                let snap = take_snapshot(&lock(&state_t).settings);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.engine_busy = false;
                    st.engine_progress = if res.is_ok() { 1.0 } else { st.engine_progress };
                    apply_snapshot(ui, st, snap);
                    let en = st.settings.en;
                    match res {
                        Ok(exe) => {
                            st.engine_msg = l(en, &format!("内置引擎已更新：{}", exe.display()), &format!("Bundled engine updated: {}", exe.display()));
                            ui.set_engine_update_msg(st.engine_msg.clone().into());
                            ui.set_notice(l(en, "内置引擎更新完成", "Bundled engine updated").into());
                        }
                        Err(e) => {
                            if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                                st.engine_msg = l(en, "已取消更新，原引擎未改动", "Update cancelled; engine unchanged");
                            } else {
                                st.engine_msg = format!("{}: {e}", l(en, "更新失败", "Update failed"));
                            }
                            ui.set_engine_update_msg(st.engine_msg.clone().into());
                            ui.set_notice(st.engine_msg.clone().into());
                        }
                    }
                    render_all(ui, st);
                });
            });
        });
    }

    // panel self-update (user's own GitHub Releases channel)
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_panel_open_release(move || {
            let (en, url) = {
                let st = lock(&state_c);
                let repo = update::repo_slug();
                let url = if !st.panel_url.is_empty() {
                    st.panel_url.clone()
                } else {
                    update::release_page_url(&repo)
                };
                (st.settings.en, url)
            };
            if url.is_empty() {
                let msg = l(en, "尚未配置面板更新渠道", "Panel update channel is not configured");
                ui_c.set_notice(msg.clone().into());
                let mut st = lock(&state_c);
                st.panel_msg = msg;
                render_engine(&ui_c, &mut st);
                return;
            }
            sysinfo::open_url(&url);
            ui_c.set_notice(l(en, "已在浏览器打开发布页", "Opened release page in browser").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_panel_check(move || {
            let (en, repo) = {
                let mut st = lock(&state_c);
                if st.panel_checking || st.panel_busy {
                    return;
                }
                let repo = update::repo_slug();
                let en = st.settings.en;
                if repo.is_empty() {
                    let msg = l(en, "尚未配置面板更新渠道", "Panel update channel is not configured");
                    st.panel_msg = msg.clone();
                    drop(st);
                    ui_c.set_notice(msg.into());
                    let mut st = lock(&state_c);
                    render_engine(&ui_c, &mut st);
                    return;
                }
                st.panel_checking = true;
                st.panel_msg = l(en, "正在检查面板更新…", "Checking panel updates…");
                (en, repo)
            };
            {
                let mut st = lock(&state_c);
                render_engine(&ui_c, &mut st);
            }
            ui_c.set_notice(l(en, "正在检查面板更新…", "Checking panel updates…").into());
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let res = update::check_latest(&repo, en);
                post(ui_weak, state_t, move |ui, st, _| {
                    st.panel_checking = false;
                    let en = st.settings.en;
                    let cur = update::PANEL_VERSION;
                    match res {
                        Ok(info) => {
                            st.panel_latest = info.tag.clone();
                            st.panel_url = if info.html_url.is_empty() {
                                update::release_page_url(&repo)
                            } else {
                                info.html_url.clone()
                            };
                            let newer = update::is_newer(&info.tag, cur);
                            st.panel_has_update = newer;
                            if newer {
                                st.panel_asset = info.asset.clone();
                                if info.asset.is_some() {
                                    st.panel_msg = l(
                                        en,
                                        &format!(
                                            "发现新版本 {}（当前 v{cur}）。可下载并运行安装程序完成更新。",
                                            info.tag
                                        ),
                                        &format!(
                                            "New version {} is available (current v{cur}). Download and run the installer to update.",
                                            info.tag
                                        ),
                                    );
                                } else {
                                    st.panel_msg = l(
                                        en,
                                        &format!(
                                            "发现新版本 {}（当前 v{cur}），但 Release 中没有匹配本版本（{}）的安装程序，请前往发布页下载。",
                                            info.tag,
                                            update::edition()
                                        ),
                                        &format!(
                                            "New version {} is available (current v{cur}), but this release has no installer matching the {} edition. Open the release page to download.",
                                            info.tag,
                                            update::edition()
                                        ),
                                    );
                                }
                            } else {
                                st.panel_asset = None;
                                st.panel_msg = l(
                                    en,
                                    &format!("已是最新版本 v{cur}"),
                                    &format!("Already up to date (v{cur})"),
                                );
                            }
                        }
                        Err(e) => {
                            st.panel_has_update = false;
                            st.panel_asset = None;
                            st.panel_msg = e;
                        }
                    }
                    ui.set_notice(st.panel_msg.clone().into());
                    render_engine(ui, st);
                });
            });
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_panel_update_cancel(move || {
            let st = lock(&state_c);
            st.panel_cancel.store(true, Ordering::Relaxed);
            let en = st.settings.en;
            drop(st);
            ui_c.set_panel_msg(l(en, "正在取消下载…", "Cancelling download…").into());
        });
    }
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        ui.on_panel_update_start(move || {
            let (asset, dl_dir, cancel, en) = {
                let mut st = lock(&state_c);
                if st.panel_busy || st.panel_checking {
                    return;
                }
                let Some(asset) = st.panel_asset.clone() else {
                    return;
                };
                st.panel_busy = true;
                st.panel_progress = 0.0;
                st.panel_cancel = Arc::new(AtomicBool::new(false));
                st.panel_msg = l(
                    st.settings.en,
                    "准备下载面板安装程序…",
                    "Preparing to download the panel installer…",
                );
                (
                    asset,
                    st.settings.effective_download_dir(),
                    st.panel_cancel.clone(),
                    st.settings.en,
                )
            };
            {
                let mut st = lock(&state_c);
                render_engine(&ui_c, &mut st);
            }
            let ui_weak = ui_c.as_weak();
            let state_t = state_c.clone();
            thread::spawn(move || {
                let ui_p = ui_weak.clone();
                let res = update::download_installer(&asset, &dl_dir, en, &cancel, |msg, ratio| {
                    let uw = ui_p.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            ui.set_panel_progress(ratio.clamp(0.0, 1.0));
                            ui.set_panel_msg(msg.clone().into());
                        }
                    });
                });
                post(ui_weak, state_t, move |ui, st, _| {
                    st.panel_busy = false;
                    let en = st.settings.en;
                    match res {
                        Ok(path) => {
                            st.panel_progress = 1.0;
                            match update::launch_installer(&path, en) {
                                Ok(()) => {
                                    st.panel_msg = l(
                                        en,
                                        "已启动安装程序，请按向导完成面板更新。",
                                        "Installer launched; follow the wizard to finish updating the panel.",
                                    );
                                }
                                Err(e) => st.panel_msg = e,
                            }
                        }
                        Err(e) => {
                            st.panel_progress = 0.0;
                            if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                                st.panel_msg = l(en, "已取消下载，未改动当前程序", "Download cancelled; current app unchanged");
                            } else {
                                st.panel_msg = format!("{}: {e}", l(en, "更新失败", "Update failed"));
                            }
                        }
                    }
                    ui.set_notice(st.panel_msg.clone().into());
                    render_engine(ui, st);
                });
            });
        });
    }

    // timers
    let poll_timer = Timer::default();
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        poll_timer.start(TimerMode::Repeated, Duration::from_secs(5), move || {
            refresh_async(&ui_c, &state_c, false);
        });
    }
    let chat_timer = Timer::default();
    {
        let ui_c = ui.clone();
        let state_c = state.clone();
        chat_timer.start(TimerMode::Repeated, Duration::from_millis(70), move || {
            let mut st = lock(&state_c);
            if !st.chat_busy {
                return;
            }
            let chunk = match st.chat_buf.lock() {
                Ok(mut b) => {
                    let s = std::mem::take(&mut *b);
                    s
                }
                Err(_) => String::new(),
            };
            if !chunk.is_empty() {
                if let Some(last) = st.chat.last_mut() {
                    if last.0 == "assistant" {
                        last.1.push_str(&chunk);
                    }
                }
                let en = st.settings.en;
                ui_c.set_chat_status(l(en, "生成中…", "Generating…").into());
                render_chat(&ui_c, &st);
            }
        });
    }

    refresh_async(&ui, &state, true);

    // Start Ollama automatically when the panel opens (hidden background process).
    {
        let (settings_clone, _) = {
            let st = lock(&state);
            (st.settings.clone(), st.settings.en)
        };
        let _ = std::fs::create_dir_all(settings_clone.effective_models_dir());
        if settings_clone.auto_start_open && settings::find_engine_exe(&settings_clone).is_some() {
            let ui_weak = ui.as_weak();
            let state_t = state.clone();
            thread::spawn(move || {
                let host = settings_clone.effective_host();
                if ollama::http_json(&host, "GET", "/api/version", None).is_ok() {
                    return;
                }
                // 端口被别的程序占着：不用白等 40 秒，直接告诉用户是谁占的
                let port = settings_clone.port();
                if !settings::port_free(port) {
                    if let Some((image, pid)) = settings::port_owner(port) {
                        let is_ollama = image.eq_ignore_ascii_case("ollama.exe") || image.eq_ignore_ascii_case("ollama app.exe");
                        if !is_ollama {
                            let msg = l(
                                settings_clone.en,
                                &format!("端口 {port} 被 {image}（PID {pid}）占用，无法自动启动 Ollama；请在「全局设置」换一个端口"),
                                &format!("Port {port} is in use by {image} (PID {pid}); cannot auto-start Ollama. Choose another port in Settings."),
                            );
                            logging::warn(&msg);
                            let u_owner = ui_weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui2) = u_owner.upgrade() {
                                    ui2.set_notice(msg.into());
                                }
                            });
                            return;
                        }
                    }
                }
                let u1 = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui2) = u1.upgrade() {
                        let en = ui2.get_en();
                        ui2.set_notice(l(en, "正在后台启动 Ollama 服务…", "Starting Ollama in the background…").into());
                    }
                });
                let started = settings::start_ollama(&settings_clone);
                let ready = started.is_ok() && settings::wait_ollama(&host, 40);
                match (&started, ready) {
                    (Ok(()), true) => logging::info("auto-start: engine ready"),
                    (Err(e), _) => logging::error(&format!("auto-start failed: {e}")),
                    _ => logging::warn("auto-start: timed out after 40s"),
                }
                let u2 = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui2) = u2.upgrade() {
                        let en = ui2.get_en();
                        match (&started, ready) {
                            (Ok(()), true) => ui2.set_notice(l(en, "Ollama 服务已自动启动", "Ollama service started automatically").into()),
                            (Err(e), _) => ui2.set_notice(format!("{}: {e}", l(en, "自动启动 Ollama 失败", "Failed to auto-start Ollama")).into()),
                            _ => ui2.set_notice(l(en, "Ollama 自动启动超时，请到「服务」页手动启动", "Ollama auto-start timed out; start it manually on the Service page").into()),
                        }
                        refresh_async(&ui2, &state_t, false);
                    }
                });
            });
        }
    }

    {
        let (lan, port, _en) = {
            let st = lock(&state);
            (st.settings.lan, st.settings.port(), st.settings.en)
        };
        if lan {
            // Upgraded from an older version: rebuild the firewall rule so it is
            // restricted to LocalSubnet instead of allowing every remote address.
            let ui_weak = ui.as_weak();
            let state_w = state.clone();
            thread::spawn(move || {
                if let Err(e) = firewall_apply_lan(port) {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            let en = lock(&state_w).settings.en;
                            ui.set_notice(l(en, &format!("局域网已开启，但重建受限防火墙规则失败（可能需要管理员权限）：{e}"), &format!("LAN is on, but rebuilding the restricted firewall rule failed (administrator approval may be required): {e}")).into());
                        }
                    });
                }
            });
        }
    }

    // 系统托盘常驻：图标 + 右键菜单
    #[cfg(target_os = "windows")]
    {
        tray::set_lang(lock(&state).settings.en);
        let ui_weak = ui.as_weak();
        let state_w = state.clone();
        tray::init(Box::new(move |act| {
            let ui_weak = ui_weak.clone();
            let state_w = state_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let en = lock(&state_w).settings.en;
                match act {
                    tray::TrayAction::Show => {
                        ui.show();
                        ui.window().set_minimized(false);
                    }
                    tray::TrayAction::StartEngine => {
                        let cfg = lock(&state_w).settings.clone();
                        match settings::start_ollama(&cfg) {
                            Ok(()) => ui.set_notice(l(en, "托盘：已启动 Ollama", "Tray: Ollama started").into()),
                            Err(e) => ui.set_notice(format!("{}: {e}", l(en, "托盘：启动失败", "Tray: start failed")).into()),
                        }
                        refresh_async_soon(&ui, &state_w, false);
                    }
                    tray::TrayAction::StopEngine => {
                        settings::stop_ollama();
                        ui.set_notice(l(en, "托盘：已停止 Ollama", "Tray: Ollama stopped").into());
                        refresh_async_soon(&ui, &state_w, false);
                    }
                    tray::TrayAction::Quit => {
                        let stop = lock(&state_w).settings.stop_engine_on_close;
                        logging::info(&format!("tray quit requested (stop_engine_on_close={stop})"));
                        if stop {
                            settings::stop_ollama();
                        }
                        let _ = slint::quit_event_loop();
                    }
                }
            });
        }));
    }

    let run_res = ui.run();
    logging::mark_session_clean();
    logging::info(&format!("panel exiting (run_res={})", if run_res.is_ok() { "ok" } else { "err" }));
    if run_res.is_err() {
        logging::error("Slint event loop failed");
    }
}

fn import_gguf(settings_obj: &settings::Settings, name: &str, path: &str) -> Result<(), String> {
    import_gguf_cancellable(settings_obj, name, path, None)
}

fn import_gguf_cancellable(settings_obj: &settings::Settings, name: &str, path: &str, cancel: Option<&Arc<AtomicBool>>) -> Result<(), String> {
    let exe = settings::find_engine_exe(settings_obj)
        .ok_or_else(|| if settings_obj.en { "ollama.exe not found".to_string() } else { "没找到 ollama.exe".to_string() })?;
    let data = settings::data_dir();
    let _ = std::fs::create_dir_all(&data);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mf = data.join(format!("import-{stamp}.Modelfile"));
    let fwd = path.replace('\\', "/");
    let text = format!("FROM \"{fwd}\"\n");
    std::fs::write(&mf, text).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&exe);
    let mf_s = mf.to_string_lossy().to_string();
    cmd.args(["create", name, "-f", &mf_s]);
    cmd.env("OLLAMA_MODELS", settings_obj.effective_models_dir());
    cmd.creation_flags(CREATE_NO_WINDOW);

    if let Some(c) = cancel {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = match cmd.spawn() {
            Ok(x) => x,
            Err(e) => {
                let _ = std::fs::remove_file(&mf);
                return Err(e.to_string());
            }
        };
        let status = loop {
            if c.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&mf);
                return Err("cancelled".to_string());
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => thread::sleep(Duration::from_millis(80)),
                Err(e) => {
                    let _ = std::fs::remove_file(&mf);
                    return Err(e.to_string());
                }
            }
        };
        let _ = std::fs::remove_file(&mf);
        if status.success() {
            Ok(())
        } else {
            Err(format!("ollama create exit code {:?}", status.code()))
        }
    } else {
        let out = match cmd.output() {
            Ok(x) => x,
            Err(e) => {
                let _ = std::fs::remove_file(&mf);
                return Err(e.to_string());
            }
        };
        let _ = std::fs::remove_file(&mf);
        if out.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let msg = format!("{} {}", stdout.trim(), stderr.trim());
            let msg = if msg.trim().is_empty() {
                format!("ollama create exit code {:?}", out.status.code())
            } else {
                msg.chars().rev().take(300).collect::<String>().chars().rev().collect()
            };
            Err(msg)
        }
    }
}

// ---------- scan disk import ----------

fn blob_name_of_digest(digest: &str) -> String {
    let d = digest.trim();
    let hex = d.strip_prefix("sha256:").unwrap_or(d);
    format!("sha256-{hex}")
}

fn manifest_rel_name(rel: &Path) -> Option<String> {
    let comps: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    if comps.len() < 3 {
        return None;
    }
    let mut rest: Vec<&str> = comps.iter().skip(1).map(|s| s.as_str()).collect();
    if rest.first().map(|s| *s == "library").unwrap_or(false) {
        rest.remove(0);
    }
    if rest.len() < 2 {
        return None;
    }
    let tag = rest[rest.len() - 1];
    let model = rest[..rest.len() - 1].join("/");
    if model.is_empty() || tag.is_empty() {
        return None;
    }
    Some(format!("{model}:{tag}"))
}

fn read_manifest_meta(path: &Path) -> Option<(Vec<String>, u64)> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let mut digests: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut size: u64 = 0;
    let mut add = |digest: Option<&str>, sz: Option<u64>| {
        if let Some(d) = digest {
            if !d.trim().is_empty() && seen.insert(d.trim().to_string()) {
                digests.push(d.trim().to_string());
                size = size.saturating_add(sz.unwrap_or(0));
            }
        }
    };
    if let Some(cfg) = v.get("config") {
        add(cfg.get("digest").and_then(|x| x.as_str()), cfg.get("size").and_then(|x| x.as_u64()));
    }
    if let Some(layers) = v.get("layers").and_then(|x| x.as_array()) {
        for l in layers {
            add(l.get("digest").and_then(|x| x.as_str()), l.get("size").and_then(|x| x.as_u64()));
        }
    }
    if digests.is_empty() {
        return None;
    }
    Some((digests, size))
}

fn walk_manifests(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, String, Vec<String>, u64)>) {
    let rd = match std::fs::read_dir(dir) {
        Ok(x) => x,
        Err(_) => return,
    };
    let mut items: Vec<std::fs::DirEntry> = rd.filter_map(|e| e.ok()).collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let p = e.path();
        let ft = match e.file_type() {
            Ok(x) => x,
            Err(_) => continue,
        };
        if ft.is_dir() {
            if depth < 8 {
                walk_manifests(root, &p, depth + 1, out);
            }
        } else if ft.is_file() {
            if let Ok(rel) = p.strip_prefix(root) {
                if let Some(name) = manifest_rel_name(rel) {
                    if let Some((digests, size)) = read_manifest_meta(&p) {
                        out.push((rel.to_path_buf(), name, digests, size));
                    }
                }
            }
        }
    }
}

/// 已安装模型名集合（统一小写）；`:latest` 的模型同时收一份不带标签的名字，
/// 这样磁盘上的 GGUF 文件名（如 qwen3-8b）也能对上库里的 `qwen3-8b:latest`。
fn target_installed_names(target: &Path) -> HashSet<String> {
    let mut set = HashSet::new();
    for sub in ["manifests-v2", "manifests"] {
        let root = target.join(sub);
        if root.is_dir() {
            let mut out = Vec::new();
            walk_manifests(&root, &root, 0, &mut out);
            for (_, name, _, _) in out {
                let lname = name.to_ascii_lowercase();
                if let Some(base) = lname.strip_suffix(":latest") {
                    set.insert(base.to_string());
                }
                set.insert(lname);
            }
        }
    }
    set
}

fn scan_store(store_root: &Path, installed: &HashSet<String>, entries: &mut Vec<ScanEntry>) {
    let mut seen: HashSet<String> = HashSet::new();
    let blob_dir = store_root.join("blobs");
    for base in ["manifests-v2", "manifests"] {
        let root = store_root.join(base);
        if !root.is_dir() {
            continue;
        }
        let mut out = Vec::new();
        walk_manifests(&root, &root, 0, &mut out);
        for (rel, name, digests, size) in out {
            if !seen.insert(name.clone()) {
                continue;
            }
            let v2 = if base == "manifests-v2" {
                Some(rel.clone())
            } else if store_root.join("manifests-v2").join(&rel).is_file() {
                Some(rel.clone())
            } else {
                None
            };
            let v1 = if base == "manifests" {
                Some(rel.clone())
            } else if store_root.join("manifests").join(&rel).is_file() {
                Some(rel.clone())
            } else {
                None
            };
            let state = if installed.contains(&name.to_ascii_lowercase()) { "exists" } else { "ready" };
            entries.push(ScanEntry {
                name,
                kind: "ollama".to_string(),
                size,
                source: store_root.to_string_lossy().to_string(),
                store_root: store_root.to_path_buf(),
                manifest_v2_rel: v2,
                manifest_v1_rel: v1,
                blob_dir: blob_dir.clone(),
                digests,
                gguf_path: PathBuf::new(),
                state: state.to_string(),
                note: String::new(),
            });
        }
    }
}

fn skip_scan_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if n == ".ollama" || n == ".lmstudio" {
        return false;
    }
    if n.starts_with('.') || n.starts_with('$') {
        return true;
    }
    if n.contains("toolbox")
        || n.contains("工具箱")
        || n.contains("buildtools")
        || n.contains("toolchain")
        || n.contains("steam")
        || n.contains("打包")
        || name.contains("工具链")
        || name.contains("工具箱")
    {
        return true;
    }
    matches!(
        n.as_str(),
        "windows" | "program files" | "program files (x86)" | "programdata" | "recovery" | "perflogs"
            | "msocache" | "windowsapps" | "appdata" | "node_modules" | ".git" | "target" | "temp" | "tmp"
            | "__pycache__" | ".venv" | "venv" | "site-packages" | "winsxs" | "cache" | "code cache"
            | "gpucache" | "driverstore" | "assembly" | "installer" | "servicing" | "packages"
            | "system volume information" | "onedrivetemp" | "onedrive" | ".cache" | ".cargo" | ".rustup"
            | "software" | "steam" | "steamapps" | "steamlibrary" | "games" | "game" | "wegame" | "epic games"
            | "epicgames" | "xboxgames" | "aibuildtools" | "vsbuildtools" | "buildtools" | "msys64"
            | "mingw64" | "cargo" | "registry" | "rustup" | "deliveryoptimization" | "msdownld.tmp"
            | "build" | "dist" | "softwaredistribution" | "软件" | "游戏"
            | "blobs" | "manifests" | "manifests-v2" | "metadata"
    )
}

fn scan_dir_priority(name: &str) -> i32 {
    let n = name.to_lowercase();
    let mut p = 0;
    for k in ["model", "ollama", "gguf", "huggingface", "llm", "download", "desktop", "ai", "模型", "下载"] {
        if n.contains(k) {
            p += 10;
        }
    }
    p
}

fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

fn sanitize_gguf_name(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            out.push(c);
        } else {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "imported".to_string() } else { out }
}

fn split_part_info(stem: &str) -> Option<(usize, usize, &str)> {
    let pos = stem.rfind("-of-")?;
    let total = stem[pos + 4..].parse::<usize>().ok()?;
    let before = &stem[..pos];
    let dash = before.rfind('-')?;
    let idx = before[dash + 1..].parse::<usize>().ok()?;
    Some((idx, total, &stem[..dash]))
}

fn unique_model_name(base: &str, used: &mut HashSet<String>) -> String {
    if !used.contains(base) {
        used.insert(base.to_string());
        return base.to_string();
    }
    let mut i = 2usize;
    loop {
        let c = format!("{base}-{i}");
        if !used.contains(&c) {
            used.insert(c.clone());
            return c;
        }
        i += 1;
    }
}

fn multipart_gguf_size(dir: &Path, file_name: &str, base: &str) -> u64 {
    let mut sum = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.eq_ignore_ascii_case(file_name) || (n.starts_with(base) && n.to_ascii_lowercase().ends_with(".gguf")) {
                if let Ok(m) = e.metadata() {
                    if m.is_file() {
                        sum = sum.saturating_add(m.len());
                    }
                }
            }
        }
    }
    if sum == 0 {
        std::fs::metadata(dir.join(file_name)).map(|m| m.len()).unwrap_or(0)
    } else {
        sum
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
}

fn is_fixed_or_removable_drive(letter: u8) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let path = format!("{}:\\", letter as char);
    let wide: Vec<u16> = std::ffi::OsStr::new(&path).encode_wide().chain(std::iter::once(0)).collect();
    match unsafe { GetDriveTypeW(wide.as_ptr()) } {
        2 | 3 => true, // removable or fixed
        _ => false,
    }
}

fn scan_disk(target: &Path, cancel: &Arc<AtomicBool>, mut report: impl FnMut(usize, &Path)) -> Vec<ScanEntry> {
    let target_s = target.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    let app_s = settings::app_dir().to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    let installed = target_installed_names(target);
    let mut entries: Vec<ScanEntry> = Vec::new();
    let mut used_gguf: HashSet<String> = installed.clone();
    let mut visited = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = Vec::new();
    for c in b'C'..=b'Z' {
        if !is_fixed_or_removable_drive(c) {
            continue;
        }
        let root = PathBuf::from(format!("{}:\\", c as char));
        if root.is_dir() {
            stack.push((root, 0));
        }
    }
    while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        visited += 1;
        if visited % 20 == 0 {
            report(visited, &dir);
        }
        let dir_s = dir.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
        if dir_s == app_s || dir_s.starts_with(&(app_s.clone() + "\\")) {
            continue;
        }
        let rd = match std::fs::read_dir(&dir) {
            Ok(x) => x,
            Err(_) => continue,
        };
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        for e in rd.flatten() {
            let ft = match e.file_type() {
                Ok(x) => x,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                dirs.push(e.path());
            } else if ft.is_file() {
                let fname = e.file_name();
                let s = fname.to_string_lossy();
                if s.to_ascii_lowercase().ends_with(".gguf") {
                    files.push(e.path());
                }
            }
        }
        let has_blobs = dir.join("blobs").is_dir();
        let has_v2 = dir.join("manifests-v2").is_dir();
        let has_v1 = dir.join("manifests").is_dir();
        if has_blobs && (has_v1 || has_v2) && dir_s != target_s && entries.len() < 400 {
            scan_store(&dir, &installed, &mut entries);
        }
        for f in files {
            if entries.len() >= 300 {
                break;
            }
            let fname = match f.file_name().and_then(|x| x.to_str()) {
                Some(x) => x.to_string(),
                None => continue,
            };
            let stem = match f.file_stem().and_then(|x| x.to_str()) {
                Some(x) => x.to_string(),
                None => continue,
            };
            let mut base: &str = &stem;
            let mut is_split = false;
            if let Some((idx, _total, b)) = split_part_info(&stem) {
                if idx != 1 {
                    continue;
                }
                base = b;
                is_split = true;
            }
            let base_name = sanitize_gguf_name(base);
            if base_name.is_empty() {
                continue;
            }
            let (name, state) = if installed.contains(&base_name) {
                (base_name.clone(), "exists")
            } else {
                (unique_model_name(&base_name, &mut used_gguf), "ready")
            };
            let size = if is_split {
                multipart_gguf_size(&f.parent().unwrap_or_else(|| Path::new(".")), &fname, base)
            } else {
                std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0)
            };
            entries.push(ScanEntry {
                name,
                kind: "gguf".to_string(),
                size,
                source: f.to_string_lossy().to_string(),
                store_root: PathBuf::new(),
                manifest_v2_rel: None,
                manifest_v1_rel: None,
                blob_dir: PathBuf::new(),
                digests: Vec::new(),
                gguf_path: f.clone(),
                state: state.to_string(),
                note: String::new(),
            });
        }
        if depth < 4 {
            dirs.sort_by_key(|d| scan_dir_priority(&d.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
            for d in dirs {
                if let Some(n) = d.file_name().and_then(|x| x.to_str()) {
                    if skip_scan_dir(n) {
                        continue;
                    }
                }
                stack.push((d, depth + 1));
            }
        }
    }
    entries.sort_by(|a, b| {
        let ka = if a.kind == "ollama" { 0 } else { 1 };
        let kb = if b.kind == "ollama" { 0 } else { 1 };
        ka.cmp(&kb).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lpDirectoryName: *const u16,
        lpFreeBytesAvailableToCaller: *mut u64,
        lpTotalNumberOfBytes: *mut u64,
        lpTotalNumberOfFreeBytes: *mut u64,
    ) -> i32;
}

fn free_space_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let mut cur = path;
    while !cur.exists() {
        match cur.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
            _ => break,
        }
    }
    let mut wide: Vec<u16> = cur.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut total_free) };
    if ok != 0 {
        Some(free)
    } else {
        None
    }
}

fn required_space_bytes(need: u64) -> u64 {
    need.saturating_mul(11) / 10
}

fn space_error_msg(en: bool, required: u64, free: u64) -> String {
    let release = required.saturating_sub(free);
    if en {
        format!(
            "Not enough disk space: need {} (including 10% margin), free {}, release at least {}",
            ollama::fmt_bytes(required),
            ollama::fmt_bytes(free),
            ollama::fmt_bytes(release)
        )
    } else {
        format!(
            "目标盘空间不足：需要 {}（含 10% 余量），可用 {}，还需释放 {}",
            ollama::fmt_bytes(required),
            ollama::fmt_bytes(free),
            ollama::fmt_bytes(release)
        )
    }
}

fn copy_file_with_progress(
    src: &Path,
    dst: &Path,
    done_bytes: &mut u64,
    total_bytes: u64,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(f32),
) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = PathBuf::from(format!("{}.part", dst.to_string_lossy()));
    let reader = std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let writer = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut reader = BufReader::with_capacity(4 * 1024 * 1024, reader);
    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, writer);
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(writer);
            let _ = std::fs::remove_file(&tmp);
            return Err("cancelled".to_string());
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(writer);
                let _ = std::fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = writer.write_all(&buf[..n]) {
            drop(writer);
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        *done_bytes = done_bytes.saturating_add(n as u64);
        let ratio = if total_bytes > 0 { (*done_bytes as f32 / total_bytes as f32).clamp(0.0, 1.0) } else { 0.0 };
        progress(ratio);
    }
    if let Err(e) = writer.flush() {
        drop(writer);
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    drop(writer);
    if dst.exists() {
        let _ = std::fs::remove_file(dst);
    }
    std::fs::rename(&tmp, dst).map_err(|e| e.to_string())?;
    Ok(())
}

fn copy_manifest_atomic(src: &Path, dst: &Path) -> Result<(), String> {
    let data = std::fs::read(src).map_err(|e| e.to_string())?;
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = PathBuf::from(format!("{}.part", dst.to_string_lossy()));
    std::fs::write(&tmp, &data).map_err(|e| e.to_string())?;
    if dst.exists() {
        let _ = std::fs::remove_file(dst);
    }
    std::fs::rename(&tmp, dst).map_err(|e| e.to_string())?;
    Ok(())
}

fn import_store_entry(entry: &ScanEntry, target: &Path, cancel: &Arc<AtomicBool>, en: bool, progress: &mut dyn FnMut(f32)) -> Result<(), String> {
    let mut needed: Vec<(PathBuf, PathBuf, u64)> = Vec::new();
    let mut total_bytes = 0u64;
    for d in &entry.digests {
        let bn = blob_name_of_digest(d);
        let src = entry.blob_dir.join(&bn);
        if !src.is_file() {
            return Err(format!("源模型缺少文件：{bn}"));
        }
        let src_len = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
        let dst = target.join("blobs").join(&bn);
        if dst.is_file() && std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(u64::MAX) == src_len {
            continue;
        }
        needed.push((src, dst, src_len));
        total_bytes = total_bytes.saturating_add(src_len);
    }
    if total_bytes > 0 {
        if let Some(free) = free_space_bytes(target) {
            let required = required_space_bytes(total_bytes);
            if free < required {
                return Err(space_error_msg(en, required, free));
            }
        }
    }
    std::fs::create_dir_all(target.join("blobs")).map_err(|e| e.to_string())?;
    let mut done = 0u64;
    for (src, dst, _len) in &needed {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        copy_file_with_progress(src, dst, &mut done, total_bytes, cancel, progress)?;
    }
    progress(1.0);
    let mut wrote_manifest = false;
    if let Some(rel) = &entry.manifest_v2_rel {
        let src = entry.store_root.join("manifests-v2").join(rel);
        if !src.is_file() {
            return Err(format!("源模型清单丢失：{}", src.display()));
        }
        copy_manifest_atomic(&src, &target.join("manifests-v2").join(rel))?;
        wrote_manifest = true;
    }
    if let Some(rel) = &entry.manifest_v1_rel {
        let src = entry.store_root.join("manifests").join(rel);
        if src.is_file() {
            let _ = copy_manifest_atomic(&src, &target.join("manifests").join(rel));
            wrote_manifest = true;
        }
    }
    if !wrote_manifest {
        return Err("源模型清单丢失".to_string());
    }
    Ok(())
}

fn start_scan_disk(ui: &AppWindow, state: &Arc<Mutex<AppState>>) {
    let (settings_clone, ui_weak, cancel) = {
        let mut st = lock(state);
        if st.dialog_busy || st.scan_scanning {
            return;
        }
        st.scan_items.clear();
        st.scan_scanning = true;
        st.dialog_busy = true;
        st.dialog_cancel.store(false, Ordering::Relaxed);
        let cancel = st.dialog_cancel.clone();
        let en = st.settings.en;
        ui.set_dialog_busy(true);
        ui.set_dialog_progress(0.0);
        ui.set_dialog_status(l(en, "正在扫描本机磁盘…", "Scanning local disks…").into());
        render_scan(ui, &st);
        (st.settings.clone(), ui.as_weak(), cancel)
    };
    let state_c = state.clone();
    thread::spawn(move || {
        let en = settings_clone.en;
        let target = PathBuf::from(settings_clone.effective_models_dir());
        let ui_weak2 = ui_weak.clone();
        let mut last_emit = Instant::now();
        let cancel_scan = cancel.clone();
        let entries = scan_disk(&target, &cancel, &mut |dirs: usize, path: &Path| {
            if last_emit.elapsed() > Duration::from_millis(180) {
                last_emit = Instant::now();
                let msg = if en {
                    format!("Scanning disks… {dirs} folders checked · {}", path.to_string_lossy())
                } else {
                    format!("正在扫描磁盘… 已检查 {dirs} 个文件夹 · {}", path.to_string_lossy())
                };
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ui.get_dialog_kind() == 6 && ui.get_scan_scanning() {
                            let cur = ui.get_dialog_status().to_string();
                            if !cur.contains("取消") && !cur.contains("Cancel") {
                                ui.set_dialog_status(msg.into());
                            }
                        }
                    }
                });
            }
        });
        let cancelled = cancel_scan.load(Ordering::Relaxed);
        post(ui_weak, state_c, move |ui, st, _| {
            let was_dialog = ui.get_dialog_kind() == 6;
            st.scan_scanning = false;
            st.dialog_busy = false;
            st.scan_items = entries;
            ui.set_dialog_busy(false);
            ui.set_dialog_progress(0.0);
            render_scan(ui, st);
            let en = st.settings.en;
            let count = st.scan_items.len();
            let msg = if cancelled {
                if en { format!("Scan stopped · {count} items found") } else { format!("扫描已停止 · 找到 {count} 项") }
            } else if count == 0 {
                l(en, "扫描完成：没有找到可导入的模型", "Scan complete: no importable models found").to_string()
            } else if en {
                format!("Scan complete · found {count} items")
            } else {
                format!("扫描完成 · 找到 {count} 项")
            };
            if was_dialog {
                ui.set_dialog_status(msg.into());
            }
        });
    });
}

fn start_scan_import(ui: &AppWindow, state: &Arc<Mutex<AppState>>, idx: usize) {
    let (entry, settings_clone, en, ui_weak, cancel) = {
        let mut st = lock(state);
        if st.dialog_busy || st.scan_scanning {
            return;
        }
        if idx >= st.scan_items.len() {
            return;
        }
        let state_str = st.scan_items[idx].state.clone();
        if state_str != "ready" && state_str != "error" {
            return;
        }
        st.dialog_busy = true;
        st.dialog_cancel.store(false, Ordering::Relaxed);
        st.scan_items[idx].state = "busy".to_string();
        st.scan_items[idx].note.clear();
        let en = st.settings.en;
        let entry = st.scan_items[idx].clone();
        let name = entry.name.clone();
        ui.set_dialog_busy(true);
        ui.set_dialog_progress(0.0);
        ui.set_dialog_status(l(en, &format!("正在导入 {name}…"), &format!("Importing {name}…")).into());
        render_scan(ui, &st);
        (entry, st.settings.clone(), en, ui.as_weak(), st.dialog_cancel.clone())
    };
    let state_c = state.clone();
    thread::spawn(move || {
        let target = PathBuf::from(settings_clone.effective_models_dir());
        let item_name = entry.name.clone();
        let ui_weak2 = ui_weak.clone();
        let mut last_emit = Instant::now();
        let mut progress_cb = |ratio: f32| {
            if last_emit.elapsed() > Duration::from_millis(140) || ratio >= 1.0 {
                last_emit = Instant::now();
                let msg = if en {
                    format!("Importing {item_name}… {:.0}%", ratio * 100.0)
                } else {
                    format!("正在导入 {item_name}… {:.0}%", ratio * 100.0)
                };
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ui.get_dialog_kind() == 6 {
                            ui.set_dialog_progress(ratio);
                            let cur = ui.get_dialog_status().to_string();
                            if !cur.contains("取消") && !cur.contains("Cancel") {
                                ui.set_dialog_status(msg.into());
                            }
                        }
                    }
                });
            }
        };
        let res: Result<(), String> = if entry.kind == "ollama" {
            import_store_entry(&entry, &target, &cancel, en, &mut progress_cb)
        } else {
            let path_s = entry.gguf_path.to_string_lossy().to_string();
            let need = entry.size;
            let free = free_space_bytes(&target);
            let mut pre_err: Option<String> = None;
            if let Some(f) = free {
                let required = required_space_bytes(need);
                if need > 0 && f < required {
                    pre_err = Some(space_error_msg(en, required, f));
                }
            }
            if let Some(e) = pre_err {
                Err(e)
            } else {
                import_gguf_cancellable(&settings_clone, &entry.name, &path_s, Some(&cancel))
            }
        };
        let snap = take_snapshot(&lock(&state_c).settings);
        post(ui_weak, state_c, move |ui, st, state_arc| {
            st.dialog_busy = false;
            ui.set_dialog_busy(false);
            ui.set_dialog_progress(0.0);
            apply_snapshot(ui, st, snap);
            let en = st.settings.en;
            let ok = res.is_ok();
            if idx < st.scan_items.len() {
                match &res {
                    Ok(()) => {
                        st.scan_items[idx].state = "done".to_string();
                        st.scan_items[idx].note.clear();
                    }
                    Err(e) if e == "cancelled" => {
                        st.scan_items[idx].state = "ready".to_string();
                        st.scan_items[idx].note = l(en, "已取消", "Cancelled").to_string();
                    }
                    Err(_) => {
                        st.scan_items[idx].state = "error".to_string();
                        st.scan_items[idx].note = l(en, "失败", "Failed").to_string();
                    }
                }
            }
            let status = match &res {
                Ok(()) => l(en, &format!("已导入：{}", entry.name), &format!("Imported {}", entry.name)).to_string(),
                Err(e) if e == "cancelled" => l(en, "已取消", "Cancelled").to_string(),
                Err(e) => format!("{}: {e}", l(en, "导入失败", "Import failed")),
            };
            ui.set_dialog_status(status.into());
            if ok {
                let name = entry.name.clone();
                ui.set_notice(l(en, &format!("已导入：{name}"), &format!("Imported {name}")).into());
                st.selected = name.clone();
                st.show = None;
                st.show_error.clear();
                st.show_req += 1;
                st.settings.last_model = name.clone();
                let _ = settings::save_settings(&st.settings);
                render_scan(ui, st);
                render_all(ui, st);
                refresh_async_soon(ui, &state_arc, false);
            } else {
                render_scan(ui, st);
            }
        });
    });
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn scan_disk_finds_models_with_clean_names() {
        let cancel = Arc::new(AtomicBool::new(false));
        let target = std::env::temp_dir().join("ollama-panel-scan-test-target-none");
        let entries = scan_disk(&target, &cancel, |_, _| {});
        let lines: Vec<String> = entries
            .iter()
            .map(|e| format!("{}|{}|{}|{}", e.kind, e.name, e.size, e.state))
            .collect();
        println!("SCAN_ENTRIES:\n{}", lines.join("\n"));
        let qwen = entries.iter().find(|e| e.kind == "ollama" && e.name == "qwen3:0.6b");
        assert!(qwen.is_some(), "qwen3:0.6b not found");
        assert!(qwen.unwrap().digests.len() >= 3);
        assert!(entries.iter().any(|e| e.kind == "gguf" && e.name.starts_with("huihui-qwen4-35b")));
        for e in &entries {
            assert!(!e.name.is_empty());
            assert!(!e.name.contains(' '), "name has space: {}", e.name);
            assert!(!e.name.contains('\\'), "name has backslash: {}", e.name);
            assert!(e.size > 0, "zero size for {}", e.name);
        }
    }

    #[test]
    fn target_installed_detects_existing_model() {
        let base = std::env::temp_dir().join("ollama-panel-scan-test-target-installed");
        let _ = std::fs::remove_dir_all(&base);
        let m = base.join("manifests-v2").join("ollama.com").join("library").join("qwen3").join("0.6b");
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        std::fs::write(&m, br#"{"config":{"digest":"sha256:abc","size":10},"layers":[]}"#).unwrap();
        let latest = base.join("manifests-v2").join("ollama.com").join("library").join("qwen3").join("latest");
        std::fs::write(&latest, br#"{"config":{"digest":"sha256:def","size":10},"layers":[]}"#).unwrap();
        let set = target_installed_names(&base);
        assert!(set.contains("qwen3:0.6b"));
        // :latest 同时收一份短名，磁盘上的 GGUF 文件名（如 qwen3-8b）靠它对上库里的模型
        assert!(set.contains("qwen3"));

        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn visible_caps_only_lists_supported() {
        let empty = BTreeMap::new();
        assert_eq!(visible_cap_indices([false, false, false], &empty), Vec::<usize>::new());
        assert_eq!(visible_cap_indices([true, false, true], &empty), vec![0, 2]);
        let mut ov = BTreeMap::new();
        ov.insert("tools".to_string(), true);
        assert_eq!(visible_cap_indices([true, false, false], &ov), vec![0, 1]);
    }
}


#[cfg(test)]
mod v12_tests {
    use super::*;

    #[test]
    fn param_bool_normalization() {
        for key in ["low_vram", "use_mlock", "use_mmap", "numa", "penalize_newline"] {
            assert_eq!(normalize_param_value(key, "true"), "1");
            assert_eq!(normalize_param_value(key, "TRUE"), "1");
            assert_eq!(normalize_param_value(key, " 1 "), "1");
            assert_eq!(normalize_param_value(key, "false"), "0");
            assert_eq!(normalize_param_value(key, "0"), "0");
        }
        // 数值参数原样保留（只去首尾空白）
        assert_eq!(normalize_param_value("num_ctx", " 8192 "), "8192");
        assert_eq!(normalize_param_value("temperature", "0.7"), "0.7");
        // 布尔参数收到非布尔值时也原样返回，由上层钳制/校验处理
        assert_eq!(normalize_param_value("numa", "maybe"), "maybe");
    }

    #[test]
    fn model_name_validation() {
        assert!(model_name_ok("qwen3:8b"));
        assert!(model_name_ok("my-model.q4_0"));
        assert!(model_name_ok("org/name:tag"));
        assert!(!model_name_ok(""));
        assert!(!model_name_ok("has space"));
        assert!(!model_name_ok("中文模型"));
        assert!(!model_name_ok("bad\\name"));
    }
}
