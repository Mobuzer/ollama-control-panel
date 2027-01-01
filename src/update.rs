use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{ollama, settings};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const PANEL_VERSION: &str = env!("CARGO_PKG_VERSION");

fn normalize_slug(raw: &str) -> String {
    let s = raw.trim().trim_end_matches('/');
    if s.is_empty() {
        return String::new();
    }
    let s = s
        .strip_prefix("https://github.com/")
        .or_else(|| s.strip_prefix("http://github.com/"))
        .or_else(|| s.strip_prefix("github.com/"))
        .unwrap_or(s);
    let s = s.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = s.split('/').filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some(owner), Some(repo)) => format!("{owner}/{repo}"),
        _ => String::new(),
    }
}

/// User-facing app update channel (this project's GitHub repository).
/// Release builds set `PANEL_UPDATE_REPO=owner/repo` at compile time; a local
/// `data/update-channel.txt` may override it without rebuilding.
pub fn repo_slug() -> String {
    let override_path = settings::data_dir().join("update-channel.txt");
    if let Ok(text) = fs::read_to_string(&override_path) {
        let slug = normalize_slug(&text);
        if !slug.is_empty() {
            return slug;
        }
    }
    normalize_slug(option_env!("PANEL_UPDATE_REPO").unwrap_or(""))
}

pub fn release_page_url(repo: &str) -> String {
    if repo.is_empty() {
        String::new()
    } else {
        format!("https://github.com/{repo}/releases/latest")
    }
}

/// Which installer/portable build is this running copy?
pub fn edition() -> &'static str {
    // 发行版在安装时就定了，运行期不会变：首次读取后缓存，避免每次渲染都读盘解析
    static CACHE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        let meta_path = settings::app_dir().join("engine").join("engine.json");
        let edition = fs::read_to_string(meta_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("edition").and_then(|x| x.as_str()).map(|x| x.to_string()))
            .unwrap_or_default();
        match edition.as_str() {
            "native-nvidia" => "NVIDIA",
            "native-amd" => "AMD",
            _ => "CPU",
        }
    })
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub digest: String,
}

#[derive(Clone, Debug)]
pub struct LatestInfo {
    pub tag: String,
    pub html_url: String,
    pub asset: Option<Asset>,
}

fn version_parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let a = version_parts(latest);
    let b = version_parts(current);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// 两个版本号是否相同（忽略前缀 v 与末尾补零，如 v1.2 == 1.2.0）。
pub fn same_version(a: &str, b: &str) -> bool {
    let x = version_parts(a);
    let y = version_parts(b);
    if x.is_empty() || y.is_empty() {
        return false;
    }
    let n = x.len().max(y.len());
    (0..n).all(|i| x.get(i).copied().unwrap_or(0) == y.get(i).copied().unwrap_or(0))
}

fn check_latest_api(agent: &ureq::Agent, repo: &str, suffix: &str, en: bool) -> Result<LatestInfo, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = agent
        .get(&url)
        .set("User-Agent", &format!("OllamaControlPanel/{PANEL_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| {
            if en {
                format!("Update check failed: {e}")
            } else {
                format!("检查面板更新失败：{e}")
            }
        })?;
    let v: Value = resp.into_json().map_err(|e| {
        if en {
            format!("Invalid release response: {e}")
        } else {
            format!("更新接口返回异常：{e}")
        }
    })?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err(if en {
            "Release has no tag".to_string()
        } else {
            "Release 缺少版本号".to_string()
        });
    }
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let mut asset = None;
    if let Some(arr) = v.get("assets").and_then(|x| x.as_array()) {
        for a in arr {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
            if name.to_ascii_lowercase().ends_with(suffix) {
                let url = a
                    .get("browser_download_url")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                if !url.is_empty() {
                    asset = Some(Asset {
                        name: name.to_string(),
                        url: url.to_string(),
                        size: a.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                        digest: a
                            .get("digest")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    });
                    break;
                }
            }
        }
    }
    Ok(LatestInfo { tag, html_url, asset })
}

/// Find matching installer link in GitHub's expanded-assets HTML fragment.
/// `needle` must include the owner/repo prefix so the returned URL is absolute.
fn find_release_asset(html: &str, repo: &str, tag: &str, suffix: &str) -> Option<(String, String)> {
    let needle = format!("/{repo}/releases/download/{tag}/");
    let mut rest = html;
    while let Some(pos) = rest.find(&needle) {
        let tail = &rest[pos..];
        let end = tail
            .find(|c: char| c == '"' || c == '\'' || c == '<' || c == '>' || c == ' ' || c == '?' || c == '&')
            .unwrap_or(tail.len());
        let path = &tail[..end];
        if let Some(name) = path.rsplit('/').next() {
            if name.to_ascii_lowercase().ends_with(suffix) {
                return Some((name.to_string(), format!("https://github.com{path}")));
            }
        }
        rest = &tail[needle.len()..];
    }
    None
}

