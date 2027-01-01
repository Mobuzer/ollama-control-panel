use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::net::{TcpListener, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    /// 配置文件 schema 版本。0 = 1.1.0 及更早（没有这个字段），2 = 1.2.0 起。
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub en: bool,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default)]
    pub ollama_exe: String,
    #[serde(default)]
    pub models_dir: String,
    #[serde(default)]
    pub start_desktop_window: bool,
    #[serde(default)]
    pub autostart: bool,
    /// 打开面板时自动在后台启动 Ollama（默认开）
    #[serde(default = "default_true")]
    pub auto_start_open: bool,
    /// 关闭面板时一并关闭 Ollama 服务（默认关）
    #[serde(default)]
    pub stop_engine_on_close: bool,
    /// 关闭窗口时最小化到系统托盘，而不是退出（默认开）
    #[serde(default = "default_true")]
    pub tray_on_close: bool,
    /// 深色主题（默认关）
    #[serde(default)]
    pub dark: bool,
    /// 引擎详细日志：给 Ollama 进程加 OLLAMA_DEBUG=1（默认关）
    #[serde(default)]
    pub debug_log: bool,
    #[serde(default)]
    pub lan: bool,
    #[serde(default)]
    pub download_dir: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub model_params: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub model_caps: BTreeMap<String, BTreeMap<String, bool>>,
    #[serde(default)]
    pub last_model: String,
    #[serde(default)]
    pub chat_model: String,
    /// 模型列表自定义排序（模型名，从前到后）
    #[serde(default)]
    pub model_order: Vec<String>,
    /// 模型列表排序模式：0 默认 / 1 名称 / 2 大小 / 3 修改时间 / 4 已加载优先 / 5 自定义
    #[serde(default)]
    pub model_sort: i32,
    /// 开机自启时直接最小化到托盘，不弹出面板窗口
    #[serde(default)]
    pub autostart_minimized: bool,
    /// 是否已经看过首次启动引导
    #[serde(default)]
    pub onboarded: bool,
    /// 是否已经确认过 AMD 版「ROCm 尚未实机验证」提示
    #[serde(default)]
    pub rocm_notice_ack: bool,
    /// 是否已经确认过「关闭窗口=最小化到托盘」提示
    #[serde(default)]
    pub tray_close_hint_ack: bool,
    /// 上次关闭时的窗口位置与大小（物理像素，0 表示未记录）
    #[serde(default)]
    pub win_x: i32,
    #[serde(default)]
    pub win_y: i32,
    #[serde(default)]
    pub win_w: i32,
    #[serde(default)]
    pub win_h: i32,
}

fn default_host() -> String {
    "http://127.0.0.1:11434".to_string()
}

fn default_true() -> bool {
    true
}

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            en: false,
            host: default_host(),
            ollama_exe: String::new(),
            models_dir: String::new(),
            start_desktop_window: false,
            autostart: false,
            auto_start_open: true,
            stop_engine_on_close: false,
            tray_on_close: true,
            dark: false,
            debug_log: false,
            lan: false,
            download_dir: String::new(),
            env: BTreeMap::new(),
            model_params: BTreeMap::new(),
            model_caps: BTreeMap::new(),
            last_model: String::new(),
            chat_model: String::new(),
            model_order: Vec::new(),
            model_sort: 0,
            autostart_minimized: false,
            onboarded: false,
            rocm_notice_ack: false,
            tray_close_hint_ack: false,
            win_x: 0,
            win_y: 0,
            win_w: 0,
            win_h: 0,
        }
    }
}

impl Settings {
    pub fn port(&self) -> u16 {
        self.host
            .rsplit(':')
            .next()
            .and_then(|s| s.trim_matches('/').parse::<u16>().ok())
            .unwrap_or(11434)
    }

    pub fn set_port(&mut self, port: u16) {
        self.host = format!("http://127.0.0.1:{port}");
    }

