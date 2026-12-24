use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::net::{TcpListener, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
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
}

fn default_host() -> String {
    "http://127.0.0.1:11434".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            en: false,
            host: default_host(),
            ollama_exe: String::new(),
            models_dir: String::new(),
            start_desktop_window: false,
            autostart: false,
            lan: false,
            download_dir: String::new(),
            env: BTreeMap::new(),
            model_params: BTreeMap::new(),
            model_caps: BTreeMap::new(),
            last_model: String::new(),
            chat_model: String::new(),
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

pub fn load_settings() -> Settings {
    let path = settings_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        let raw = raw.trim_start_matches('\u{feff}');
        if let Ok(mut s) = serde_json::from_str::<Settings>(raw) {
            if s.host.trim().is_empty() {
                s.host = default_host();
            }
            return s;
        }
    }
    Settings::default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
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

pub fn find_ollama_app_exe(engine: Option<&Path>) -> Option<PathBuf> {
    if let Some(exe) = engine {
        if let Some(dir) = exe.parent() {
            let app = dir.join("ollama app.exe");
            if app.is_file() {
                return Some(app);
            }
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Local"));
    for base in [
        PathBuf::from(&local).join("Programs").join("Ollama"),
        PathBuf::from(r"C:\Program Files\Ollama"),
        PathBuf::from(r"C:\Program Files (x86)\Ollama"),
    ] {
        let app = base.join("ollama app.exe");
        if app.is_file() {
            return Some(app);
        }
    }
    None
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

pub fn stop_ollama() {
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
}

pub fn start_ollama(settings: &Settings) -> Result<(), String> {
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
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd.spawn().map_err(|e| if settings.en { format!("Failed to start: {e}") } else { format!("启动失败: {e}") })?;
    Ok(())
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
    stop_ollama();
    start_ollama(settings)?;
    if wait_ollama(&settings.effective_host(), 45) {
        Ok(())
    } else if settings.en {
        Err("Ollama did not become ready within 45s".to_string())
    } else {
        Err("45 秒内没有等到 Ollama 就绪".to_string())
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
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='';$s.WorkingDirectory='{}';$s.WindowStyle=1;$s.Description='Ollama Control Panel';$s.Save()",
        ps_escape(&lnk.to_string_lossy()),
        ps_escape(&panel.to_string_lossy()),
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