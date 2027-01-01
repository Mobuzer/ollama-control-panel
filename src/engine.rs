use crate::ollama;
use crate::settings;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn ps_run(script: &str) -> Result<String, String> {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn get_release(en: bool) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(20))
        .build();
    let resp = agent
        .get("https://api.github.com/repos/ollama/ollama/releases/latest")
        .set("User-Agent", "OllamaControlPanel-Native")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| {
            if en { format!("Failed to query GitHub releases: {e}") } else { format!("查询 GitHub 发布失败: {e}") }
        })?;
    resp.into_json::<Value>().map_err(|e| {
        if en { format!("Failed to parse release info: {e}") } else { format!("解析发布信息失败: {e}") }
    })
}

fn find_exe_recursive(root: &Path, depth: u32) -> Option<PathBuf> {
    if depth > 5 {
        return None;
    }
    let direct = root.join("ollama.exe");
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(found) = find_exe_recursive(&p, depth + 1) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn copy_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let rd = fs::read_dir(src).map_err(|e| e.to_string())?;
    for e in rd.flatten() {
        let sp = e.path();
        let dp = dst.join(e.file_name());
        let meta = e.metadata().map_err(|x| x.to_string())?;
        if meta.is_dir() {
            copy_recursive(&sp, &dp)?;
        } else if meta.is_file() {
            fs::copy(&sp, &dp).map_err(|x| format!("{}: {x}", sp.display()))?;
        }
    }
    Ok(())
}

fn engine_flavor_dirs(engine_dir: &Path, prefix: &str, dll_name: &str) -> Vec<String> {
    let lib = engine_dir.join("lib").join("ollama");
    let mut found = Vec::new();
    if let Ok(rd) = fs::read_dir(&lib) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if p.is_dir() && lower.starts_with(prefix) && p.join(dll_name).is_file() {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

fn engine_cuda_dirs(engine_dir: &Path) -> Vec<String> {
    engine_flavor_dirs(engine_dir, "cuda", "ggml-cuda.dll")
}

fn engine_rocm_dirs(engine_dir: &Path) -> Vec<String> {
    engine_flavor_dirs(engine_dir, "rocm", "ggml-hip.dll")
}

fn copy_engine_slim(src: &Path, dst: &Path, include_cuda: bool, include_rocm: bool) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let rd = fs::read_dir(src).map_err(|e| e.to_string())?;
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if p.is_dir() {
            // Slim keeps CPU + Vulkan only; NVIDIA adds CUDA packs; AMD adds ROCm packs.
            // GPU runtime packs (ROCm has nested rocblas dirs) are copied as whole trees.
            let is_container = matches!(lower.as_str(), "lib" | "ollama" | "vulkan");
            let is_cuda = include_cuda && lower.starts_with("cuda") && p.join("ggml-cuda.dll").is_file();
            let is_rocm = include_rocm && lower.starts_with("rocm") && p.join("ggml-hip.dll").is_file();
            if is_cuda || is_rocm {
                copy_recursive(&p, &dst.join(&name))?;
            } else if is_container {
                copy_engine_slim(&p, &dst.join(&name), include_cuda, include_rocm)?;
            }
            continue;
        }
        // Keep every executable in the engine tree: since Ollama 0.40 the Windows
        // package ships extra runner tools under lib\ollama (llama-server.exe,
        // llama-quantize.exe) and ollama.exe fails to load any model without them.
        let keep = lower.ends_with(".exe")
            || lower.ends_with(".dll")
            || lower.contains("license")
            || lower == "engine.json";
        if keep && p.is_file() {
            fs::copy(&p, dst.join(&name)).map_err(|x| format!("{}: {x}", p.display()))?;
        }
    }
    Ok(())
}

fn copy_rocm_overlay(overlay_root: &Path, dst_engine: &Path) -> Result<(), String> {
    let src_lib = overlay_root.join("lib").join("ollama");
    let dst_lib = dst_engine.join("lib").join("ollama");
    fs::create_dir_all(&dst_lib).map_err(|e| e.to_string())?;
    let rd = fs::read_dir(&src_lib).map_err(|e| format!("{}: {e}", src_lib.display()))?;
    let mut copied = 0usize;
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if p.is_dir() && lower.starts_with("rocm") {
            copy_recursive(&p, &dst_lib.join(&name))?;
            copied += 1;
        }
    }
    if copied == 0 {
        return Err("ROCm overlay contains no rocm* directory".to_string());
    }
    let readme = overlay_root.join("README_ROCm.txt");
    if readme.is_file() {
        fs::copy(&readme, dst_engine.join("README_ROCm.txt")).map_err(|x| x.to_string())?;
    }
    Ok(())
}