    pub fn effective_host(&self) -> String {
        self.host.trim_end_matches('/').to_string()
    }

    pub fn effective_models_dir(&self) -> String {
        if !self.models_dir.trim().is_empty() {
            return self.models_dir.trim().to_string();
        }
        // Portable by default: models live in <program folder>\models.
        app_dir().join("models").to_string_lossy().to_string()
    }

    pub fn effective_download_dir(&self) -> PathBuf {
        if !self.download_dir.trim().is_empty() {
            return PathBuf::from(self.download_dir.trim());
        }
        // Portable by default: update downloads live in <program folder>\downloads.
        app_dir().join("downloads")
    }

    /// Environment variables passed to the Ollama process.
    pub fn service_env(&self) -> BTreeMap<String, String> {
        let mut env = self.env.clone();
        let port = self.port();
        if self.lan {
            env.insert("OLLAMA_HOST".into(), format!("0.0.0.0:{port}"));
            env.insert("OLLAMA_ORIGINS".into(), "*".into());
        } else {
            env.insert("OLLAMA_HOST".into(), format!("127.0.0.1:{port}"));
            env.remove("OLLAMA_ORIGINS");
        }
        // Always point the service at the effective folder so inherited env vars
        // cannot silently redirect models outside the program folder.
        env.insert("OLLAMA_MODELS".into(), self.effective_models_dir());
        // 详细日志开关：不覆盖用户在环境变量里自己写的 OLLAMA_DEBUG
        if self.debug_log && !env.contains_key("OLLAMA_DEBUG") {
            env.insert("OLLAMA_DEBUG".into(), "1".into());
        }
        env
    }
}

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("OLLAMA_PANEL_DATA") {
        if !d.trim().is_empty() {
            let p = PathBuf::from(d);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    let candidate = app_dir().join("data");
    if fs::create_dir_all(&candidate).is_ok() {
        return candidate;
    }
    let fallback = std::env::var("APPDATA")
        .map(|d| PathBuf::from(d).join("OllamaControlPanel").join("data"))
        .unwrap_or_else(|_| PathBuf::from("data"));
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// 把旧版本写下的配置升级到当前 schema。每一步都只做增量、可重复执行。
pub fn migrate(mut s: Settings) -> Settings {
    let from = s.schema_version;
    if from < 2 {
        // v0 / v1 -> v2：
        // - host 统一成 http://... 形式（早期手填过裸 host:port）
        // - 两个 1.1 新增开关在 v0 里缺省，靠 serde default 已经是 true / false，这里无需改动
        let host = s.host.trim().to_string();
        if host.is_empty() {
            s.host = default_host();
        } else if !host.starts_with("http://") && !host.starts_with("https://") {
            s.host = format!("http://{host}");
        } else {
            s.host = host;
        }
        s.schema_version = 2;
    }
    if s.schema_version < SETTINGS_SCHEMA_VERSION {
        s.schema_version = SETTINGS_SCHEMA_VERSION;
    }
    s
}

pub fn load_settings() -> Settings {
    let path = settings_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        let raw = raw.trim_start_matches('\u{feff}');
        if let Ok(s) = serde_json::from_str::<Settings>(raw) {
            let from = s.schema_version;
            let s = migrate(s);
            if from < SETTINGS_SCHEMA_VERSION {
                // 迁移前留一份原始备份，之后保存时再写回新版本号
                let backup = data_dir().join(format!("settings.v{from}.bak.json"));
                if !backup.exists() {
                    let _ = fs::write(&backup, raw);
                }
                let _ = save_settings(&s);
                crate::logging::info(&format!(
                    "settings migrated v{from} -> v{} (backup: {})",
                    s.schema_version,
                    backup.display()
                ));
            }
            return s;
        }
    }
    Settings::default()
}

/// 只解析不落盘，用于导入配置时做校验。
pub fn parse_settings_text(raw: &str) -> Result<Settings, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    // 先确认这是本程序的配置，而不是随便一个 JSON（serde default 会把任意 JSON 变成全默认值）
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or_else(|| "not a settings object".to_string())?;
    let known = ["host", "models_dir", "en", "schema_version", "ollama_exe", "env"];
    if !known.iter().any(|k| obj.contains_key(*k)) {
        return Err("not a settings file".to_string());
    }
    let s: Settings = serde_json::from_value(value).map_err(|e| e.to_string())?;
    Ok(migrate(s))
}