fn fetch_checksum(agent: &ureq::Agent, repo: &str, tag: &str, asset_name: &str) -> String {
    let url = format!("https://github.com/{repo}/releases/download/{tag}/SHA256SUMS.txt");
    let Ok(resp) = agent
        .get(&url)
        .set("User-Agent", &format!("OllamaControlPanel/{PANEL_VERSION}"))
        .call()
    else {
        return String::new();
    };
    let Ok(text) = resp.into_string() else {
        return String::new();
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(hash), Some(name)) = (parts.next(), parts.next()) {
            if name == asset_name
                && hash.len() == 64
                && hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                return format!("sha256:{}", hash.to_ascii_lowercase());
            }
        }
    }
    String::new()
}

/// Fallback for environments where GitHub's anonymous API is rate-limited.
/// The public release page and its expanded assets fragment are not subject to
/// the API's 60 requests/hour limit; checksums come from SHA256SUMS.txt.
fn check_latest_html(agent: &ureq::Agent, repo: &str, suffix: &str, en: bool) -> Result<LatestInfo, String> {
    let latest_url = format!("https://github.com/{repo}/releases/latest");
    let resp = agent
        .get(&latest_url)
        .set("User-Agent", &format!("OllamaControlPanel/{PANEL_VERSION}"))
        .set("Accept", "text/html")
        .call()
        .map_err(|e| {
            if en {
                format!("Release page check failed: {e}")
            } else {
                format!("检查发布页失败：{e}")
            }
        })?;
    let final_url = resp.get_url().to_string();
    let tag = final_url
        .split("/releases/tag/")
        .nth(1)
        .unwrap_or("")
        .split(['?', '#', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err(if en {
            "Latest release tag not found".to_string()
        } else {
            "未找到最新版本号".to_string()
        });
    }
    let expanded_url = format!("https://github.com/{repo}/releases/expanded_assets/{tag}");
    let html = agent
        .get(&expanded_url)
        .set("User-Agent", &format!("OllamaControlPanel/{PANEL_VERSION}"))
        .set("Accept", "text/html")
        .call()
        .map_err(|e| {
            if en {
                format!("Release assets page failed: {e}")
            } else {
                format!("获取发布资产列表失败：{e}")
            }
        })?
        .into_string()
        .map_err(|e| e.to_string())?;
    let html_url = format!("https://github.com/{repo}/releases/tag/{tag}");
    let asset = find_release_asset(&html, repo, &tag, suffix).map(|(name, url)| {
        let digest = fetch_checksum(agent, repo, &tag, &name);
        Asset { name, url, size: 0, digest }
    });
    Ok(LatestInfo { tag, html_url, asset })
}

pub fn check_latest(repo: &str, en: bool) -> Result<LatestInfo, String> {
    let repo = normalize_slug(repo);
    if repo.is_empty() {
        return Err(if en {
            "Update channel is not configured".to_string()
        } else {
            "尚未配置面板更新渠道".to_string()
        });
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .build();
    let suffix = format!("-{}-installer.exe", edition()).to_ascii_lowercase();
    match check_latest_api(&agent, &repo, &suffix, en) {
        Ok(info) => Ok(info),
        Err(api_err) => check_latest_html(&agent, &repo, &suffix, en).map_err(|_| api_err),
    }
}

fn sha256_verify(path: &Path, digest: &str, en: bool) -> Result<(), String> {
    let Some(hash) = digest.strip_prefix("sha256:") else {
        return Ok(());
    };
    let ps = format!(
        "(Get-FileHash -Algorithm SHA256 -LiteralPath '{}').Hash.ToLower()",
        path.to_string_lossy().replace('\'', "''")
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let actual = String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase();
    if actual != hash.to_ascii_lowercase() {
        return Err(if en {
            "Installer SHA-256 mismatch; update aborted".to_string()
        } else {
            "安装程序 SHA-256 校验不一致，已中止更新".to_string()
        });
    }
    Ok(())
}

/// 已下载的 .part 可以续传的字节数：文件存在且还没下完就返回它的大小，否则 0（从头下）。
fn part_resume_offset(part: &Path, total: u64) -> u64 {
    match fs::metadata(part) {
        Ok(m) if m.is_file() => {
            let len = m.len();
            if len > 0 && (total == 0 || len < total) { len } else { 0 }
        }
        _ => 0,
    }
}

pub fn download_installer<F>(
    asset: &Asset,
    download_dir: &Path,
    en: bool,
    cancel: &AtomicBool,
    mut progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(String, f32),
{
    let safe_name = Path::new(&asset.name)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("OllamaControlPanel-{}-installer.exe", PANEL_VERSION));
    let safe_name = if safe_name.to_ascii_lowercase().ends_with(".exe") {
        safe_name
    } else {
        format!("{safe_name}.exe")
    };
    fs::create_dir_all(download_dir).map_err(|e| e.to_string())?;
    let final_path = download_dir.join(&safe_name);
    let part_path = download_dir.join(format!("{safe_name}.part"));
    let _ = fs::remove_file(&part_path);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();
    let mut last_err = String::new();
    for attempt in 1..=3u32 {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&part_path);
            return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
        }
        if attempt > 1 {
            let off = part_resume_offset(&part_path, asset.size);
            let msg = if en {
                format!("Download interrupted, retrying ({attempt}/3){}…", if off > 0 { ", resuming" } else { "" })
            } else {
                format!("下载被中断，正在重试（{attempt}/3）{}…", if off > 0 { "，从断点继续" } else { "" })
            };
            progress(msg, 0.0);
            std::thread::sleep(Duration::from_millis(900));
        }
        match download_installer_once(&agent, asset, &part_path, en, cancel, &mut progress) {
            Ok(()) => {
                if final_path.exists() {
                    let _ = fs::remove_file(&final_path);
                }
                fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
                progress(
                    if en {
                        format!("Downloaded: {}", final_path.display())
                    } else {
                        format!("下载完成：{}", final_path.display())
                    },
                    1.0,
                );
                return Ok(final_path);
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = fs::remove_file(&part_path);
                    return Err(e);
                }
                last_err = e;
            }
        }
    }
    let _ = fs::remove_file(&part_path);
    Err(if en {
        format!("Download failed after 3 attempts: {last_err}")
    } else {
        format!("下载失败（已重试 3 次仍未成功）：{last_err}")
    })
}

