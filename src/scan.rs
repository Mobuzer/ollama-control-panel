//! 扫描磁盘导入：发现本机 Ollama 模型库 / GGUF、空间预检、复制导入。

use crate::{ollama, settings, CREATE_NO_WINDOW};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub(crate) struct ScanEntry {
    pub(crate) name: String,
    pub(crate) kind: String, // "ollama" | "gguf"
    pub(crate) size: u64,
    pub(crate) source: String,
    pub(crate) store_root: PathBuf,
    pub(crate) manifest_v2_rel: Option<PathBuf>,
    pub(crate) manifest_v1_rel: Option<PathBuf>,
    pub(crate) blob_dir: PathBuf,
    pub(crate) digests: Vec<String>,
    pub(crate) gguf_path: PathBuf,
    pub(crate) state: String, // ready | busy | done | exists | error
    pub(crate) note: String,
}

pub(crate) fn import_gguf(settings_obj: &settings::Settings, name: &str, path: &str) -> Result<(), String> {
    import_gguf_cancellable(settings_obj, name, path, None)
}

pub(crate) fn import_gguf_cancellable(settings_obj: &settings::Settings, name: &str, path: &str, cancel: Option<&Arc<AtomicBool>>) -> Result<(), String> {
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

pub(crate) fn blob_name_of_digest(digest: &str) -> String {
    let d = digest.trim();
    let hex = d.strip_prefix("sha256:").unwrap_or(d);
    format!("sha256-{hex}")
}

pub(crate) fn manifest_rel_name(rel: &Path) -> Option<String> {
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

pub(crate) fn read_manifest_meta(path: &Path) -> Option<(Vec<String>, u64)> {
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

pub(crate) fn walk_manifests(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, String, Vec<String>, u64)>) {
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
pub(crate) fn target_installed_names(target: &Path) -> HashSet<String> {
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

pub(crate) fn scan_store(store_root: &Path, installed: &HashSet<String>, entries: &mut Vec<ScanEntry>) {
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

pub(crate) fn skip_scan_dir(name: &str) -> bool {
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

pub(crate) fn scan_dir_priority(name: &str) -> i32 {
    let n = name.to_lowercase();
    let mut p = 0;
    for k in ["model", "ollama", "gguf", "huggingface", "llm", "download", "desktop", "ai", "模型", "下载"] {
        if n.contains(k) {
            p += 10;
        }
    }
    p
}

pub(crate) fn sanitize_gguf_name(stem: &str) -> String {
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

pub(crate) fn split_part_info(stem: &str) -> Option<(usize, usize, &str)> {
    let pos = stem.rfind("-of-")?;
    let total = stem[pos + 4..].parse::<usize>().ok()?;
    let before = &stem[..pos];
    let dash = before.rfind('-')?;
    let idx = before[dash + 1..].parse::<usize>().ok()?;
    Some((idx, total, &stem[..dash]))
}

pub(crate) fn unique_model_name(base: &str, used: &mut HashSet<String>) -> String {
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

pub(crate) fn multipart_gguf_size(dir: &Path, file_name: &str, base: &str) -> u64 {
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

pub(crate) fn is_fixed_or_removable_drive(letter: u8) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let path = format!("{}:\\", letter as char);
    let wide: Vec<u16> = std::ffi::OsStr::new(&path).encode_wide().chain(std::iter::once(0)).collect();
    match unsafe { GetDriveTypeW(wide.as_ptr()) } {
        2 | 3 => true, // removable or fixed
        _ => false,
    }
}

pub(crate) fn scan_disk(target: &Path, cancel: &Arc<AtomicBool>, mut report: impl FnMut(usize, &Path)) -> Vec<ScanEntry> {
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

pub(crate) fn free_space_bytes(path: &Path) -> Option<u64> {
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

/// 导入前需要预留的磁盘空间：原始大小 + 10% 余量。
/// 用 u128 计算避免超大数乘法溢出（溢出会让“需要的空间”反变小，预检形同虚设）。
pub(crate) fn required_space_bytes(need: u64) -> u64 {
    ((need as u128 * 11 / 10).min(u64::MAX as u128)) as u64
}

/// 空间预检：给定文件大小与可用空间，判断是否放得下（含 10% 余量）。
/// 边界约定：need == 0 永远放行；可用空间恰好等于所需（required == free）视为放得下。
pub(crate) fn space_allows(need: u64, free: u64) -> bool {
    if need == 0 {
        return true;
    }
    free >= required_space_bytes(need)
}

pub(crate) fn space_error_msg(en: bool, required: u64, free: u64) -> String {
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

pub(crate) fn copy_file_with_progress(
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

pub(crate) fn copy_manifest_atomic(src: &Path, dst: &Path) -> Result<(), String> {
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

pub(crate) fn import_store_entry(entry: &ScanEntry, target: &Path, cancel: &Arc<AtomicBool>, en: bool, progress: &mut dyn FnMut(f32)) -> Result<(), String> {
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
    if let Some(free) = free_space_bytes(target) {
        if !space_allows(total_bytes, free) {
            let required = required_space_bytes(total_bytes);
            return Err(space_error_msg(en, required, free));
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

// ---------- 单元测试 ----------// ---------- 单元测试 ----------
#[cfg(test)]
mod tests {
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
        // 本机磁盘上有没有 GGUF 取决于用户自己放了什么，这里只在确实扫到 GGUF 时才校验命名
        if entries.iter().any(|e| e.kind == "gguf") {
            assert!(entries.iter().any(|e| e.kind == "gguf" && e.name.starts_with("huihui-qwen4-35b")));
        }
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

    #[test]
    fn gguf_name_split_and_unique() {
        assert_eq!(sanitize_gguf_name(""), "imported");
        assert_eq!(sanitize_gguf_name("---"), "imported");
        assert_eq!(sanitize_gguf_name("Qwen3 32B (Q4_K_M)"), "qwen3-32b--q4_k_m");
        assert_eq!(sanitize_gguf_name("my.model_v1"), "my.model_v1");

        assert_eq!(split_part_info("foo-00001-of-00003"), Some((1, 3, "foo")));
        assert_eq!(split_part_info("model-2-of-4"), Some((2, 4, "model")));
        assert_eq!(split_part_info("no-parts-here"), None);
        assert_eq!(split_part_info("foo-of-3"), None);
        assert_eq!(split_part_info("foo-x-of-3"), None);

        let mut used = HashSet::new();
        assert_eq!(unique_model_name("m", &mut used), "m");
        assert_eq!(unique_model_name("m", &mut used), "m-2");
        assert_eq!(unique_model_name("m", &mut used), "m-3");
        assert_eq!(unique_model_name("k", &mut used), "k");
    }

    #[test]
    fn space_preflight_math() {
        assert_eq!(required_space_bytes(0), 0);
        assert_eq!(required_space_bytes(100), 110);
        assert_eq!(required_space_bytes(1_000_000_007), 1_100_000_007);
        // 超大数不再因乘法溢出反而变小，而是饱和到 u64::MAX
        assert_eq!(required_space_bytes(u64::MAX), u64::MAX);
        assert!(required_space_bytes(u64::MAX / 2) > u64::MAX / 2);

        // 边界：刚好等于所需（含 10% 余量）放行，差 1 字节就不放行
        assert!(space_allows(100, 110));
        assert!(!space_allows(100, 109));
        assert!(space_allows(100, u64::MAX));
        // 0 字节文件永远放行（哪怕磁盘 0 可用）
        assert!(space_allows(0, 0));
        // 超大文件在任何可用空间下都不放行
        assert!(!space_allows(u64::MAX, u64::MAX - 1));

        let zh = space_error_msg(false, 1100, 100);
        assert!(zh.contains("空间不足"), "zh msg: {zh}");
        assert!(zh.contains("还需释放"), "zh msg: {zh}");
        let en = space_error_msg(true, 1100, 100);
        assert!(en.contains("Not enough disk space"), "en msg: {en}");
        assert!(en.contains("release at least"), "en msg: {en}");
    }
}