fn sha256_verify(path: &Path, digest: &str, en: bool) -> Result<(), String> {
    if let Some(hash) = digest.strip_prefix("sha256:") {
        let script = format!(
            "(Get-FileHash -Algorithm SHA256 -LiteralPath '{}').Hash.ToLower()",
            ps_escape(&path.to_string_lossy())
        );
        let actual = ps_run(&script).map_err(|e| if en { format!("Verification failed: {e}") } else { format!("校验失败: {e}") })?.to_ascii_lowercase();
        if actual != hash.to_ascii_lowercase() {
            return Err(if en {
                "SHA-256 mismatch; update aborted".to_string()
            } else {
                "SHA-256 校验不一致，已中止更新".to_string()
            });
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
/// 下载引擎 zip：连接/TLS 被中断（GitHub 直连常见）时自动重试，最多 3 次。
#[allow(clippy::too_many_arguments)]
fn download_engine_zip<F>(
    agent: &ureq::Agent,
    en: bool,
    cancel: &AtomicBool,
    url: &str,
    size: u64,
    digest: &str,
    zip_path: &Path,
    tag: &str,
    overlay: bool,
    p_lo: f32,
    p_hi: f32,
    progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(String, f32),
{
    let mut last_err = String::new();
    for attempt in 1..=3u32 {
        if cancel.load(Ordering::Relaxed) {
            return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
        }
        if attempt > 1 {
            let resuming = fs::metadata(zip_path).map(|m| m.len() > 0).unwrap_or(false);
            progress(
                if en {
                    format!("Download interrupted, retrying ({attempt}/3){}…", if resuming { ", resuming" } else { "" })
                } else {
                    format!("下载被中断，正在重试（{attempt}/3）{}…", if resuming { "，从断点继续" } else { "" })
                },
                p_lo,
            );
            std::thread::sleep(Duration::from_millis(1200));
        }
        match download_engine_zip_once(agent, en, cancel, url, size, digest, zip_path, tag, overlay, p_lo, p_hi, progress) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(e);
                }
                // 保留已下载的部分文件，下一次重试会用 Range 从断点续传；
                // 若是校验失败（文件已是完整长度），下一次会自动按 0 偏移重下。
                last_err = e;
            }
        }
    }
    let _ = fs::remove_file(zip_path);
    Err(if en {
        format!("Download failed after 3 attempts: {last_err}")
    } else {
        format!("下载失败（重试 3 次仍未成功，请检查网络或代理后重试）: {last_err}")
    })
}

#[allow(clippy::too_many_arguments)]
fn download_engine_zip_once<F>(
    agent: &ureq::Agent,
    en: bool,
    cancel: &AtomicBool,
    url: &str,
    size: u64,
    digest: &str,
    zip_path: &Path,
    tag: &str,
    overlay: bool,
    p_lo: f32,
    p_hi: f32,
    progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(String, f32),
{
    let label = if overlay {
        if en { "ROCm runtime" } else { "ROCm 运行时" }
    } else {
        tag
    };
    let start_msg = if en {
        format!("Downloading {label} ({})…", ollama::fmt_bytes(size))
    } else {
        format!("正在下载 {label}（{}）…", ollama::fmt_bytes(size))
    };
    progress(start_msg, p_lo);
    let offset = {
        match fs::metadata(zip_path) {
            Ok(m) if m.is_file() && m.len() > 0 && (size == 0 || m.len() < size) => m.len(),
            _ => 0,
        }
    };
    let mut req = agent
        .get(url)
        .set("User-Agent", "OllamaControlPanel-Native");
    if offset > 0 {
        req = req.set("Range", &format!("bytes={offset}-"));
    }
    let resp = req
        .call()
        .map_err(|e| if en { format!("Download failed: {e}") } else { format!("下载失败: {e}") })?;
    let resuming = offset > 0 && resp.status() == 206;
    let cl = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0);
    let total_hint = if resuming {
        if size > 0 {
            size
        } else {
            cl.map(|n| offset + n).unwrap_or(0)
        }
    } else {
        cl.unwrap_or(size)
    };
    let (mut file, mut got) = if resuming {
        let f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(zip_path)
            .map_err(|e| e.to_string())?;
        (f, offset)
    } else {
        let f = File::create(zip_path).map_err(|e| e.to_string())?;
        (f, 0u64)
    };
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 65536];
    let mut last_emit = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(zip_path);
            return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if last_emit.elapsed() > Duration::from_millis(220) {
            last_emit = Instant::now();
            let frac = if total_hint > 0 {
                (got as f32 / total_hint as f32).clamp(0.0, 1.0)
            } else {
                0.4
            };
            let msg = if en {
                format!("Downloading {}… {} / {}", overlay_label_text(true, overlay, tag), ollama::fmt_bytes(got), if total_hint > 0 { ollama::fmt_bytes(total_hint) } else { "?".into() })
            } else {
                format!("正在下载 {}… {} / {}", overlay_label_text(false, overlay, tag), ollama::fmt_bytes(got), if total_hint > 0 { ollama::fmt_bytes(total_hint) } else { "?".into() })
            };
            progress(msg, p_lo + (p_hi - p_lo) * frac);
        }
    }
    drop(file);
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(zip_path);
        return Err(if en { "Cancelled".to_string() } else { "已取消".to_string() });
    }
    if total_hint > 0 && got < total_hint {
        // 不删文件：下一次重试从断点续传
        return Err(if en {
            format!("Download incomplete: {} / {}", ollama::fmt_bytes(got), ollama::fmt_bytes(total_hint))
        } else {
            format!("下载不完整：{} / {}", ollama::fmt_bytes(got), ollama::fmt_bytes(total_hint))
        });
    }
    if !digest.is_empty() {
        if en { progress("Verifying SHA-256…".to_string(), (p_hi - 0.01).max(p_lo)); }
        else { progress("正在校验 SHA-256…".to_string(), (p_hi - 0.01).max(p_lo)); }
        if let Err(e) = sha256_verify(zip_path, digest, en) {
            let _ = fs::remove_file(zip_path);
            return Err(e);
        }
    }
    Ok(())
}

