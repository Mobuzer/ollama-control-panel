//! 运行日志与崩溃记录。
//!
//! - `data\logs\engine.log`：内置 `ollama serve` 的 stdout / stderr 重定向到这里（超过 10 MB 滚动到 engine.prev.log）
//! - `data\logs\panel.log`：面板自身动作（启停引擎、切端口、导入导出配置、检查更新等）
//! - `data\logs\crash-*.log`：崩溃记录（panic hook 写入），下次启动时提示用户

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Once;

const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;

pub fn log_dir() -> PathBuf {
    let d = crate::settings::data_dir().join("logs");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn engine_log_path() -> PathBuf {
    log_dir().join("engine.log")
}

pub fn panel_log_path() -> PathBuf {
    log_dir().join("panel.log")
}

fn crash_latest_path() -> PathBuf {
    log_dir().join("crash-latest.txt")
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(target_os = "windows")]
extern "system" {
    fn GetLocalTime(lp_system_time: *mut WinSystemTime);
}

fn local_now() -> (String, String) {
    #[cfg(target_os = "windows")]
    unsafe {
        let mut t = WinSystemTime::default();
        GetLocalTime(&mut t);
        (
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                t.year, t.month, t.day, t.hour, t.minute, t.second
            ),
            format!(
                "{:04}{:02}{:02}-{:02}{:02}{:02}",
                t.year, t.month, t.day, t.hour, t.minute, t.second
            ),
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        (format!("unix-{secs}"), format!("{secs}"))
    }
}

pub fn now_text() -> String {
    local_now().0
}

fn rotate_if_big(path: &PathBuf) {
    if let Ok(m) = fs::metadata(path) {
        if m.len() > MAX_LOG_BYTES {
            let prev = path.with_file_name(
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string() + ".prev.log")
                    .unwrap_or_else(|| "prev.log".to_string()),
            );
            let _ = fs::remove_file(&prev);
            let _ = fs::rename(path, &prev);
        }
    }
}

/// 往 panel.log 追加一行。不会 panic，写失败直接忽略。
pub fn panel(level: &str, msg: &str) {
    let path = panel_log_path();
    rotate_if_big(&path);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] [{}] {}", now_text(), level, msg);
    }
}

pub fn info(msg: &str) {
    panel("INFO", msg);
}

pub fn warn(msg: &str) {
    panel("WARN", msg);
}

pub fn error(msg: &str) {
    panel("ERROR", msg);
}

/// 以追加方式打开 engine.log，交给 `ollama serve` 的 stdout / stderr。
pub fn open_engine_log() -> Option<File> {
    let path = engine_log_path();
    rotate_if_big(&path);
    OpenOptions::new().create(true).append(true).open(&path).ok()
}

/// 记录上次运行是否干净退出：启动时写 lock，正常退出时删除。
pub fn session_lock_path() -> PathBuf {
    log_dir().join(".running")
}

pub fn mark_session_started() {
    let _ = fs::write(session_lock_path(), now_text());
}

pub fn mark_session_clean() {
    let _ = fs::remove_file(session_lock_path());
}

pub fn session_was_unclean() -> bool {
    session_lock_path().is_file()
}

/// 上一次崩溃的报告路径（读取后删除标记，避免每次都提示）。
pub fn take_crash_report() -> Option<(PathBuf, String)> {
    let marker = crash_latest_path();
    let path = fs::read_to_string(&marker).ok()?.trim().to_string();
    let _ = fs::remove_file(&marker);
    if path.is_empty() {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    Some((PathBuf::from(path), text))
}

static HOOK: Once = Once::new();

/// 安装全局 panic hook：写 `data\logs\crash-时间.log` 并留下标记供下次启动提示。
pub fn install_panic_hook() {
    HOOK.call_once(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let (stamp_text, stamp_file) = local_now();
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            let thread = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let trace = std::backtrace::Backtrace::force_capture();
            let report = format!(
                "Ollama Control Panel crash report\nTime: {stamp_text}\nVersion: {}\nThread: {thread}\nLocation: {location}\nMessage: {payload}\n\nBacktrace:\n{trace}\n",
                env!("CARGO_PKG_VERSION")
            );
            let dir = log_dir();
            let file = dir.join(format!("crash-{stamp_file}.log"));
            let _ = fs::write(&file, &report);
            let _ = fs::write(crash_latest_path(), file.to_string_lossy().as_bytes());
            panel("ERROR", &format!("panic: {payload} @ {location}"));
            // 继续走默认 hook（stderr 已无控制台，但保留给调试构建）。
            default_hook(info);
        }));
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_helper_keeps_small_file() {
        let dir = std::env::temp_dir().join("ollama-panel-logtest-rot");
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("x.log");
        let _ = fs::write(&f, b"hello");
        rotate_if_big(&f);
        assert!(f.is_file());
        assert!(!dir.join("x.prev.log").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panic_hook_writes_crash_report() {
        install_panic_hook();
        let r = std::panic::catch_unwind(|| {
            panic!("v12-test-boom");
        });
        assert!(r.is_err());
        let marker = crash_latest_path();
        assert!(marker.is_file(), "crash-latest.txt must exist after a panic");
        let path = fs::read_to_string(&marker).unwrap();
        let text = fs::read_to_string(path.trim()).unwrap();
        assert!(text.contains("v12-test-boom"), "report should contain the panic message: {text}");
        assert!(text.contains("Location:"), "report should contain the panic location");
        assert!(text.contains(&format!("Version: {}", env!("CARGO_PKG_VERSION"))));
        // 清理：不要让下一次真正的启动提示测试留下的崩溃
        let _ = fs::remove_file(path.trim());
        let _ = fs::remove_file(&marker);
    }
}

