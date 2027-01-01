#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod engine;
mod events;
mod i18n;
mod ollama;
mod settings;
mod sysinfo;
mod params;
mod scan;
mod update;

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

use params::*;
use scan::*;

use i18n::{chat_status, explain_error, l};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "windows")]
mod single_instance;
#[cfg(target_os = "windows")]
mod window_icon;
#[cfg(target_os = "windows")]
mod winpos;
#[cfg(target_os = "windows")]
mod tray;
mod logging;

struct Snap {
    online: bool,
    version: String,
    error: String,
    models: Vec<ollama::ModelInfo>,
    running: Vec<ollama::RunningInfo>,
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
    batch_busy: bool,
    checked: std::collections::BTreeSet<String>,
    rows: Vec<String>,
    pull_queue: Vec<String>,
}

/// 启动首屏探测（tasklist / netstat / nvidia-smi）是否已在后台预热完成。
/// 为 false 时渲染函数只看缓存、绝不起外部进程，保证窗口第一帧不被几百毫秒的探测卡住。
static PROBES_READY: AtomicBool = AtomicBool::new(false);

impl AppState {
    fn new(s: settings::Settings) -> Self {
        let sort_mode = s.model_sort.clamp(0, 5);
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
            sort_mode,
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
            batch_busy: false,
            checked: std::collections::BTreeSet::new(),
            rows: Vec::new(),
            pull_queue: Vec::new(),
            ram_hist: Vec::new(),
            gpu_hist: Vec::new(),
            last_hist_sample: std::time::Instant::now(),
        }
    }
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
                l(en, &format!("端口 {port} 已被占用（PID {pid}），请在「服务」页换一个端口"), &format!("Port {port} is in use (PID {pid}); choose another port on the Service page")).to_string()
            } else {
                l(en, &format!("端口 {port} 被 {image}（PID {pid}）占用，请在「服务」页换一个端口"), &format!("Port {port} is in use by {image} (PID {pid}); choose another port on the Service page")).to_string()
            }
        }
        None => l(en, fallback_zh, fallback_en).to_string(),
    }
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

fn selected_raw_params(st: &AppState) -> BTreeMap<String, String> {
    st.show.as_ref().map(parse_show_params).unwrap_or_default()
}

/// 运行中的模型 → 界面行（模型库侧栏与「服务」页共用）。
fn run_rows(st: &AppState, en: bool) -> Vec<RunRow> {
    st.running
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
        .collect()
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

    // 启动首屏：后台预热完成前只读缓存（不现起 tasklist / netstat / nvidia-smi），窗口先出来不卡；
    // 预热完成后 PROBES_READY 置真并主动再画一次侧栏与服务页。
    let stat = if PROBES_READY.load(Ordering::Relaxed) {
        sysinfo::system_stat()
    } else {
        sysinfo::system_stat_peek().unwrap_or_default()
    };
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
    sync_rows(ui.get_ram_hist(), st.ram_hist.clone(), |m| ui.set_ram_hist(m));
    sync_rows(ui.get_gpu_hist(), st.gpu_hist.clone(), |m| ui.set_gpu_hist(m));
    ui.set_ram_pct(ram_norm);
    ui.set_ram_text(
        if stat.ram_total_gb > 0.0 {
            format!("{:.1}/{:.1} GB", stat.ram_used_gb, stat.ram_total_gb)
        } else {
            "—".to_string()
        }
        .into(),
    );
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
            3 => l(en, "时间", "Time"),
            4 => l(en, "已载", "Loaded"),
            5 => l(en, "自定义", "Custom"),
            _ => l(en, "默认", "Default"),
        }
        .into(),
    );
    ui.set_model_count(format!("{}/{}", list.len(), st.models.len()).into());
    ui.set_batch_mode(st.batch_mode);
    ui.set_checked_count(st.checked.len() as i32);
    ui.set_custom_sort(st.sort_mode == 5);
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
    sync_rows(ui.get_models(), rows, |m| ui.set_models(m));

    sync_rows(ui.get_running(), run_rows(st, en), |m| ui.set_running(m));
}