/// 把当前配置原样导出为 JSON 文件。
pub fn export_settings(path: &Path) -> Result<(), String> {
    let mut s = load_settings();
    s.schema_version = SETTINGS_SCHEMA_VERSION;
    let json = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())?;
    crate::logging::info(&format!("settings exported to {}", path.display()));
    Ok(())
}

/// 找出环境变量里可能带凭据（key/token/密码、或 URL 里带 user@host）的键名，导出时提醒用户。
pub fn secret_env_keys(s: &Settings) -> Vec<String> {
    const NEEDLES: [&str; 6] = ["TOKEN", "KEY", "SECRET", "PASSWORD", "PASSWD", "AUTH"];
    let mut out: Vec<String> = Vec::new();
    for (k, v) in &s.env {
        let ku = k.to_ascii_uppercase();
        let url_cred = v
            .split("://")
            .nth(1)
            .map(|rest| rest.split('/').next().unwrap_or("").contains('@'))
            .unwrap_or(false);
        if NEEDLES.iter().any(|n| ku.contains(n)) || url_cred {
            out.push(k.clone());
        }
    }
    out.sort();
    out
}

/// 从文件读入并校验一份导出的配置（不落盘、不应用）。
pub fn import_settings_file(path: &Path) -> Result<Settings, String> {
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let s = parse_settings_text(&raw)?;
    crate::logging::info(&format!("settings imported from {}", path.display()));
    Ok(s)
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    let mut to_write = s.clone();
    if to_write.schema_version < SETTINGS_SCHEMA_VERSION {
        to_write.schema_version = SETTINGS_SCHEMA_VERSION;
    }
    let json = serde_json::to_string_pretty(&to_write).map_err(|e| e.to_string())?;
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    // Keep a plain-text ollama.env for compatibility with the legacy launcher / VBS.
    let mut lines = vec![
        "# Ollama 服务级环境变量。由 Ollama 控制面板写入。".to_string(),
        "# 改完必须重启 Ollama 才生效。".to_string(),
        String::new(),
    ];
    for (k, v) in s.service_env() {
        if !v.trim().is_empty() {
            lines.push(format!("{k}={v}"));
        }
    }
    let _ = fs::write(data_dir().join("ollama.env"), lines.join("\r\n") + "\r\n");
    Ok(())
}

pub fn find_exe_in_dir(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("ollama.exe");
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && e.file_name().to_string_lossy().eq_ignore_ascii_case("ollama.exe") {
                return Some(p);
            }
        }
    }
    None
}

pub fn find_engine_exe(settings: &Settings) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if !settings.ollama_exe.trim().is_empty() {
        let p = PathBuf::from(settings.ollama_exe.trim().trim_matches('"'));
        if p.is_file() {
            cands.push(p);
        } else if p.is_dir() {
            if let Some(exe) = find_exe_in_dir(&p) {
                cands.push(exe);
            }
        }
    }
    if let Ok(v) = std::env::var("OLLAMA_EXE") {
        let p = PathBuf::from(v.trim().trim_matches('"'));
        if p.is_file() {
            cands.push(p);
        } else if let Some(exe) = find_exe_in_dir(&p) {
            cands.push(exe);
        }
    }
    let dir = app_dir();
    if let Some(exe) = find_exe_in_dir(&dir.join("engine")) {
        cands.push(exe);
    }
    if let Some(exe) = find_exe_in_dir(&dir) {
        cands.push(exe);
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Local"));
    for base in [
        PathBuf::from(&local).join("Programs").join("Ollama"),
        PathBuf::from(r"C:\Program Files\Ollama"),
        PathBuf::from(r"C:\Program Files (x86)\Ollama"),
    ] {
        if let Some(exe) = find_exe_in_dir(&base) {
            cands.push(exe);
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for part in path.split(';') {
            let p = PathBuf::from(part.trim()).join("ollama.exe");
            if p.is_file() {
                cands.push(p);
            }
        }
    }
    cands.into_iter().next()
}

pub fn process_running(image: &str) -> bool {
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("IMAGENAME eq {image}"), "/FO", "CSV", "/NH"]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Ok(out) = cmd.output() {
        let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
        return s.contains(&image.to_lowercase());
    }
    false
}