fn overlay_label_text(en: bool, overlay: bool, tag: &str) -> String {
    if overlay {
        if en { "ROCm runtime".to_string() } else { "ROCm 运行时".to_string() }
    } else {
        tag.to_string()
    }
}

fn asset_info(asset: &Value, en: bool) -> Result<(String, u64, String), String> {
    let url = asset
        .get("browser_download_url")
        .and_then(|x| x.as_str())
        .ok_or_else(|| if en { "Missing download URL".to_string() } else { "缺少下载地址".to_string() })?
        .to_string();
    let size = asset.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
    let digest = asset.get("digest").and_then(|x| x.as_str()).unwrap_or("").to_string();
    Ok((url, size, digest))
}

pub fn update_engine<F>(settings_obj: &settings::Settings, cancel: &AtomicBool, mut progress: F) -> Result<PathBuf, String>
where
    F: FnMut(String, f32),
{
    let en = settings_obj.en;
    let say = |zh: &str, en_s: &str| if en { en_s.to_string() } else { zh.to_string() };

    progress(say("正在查询官方最新发布…", "Fetching latest official release…"), 0.0);
    let release = get_release(en)?;
    let tag = release.get("tag_name").and_then(|x| x.as_str()).unwrap_or("latest").to_string();
    let assets = release
        .get("assets")
        .and_then(|x| x.as_array())
        .ok_or_else(|| say("发布信息里没有可下载文件", "Release has no downloadable assets"))?;
    let mut chosen: Option<&Value> = assets
        .iter()
        .find(|a| a.get("name").and_then(|x| x.as_str()) == Some("ollama-windows-amd64.zip"));
    if chosen.is_none() {
        chosen = assets.iter().find(|a| {
            let n = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
            n.to_ascii_lowercase().contains("windows") && n.ends_with(".zip") && !n.to_ascii_lowercase().contains("arm")
        });
    }
    let asset = chosen.ok_or_else(|| say("这个版本里没找到 Ollama Windows 压缩包", "No Ollama Windows zip asset found in this release"))?;
    let (url, size, digest) = asset_info(asset, en)?;

    let app_dir = settings::app_dir();
    let engine_dir = app_dir.join("engine");
    let include_cuda = !engine_cuda_dirs(&engine_dir).is_empty();
    let include_rocm = !engine_rocm_dirs(&engine_dir).is_empty();
    let rocm_info = if include_rocm {
        let ra = assets
            .iter()
            .find(|a| a.get("name").and_then(|x| x.as_str()) == Some("ollama-windows-amd64-rocm.zip"))
            .ok_or_else(|| say(
                "这个版本没有 Windows ROCm 运行时包，无法安全更新 AMD 版引擎",
                "This release has no Windows ROCm runtime pack; cannot safely update the AMD engine",
            ))?;
        Some(asset_info(ra, en)?)
    } else {
        None
    };

    let data = settings::data_dir();
    let _ = fs::create_dir_all(&data);
    let dl_dir = settings_obj.effective_download_dir();
    let _ = fs::create_dir_all(&dl_dir);
    let zip_path = dl_dir.join("engine-update.zip");
    let rocm_zip_path = dl_dir.join("engine-update-rocm.zip");
    let staging = data.join("engine-staging");
    let rocm_staging = data.join("engine-rocm-staging");
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&rocm_staging);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(120))
        .build();
    let (base_hi, rocm_lo, rocm_hi, extract_p, switch_p) = if include_rocm {
        (0.60, 0.60, 0.76, 0.80, 0.88)
    } else {
        (0.72, 0.72, 0.72, 0.78, 0.86)
    };
    download_engine_zip(&agent, en, cancel, &url, size, &digest, &zip_path, &tag, false, 0.01, base_hi, &mut progress)?;
    if let Some((rurl, rsize, rdigest)) = &rocm_info {
        if let Err(e) = download_engine_zip(&agent, en, cancel, rurl, *rsize, rdigest, &rocm_zip_path, &tag, true, rocm_lo, rocm_hi, &mut progress) {
            let _ = fs::remove_file(&zip_path);
            let _ = fs::remove_file(&rocm_zip_path);
            return Err(e);
        }
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_file(&rocm_zip_path);
        return Err(say("已取消", "Cancelled"));
    }
    progress(say("正在解压新引擎…", "Extracting new engine…"), extract_p);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let script = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        ps_escape(&zip_path.to_string_lossy()),
        ps_escape(&staging.to_string_lossy())
    );
    if let Err(e) = ps_run(&script) {
        let _ = fs::remove_dir_all(&staging);
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_file(&rocm_zip_path);
        return Err(if en { format!("Extraction failed: {e}") } else { format!("解压失败: {e}") });
    }
    let _ = fs::remove_file(&zip_path);
    let exe = find_exe_recursive(&staging, 0)
        .ok_or_else(|| say("解压后没找到 ollama.exe", "ollama.exe not found after extraction"))?;
    let src_root = exe.parent().map(|p| p.to_path_buf()).ok_or_else(|| "bad exe path".to_string())?;

    if rocm_info.is_some() {
        fs::create_dir_all(&rocm_staging).map_err(|e| e.to_string())?;
        let rscript = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            ps_escape(&rocm_zip_path.to_string_lossy()),
            ps_escape(&rocm_staging.to_string_lossy())
        );
        if let Err(e) = ps_run(&rscript) {
            let _ = fs::remove_dir_all(&rocm_staging);
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_file(&rocm_zip_path);
            return Err(if en { format!("ROCm runtime extraction failed: {e}") } else { format!("ROCm 运行时解压失败: {e}") });
        }
        let _ = fs::remove_file(&rocm_zip_path);
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_dir_all(&staging);
        let _ = fs::remove_dir_all(&rocm_staging);
        return Err(say("已取消", "Cancelled"));
    }
    progress(say("正在切换引擎（停止 Ollama）…", "Switching engine (stopping Ollama)…"), switch_p);
    let engine_new = app_dir.join("engine.new");
    let engine_old = app_dir.join("engine.old");
    let _ = fs::remove_dir_all(&engine_new);
    let _ = fs::remove_dir_all(&engine_old);
    copy_engine_slim(&src_root, &engine_new, include_cuda, include_rocm).map_err(|e| if en { format!("Failed to prepare new engine folder: {e}") } else { format!("准备新引擎目录失败: {e}") })?;
    if include_rocm {
        if let Err(e) = copy_rocm_overlay(&rocm_staging, &engine_new) {
            let _ = fs::remove_dir_all(&engine_new);
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_dir_all(&rocm_staging);
            return Err(if en { format!("Failed to add ROCm runtime: {e}") } else { format!("写入 ROCm 运行时失败: {e}") });
        }
    }
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&rocm_staging);
    let new_exe = engine_new.join("ollama.exe");
    if !new_exe.is_file() {
        let _ = fs::remove_dir_all(&engine_new);
        return Err(say("新引擎目录不完整（缺少 ollama.exe）", "New engine folder incomplete (missing ollama.exe)"));
    }
    let cuda_dirs = engine_cuda_dirs(&engine_new);
    let rocm_dirs = engine_rocm_dirs(&engine_new);
    if include_rocm && rocm_dirs.is_empty() {
        let _ = fs::remove_dir_all(&engine_new);
        return Err(say("新引擎目录不完整（缺少 ROCm/ggml-hip.dll）", "New engine folder incomplete (missing ROCm/ggml-hip.dll)"));
    }
    let (meta_bytes, meta_files) = settings::dir_stats(&engine_new);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut backends = vec!["cpu".to_string(), "vulkan".to_string()];
    backends.extend(cuda_dirs.iter().cloned());
    backends.extend(rocm_dirs.iter().cloned());
    let edition = if !cuda_dirs.is_empty() && !rocm_dirs.is_empty() {
        "native-full"
    } else if !rocm_dirs.is_empty() {
        "native-amd"
    } else if !cuda_dirs.is_empty() {
        "native-nvidia"
    } else {
        "native-slim"
    };
    let meta_value = serde_json::json!({
        "edition": edition,
        "version": tag.trim_start_matches('v'),
        "updatedAt": stamp,
        "source": format!("official: ollama/ollama {tag}"),
        "backends": backends,
        "files": meta_files,
        "bytes": meta_bytes,
    });
    let meta = serde_json::to_string_pretty(&meta_value).map_err(|e| e.to_string())? + "\n";
    let _ = fs::write(engine_new.join("engine.json"), meta);

    settings::stop_ollama();
    let had_old = engine_dir.exists();
    if had_old {
        fs::rename(&engine_dir, &engine_old).map_err(|e| {
            let _ = fs::remove_dir_all(&engine_new);
            if en { format!("Failed to back up old engine: {e}") } else { format!("备份旧引擎失败: {e}") }
        })?;
    }
    if let Err(e) = fs::rename(&engine_new, &engine_dir) {
        if had_old {
            let _ = fs::rename(&engine_old, &engine_dir);
        }
        let _ = fs::remove_dir_all(&engine_new);
        return Err(if en { format!("Failed to switch engine: {e}") } else { format!("切换引擎失败: {e}") });
    }

    let mut new_settings = settings_obj.clone();
    // Keep portable behavior: if the old path was empty or pointed inside app_dir/engine,
    // let discovery find app_dir/engine\ollama.exe. If a custom exe was configured outside, it stays untouched.
    let old_configured = settings_obj.ollama_exe.trim();
    let old_was_bundled = old_configured.is_empty()
        || Path::new(old_configured).starts_with(app_dir.join("engine"))
        || Path::new(old_configured).parent() == Some(app_dir.as_path());
    if old_was_bundled {
        new_settings.ollama_exe.clear();
    }
    progress(say("正在启动新引擎并核验…", "Starting new engine and verifying…"), 0.95);
    let start_res = settings::start_ollama(&new_settings);
    let ok = start_res.is_ok() && settings::wait_ollama(&new_settings.effective_host(), 45);
    if !ok {
        let err = start_res.err().unwrap_or_else(|| say("新引擎 45 秒内未就绪", "New engine not ready in 45s"));
        // Rollback to old engine.
        settings::stop_ollama();
        let _ = fs::remove_dir_all(&engine_dir);
        if had_old {
            let _ = fs::rename(&engine_old, &engine_dir);
        }
        let _ = settings::start_ollama(settings_obj);
        let _ = settings::wait_ollama(&settings_obj.effective_host(), 30);
        if en {
            return Err(format!("New engine failed to start ({err}); rolled back to the previous engine"));
        }
        return Err(format!("新引擎启动失败: {err}；已回滚到原引擎"));
    }
    let _ = fs::remove_dir_all(&engine_old);
    if old_was_bundled {
        let _ = settings::save_settings(&new_settings);
    }
    let built_exe = engine_dir.join("ollama.exe");
    progress(say("内置引擎更新完成", "Bundled engine updated"), 1.0);
    let _ = thread::yield_now();
    Ok(built_exe)
}
#[cfg(test)]
mod engine_tests {
    use super::*;