/// 列表增量同步：每 5 秒轮询都会重画侧栏，以前每次都整张替换 ModelRc，
/// 模型一多就整列重建（行悬停高亮闪一下、滚动位置被拽回顶部）。
/// 行数没变就只改内容有变化的行；行数变了才整张换掉。
fn sync_rows<T: PartialEq + Clone + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    apply: impl FnOnce(ModelRc<T>),
) {
    if let Some(vm) = current.as_any().downcast_ref::<VecModel<T>>() {
        if vm.row_count() == rows.len() {
            for (i, r) in rows.into_iter().enumerate() {
                if vm.row_data(i).as_ref() != Some(&r) {
                    vm.set_row_data(i, r);
                }
            }
            return;
        }
    }
    apply(ModelRc::new(VecModel::from(rows)));
}

/// 开始下载（拉取）一个模型；结束后若状态里有排队中的名字则自动继续。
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
            b.modified_at
                .cmp(&a.modified_at)
                .then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        }),
        4 => list.sort_by(|a, b| {
            let la = is_loaded(&st.running, &a.name);
            let lb = is_loaded(&st.running, &b.name);
            lb.cmp(&la).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        }),
        5 => list.sort_by(|a, b| {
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
    if let Some(_s) = show.as_ref() {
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
    sync_rows(ui.get_sel_info(), info, |m| ui.set_sel_info(m));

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
    sync_rows(ui.get_caps(), caps, |m| ui.set_caps(m));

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
    sync_rows(ui.get_params(), rows, |m| ui.set_params(m));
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
    sync_rows(ui.get_chat_models(), sh, |m| ui.set_chat_models(m));
    ui.set_chat_model_index(idx as i32);
    ui.set_chat_busy(st.chat_busy);
    render_chat(ui, st);
}

fn chat_row(role: &str, content: &str) -> ChatMsg {
    ChatMsg {
        role: role.into(),
        content: content.into(),
        chars: content.chars().count() as i32,
    }
}

fn render_chat(ui: &AppWindow, st: &AppState) {
    // 流式输出时每 70ms 调一次。以前每次整表重建 VecModel：消息一多就会整列重排 + 滚动条跳。
    // 现在条数不变就只更新内容变了的那一行（流式期间通常就是最后一行）。
    let model = ui.get_chat_msgs();
    if let Some(vm) = model.as_any().downcast_ref::<VecModel<ChatMsg>>() {
        if vm.row_count() == st.chat.len() {
            for (i, (role, content)) in st.chat.iter().enumerate() {
                let same = match vm.row_data(i) {
                    Some(cur) => cur.role.as_str() == role.as_str() && cur.content.as_str() == content.as_str(),
                    None => false,
                };
                if !same {
                    vm.set_row_data(i, chat_row(role, content));
                }
            }
            return;
        }
    }
    let rows: Vec<ChatMsg> = st.chat.iter().map(|(role, content)| chat_row(role, content)).collect();
    ui.set_chat_msgs(ModelRc::new(VecModel::from(rows)));
}

fn render_service(ui: &AppWindow, st: &mut AppState) {
    let en = st.settings.en;
    let exe = settings::find_engine_exe(&st.settings)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| l(en, "未找到 ollama.exe", "ollama.exe not found"));
    let (running, owner) = if PROBES_READY.load(Ordering::Relaxed) {
        let running = settings::process_running_cached("ollama.exe") || settings::process_running_cached("ollama app.exe");
        let owner = if running { settings::port_owner_cached(st.settings.port()) } else { None };
        (running, owner)
    } else {
        let running = settings::process_running_peek("ollama.exe").unwrap_or(false)
            || settings::process_running_peek("ollama app.exe").unwrap_or(false);
        let owner = if running { settings::port_owner_peek(st.settings.port()).flatten() } else { None };
        (running, owner)
    };
    let pid_text = if running {
        match owner {
            Some((image, pid)) if image.to_ascii_lowercase().contains("ollama") => pid.to_string(),
            _ => "—".to_string(),
        }
    } else {
        "—".to_string()
    };
    ui.set_svc_version((if st.version.is_empty() { "—".to_string() } else { st.version.clone() }).into());
    ui.set_svc_base(st.settings.host.clone().into());
    ui.set_svc_exe(exe.into());
    ui.set_svc_pid(pid_text.into());
    ui.set_svc_task(st.svc_task.clone().into());
    ui.set_svc_busy(st.svc_busy);
    ui.set_autostart(st.settings.autostart);
    ui.set_auto_start_open(st.settings.auto_start_open);
    ui.set_stop_engine_on_close(st.settings.stop_engine_on_close);
    ui.set_start_desktop(st.settings.start_desktop_window);
    ui.set_svc_running(ModelRc::new(VecModel::from(run_rows(st, en))));
    ui.set_autostart_minimized(st.settings.autostart_minimized);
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
    ui.set_engine_edition(update::edition().into());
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
    // 已导入的条目也照常列出，只是右侧按钮变成「已导入」
    let rows: Vec<ScanRow> = st
        .scan_items
        .iter()
        .enumerate()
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
            let no_space = target_free.map(|f| !space_allows(e.size, f)).unwrap_or(false);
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
                "exists" => (l(en, "已导入", "Imported"), false, false, true, false),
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
    sync_rows(ui.get_scan_items(), rows, |m| ui.set_scan_items(m));
    let summary = if st.scan_scanning {
        l(en, "正在扫描磁盘…", "Scanning disks…").to_string()
    } else if st.scan_items.is_empty() {
        l(en, "未找到可导入的模型", "No importable models found").to_string()
    } else {
        let total = st.scan_items.len();
        let pending = st
            .scan_items
            .iter()
            .filter(|e| matches!(e.state.as_str(), "ready" | "error" | "busy"))
            .count();
        if pending == 0 {
            if en {
                format!("Found {total} items · all imported")
            } else {
                format!("找到 {total} 项 · 均已导入")
            }
        } else if en {
            format!("Found {total} items · {pending} to import")
        } else {
            format!("找到 {total} 项 · {pending} 项待导入")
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
    // 三个接口并发请求：以前串行，服务刚起来或机器慢时首屏要连等三轮；
    // 现在总耗时 ≈ 最慢的那一个（服务离线时两个列表请求一起秒失败，可忽略）。
    let host_ref = host.as_str();
    let (vr, models, running) = std::thread::scope(|sc| {
        let t_ver = sc.spawn(|| ollama::get_version(host_ref));
        let t_models = sc.spawn(|| ollama::list_models(host_ref));
        let t_running = sc.spawn(|| ollama::list_running(host_ref));
        let vr = t_ver.join().unwrap_or_else(|_| Err("snapshot thread panicked".to_string()));
        let models: Vec<ollama::ModelInfo> = t_models.join().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
        let running: Vec<ollama::RunningInfo> = t_running.join().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
        (vr, models, running)
    });
    // 快照本身用不到内存/显卡占用（那是 render_sidebar 每次刷新自己取的），这里不跑 nvidia-smi。
    match vr {
        Ok(version) => Snap { online: true, version, error: String::new(), models, running },
        Err(e) => Snap {
            online: false,
            version: String::new(),
            error: e,
            models: Vec::new(),
            running: Vec::new(),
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

/// 拉取中断（断网 / 服务端错误，非用户取消）后的重试计划：
/// 把失败的模型名放回队首（已在队列里就不重复插），返回「先拉谁 + 后面排谁」的完整顺序。
/// 调用方把它填回输入框，用户再点确认就能从断点继续把整条队列跑完。
pub(crate) fn pull_retry_plan(failed: &str, queue: &mut Vec<String>) -> Vec<String> {
    if !queue.iter().any(|n| n == failed) {
        queue.insert(0, failed.to_string());
    }
    queue.clone()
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

/// AMD 版：首次启动提示「ROCm 推理尚未在 AMD 实机验证，失败会回退 Vulkan/CPU」。
/// 确认或关闭后写入 settings.json 的 rocm_notice_ack，之后不再出现。
pub(crate) fn maybe_show_rocm_notice(ui: &AppWindow, state: &Arc<Mutex<AppState>>) {
    if update::edition() != "AMD" {
        return;
    }
    let need = {
        let st = lock(state);
        st.settings.onboarded && !st.settings.rocm_notice_ack
    };
    if !need || ui.get_dialog_kind() != 0 || ui.get_onboard_show() {
        return;
    }
    let hint_zh = "本版本是 AMD 版，但 AMD ROCm 推理还没有在 AMD 显卡实机上验证过。\n\n加载模型时如果 ROCm 不可用或出错，会自动回退到 Vulkan，再不行回退到 CPU——能跑，只是速度会慢一些，不会损坏模型和设置。\n\n如果用着正常，可以继续；如果遇到异常，把「日志」页连同显卡型号发给作者即可。";
    let hint_en = "This is the AMD build, but AMD ROCm inference has not been verified on real AMD hardware yet.\n\nWhen loading a model, if ROCm is unavailable or fails it will fall back to Vulkan, then to CPU — it still runs, just slower, and it will not damage models or settings.\n\nIf it works fine, keep using it; if you hit problems, share the Logs page and your GPU model with the author.";
    spawn_dialog_open(
        ui,
        state,
        8,
        "AMD ROCm 推理尚未实机验证",
        "AMD ROCm inference not verified on real hardware",
        hint_zh,
        hint_en,
        "",
        "",
        "",
        false,
    );
}

/// 首次「关闭窗口 ＝ 最小化到托盘」的发呆提示：在窗口里确认一次，确认后不再提示。
pub(crate) fn show_tray_close_hint(ui: &AppWindow, state: &Arc<Mutex<AppState>>) {
    if ui.get_dialog_kind() != 0 || ui.get_onboard_show() {
        return;
    }
    let hint_zh = "关闭窗口后，程序不会退出，而是最小化到右下角系统托盘继续运行（Ollama 服务也不会停）。\n\n恢复窗口：双击右下角托盘图标，或右键托盘图标 →「显示面板」。\n彻底退出：右键托盘图标 →「退出」。\n\n点「确认并最小化到托盘」会记住这个选择，以后不再提示；点「取消」留在当前窗口。";
    let hint_en = "Closing the window does not exit the app: it is minimized to the notification-area tray and keeps running (the Ollama service keeps running too).\n\nRestore the window: double-click the tray icon, or right-click it → \"Show panel\".\nQuit completely: right-click the tray icon → \"Exit\".\n\n\"Minimize to tray\" remembers this choice and will not ask again; \"Cancel\" keeps the window open.";
    spawn_dialog_open(
        ui,
        state,
        9,
        "关闭窗口将最小化到托盘继续运行",
        "Closing the window minimizes it to the tray",
        hint_zh,
        hint_en,
        "",
        "",
        "",
        false,
    );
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
    for (key, base_ctx, num_batch, base_predict, nz, ne, _dz, _de) in tier_defs {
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
    sync_rows(ui.get_recs(), rows, |m| ui.set_recs(m));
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
                    ui.set_notice(format!("{}: {}", l(en, "操作失败", "Failed"), explain_error(en, &e)).into());
                }
            }
        });
    });
}

/// 把当前窗口位置/大小写进 settings.json（仅在变化时落盘）。
fn save_window_geometry(state: &Arc<Mutex<AppState>>) {
    #[cfg(target_os = "windows")]
    if let Some((x, y, w, h)) = winpos::capture() {
        let mut st = lock(state);
        if st.settings.win_x != x
            || st.settings.win_y != y
            || st.settings.win_w != w
            || st.settings.win_h != h
        {
            st.settings.win_x = x;
            st.settings.win_y = y;
            st.settings.win_w = w;
            st.settings.win_h = h;
            let _ = settings::save_settings(&st.settings);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = state;
}

/// 按 settings.json 里记录的位置/大小恢复窗口（窗口创建后异步重试）。
fn restore_window_geometry(state: &Arc<Mutex<AppState>>) {
    #[cfg(target_os = "windows")]
    {
        let (x, y, w, h) = {
            let st = lock(state);
            (st.settings.win_x, st.settings.win_y, st.settings.win_w, st.settings.win_h)
        };
        if w > 0 && h > 0 {
            winpos::schedule_restore(x, y, w, h);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = state;
}

fn main() {
    // 开机自启且勾了“最小化到托盘”时，快捷方式会带 --minimized
    let minimized_arg = std::env::args().any(|a| a == "--minimized");
    // 单实例：已经有面板在跑，就把那个窗口叫到前台，这一份直接退出
    #[cfg(target_os = "windows")]
    let _instance_guard = match single_instance::acquire() {
        Some(g) => g,
        None => {
            if !minimized_arg {
                single_instance::focus_existing();
            }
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

    // 冷启动首帧：上面渲染时 PROBES_READY 仍是 false，只画缓存占位（不再同步起 tasklist/netstat/nvidia-smi）。
    // 这里起一个后台线程把这些探测预热进缓存，完成后立刻让界面用真实数据再刷一次。
    {
        let ui_weak = ui.as_weak();
        let state_c = state.clone();
        std::thread::spawn(move || {
            let port = lock(&state_c).settings.port();
            settings::prewarm_proc_probes(port);
            let _ = sysinfo::system_stat();
            PROBES_READY.store(true, Ordering::Relaxed);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    let mut st = lock(&state_c);
                    render_sidebar(&ui, &mut st);
                    render_service(&ui, &mut st);
                }
            });
        });
    }

    // 关闭面板时是否顺带关掉 Ollama 服务（默认保留服务在后台跑）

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

    // 首次启动引导（看完后写入 settings.json 的 onboarded，之后不再出现）
    ui.set_onboard_show(!lock(&state).settings.onboarded);
    // AMD 版：首次启动的 ROCm 未实机验证提示（引导看完后才弹）
    maybe_show_rocm_notice(&ui, &state);

    // 标题栏 / 任务栏缩略图的图标：用 exe 内嵌的应用图标（不是系统默认窗口图标）
    #[cfg(target_os = "windows")]
    window_icon::schedule(Rc::new(std::cell::Cell::new(0u32)));

    // refresh all

    // language toggle

    // tabs

    // search / sort

    // 批量选择 / 批量操作 / 自定义排序移动

    // select model

    // model actions

    // dialogs open

    // scan disk import

    // dialog browse

    // dialog cancel / confirm

    // caps and params

    // recommendation

    // chat

    // service


    // settings: port/exe/dir/lan/env

    // settings: engine debug log switch

    // settings: minimize to tray on close

    // settings: dark theme

    // settings: export / import configuration

    // logs

    // engine

    // panel self-update (user's own GitHub Releases channel)

    // 各页面 UI 事件（按页面拆在 events/ 下）
    events::bind_all(&ui, &state);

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
                                &format!("端口 {port} 被 {image}（PID {pid}）占用，无法自动启动 Ollama；请在「服务」页换一个端口"),
                                &format!("Port {port} is in use by {image} (PID {pid}); cannot auto-start Ollama. Choose another port on the Service page."),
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
                        let _ = ui.show();
                        ui.window().set_minimized(false);
                        restore_window_geometry(&state_w);
                        #[cfg(target_os = "windows")]
                        window_icon::schedule(Rc::new(std::cell::Cell::new(0u32)));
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
                        save_window_geometry(&state_w);
                        if stop {
                            settings::stop_ollama();
                        }
                        let _ = slint::quit_event_loop();
                    }
                }
            });
        }));
    }

    // 用事件循环的“直到主动 quit 才退出”模式：隐藏到托盘后进程和托盘图标都要继续活着。
    // （ui.run() 会在最后一个窗口隐藏时自动结束事件循环，导致点关闭直接退出、托盘图标也没了。）
    let start_hidden = minimized_arg && lock(&state).settings.tray_on_close;
    if start_hidden {
        logging::info("started minimized to tray (--minimized)");
    } else {
        if let Err(e) = ui.show() {
            logging::error(&format!("Slint show failed: {e:?}"));
        }
        restore_window_geometry(&state);
    }
    let run_res = slint::run_event_loop_until_quit();
    save_window_geometry(&state);
    let _ = ui.hide();
    logging::mark_session_clean();
    logging::info(&format!("panel exiting (run_res={})", if run_res.is_ok() { "ok" } else { "err" }));
    if run_res.is_err() {
        logging::error("Slint event loop failed");
    }
}

#[cfg(test)]
mod retry_plan_tests {
    use super::*;

    #[test]
    fn retry_plan_puts_failed_model_first() {
        let mut q = vec!["llama3:8b".to_string(), "qwen3:0.6b".to_string()];
        let plan = pull_retry_plan("deepseek-r1:7b", &mut q);
        assert_eq!(plan, vec!["deepseek-r1:7b", "llama3:8b", "qwen3:0.6b"]);
        assert_eq!(q.len(), 3);
    }

    #[test]
    fn retry_plan_does_not_duplicate_existing_entry() {
        let mut q = vec!["qwen3:0.6b".to_string(), "llama3:8b".to_string()];
        let plan = pull_retry_plan("qwen3:0.6b", &mut q);
        assert_eq!(plan, vec!["qwen3:0.6b", "llama3:8b"]);
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn retry_plan_keeps_rest_of_queue_intact() {
        let mut q: Vec<String> = Vec::new();
        let plan = pull_retry_plan("qwen3:0.6b", &mut q);
        assert_eq!(plan, vec!["qwen3:0.6b"]);
    }
}