// ---- 侧栏刷新用的短缓存 ----
// tasklist / netstat 每次调用要 50~150ms，而 render_service 会在轮询和每次点击后跑一遍；
// 以前每次重绘都要现起两个 tasklist + 一个 netstat，界面偶发卡顿。这里缓存 1.2 秒，
// 启动/停止动作会主动清缓存，所以不会影响“点完马上看到变化”。
const SIDEBAR_CACHE_TTL: Duration = Duration::from_millis(1200);
static PROC_CACHE: OnceLock<Mutex<std::collections::HashMap<String, (Instant, bool)>>> = OnceLock::new();
static PORT_CACHE: OnceLock<Mutex<Option<(Instant, u16, Option<(String, u32)>)>>> = OnceLock::new();

pub fn process_running_cached(image: &str) -> bool {
    let cache = PROC_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(g) = cache.lock() {
        if let Some((at, v)) = g.get(image) {
            if at.elapsed() < SIDEBAR_CACHE_TTL {
                return *v;
            }
        }
    }
    let v = process_running(image);
    if let Ok(mut g) = cache.lock() {
        g.insert(image.to_string(), (Instant::now(), v));
    }
    v
}

pub fn port_owner_cached(port: u16) -> Option<(String, u32)> {
    let cache = PORT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(g) = cache.lock() {
        if let Some((at, p, v)) = g.as_ref() {
            if *p == port && at.elapsed() < SIDEBAR_CACHE_TTL {
                return v.clone();
            }
        }
    }
    let v = port_owner(port);
    if let Ok(mut g) = cache.lock() {
        *g = Some((Instant::now(), port, v.clone()));
    }
    v
}

pub fn invalidate_proc_caches() {
    if let Some(c) = PROC_CACHE.get() {
        if let Ok(mut g) = c.lock() {
            g.clear();
        }
    }
    if let Some(c) = PORT_CACHE.get() {
        if let Ok(mut g) = c.lock() {
            *g = None;
        }
    }
}

/// 首次开窗用：只读缓存、绝不起进程；没有缓存返回 None（界面先画占位，后台预热完再刷）。
pub fn process_running_peek(image: &str) -> Option<bool> {
    let cache = PROC_CACHE.get()?;
    let g = cache.lock().ok()?;
    g.get(image).map(|(_, v)| *v)
}

/// `port_owner_cached` 的只读版：外层 None = 还没探测过，Some(v) = 缓存结果（v 可能是 None）。
pub fn port_owner_peek(port: u16) -> Option<Option<(String, u32)>> {
    let cache = PORT_CACHE.get()?;
    let g = cache.lock().ok()?;
    match g.as_ref() {
        Some((_, p, v)) if *p == port => Some(v.clone()),
        _ => None,
    }
}

/// 后台预热启动首屏要用到的进程 / 端口探测（结果写入缓存，不碰界面）。
pub fn prewarm_proc_probes(port: u16) {
    let running = process_running_cached("ollama.exe") || process_running_cached("ollama app.exe");
    if running {
        let _ = port_owner_cached(port);
    }
}