fn download_installer_once<F>(
    agent: &ureq::Agent,
    asset: &Asset,
    part_path: &Path,
    en: bool,
    cancel: &AtomicBool,
    progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(String, f32),
{
    progress(
        if asset.size > 0 {
            if en {
                format!("Downloading panel installer ({})…", ollama::fmt_bytes(asset.size))
            } else {
                format!("正在下载面板安装程序（{}）…", ollama::fmt_bytes(asset.size))
            }
        } else if en {
            "Downloading panel installer…".to_string()
        } else {
            "正在下载面板安装程序…".to_string()
        },
        0.0,
    );
    let offset = part_resume_offset(part_path, asset.size);
    let mut req = agent
        .get(&asset.url)
        .set("User-Agent", &format!("OllamaControlPanel/{PANEL_VERSION}"));
    if offset > 0 {
        req = req.set("Range", &format!("bytes={offset}-"));
    }
    let resp = req.call().map_err(|e| {
        if en {
            format!("Download failed: {e}")
        } else {
            format!("下载失败：{e}")
        }
    })?;
    let resuming = offset > 0 && resp.status() == 206;
    let cl = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0);
    let total = if resuming {
        if asset.size > 0 {
            asset.size
        } else {
            cl.map(|n| offset + n).unwrap_or(0)
        }
    } else {
        cl.unwrap_or(asset.size)
    };
    let (mut file, mut got) = if resuming {
        let f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(part_path)
            .map_err(|e| e.to_string())?;
        (f, offset)
    } else {
        let f = File::create(part_path).map_err(|e| e.to_string())?;
        (f, 0u64)
    };
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 65536];
    let mut last_emit = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(part_path);
            return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if last_emit.elapsed() > Duration::from_millis(200) {
            last_emit = Instant::now();
            let frac = if total > 0 {
                (got as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.5
            };
            progress(
                if en {
                    format!(
                        "Downloading panel installer… {} / {}",
                        ollama::fmt_bytes(got),
                        if total > 0 { ollama::fmt_bytes(total) } else { "?".into() }
                    )
                } else {
                    format!(
                        "正在下载面板安装程序… {} / {}",
                        ollama::fmt_bytes(got),
                        if total > 0 { ollama::fmt_bytes(total) } else { "?".into() }
                    )
                },
                frac * 0.98,
            );
        }
    }
    drop(file);
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(part_path);
        return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
    }
    if total > 0 && got < total {
        // 不删 .part：下一次重试会用 Range 从断点继续。
        return Err(if en {
            format!("Download incomplete: {} / {}", ollama::fmt_bytes(got), ollama::fmt_bytes(total))
        } else {
            format!("下载不完整：{} / {}", ollama::fmt_bytes(got), ollama::fmt_bytes(total))
        });
    }
    if !asset.digest.is_empty() {
        progress(
            if en { "Verifying SHA-256…".to_string() } else { "正在校验 SHA-256…".to_string() },
            0.99,
        );
        if let Err(e) = sha256_verify(part_path, &asset.digest, en) {
            let _ = fs::remove_file(part_path);
            return Err(e);
        }
    }
    Ok(())
}

