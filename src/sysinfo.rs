use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, Default)]
pub struct GpuStat {
    pub name: String,
    pub used_mb: u64,
    pub total_mb: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SystemStat {
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub commit_limit_gb: f64,
    pub commit_avail_gb: f64,
    pub gpu_name: String,
    pub gpu_used_mb: u64,
    pub gpu_total_mb: u64,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(target_os = "windows")]
extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
}

pub fn ram_gb() -> (f64, f64) {
    ram_and_commit_gb().0
}

/// Returns ((used_phys, total_phys), (commit_limit, commit_available)).
/// The page-file fields of MEMORYSTATUSEX are the system-wide commit limit and
/// available commit charge (physical memory plus page file), not file sizes.
pub fn ram_and_commit_gb() -> ((f64, f64), (f64, f64)) {
    #[cfg(target_os = "windows")]
    unsafe {
        let mut m = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if GlobalMemoryStatusEx(&mut m) != 0 {
            const GB: f64 = 1024.0 * 1024.0 * 1024.0;
            let total = m.ull_total_phys as f64 / GB;
            let free = m.ull_avail_phys as f64 / GB;
            let commit_limit = m.ull_total_page_file as f64 / GB;
            let commit_avail = m.ull_avail_page_file as f64 / GB;
            return (
                ((total - free).max(0.0), total.max(0.0)),
                (commit_limit.max(0.0), commit_avail.max(0.0)),
            );
        }
    }
    ((0.0, 0.0), (0.0, 0.0))
}

fn nvidia_smi() -> Option<GpuStat> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.used,memory.total",
        "--format=csv,noheader,nounits",
    ]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.len() < 3 {
        return None;
    }
    Some(GpuStat {
        name: parts[0].to_string(),
        used_mb: parts[1].parse::<u64>().unwrap_or(0),
        total_mb: parts[2].parse::<u64>().unwrap_or(0),
    })
}

fn gpu_name_wmi() -> String {
    static CACHE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some(v) = guard.as_ref() {
            return v.clone();
        }
    }
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Get-CimInstance Win32_VideoController | Select-Object -First 1 -ExpandProperty Name",
    ]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let name = cmd
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(name.clone());
    }
    name
}

static STAT_CACHE: OnceLock<Mutex<Option<(Instant, SystemStat)>>> = OnceLock::new();

pub fn system_stat() -> SystemStat {
    let cache = STAT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, data)) = guard.as_ref() {
            if at.elapsed() < Duration::from_millis(1800) {
                return data.clone();
            }
        }
    }
    let ((ram_used, ram_total), (commit_limit, commit_avail)) = ram_and_commit_gb();
    let gpu = nvidia_smi();
    let data = if let Some(g) = gpu {
        SystemStat {
            ram_used_gb: ram_used,
            ram_total_gb: ram_total,
            commit_limit_gb: commit_limit,
            commit_avail_gb: commit_avail,
            gpu_name: g.name,
            gpu_used_mb: g.used_mb,
            gpu_total_mb: g.total_mb,
        }
    } else {
        SystemStat {
            ram_used_gb: ram_used,
            ram_total_gb: ram_total,
            commit_limit_gb: commit_limit,
            commit_avail_gb: commit_avail,
            gpu_name: gpu_name_wmi(),
            gpu_used_mb: 0,
            gpu_total_mb: 0,
        }
    };
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), data.clone()));
    }
    data
}

pub fn ollama_log_dir() -> std::path::PathBuf {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    std::path::PathBuf::from(local).join("Ollama")
}

pub fn read_tail(path: &std::path::Path, max_bytes: u64) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf).to_string();
    if start > 0 {
        // Drop the first partial line.
        if let Some(pos) = s.find('\n') {
            return Some(s[pos + 1..].to_string());
        }
    }
    Some(s)
}

pub fn read_logs() -> (String, String) {
    let dir = ollama_log_dir();
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.ends_with(".log") {
                    let modified = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    files.push((name, p));
                    let _ = modified;
                }
            }
        }
    }
    files.sort_by_key(|(name, _)| {
        if name == "server.log" {
            0
        } else if name == "app.log" {
            1
        } else {
            2
        }
    });
    if files.is_empty() {
        return (dir.to_string_lossy().to_string(), "未找到 Ollama 日志文件（server.log / app.log）。".into());
    }
    let mut out = String::new();
    for (name, p) in files.iter().take(4) {
        if let Some(txt) = read_tail(p, 48 * 1024) {
            out.push_str(&format!("===== {} =====\n", name));
            out.push_str(&txt);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push('\n');
        }
    }
    if out.trim().is_empty() {
        out = "日志文件为空。".into();
    }
    (dir.to_string_lossy().to_string(), out)
}

pub fn open_folder(path: &str) {
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(path);
    let _ = cmd.spawn();
}

pub fn open_url(url: &str) {
    let mut cmd = Command::new("cmd");
    cmd.args(["/C", "start", "", url]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.spawn();
}