pub fn stop_ollama() {
    invalidate_proc_caches();
    crate::logging::info("stop_ollama: taskkill ollama app.exe / ollama.exe");
    for image in ["ollama app.exe", "ollama.exe"] {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/IM", image, "/T", "/F"]);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.output();
    }
    for _ in 0..10 {
        if !process_running("ollama.exe") && !process_running("ollama app.exe") {
            break;
        }
        thread::sleep(Duration::from_millis(300));
    }
    invalidate_proc_caches();
}

pub fn start_ollama(settings: &Settings) -> Result<(), String> {
    invalidate_proc_caches();
    let engine = find_engine_exe(settings).ok_or_else(|| {
        if settings.en { "ollama.exe not found; set its path in Settings".to_string() } else { "没找到 ollama.exe，请在设置里指定路径".to_string() }
    })?;
    let env_map = settings.service_env();
    let models_dir = settings.effective_models_dir();
    let _ = fs::create_dir_all(&models_dir);

    // Always run the headless `ollama serve` process with no console window.
    // Never launch `ollama app.exe`, which would bring its own desktop window.
    let mut cmd = Command::new(&engine);
    cmd.arg("serve");
    for (k, v) in &env_map {
        cmd.env(k, v);
    }
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(std::process::Stdio::null());
    // 引擎输出落盘到 data\logs\engine.log（带滚动），日志页直接读它
    let log_path = crate::logging::engine_log_path();
    match crate::logging::open_engine_log() {
        Some(mut f) => {
            let _ = std::io::Write::write_all(
                &mut f,
                format!(
                    "\n===== [{}] start `{} serve` | host={} | models={} =====\n",
                    crate::logging::now_text(),
                    engine.display(),
                    settings.effective_host(),
                    models_dir
                )
                .as_bytes(),
            );
            match f.try_clone() {
                Ok(f2) => {
                    cmd.stdout(std::process::Stdio::from(f));
                    cmd.stderr(std::process::Stdio::from(f2));
                }
                Err(_) => {
                    cmd.stdout(std::process::Stdio::from(f));
                    cmd.stderr(std::process::Stdio::null());
                }
            }
        }
        None => {
            cmd.stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
        }
    }
    match cmd.spawn() {
        Ok(child) => {
            crate::logging::info(&format!(
                "start_ollama: spawned `{} serve` pid={} host={} (log: {})",
                engine.display(),
                child.id(),
                settings.effective_host(),
                log_path.display()
            ));
            Ok(())
        }
        Err(e) => {
            crate::logging::error(&format!("start_ollama: spawn failed: {e}"));
            Err(if settings.en { format!("Failed to start: {e}") } else { format!("启动失败: {e}") })
        }
    }
}

pub fn wait_ollama(base: &str, secs: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        if crate::ollama::http_json(base, "GET", "/api/version", None).is_ok() {
            return true;
        }
        thread::sleep(Duration::from_millis(600));
    }
    false
}

pub fn restart_ollama(settings: &Settings) -> Result<(), String> {
    crate::logging::info(&format!(
        "restart_ollama: host={} models={}",
        settings.effective_host(),
        settings.effective_models_dir()
    ));
    stop_ollama();
    start_ollama(settings)?;
    if wait_ollama(&settings.effective_host(), 45) {
        crate::logging::info("restart_ollama: ready");
        Ok(())
    } else {
        crate::logging::error("restart_ollama: not ready within 45s");
        if settings.en {
            Err("Ollama did not become ready within 45s".to_string())
        } else {
            Err("45 秒内没有等到 Ollama 就绪".to_string())
        }
    }
}

/// 谁在监听这个端口？返回 (进程名, PID)。找不到返回 None。
pub fn port_owner(port: u16) -> Option<(String, u32)> {
    let mut cmd = Command::new("netstat");
    cmd.args(["-ano", "-p", "tcp"]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let suffix = format!(":{port}");
    let mut pid: Option<u32> = None;
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5
            && cols[0].eq_ignore_ascii_case("TCP")
            && cols[1].ends_with(&suffix)
            && cols[3].eq_ignore_ascii_case("LISTENING")
        {
            if let Ok(p) = cols[4].parse::<u32>() {
                pid = Some(p);
                break;
            }
        }
    }
    let pid = pid?;
    let image = process_image_of_pid(pid).unwrap_or_else(|| "unknown".to_string());
    Some((image, pid))
}