    fn make_tree(root: &Path) {
        let lib = root.join("lib").join("ollama");
        fs::create_dir_all(lib.join("vulkan")).unwrap();
        fs::create_dir_all(lib.join("cuda_v12")).unwrap();
        fs::create_dir_all(lib.join("cuda_v13")).unwrap();
        fs::create_dir_all(lib.join("rocm_v7_1")).unwrap();
        fs::create_dir_all(lib.join("rocm_empty")).unwrap();
        fs::write(root.join("ollama.exe"), b"exe").unwrap();
        fs::write(lib.join("llama-server.exe"), b"runner").unwrap();
        fs::write(lib.join("llama-quantize.exe"), b"quantize").unwrap();
        fs::write(lib.join("ggml-base.dll"), b"cpu").unwrap();
        fs::write(lib.join("vulkan").join("ggml-vulkan.dll"), b"vk").unwrap();
        fs::write(lib.join("cuda_v12").join("ggml-cuda.dll"), b"cuda12").unwrap();
        fs::write(lib.join("cuda_v13").join("ggml-cuda.dll"), b"cuda13").unwrap();
        fs::write(lib.join("rocm_v7_1").join("ggml-hip.dll"), b"rocm").unwrap();
    }

    #[test]
    fn copy_engine_keeps_or_drops_gpu_packs_by_flavor() {
        let base = std::env::temp_dir().join(format!("ocp-engine-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        make_tree(&src);

        let slim = base.join("slim");
        copy_engine_slim(&src, &slim, false, false).unwrap();
        assert!(slim.join("ollama.exe").is_file());
        assert!(slim.join("lib").join("ollama").join("llama-server.exe").is_file(), "llama-server.exe runner must be kept");
        assert!(slim.join("lib").join("ollama").join("llama-quantize.exe").is_file());
        assert!(slim.join("lib").join("ollama").join("vulkan").join("ggml-vulkan.dll").is_file());
        assert!(!slim.join("lib").join("ollama").join("cuda_v12").exists());
        assert!(!slim.join("lib").join("ollama").join("cuda_v13").exists());
        assert!(!slim.join("lib").join("ollama").join("rocm_v7_1").exists());
        assert!(engine_cuda_dirs(&slim).is_empty());
        assert!(engine_rocm_dirs(&slim).is_empty());

        let nvidia = base.join("nvidia");
        copy_engine_slim(&src, &nvidia, true, false).unwrap();
        assert!(nvidia.join("lib").join("ollama").join("cuda_v12").join("ggml-cuda.dll").is_file());
        assert!(nvidia.join("lib").join("ollama").join("cuda_v13").join("ggml-cuda.dll").is_file());
        assert!(!nvidia.join("lib").join("ollama").join("rocm_v7_1").exists());
        let dirs = engine_cuda_dirs(&nvidia);
        assert_eq!(dirs, vec!["cuda_v12".to_string(), "cuda_v13".to_string()]);

        let amd = base.join("amd");
        copy_engine_slim(&src, &amd, false, true).unwrap();
        assert!(amd.join("lib").join("ollama").join("rocm_v7_1").join("ggml-hip.dll").is_file());
        assert!(!amd.join("lib").join("ollama").join("cuda_v12").exists());
        assert!(!amd.join("lib").join("ollama").join("rocm_empty").exists(), "only dirs with ggml-hip.dll are runtime packs");
        assert_eq!(engine_rocm_dirs(&amd), vec!["rocm_v7_1".to_string()]);
        assert!(engine_cuda_dirs(&amd).is_empty());

        let overlay = base.join("overlay");
        let olib = overlay.join("lib").join("ollama").join("rocm_v7_1");
        fs::create_dir_all(&olib).unwrap();
        fs::write(olib.join("ggml-hip.dll"), b"hip-overlay").unwrap();
        fs::write(overlay.join("README_ROCm.txt"), b"notes").unwrap();
        let merged = base.join("merged");
        copy_engine_slim(&src, &merged, false, false).unwrap();
        copy_rocm_overlay(&overlay, &merged).unwrap();
        assert!(merged.join("lib").join("ollama").join("rocm_v7_1").join("ggml-hip.dll").is_file());
        assert!(merged.join("README_ROCm.txt").is_file());
        assert_eq!(engine_rocm_dirs(&merged), vec!["rocm_v7_1".to_string()]);

        let _ = fs::remove_dir_all(&base);
    }
}
