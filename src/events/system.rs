//! 日志页、引擎页与面板更新的 UI 事件。

use crate::*;
use std::rc::Rc;

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_logs_refresh(move || {
        let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
        let (meta, text) = sysinfo::read_logs(en, verbose);
        ui_c.set_log_meta(meta.into());
        ui_c.set_log_text(text.into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_logs_open_dir(move || {
        let dir = logging::log_dir();
        let _ = std::fs::create_dir_all(&dir);
        sysinfo::open_folder(&dir.to_string_lossy());
        let en = lock(&state_c).settings.en;
        ui_c.set_notice(l(en, "已打开日志目录（data\\logs）", "Opened log folder (data\\logs)").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_logs_export(move || {
        let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
        let (meta, text) = sysinfo::read_logs(en, verbose);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let default_name = format!("ollama-logs-{stamp}.txt");
        let dl_dir = lock(&state_c).settings.effective_download_dir();
        let _ = std::fs::create_dir_all(&dl_dir);
        let mut dlg = rfd::FileDialog::new().set_file_name(&default_name).add_filter("Text", &["txt", "log"]);
        if dl_dir.is_dir() {
            dlg = dlg.set_directory(&dl_dir);
        }
        if let Some(path) = dlg.save_file() {
            let body = format!("# {meta}\n\n{text}");
            match std::fs::write(&path, body) {
                Ok(()) => ui_c.set_notice(l(en, &format!("日志已导出：{}", path.display()), &format!("Logs exported: {}", path.display())).into()),
                Err(e) => ui_c.set_notice(format!("{}: {e}", l(en, "导出失败", "Export failed")).into()),
            }
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_engine_open_release(move || {
        sysinfo::open_url("https://github.com/ollama/ollama/releases/latest");
        let en = lock(&state_c).settings.en;
        ui_c.set_notice(l(en, "已在浏览器打开发布页", "Opened release page in browser").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_engine_check(move || {
        // 唯一的“检查官方最新版”入口（服务页的重复入口已合并到这里）
        let en = {
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.engine_checking = true;
            st.engine_msg = l(en, "正在检查官方最新版本…", "Checking latest release…");
            en
        };
        ui_c.set_engine_checking(true);
        ui_c.set_engine_update_msg(l(en, "正在检查官方最新版本…", "Checking latest release…").into());
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let res = ollama::latest_ollama_version();
            post(ui_weak, state_t, move |ui, st, _| {
                st.engine_checking = false;
                let en = st.settings.en;
                match res {
                    Ok(v) => {
                        st.latest_version = v.clone();
                        let cur = st.version.trim_start_matches('v').to_string();
                        let latest = v.trim_start_matches('v');
                        st.engine_msg = if cur == latest {
                            l(en, "已是最新版本", "Already on the latest version")
                        } else if cur.is_empty() {
                            l(en, "未能读取本机版本，请确认 Ollama 在线", "Cannot read local version; check Ollama is online")
                        } else {
                            l(en, &format!("官方最新：{latest}（当前 {cur}）。可使用下方按钮更新内置引擎。"), &format!("Official latest: {latest} (current {cur}). Use the button below to update the bundled engine."))
                        };
                    }
                    Err(_) => st.engine_msg = l(en, "检查更新失败（网络或 GitHub 限制）", "Update check failed (network or GitHub rate limit)"),
                }
                logging::info(&format!("engine update check finished: {}", if st.engine_msg.is_empty() { "-" } else { &st.engine_msg }));
                render_service(ui, st);
                render_engine(ui, st);
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_engine_update_cancel(move || {
        let st = lock(&state_c);
        st.engine_cancel.store(true, Ordering::Relaxed);
        let en = st.settings.en;
        drop(st);
        ui_c.set_engine_update_msg(l(en, "正在取消更新…", "Cancelling update…").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_engine_update_start(move || {
        // 已经确认是最新版本时，不直接开始下载约 1.7GB 的官方包，先弹确认框（用户可能只是想修复重装）
        let (already_latest, latest) = {
            let st = lock(&state_c);
            let cur = st.version.trim().trim_start_matches('v').to_string();
            let latest = st.latest_version.trim().trim_start_matches('v').to_string();
            let same = !cur.is_empty() && !latest.is_empty() && cur == latest;
            (same, latest)
        };
        if already_latest {
            spawn_dialog_open(
                &ui_c,
                &state_c,
                10,
                "重新下载并更新引擎？",
                "Re-download and update the engine?",
                &format!("当前引擎已是最新版本 v{latest}。重新更新会重新下载官方引擎包（约 1.7GB）并覆盖内置引擎，确定继续吗？"),
                &format!("The engine is already on the latest version v{latest}. Re-updating downloads the official package again (about 1.7 GB) and overwrites the bundled engine. Continue?"),
                "",
                "",
                "",
                false,
            );
            return;
        }
        start_engine_update(&ui_c, &state_c);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_panel_open_release(move || {
        let (en, url) = {
            let st = lock(&state_c);
            let repo = update::repo_slug();
            let url = if !st.panel_url.is_empty() {
                st.panel_url.clone()
            } else {
                update::release_page_url(&repo)
            };
            (st.settings.en, url)
        };
        if url.is_empty() {
            let msg = l(en, "尚未配置面板更新渠道", "Panel update channel is not configured");
            ui_c.set_notice(msg.clone().into());
            let mut st = lock(&state_c);
            st.panel_msg = msg;
            render_engine(&ui_c, &mut st);
            return;
        }
        sysinfo::open_url(&url);
        ui_c.set_notice(l(en, "已在浏览器打开发布页", "Opened release page in browser").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_panel_check(move || {
        let (en, repo) = {
            let mut st = lock(&state_c);
            if st.panel_checking || st.panel_busy {
                return;
            }
            let repo = update::repo_slug();
            let en = st.settings.en;
            if repo.is_empty() {
                let msg = l(en, "尚未配置面板更新渠道", "Panel update channel is not configured");
                st.panel_msg = msg.clone();
                drop(st);
                ui_c.set_notice(msg.into());
                let mut st = lock(&state_c);
                render_engine(&ui_c, &mut st);
                return;
            }
            st.panel_checking = true;
            st.panel_msg = l(en, "正在检查面板更新…", "Checking panel updates…");
            (en, repo)
        };
        {
            let mut st = lock(&state_c);
            render_engine(&ui_c, &mut st);
        }
        ui_c.set_notice(l(en, "正在检查面板更新…", "Checking panel updates…").into());
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let res = update::check_latest(&repo, en);
            post(ui_weak, state_t, move |ui, st, _| {
                st.panel_checking = false;
                let en = st.settings.en;
                let cur = update::PANEL_VERSION;
                match res {
                    Ok(info) => {
                        st.panel_latest = info.tag.clone();
                        st.panel_url = if info.html_url.is_empty() {
                            update::release_page_url(&repo)
                        } else {
                            info.html_url.clone()
                        };
                        let newer = update::is_newer(&info.tag, cur);
                        st.panel_has_update = newer;
                        if newer {
                            st.panel_asset = info.asset.clone();
                            if info.asset.is_some() {
                                st.panel_msg = l(
                                    en,
                                    &format!(
                                        "发现新版本 {}（当前 v{cur}）。可下载并运行安装程序完成更新。",
                                        info.tag
                                    ),
                                    &format!(
                                        "New version {} is available (current v{cur}). Download and run the installer to update.",
                                        info.tag
                                    ),
                                );
                            } else {
                                st.panel_msg = l(
                                    en,
                                    &format!(
                                        "发现新版本 {}（当前 v{cur}），但 Release 中没有匹配本版本（{}）的安装程序，请前往发布页下载。",
                                        info.tag,
                                        update::edition()
                                    ),
                                    &format!(
                                        "New version {} is available (current v{cur}), but this release has no installer matching the {} edition. Open the release page to download.",
                                        info.tag,
                                        update::edition()
                                    ),
                                );
                            }
                        } else {
                            st.panel_asset = None;
                            let online = info.tag.trim().to_string();
                            if !online.is_empty() && !update::same_version(&online, cur) {
                                // 线上最新比当前运行的版本还低：本地是尚未发布的开发版，不必更新
                                st.panel_msg = l(
                                    en,
                                    &format!("当前 v{cur} 高于线上最新 {online}（本地未发布版本），无需更新"),
                                    &format!("Current v{cur} is ahead of the latest release {online} (local unreleased build); no update needed"),
                                );
                            } else {
                                st.panel_msg = l(
                                    en,
                                    &format!("已是最新版本 v{cur}"),
                                    &format!("Already up to date (v{cur})"),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        st.panel_has_update = false;
                        st.panel_asset = None;
                        st.panel_msg = explain_error(en, &e);
                    }
                }
                ui.set_notice(st.panel_msg.clone().into());
                render_engine(ui, st);
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_panel_update_cancel(move || {
        let st = lock(&state_c);
        st.panel_cancel.store(true, Ordering::Relaxed);
        let en = st.settings.en;
        drop(st);
        ui_c.set_panel_msg(l(en, "正在取消下载…", "Cancelling download…").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_panel_update_start(move || {
        let (asset, dl_dir, cancel, en) = {
            let mut st = lock(&state_c);
            if st.panel_busy || st.panel_checking {
                return;
            }
            let Some(asset) = st.panel_asset.clone() else {
                return;
            };
            st.panel_busy = true;
            st.panel_progress = 0.0;
            st.panel_cancel = Arc::new(AtomicBool::new(false));
            st.panel_msg = l(
                st.settings.en,
                "准备下载面板安装程序…",
                "Preparing to download the panel installer…",
            );
            (
                asset,
                st.settings.effective_download_dir(),
                st.panel_cancel.clone(),
                st.settings.en,
            )
        };
        {
            let mut st = lock(&state_c);
            render_engine(&ui_c, &mut st);
        }
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let ui_p = ui_weak.clone();
            let res = update::download_installer(&asset, &dl_dir, en, &cancel, |msg, ratio| {
                let uw = ui_p.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_panel_progress(ratio.clamp(0.0, 1.0));
                        ui.set_panel_msg(msg.clone().into());
                    }
                });
            });
            post(ui_weak, state_t, move |ui, st, _| {
                st.panel_busy = false;
                let en = st.settings.en;
                match res {
                    Ok(path) => {
                        st.panel_progress = 1.0;
                        match update::launch_installer(&path, en) {
                            Ok(()) => {
                                st.panel_msg = l(
                                    en,
                                    "已启动安装程序，请按向导完成面板更新。",
                                    "Installer launched; follow the wizard to finish updating the panel.",
                                );
                            }
                            Err(e) => st.panel_msg = e,
                        }
                    }
                    Err(e) => {
                        st.panel_progress = 0.0;
                        if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                            st.panel_msg = l(en, "已取消下载，未改动当前程序", "Download cancelled; current app unchanged");
                        } else {
                            st.panel_msg = format!("{}: {}", l(en, "更新失败", "Update failed"), explain_error(en, &e));
                        }
                    }
                }
                ui.set_notice(st.panel_msg.clone().into());
                render_engine(ui, st);
            });
        });
    });
}
}

/// 后台下载并更新内置引擎（由「下载并更新引擎」按钮或 kind 10 确认框触发）。
pub(super) fn start_engine_update(ui_c: &Rc<AppWindow>, state_c: &Arc<Mutex<AppState>>) {
    let (settings_clone, cancel, en, busy) = {
        let mut st = lock(state_c);
        if st.engine_busy {
            return;
        }
        st.engine_busy = true;
        st.engine_progress = 0.0;
        st.engine_cancel = Arc::new(AtomicBool::new(false));
        st.engine_msg = l(st.settings.en, "准备更新内置引擎…", "Preparing engine update…");
        (st.settings.clone(), st.engine_cancel.clone(), st.settings.en, true)
    };
    ui_c.set_engine_busy(busy);
    ui_c.set_engine_progress(0.0);
    ui_c.set_engine_update_msg(l(en, "准备更新内置引擎…", "Preparing engine update…").into());
    let ui_weak = ui_c.as_weak();
    let state_t = state_c.clone();
    thread::spawn(move || {
        let ui_p = ui_weak.clone();
        let res = engine::update_engine(&settings_clone, &cancel, |msg, ratio| {
            let uw = ui_p.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    ui.set_engine_progress(ratio.clamp(0.0, 1.0));
                    ui.set_engine_update_msg(msg.clone().into());
                }
            });
        });
        let snap = take_snapshot(&lock(&state_t).settings);
        post(ui_weak, state_t, move |ui, st, _| {
            st.engine_busy = false;
            st.engine_progress = if res.is_ok() { 1.0 } else { st.engine_progress };
            apply_snapshot(ui, st, snap);
            let en = st.settings.en;
            match res {
                Ok(exe) => {
                    st.engine_msg = l(en, &format!("内置引擎已更新：{}", exe.display()), &format!("Bundled engine updated: {}", exe.display()));
                    ui.set_engine_update_msg(st.engine_msg.clone().into());
                    ui.set_notice(l(en, "内置引擎更新完成", "Bundled engine updated").into());
                }
                Err(e) => {
                    if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                        st.engine_msg = l(en, "已取消更新，原引擎未改动", "Update cancelled; engine unchanged");
                    } else {
                        st.engine_msg = format!("{}: {}", l(en, "更新失败", "Update failed"), explain_error(en, &e));
                    }
                    ui.set_engine_update_msg(st.engine_msg.clone().into());
                    ui.set_notice(st.engine_msg.clone().into());
                }
            }
            render_all(ui, st);
        });
    });
}
