//! 模型参数 / 上下文 / 能力标记的纯计算（不碰 UI 与全局状态）。

use crate::{ollama, settings, sysinfo};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) struct ParamDef {
    pub(crate) key: &'static str,
    pub(crate) zh: &'static str,
    pub(crate) en: &'static str,
    pub(crate) def: &'static str,
    pub(crate) desc_zh: &'static str,
    pub(crate) desc_en: &'static str,
    pub(crate) reload: bool,
}

#[derive(Clone)]
pub(crate) struct ContextInfo {
    pub(crate) native: Option<u64>,
    pub(crate) modelfile: Option<u64>,
    pub(crate) env: Option<u64>,
    pub(crate) cap: u64,
    pub(crate) source_zh: String,
    pub(crate) source_en: String,
}

pub(crate) fn param_schema() -> Vec<ParamDef> {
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

pub(crate) fn model_name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c))
}

pub(crate) fn parse_show_params(show: &Value) -> BTreeMap<String, String> {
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

pub(crate) fn context_info(show: Option<&Value>, settings: &settings::Settings) -> ContextInfo {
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

pub(crate) fn json_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_i64().filter(|x| *x > 0).map(|x| x as u64))
}

pub(crate) fn model_meta_u64(obj: &serde_json::Map<String, Value>, arch: &str, suffix: &str) -> Option<u64> {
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
#[allow(dead_code)] // layers/heads_kv/key_dim/value_dim 仅单测断言使用
pub(crate) struct KvSpec {
    pub(crate) blocks: u64,
    pub(crate) layers: u64,
    pub(crate) heads_kv: u64,
    pub(crate) key_dim: u64,
    pub(crate) value_dim: u64,
    pub(crate) per_token_bytes: f64,
}

pub(crate) fn kv_spec(show: Option<&Value>, kv_prec: &str) -> KvSpec {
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

pub(crate) struct HwLimit {
    pub(crate) usable_gb: f64,
    pub(crate) ram_avail_gb: f64,
    pub(crate) commit_avail_gb: f64,
    pub(crate) weights_gb: f64,
    pub(crate) per_ctx_gb: f64,
    pub(crate) ctx_max: u64,
    pub(crate) model_fits: bool,
    pub(crate) kv: KvSpec,
}

pub(crate) fn hw_ctx_limit(show: Option<&Value>, model_size_bytes: u64, ci: &ContextInfo, settings: &settings::Settings, stat: &sysinfo::SystemStat) -> HwLimit {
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

pub(crate) fn ctx_short(n: u64) -> String {
    if n >= 1024 && n % 1024 == 0 {
        format!("{}K", n / 1024)
    } else {
        n.to_string()
    }
}

pub(crate) fn normalize_param_value(key: &str, raw: &str) -> String {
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

pub(crate) fn param_original(def: &ParamDef, raw: &BTreeMap<String, String>, ci: &ContextInfo) -> String {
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

/// 保存上下文参数前的拦截结果。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NumCtxReject {
    /// 当前硬件可用内存装不下（cap == 0）
    NoMemory,
    /// 超出当前硬件允许的上限
    OutOfRange { n: u64, cap: u64 },
}

/// 校验用户输入并准备保存的 num_ctx：小于 512 或超过硬件上限一律拒绝保存。
/// 非数字输入不在这里拦（与旧行为一致：原样展示，模型侧再兜底）。
pub(crate) fn check_num_ctx_save(raw: &str, model_fits: bool, ctx_max: u64) -> Result<(), NumCtxReject> {
    let Ok(n) = raw.trim().parse::<u64>() else {
        return Ok(());
    };
    let cap = if model_fits && ctx_max >= 512 { ctx_max } else { 0 };
    if n < 512 || n > cap {
        if cap == 0 {
            Err(NumCtxReject::NoMemory)
        } else {
            Err(NumCtxReject::OutOfRange { n, cap })
        }
    } else {
        Ok(())
    }
}

pub(crate) fn auto_caps(show: Option<&Value>, model: Option<&ollama::ModelInfo>) -> [bool; 3] {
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
pub(crate) fn visible_cap_indices(base: [bool; 3], overrides: &BTreeMap<String, bool>) -> Vec<usize> {
    const KEYS: [&str; 3] = ["vision", "tools", "thinking"];
    (0..3)
        .filter(|&i| base[i] || overrides.get(KEYS[i]) == Some(&true))
        .collect()
}

pub(crate) fn model_by_name<'a>(models: &'a [ollama::ModelInfo], name: &str) -> Option<&'a ollama::ModelInfo> {
    models.iter().find(|m| m.name == name)
}

pub(crate) fn is_loaded(running: &[ollama::RunningInfo], name: &str) -> bool {
    running.iter().any(|r| r.name == name)
}

// ---------- 单元测试 ----------
#[cfg(test)]
mod tests {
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

    #[test]
    fn kv_spec_math() {
        let show: Value = serde_json::from_str(r#"{
            "model_info": {
                "general.architecture": "llama",
                "llama.block_count": 4,
                "llama.attention.head_count": 8,
                "llama.attention.head_count_kv": 2,
                "llama.embedding_length": 512,
                "llama.attention.key_length": 64,
                "llama.attention.value_length": 64
            }
        }"#).unwrap();
        let f16 = kv_spec(Some(&show), "f16");
        assert_eq!((f16.blocks, f16.layers, f16.heads_kv, f16.key_dim, f16.value_dim), (4, 4,2, 64, 64));
        assert!((f16.per_token_bytes - 2048.0).abs() < 1e-6);
        let q8 = kv_spec(Some(&show), " Q8_0 ");
        assert!((q8.per_token_bytes - 1024.0).abs() < 1e-6);
        let q4 = kv_spec(Some(&show), "q4_0");
        assert!((q4.per_token_bytes - 512.0).abs() < 1e-6);

        // 缺省：32 层、8 头、128 维、f16
        let d = kv_spec(None, "f16");
        assert_eq!((d.blocks, d.layers, d.heads_kv, d.key_dim, d.value_dim), (32, 32, 8, 128, 128));
        assert!((d.per_token_bytes - 131072.0).abs() < 1e-6);

        // GQA + full_attention_interval：层数按间隔折算
        let gqa: Value = serde_json::from_str(r#"{
            "model_info": {
                "general.architecture": "qwen3",
                "qwen3.block_count": 8,
                "qwen3.full_attention_interval": 4,
                "qwen3.attention.head_count": 16,
                "qwen3.attention.head_count_kv": 4,
                "qwen3.embedding_length": 1024
            }
        }"#).unwrap();
        let k = kv_spec(Some(&gqa), "f16");
        // layers = ceil(8/4) = 2；key_dim 派生 = ceil(1024/16) = 64，value 同 key
        assert_eq!((k.blocks, k.layers, k.heads_kv, k.key_dim, k.value_dim), (8, 2, 4, 64, 64));
        assert!((k.per_token_bytes - 2.0 * 4.0 * 128.0 * 2.0).abs() < 1e-6);
    }

    #[test]
    fn param_original_clamps_context() {
        let ci = ContextInfo {
            native: Some(8192),
            modelfile: None,
            env: None,
            cap: 8192,
            source_zh: String::new(),
            source_en: String::new(),
        };
        let schema = param_schema();
        let ctx = schema.iter().find(|d| d.key == "num_ctx").unwrap();
        let temp = schema.iter().find(|d| d.key == "temperature").unwrap();
        let mmap = schema.iter().find(|d| d.key == "use_mmap").unwrap();

        let mut raw = BTreeMap::new();
        // 缺省 = 8192
        assert_eq!(param_original(ctx, &raw, &ci), "8192");
        // 超上限钳到 cap
        raw.insert("num_ctx".to_string(), "16384".to_string());
        assert_eq!(param_original(ctx, &raw, &ci), "8192");
        // 合法值保留
        raw.insert("num_ctx".to_string(), "4096".to_string());
        assert_eq!(param_original(ctx, &raw, &ci), "4096");
        // 0 / 非数字回退默认
        raw.insert("num_ctx".to_string(), "0".to_string());
        assert_eq!(param_original(ctx, &raw, &ci), "8192");
        raw.insert("num_ctx".to_string(), "abc".to_string());
        assert_eq!(param_original(ctx, &raw, &ci), "8192");

        // 普通参数：缺省用 def，布尔值归一
        let mut raw2 = BTreeMap::new();
        assert_eq!(param_original(temp, &raw2, &ci), "0.8");
        assert_eq!(param_original(mmap, &raw2, &ci), "1");
        raw2.insert("use_mmap".to_string(), "true".to_string());
        assert_eq!(param_original(mmap, &raw2, &ci), "1");
        raw2.insert("use_mmap".to_string(), "false".to_string());
        assert_eq!(param_original(mmap, &raw2, &ci), "0");
        raw2.insert("temperature".to_string(), " 1.15 ".to_string());
        assert_eq!(param_original(temp, &raw2, &ci), "1.15");
    }

    #[test]
    fn num_ctx_save_boundaries() {
        // 正常范围：512 ~ 硬件上限（含两端）都放行
        assert_eq!(check_num_ctx_save("512", true, 8192), Ok(()));
        assert_eq!(check_num_ctx_save("8192", true, 8192), Ok(()));
        assert_eq!(check_num_ctx_save(" 4096 ", true, 8192), Ok(()));
        // 低于下限 / 超过上限（只多 1）拒绝保存，并回报上限值
        assert_eq!(check_num_ctx_save("511", true, 8192), Err(NumCtxReject::OutOfRange { n: 511, cap: 8192 }));
        assert_eq!(check_num_ctx_save("0", true, 8192), Err(NumCtxReject::OutOfRange { n: 0, cap: 8192 }));
        assert_eq!(check_num_ctx_save("8193", true, 8192), Err(NumCtxReject::OutOfRange { n: 8193, cap: 8192 }));
        // 模型装不下 / 上限本身低于 512：一律按内存不足拒绝
        assert_eq!(check_num_ctx_save("4096", false, 8192), Err(NumCtxReject::NoMemory));
        assert_eq!(check_num_ctx_save("4096", true, 511), Err(NumCtxReject::NoMemory));
        // 非数字不在这里拦（沿用旧行为）
        assert_eq!(check_num_ctx_save("abc", true, 8192), Ok(()));
        assert_eq!(check_num_ctx_save("", true, 8192), Ok(()));
        // 超大数字也不 panic、按超限拒绝
        assert_eq!(
            check_num_ctx_save("18446744073709551615", true, 8192),
            Err(NumCtxReject::OutOfRange { n: u64::MAX, cap: 8192 })
        );
    }
}