pub fn process_image_of_pid(pid: u32) -> Option<String> {
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().find(|l| !l.trim().is_empty())?;
    let name = first.trim().trim_start_matches('"').split('"').next()?.to_string();
    if name.is_empty() || name.contains("INFO") {
        None
    } else {
        Some(name)
    }
}

pub fn port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
        && TcpListener::bind(("0.0.0.0", port)).is_ok()
}

pub fn local_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Best-effort IPv4 address and prefix length for the active LAN adapter.
pub fn local_lan_info() -> (String, u8) {
    #[cfg(target_os = "windows")]
    {
        let ps = "Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | Sort-Object InterfaceMetric | Select-Object -First 1 IPAddress,PrefixLength | ConvertTo-Json -Compress";
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout);
            let text = text.trim().trim_start_matches('\u{feff}');
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
                if let Some(ip) = v.get("IPAddress").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                    let prefix = v.get("PrefixLength").and_then(|x| x.as_u64()).unwrap_or(24).clamp(0, 32) as u8;
                    return (ip.to_string(), prefix);
                }
            }
        }
    }
    (local_ip(), 24)
}

pub fn ipv4_network(ip: &str, prefix: u8) -> String {
    let parts: Vec<u8> = ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
    if parts.len() != 4 {
        return format!("{ip}/{prefix}");
    }
    let addr = u32::from_be_bytes([parts[0], parts[1], parts[2], parts[3]]);
    let prefix = prefix.min(32);
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    let net = addr & mask;
    let b = net.to_be_bytes();
    format!("{}.{}.{}.{}/{}", b[0], b[1], b[2], b[3], prefix)
}

fn startup_dir() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(|a| {
        PathBuf::from(a)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
    })
}

pub fn startup_shortcut_path() -> Option<PathBuf> {
    startup_dir().map(|d| d.join("Ollama控制面板.lnk"))
}

fn legacy_startup_shortcut_path() -> Option<PathBuf> {
    startup_dir().map(|d| d.join("Ollama.lnk"))
}

