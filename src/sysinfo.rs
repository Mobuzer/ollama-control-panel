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

/// 只看缓存的内存 / 显卡占用，绝不现跑 nvidia-smi / PowerShell。
/// 首帧占位与“后台预热完再刷”用；缓存超过 10 秒也当作过期返回 None。
pub fn system_stat_peek() -> Option<SystemStat> {
    let cache = STAT_CACHE.get()?;
    let g = cache.lock().ok()?;
    g.as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(10))
        .map(|(_, d)| d.clone())
}

pub fn system_stat() -> SystemStat {
    let cache = STAT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, data)) = guard.as_ref() {
            if at.elapsed() < Duration::from_millis(1800) {
                return data.clone();
            }
        }
    }
    let ((ram_used, ram_total), (_commit_limit, commit_avail)) = ram_and_commit_gb();
    let gpu = nvidia_smi();
    let data = if let Some(g) = gpu {
        SystemStat {
            ram_used_gb: ram_used,
            ram_total_gb: ram_total,
            commit_avail_gb: commit_avail,
            gpu_name: g.name,
            gpu_used_mb: g.used_mb,
            gpu_total_mb: g.total_mb,
        }
    } else {
        SystemStat {
            ram_used_gb: ram_used,
            ram_total_gb: ram_total,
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

/// 去掉 Ollama 每次 API 轮询产生的 `[GIN] ... GET "/api/ps"` 访问日志行，返回 (过滤后文本, 隐藏行数)。
pub fn strip_access_log(txt: &str) -> (String, usize) {
    let mut out = String::with_capacity(txt.len());
    let mut hidden = 0usize;
    for line in txt.lines() {
        if line.trim_start().starts_with("[GIN]") {
            hidden += 1;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, hidden)
}

/// `verbose = true`（打开了「引擎详细日志」）时保留全部引擎输出，否则隐藏 [GIN] 请求行。
pub fn read_logs(en: bool, verbose: bool) -> (String, String) {
    let dir = crate::logging::log_dir();
    let mut entries: Vec<(String, std::path::PathBuf, u8)> = Vec::new();

    // 1) 本面板写下的日志：引擎输出（engine*.log）优先，其次面板动作（panel.log），再是崩溃记录
    for (name, rank) in [
        ("engine.log", 0u8),
        ("engine.prev.log", 1),
        ("panel.log", 2),
        ("panel.prev.log", 3),
    ] {
        let p = dir.join(name);
        if p.is_file() {
            entries.push((name.to_string(), p, rank));
        }
    }
    if let Ok(rd) = fs::read_dir(&dir) {
        let mut crashes: Vec<(String, std::path::PathBuf)> = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("crash-") && name.ends_with(".log") {
                crashes.push((name, e.path()));
            }
        }
        crashes.sort_by(|a, b| b.0.cmp(&a.0));
        for (name, p) in crashes.into_iter().take(3) {
            entries.push((name, p, 4));
        }
    }

    // 2) 旧版 Ollama 自己的日志目录（%LOCALAPPDATA%\Ollama\server.log / app.log），如果存在也带上
    let legacy = ollama_log_dir();
    if let Ok(rd) = fs::read_dir(&legacy) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.ends_with(".log") {
                    entries.push((format!("ollama\\{name}"), p, 5));
                }
            }
        }
    }

    let meta = format!("{}  ({} file(s))", dir.display(), entries.len());
    if entries.is_empty() {
        let msg = if en {
            "No log entries yet.\nEngine output is written to data\\logs\\engine.log, panel actions to data\\logs\\panel.log."
        } else {
            "还没有日志。\n引擎输出会写到 data\\logs\\engine.log，面板动作写到 data\\logs\\panel.log。"
        };
        return (meta, msg.into());
    }
    entries.sort_by_key(|(_, _, rank)| *rank);

    let mut out = String::new();
    let mut hidden_gin = 0usize;
    for (name, p, _) in entries.iter().take(6) {
        if let Some(txt) = read_tail(p, 48 * 1024) {
            let txt = txt.trim_end_matches(['\r', '\n']);
            out.push_str(&format!("===== {} =====\n", name));
            // 引擎日志里大量 [GIN] 请求行只在“详细日志”模式显示，平时折叠掉，免得把真正的错误淹了
            if !verbose && name.starts_with("engine") {
                let (filtered, n) = strip_access_log(txt);
                hidden_gin += n;
                out.push_str(filtered.trim_end_matches('\n'));
            } else {
                out.push_str(txt);
            }
            out.push_str("\n\n");
        }
    }
    if hidden_gin > 0 {
        if en {
            out.push_str(&format!(
                "… {} Ollama request access-log lines ([GIN]) hidden; enable \"Detailed engine log\" on the Logs page to show them.\n",
                hidden_gin
            ));
        } else {
            out.push_str(&format!(
                "… 已折叠 {} 行 Ollama 请求访问日志（[GIN]）；在「日志」页打开「引擎详细日志」后显示。\n",
                hidden_gin
            ));
        }
    }
    if out.trim().is_empty() {
        out = if en { "Log files are empty." } else { "日志文件为空。" }.into();
    }
    (meta, out)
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
#[cfg(test)]
mod log_filter_tests {
    use super::strip_access_log;

    #[test]
    fn strips_gin_request_lines() {
        let raw = "[GIN] 2026/12/26 - 10:00:00 | 200 | 1.2ms | 127.0.0.1 | GET \"/api/ps\"\ntime=2026-12-26T10:00:01 level=INFO msg=\"Listening on 127.0.0.1:11434\"\n[GIN] 2026/12/26 - 10:00:05 | 200 | 1.0ms | 127.0.0.1 | GET \"/api/ps\"\n[GIN] 2026/12/26 - 10:00:06 | 404 | 0.2ms | 127.0.0.1 | POST \"/api/show\"\n";
        let (out, hidden) = strip_access_log(raw);
        assert_eq!(hidden, 3);
        assert!(out.contains("Listening on 127.0.0.1:11434"));
        assert!(!out.contains("[GIN]"));
    }

    #[test]
    fn keeps_plain_log_untouched() {
        let raw = "level=WARN msg=slow\npanic: boom\n";
        let (out, hidden) = strip_access_log(raw);
        assert_eq!(hidden, 0);
        assert_eq!(out, raw);
    }
}