pub fn launch_installer(path: &Path, en: bool) -> Result<(), String> {
    let mut cmd = Command::new(path);
    if let Some(dir) = path.parent() {
        cmd.current_dir(dir);
    }
    cmd.spawn().map_err(|e| {
        if en {
            format!("Failed to launch installer: {e}")
        } else {
            format!("启动安装程序失败：{e}")
        }
    })?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("v1.2.0", "1.1.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("v1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.9", "1.1.0"));
        assert!(!is_newer("", "1.1.0"));
        assert!(is_newer("1.2", "1.1.9"));
    }

    #[test]
    fn slug_normalization() {
        assert_eq!(normalize_slug("https://github.com/someone/ollama-panel/"), "someone/ollama-panel");
        assert_eq!(normalize_slug("github.com/someone/repo.git"), "someone/repo");
        assert_eq!(normalize_slug("  owner/repo  "), "owner/repo");
        assert_eq!(normalize_slug("not a slug"), "");
        assert_eq!(normalize_slug(""), "");
    }

    #[test]
    fn release_page_url_format() {
        assert_eq!(release_page_url("owner/repo"), "https://github.com/owner/repo/releases/latest");
        assert_eq!(release_page_url(""), "");
    }

    #[test]
    fn version_compare_edges() {
        assert!(!is_newer("1.2.0", "1.2"));
        assert!(!is_newer("v1.2.0", "V1.2.0"));
        assert!(is_newer("2", "1.9.9"));
        assert!(!is_newer("abc", "1.0"));
        assert!(!is_newer("1.0", "abc"));
        assert!(is_newer("1.2.1", "1.2.0"));
        assert!(!is_newer("1.2.0", "1.2.1"));
    }

    #[test]
    fn release_asset_pick() {
        let html = r#"<a href="/owner/repo/releases/download/v1.2.0/NVIDIA-portable.exe">x</a>
            <a href="/owner/repo/releases/download/v1.2.0/NVIDIA-portable.zip">x</a>
            <a href='/owner/repo/releases/download/v1.2.0/SHA256SUMS.txt'>x</a>"#;
        let exe = find_release_asset(html, "owner/repo", "v1.2.0", "-portable.exe").unwrap();
        assert_eq!(exe.0, "NVIDIA-portable.exe");
        assert_eq!(exe.1, "https://github.com/owner/repo/releases/download/v1.2.0/NVIDIA-portable.exe");
        let zip = find_release_asset(html, "owner/repo", "v1.2.0", ".zip").unwrap();
        assert_eq!(zip.0, "NVIDIA-portable.zip");
        assert!(find_release_asset(html, "owner/repo", "v1.2.0", ".msi").is_none());
        assert!(find_release_asset(html, "owner/repo", "v1.3.0", "-portable.exe").is_none());
        assert!(find_release_asset(html, "other/repo", "v1.2.0", "-portable.exe").is_none());
        assert!(find_release_asset("", "owner/repo", "v1.2.0", ".exe").is_none());
    }

    #[test]
    fn resume_offset_rules() {
        let dir = std::env::temp_dir().join(format!("ocp-resume-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let part = dir.join("x.part");
        let _ = fs::remove_file(&part);
        // 没有 .part：从头下
        assert_eq!(part_resume_offset(&part, 1000), 0);
        // 半截文件：从已有长度继续
        fs::write(&part, vec![0u8; 400]).unwrap();
        assert_eq!(part_resume_offset(&part, 1000), 400);
        // 大小未知（服务端没给 Content-Length）：也允许续传
        assert_eq!(part_resume_offset(&part, 0), 400);
        // .part 已不小于目标大小（旧残留/异常）：放弃续传从头下
        assert_eq!(part_resume_offset(&part, 400), 0);
        assert_eq!(part_resume_offset(&part, 300), 0);
        // 空文件：从头下
        fs::write(&part, b"").unwrap();
        assert_eq!(part_resume_offset(&part, 1000), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