pub fn set_autostart(settings: &Settings) -> Result<(), String> {
    let lnk = startup_shortcut_path().ok_or_else(|| {
        if settings.en { "Startup folder not found".to_string() } else { "找不到启动文件夹".to_string() }
    })?;
    if let Some(legacy) = legacy_startup_shortcut_path() {
        if legacy.is_file() {
            let _ = fs::remove_file(&legacy);
        }
    }
    if !settings.autostart {
        if lnk.is_file() {
            fs::remove_file(&lnk).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let panel = std::env::current_exe().map_err(|e| e.to_string())?;
    let args = autostart_args(settings.autostart_minimized);
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='{}';$s.WorkingDirectory='{}';$s.WindowStyle=1;$s.Description='Ollama Control Panel';$s.Save()",
        ps_escape(&lnk.to_string_lossy()),
        ps_escape(&panel.to_string_lossy()),
        ps_escape(args),
        ps_escape(&panel.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default())
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// 开机自启快捷方式的启动参数：选了「启动时最小化到托盘」就带上 --minimized。
pub fn autostart_args(minimized: bool) -> &'static str {
    if minimized { "--minimized" } else { "" }
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

pub fn dir_stats(path: &Path) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut stack = vec![(path.to_path_buf(), 0u32)];
    while let Some((p, depth)) = stack.pop() {
        if depth > 12 || files > 100_000 {
            continue;
        }
        if let Ok(rd) = fs::read_dir(&p) {
            for e in rd.flatten() {
                if let Ok(meta) = e.metadata() {
                    if meta.is_dir() {
                        stack.push((e.path(), depth + 1));
                    } else if meta.is_file() {
                        bytes = bytes.saturating_add(meta.len());
                        files += 1;
                    }
                }
            }
        }
    }
    (bytes, files)
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let rd = fs::read_dir(src).map_err(|e| e.to_string())?;
    for e in rd.flatten() {
        let sp = e.path();
        let dp = dst.join(e.file_name());
        let meta = e.metadata().map_err(|x| x.to_string())?;
        if meta.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else if meta.is_file() {
            fs::copy(&sp, &dp).map_err(|x| format!("{}: {x}", sp.display()))?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_roundtrip() {
        let mut s = Settings::default();
        assert_eq!(s.port(), 11434);
        s.set_port(11500);
        assert_eq!(s.port(), 11500);
        assert_eq!(s.effective_host(), "http://127.0.0.1:11500");
    }

    #[test]
    fn ipv4_network_masks_host_bits() {
        assert_eq!(ipv4_network("192.168.1.77", 24), "192.168.1.0/24");
        assert_eq!(ipv4_network("10.1.2.3", 8), "10.0.0.0/8");
        assert_eq!(ipv4_network("bad", 24), "bad/24");
    }

    #[test]
    fn migrate_v0_settings() {
        let raw = r#"{"en":true,"host":"127.0.0.1:11434"}"#;
        let s = parse_settings_text(raw).expect("should parse");
        assert_eq!(s.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(s.host, "http://127.0.0.1:11434");
        assert!(s.auto_start_open, "auto_start_open must default to true");
        assert!(!s.stop_engine_on_close);
        assert!(s.en);
    }

    #[test]
    fn migrate_keeps_existing_host() {
        let raw = r#"{"schema_version":2,"host":"http://127.0.0.1:12000","auto_start_open":false}"#;
        let s = parse_settings_text(raw).unwrap();
        assert_eq!(s.host, "http://127.0.0.1:12000");
        assert!(!s.auto_start_open);
        assert_eq!(s.port(), 12000);
    }

    #[test]
    fn migrate_edge_cases_are_idempotent() {
        // 空 host 回默认
        let s = parse_settings_text(r#"{"schema_version":0,"host":"   "}"#).unwrap();
        assert_eq!(s.host, "http://127.0.0.1:11434");
        assert_eq!(s.schema_version, SETTINGS_SCHEMA_VERSION);
        // 裸 host:port 补 http:// 并去掉首尾空白
        let s1 = parse_settings_text(r#"{"host":" 192.168.1.9:11434 "}"#).unwrap();
        assert_eq!(s1.host, "http://192.168.1.9:11434");
        assert_eq!(s1.port(), 11434);
        // 重复迁移结果不变（幂等）
        let s2 = migrate(s1.clone());
        assert_eq!(s2.host, s1.host);
        assert_eq!(s2.schema_version, SETTINGS_SCHEMA_VERSION);
        // 已是 https:// 的地址保持原样
        let s3 = parse_settings_text(r#"{"host":"https://gpu-box.local:11500"}"#).unwrap();
        assert_eq!(s3.host, "https://gpu-box.local:11500");
        assert_eq!(s3.port(), 11500);
    }

    #[test]
    fn migrate_preserves_new_fields_and_ignores_unknown() {
        // 老配置（无 schema_version）升级时不能丢掉后来新增的字段、参数表与自定义排序，也不能因未知键报错
        let raw = r#"{
            "host": "127.0.0.1:11434",
            "rocm_notice_ack": true,
            "tray_close_hint_ack": true,
            "onboarded": true,
            "model_params": {"qwen3:8b": {"num_ctx": "4096"}},
            "model_order": ["b", "a"],
            "model_sort": 5,
            "unknown_future_key": {"x": 1}
        }"#;
        let s = parse_settings_text(raw).unwrap();
        assert!(s.rocm_notice_ack);
        assert!(s.tray_close_hint_ack);
        assert!(s.onboarded);
        assert_eq!(s.model_params["qwen3:8b"]["num_ctx"], "4096");
        assert_eq!(s.model_order, vec!["b".to_string(), "a".to_string()]);
        assert_eq!(s.model_sort, 5);
        assert_eq!(s.schema_version, SETTINGS_SCHEMA_VERSION);
        // 来自更高版本的配置不被降级改写版本号
        let future = parse_settings_text(r#"{"schema_version":99,"host":"http://127.0.0.1:11434"}"#).unwrap();
        assert_eq!(future.schema_version, 99);
    }

    #[test]
    fn import_rejects_unrelated_json() {
        assert!(parse_settings_text(r#"{"hello":"world"}"#).is_err());
        assert!(parse_settings_text("[1,2,3]").is_err());
        assert!(parse_settings_text("not json").is_err());
    }

    #[test]
    fn service_env_pins_models_dir_and_host() {
        let mut s = Settings::default();
        s.lan = false;
        s.env.insert("OLLAMA_DEBUG".into(), "1".into());
        let env = s.service_env();
        assert_eq!(env.get("OLLAMA_HOST").map(String::as_str), Some("127.0.0.1:11434"));
        assert!(env.contains_key("OLLAMA_MODELS"));
        assert_eq!(env.get("OLLAMA_DEBUG").map(String::as_str), Some("1"));
        s.lan = true;
        let env = s.service_env();
        assert_eq!(env.get("OLLAMA_HOST").map(String::as_str), Some("0.0.0.0:11434"));
        assert_eq!(env.get("OLLAMA_ORIGINS").map(String::as_str), Some("*"));
    }

    #[test]
    fn settings_json_roundtrip_has_schema_version() {
        let s = Settings::default();
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"schema_version\""));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.schema_version, SETTINGS_SCHEMA_VERSION);
    }

    #[test]
    fn notice_acks_default_off_and_survive_roundtrip() {
        // 老配置里没有这两个字段：默认都是 false（提示还会出现一次）
        let old = parse_settings_text(r#"{"schema_version":2,"host":"http://127.0.0.1:11434"}"#).unwrap();
        assert!(!old.rocm_notice_ack);
        assert!(!old.tray_close_hint_ack);
        // 确认后写 true，再读回来还是 true
        let mut s = Settings::default();
        s.rocm_notice_ack = true;
        s.tray_close_hint_ack = true;
        let back = parse_settings_text(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(back.rocm_notice_ack);
        assert!(back.tray_close_hint_ack);
    }

    #[test]
    fn tray_close_hint_defaults_to_asking_once() {
        // 托盘关闭默认开，且首次关闭必须提示（ack 默认 false）
        let s = Settings::default();
        assert!(s.tray_on_close);
        assert!(!s.tray_close_hint_ack);
    }
}

#[cfg(test)]
mod secret_tests {
    use super::*;

    #[test]
    fn flags_credential_like_env_only() {
        let mut s = Settings::default();
        s.env.insert("HTTP_PROXY".into(), "http://user:pass@127.0.0.1:7890".into());
        s.env.insert("HF_TOKEN".into(), "hf_xxx".into());
        s.env.insert("OLLAMA_HOST".into(), "127.0.0.1:11434".into());
        s.env.insert("MY_KEY".into(), "abc".into());
        let keys = secret_env_keys(&s);
        assert!(keys.contains(&"HTTP_PROXY".to_string()));
        assert!(keys.contains(&"HF_TOKEN".to_string()));
        assert!(keys.contains(&"MY_KEY".to_string()));
        assert!(!keys.contains(&"OLLAMA_HOST".to_string()));
    }

    #[test]
    fn plain_env_reports_nothing() {
        let mut s = Settings::default();
        s.env.insert("OLLAMA_HOST".into(), "127.0.0.1:11434".into());
        assert!(secret_env_keys(&s).is_empty());
    }
}
