//! 全局设置页与面板页的 UI 事件。

use crate::*;
use std::rc::Rc;

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_save_port(move || {
        let (old, en) = {
            let st = lock(&state_c);
            (st.settings.clone(), st.settings.en)
        };
        let port_txt = ui_c.get_set_port().trim().to_string();
        let port = match port_txt.parse::<u16>() {
            Ok(p) if (1025..=65535).contains(&p) => p,
            _ => {
                ui_c.set_notice(l(en, "端口必须是 1025–65535 的整数", "Port must be an integer from 1025 to 65535").into());
                return;
            }
        };
        if port == old.port() {
            ui_c.set_notice(l(en, "端口没有变化", "Port unchanged").into());
            return;
        }
        if !settings::port_free(port) {
            let msg = port_in_use_msg(en, port, &format!("端口 {port} 已被占用，换一个"), &format!("Port {port} is in use; choose another"));
            logging::warn(&msg);
            ui_c.set_notice(msg.into());
            return;
        }
        let mut new_s = old.clone();
        new_s.set_port(port);
        let ui_weak = ui_c.as_weak();
        spawn_settings_task(ui_weak, state_c.clone(), new_s, old, true, format!("端口已切换为 {port}"), format!("Port switched to {port}"), format!("正在切换端口到 {port}…"), format!("Switching port to {port}…"));
    });
}

{
    let ui_c = ui.clone();
    let _state_c = state.clone();
    ui.on_settings_browse_exe(move || {
        if let Some(p) = rfd::FileDialog::new().add_filter("Ollama", &["exe"]).pick_file() {
            ui_c.set_set_exe(p.to_string_lossy().to_string().into());
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_save_exe(move || {
        let mut st = lock(&state_c);
        let en = st.settings.en;
        let p = ui_c.get_set_exe().trim().to_string();
        if !p.is_empty() && !Path::new(&p).is_file() {
            drop(st);
            ui_c.set_notice(l(en, "找不到这个 ollama.exe 文件", "Cannot find this ollama.exe file").into());
            return;
        }
        st.settings.ollama_exe = p;
        let _ = settings::save_settings(&st.settings);
        render_settings(&ui_c, &mut st);
        render_service(&ui_c, &mut st);
        render_engine(&ui_c, &mut st);
        ui_c.set_notice(l(en, "已记住 Ollama 程序位置", "Ollama executable path saved").into());
    });
}

{
    let ui_c = ui.clone();
    ui.on_settings_browse_dir(move || {
        if let Some(p) = rfd::FileDialog::new().pick_folder() {
            ui_c.set_set_models_dir(p.to_string_lossy().to_string().into());
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_download_dir_browse(move || {
        if let Some(p) = rfd::FileDialog::new().pick_folder() {
            let s = p.to_string_lossy().to_string();
            let _ = std::fs::create_dir_all(&p);
            ui_c.set_set_download_dir(s.clone().into());
            let mut st = lock(&state_c);
            st.settings.download_dir = s;
            let _ = settings::save_settings(&st.settings);
            let en = st.settings.en;
            drop(st);
            ui_c.set_notice(l(en, "已设置下载目录（引擎更新包、导出的日志保存到这里）", "Download folder set (engine updates and log exports are saved here)").into());
        }
    });
}

{
    let _ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_open_dir(move || {
        let dir = lock(&state_c).settings.effective_models_dir();
        let _ = std::fs::create_dir_all(&dir);
        sysinfo::open_folder(&dir);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_apply_dir(move |move_models| {
        let (old, en) = {
            let st = lock(&state_c);
            (st.settings.clone(), st.settings.en)
        };
        let new_dir = ui_c.get_set_models_dir().trim().to_string();
        if new_dir.is_empty() {
            ui_c.set_notice(l(en, "请填写模型目录", "Enter a models folder").into());
            return;
        }
        if Path::new(&new_dir) == Path::new(&old.effective_models_dir()) {
            ui_c.set_notice(l(en, "模型目录没有变化", "Models folder unchanged").into());
            return;
        }
        let old_dir = old.effective_models_dir();
        let mut new_s = old.clone();
        new_s.models_dir = new_dir.clone();
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        {
            let mut st = lock(&state_c);
            st.svc_busy = true;
            st.set_busy = true;
            st.svc_task = l(en, if move_models { "正在复制模型文件…" } else { "正在切换模型目录…" }, if move_models { "Copying models…" } else { "Switching models folder…" });
            st.set_task = st.svc_task.clone();
        }
        ui_c.set_svc_busy(true);
        ui_c.set_set_busy(true);
        let task = l(en, if move_models { "正在复制模型文件…" } else { "正在切换模型目录…" }, if move_models { "Copying models…" } else { "Switching models folder…" });
        ui_c.set_svc_task(task.clone().into());
        ui_c.set_set_task(task.into());
        thread::spawn(move || {
            let mut copy_err: Option<String> = None;
            let mut copied_info = String::new();
            if move_models {
                let src = Path::new(&old_dir);
                let dst = Path::new(&new_dir);
                let (sb, sf) = settings::dir_stats(src);
                if sf > 0 {
                    if let Err(e) = settings::copy_dir_recursive(src, dst) {
                        copy_err = Some(e);
                    } else {
                        let (db, df) = settings::dir_stats(dst);
                        if df < sf {
                            copy_err = Some(format!(
                                "{}: {} {} < {} {}",
                                if en { "file count mismatch" } else { "复制后文件数不一致" },
                                df,
                                if en { "files" } else { "个" },
                                sf,
                                if en { "source files" } else { "个原文件" }
                            ));
                        } else {
                            copied_info = format!(
                                "{} {} · {} {} → {:.1}%",
                                sf,
                                if en { "files copied" } else { "个文件已复制" },
                                ollama::fmt_bytes(db),
                                if en { "total" } else { "合计" },
                                if sb > 0 { db as f64 / sb as f64 * 100.0 } else { 100.0 }
                            );
                        }
                    }
                } else {
                    copied_info = l(en, "原模型目录为空，无需复制", "Source folder empty; nothing to copy");
                }
            }
            let mut res: Result<(), String> = match copy_err {
                Some(e) => Err(format!("{}: {e}", if en { "Copy failed" } else { "复制失败" })),
                None => {
                    let r = settings::restart_ollama(&new_s);
                    if r.is_ok() {
                        let _ = settings::save_settings(&new_s);
                    }
                    r
                }
            };
            let mut active = new_s.clone();
            if res.is_err() {
                let _ = settings::save_settings(&old);
                match settings::restart_ollama(&old) {
                    Ok(()) => {
                        res = Err(format!("{}; {}", res.err().unwrap_or_default(), if en { "rolled back to previous folder" } else { "已还原为原模型目录" }));
                    }
                    Err(e2) => {
                        res = Err(format!("{}; {}: {e2}", res.err().unwrap_or_default(), if en { "rollback failed" } else { "还原也失败" }));
                    }
                }
                active = old.clone();
            }
            let snap = take_snapshot(&active);
            post(ui_weak, state_t, move |ui, st, _| {
                st.svc_busy = false;
                st.set_busy = false;
                st.svc_task.clear();
                st.set_task.clear();
                if res.is_ok() {
                    st.settings = active.clone();
                    st.models_dir_info = format!(
                        "{}: {} · {}",
                        if en { "Models folder" } else { "模型目录" },
                        active.effective_models_dir(),
                        copied_info
                    );
                }
                apply_snapshot(ui, st, snap);
                render_all(ui, st);
                let en = st.settings.en;
                match res {
                    Ok(()) => {
                        let msg = l(en, &format!("模型目录已切换到 {}（{}）", active.effective_models_dir(), copied_info), &format!("Models folder switched to {} ({})", active.effective_models_dir(), copied_info));
                        ui.set_notice(msg.into());
                    }
                    Err(e) => {
                        ui.set_notice(format!("{}: {e}", l(en, "切换模型目录失败", "Failed to switch models folder")).into());
                    }
                }
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_lan_toggle(move |v| {
        if v {
            // Never turn LAN on directly: ask for confirmation first.
            ui_c.set_set_lan(false);
            let ui_weak = ui_c.as_weak();
            let state_w = state_c.clone();
            let port = { lock(&state_c).settings.port() };
            thread::spawn(move || {
                let (ip, prefix) = settings::local_lan_info();
                let subnet = settings::ipv4_network(&ip, prefix);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        let _en = lock(&state_w).settings.en;
                        let hint_zh = format!(
                            "本机局域网 IP：{ip}\n将放行网段：{subnet}（仅此网段可访问，端口 {port}）\n\n开启后，同网段任何设备都能使用你的模型（无密码），也能下载或删除模型。\nWindows 防火墙只放行该网段访问端口 {port}；需要管理员批准，关闭或卸载时会删除规则。\n\n确认后会弹出管理员授权窗口（UAC），请点「是」。"
                        );
                        let hint_en = format!(
                            "Local LAN IP: {ip}\nSubnet to allow: {subnet} (this subnet only, port {port})\n\nOnce enabled, any device on this subnet can use your models (no password) and pull or delete models.\nWindows Firewall will only allow this subnet to reach port {port}; administrator approval is required, and the rule is removed when disabled or uninstalled.\n\nAfter confirming, a UAC prompt appears — click \"Yes\"."
                        );
                        spawn_dialog_open(&ui, &state_w, 7, "开启局域网访问？", "Enable LAN access?", &hint_zh, &hint_en, "", "", "", false);
                        ui.set_set_lan(false);
                    }
                });
            });
        } else {
            // Closing never asks for confirmation: restore 127.0.0.1 right away,
            // then try to remove the firewall rule (may prompt for elevation).
            let old = { lock(&state_c).settings.clone() };
            let mut new_s = old.clone();
            new_s.lan = false;
            new_s.env.remove("OLLAMA_HOST");
            new_s.env.remove("OLLAMA_ORIGINS");
            let success_zh = "局域网访问已关闭，已还原为 127.0.0.1".to_string();
            let success_en = "LAN access disabled; restored to 127.0.0.1".to_string();
            let task_zh = "正在关闭局域网访问…".to_string();
            let task_en = "Disabling LAN access…".to_string();
            spawn_settings_task(ui_c.as_weak(), state_c.clone(), new_s, old, true, success_zh, success_en, task_zh, task_en);
            let fw_ui = ui_c.as_weak();
            let fw_state = state_c.clone();
            thread::spawn(move || {
                if let Err(e) = firewall_remove_lan() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = fw_ui.upgrade() {
                            let en = lock(&fw_state).settings.en;
                            ui.set_notice(l(en, &format!("局域网已关闭，但删除防火墙规则失败：{e}"), &format!("LAN disabled, but removing the firewall rule failed: {e}")).into());
                        }
                    });
                }
            });
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_kv_select(move |v_sh| {
        let v = v_sh.to_string();
        let mut st = lock(&state_c);
        let en = st.settings.en;
        st.settings.env.insert("OLLAMA_KV_CACHE_TYPE".into(), v.clone());
        let fa = if v == "f16" { "0" } else { "1" };
        st.settings.env.insert("OLLAMA_FLASH_ATTENTION".into(), fa.into());
        let _ = settings::save_settings(&st.settings);
        render_settings(&ui_c, &mut st);
        ui_c.set_notice(l(en, "已保存 KV cache / Flash Attention 设置，重启 Ollama 后生效", "KV cache / Flash Attention saved; restart Ollama to apply").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_fa_select(move |v_sh| {
        let v = v_sh.to_string();
        let mut st = lock(&state_c);
        let en = st.settings.en;
        st.settings.env.insert("OLLAMA_FLASH_ATTENTION".into(), v);
        let _ = settings::save_settings(&st.settings);
        render_settings(&ui_c, &mut st);
        ui_c.set_notice(l(en, "已保存 Flash Attention 设置，重启 Ollama 后生效", "Flash Attention saved; restart Ollama to apply").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_parallel_select(move |v_sh| {
        let v = v_sh.to_string();
        let mut st = lock(&state_c);
        let en = st.settings.en;
        st.settings.env.insert("OLLAMA_NUM_PARALLEL".into(), v);
        let _ = settings::save_settings(&st.settings);
        render_settings(&ui_c, &mut st);
        ui_c.set_notice(l(en, "已保存并发设置，重启 Ollama 后生效", "Parallel setting saved; restart Ollama to apply").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_maxloaded_select(move |v_sh| {
        let v = v_sh.to_string();
        let mut st = lock(&state_c);
        let en = st.settings.en;
        st.settings.env.insert("OLLAMA_MAX_LOADED_MODELS".into(), v);
        let _ = settings::save_settings(&st.settings);
        render_settings(&ui_c, &mut st);
        ui_c.set_notice(l(en, "已保存同时驻留模型数，重启 Ollama 后生效", "Max loaded models saved; restart Ollama to apply").into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_env_save(move || {
        let (old, en) = {
            let st = lock(&state_c);
            (st.settings.clone(), st.settings.en)
        };
        let text = ui_c.get_set_env_text().to_string();
        let mut new_env = BTreeMap::new();
        for k in [
            "OLLAMA_KV_CACHE_TYPE",
            "OLLAMA_FLASH_ATTENTION",
            "OLLAMA_NUM_PARALLEL",
            "OLLAMA_MAX_LOADED_MODELS",
        ] {
            if let Some(v) = old.env.get(k) {
                new_env.insert(k.to_string(), v.clone());
            }
        }
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                ui_c.set_notice(l(en, &format!("第 {} 行缺少 = ：{line}", ln + 1), &format!("Line {} is missing =: {line}", ln + 1)).into());
                return;
            };
            let k = k.trim();
            let v = v.trim();
            if k.is_empty() || !k.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                ui_c.set_notice(l(en, &format!("第 {} 行变量名不合法：{k}", ln + 1), &format!("Invalid variable name on line {}: {k}", ln + 1)).into());
                return;
            }
            if MANAGED_ENV.contains(&k) {
                ui_c.set_notice(l(en, &format!("{k} 由面板自动管理（端口/局域网/模型目录/KV/并发），无需手写"), &format!("{k} is managed by the panel (port/LAN/models folder/KV/parallel); no need to type it")).into());
                return;
            }
            new_env.insert(k.to_string(), v.to_string());
        }
        let mut new_s = old.clone();
        new_s.env = new_env;
        let ui_weak = ui_c.as_weak();
        spawn_settings_task(ui_weak, state_c.clone(), new_s, old, true, "环境变量已保存，Ollama 已重启".into(), "Environment saved; Ollama restarted".into(), "正在保存环境变量并重启 Ollama…".into(), "Saving environment and restarting Ollama…".into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_restart(move || {
        let old = lock(&state_c).settings.clone();
        let en = old.en;
        let ui_weak = ui_c.as_weak();
        spawn_settings_task(ui_weak, state_c.clone(), old.clone(), old, true, "Ollama 已重启".into(), "Ollama restarted".into(), "正在重启 Ollama…".into(), "Restarting Ollama…".into());
        let _ = en;
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_debug_log_toggle(move |v| {
        let old = lock(&state_c).settings.clone();
        let en = old.en;
        let mut new_s = old.clone();
        new_s.debug_log = v;
        logging::info(&format!("debug_log toggled -> {v}, restarting engine"));
        let ui_weak = ui_c.as_weak();
        spawn_settings_task(
            ui_weak,
            state_c.clone(),
            new_s,
            old,
            true,
            if v { "已开启引擎详细日志，Ollama 已重启".into() } else { "已关闭引擎详细日志，Ollama 已重启".into() },
            if v { "Detailed engine log enabled; Ollama restarted".into() } else { "Detailed engine log disabled; Ollama restarted".into() },
            "正在应用日志级别并重启 Ollama…".into(),
            "Applying log level and restarting Ollama…".into(),
        );
        let _ = en;
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_tray_on_close_toggle(move |v| {
        let mut st = lock(&state_c);
        st.settings.tray_on_close = v;
        let en = st.settings.en;
        let _ = settings::save_settings(&st.settings);
        logging::info(&format!("tray_on_close toggled -> {v}"));
        ui_c.set_notice(
            l(
                en,
                if v { "关闭窗口时最小化到托盘：已开启" } else { "关闭窗口时最小化到托盘：已关闭（关闭即退出）" },
                if v { "Minimize to tray on close: on" } else { "Minimize to tray on close: off (close quits)" },
            )
            .into(),
        );
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_dark_toggle(move |v| {
        let mut st = lock(&state_c);
        st.settings.dark = v;
        let en = st.settings.en;
        let _ = settings::save_settings(&st.settings);
        logging::info(&format!("dark theme toggled -> {v}"));
        ui_c.set_dark(v);
        ui_c.global::<Palette>().set_dark(v);
        ui_c.set_notice(
            l(
                en,
                if v { "已切换到深色主题" } else { "已切换到浅色主题" },
                if v { "Switched to dark theme" } else { "Switched to light theme" },
            )
            .into(),
        );
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_export_config(move || {
        let en = lock(&state_c).settings.en;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let dl_dir = lock(&state_c).settings.effective_download_dir();
        let _ = std::fs::create_dir_all(&dl_dir);
        let mut dlg = rfd::FileDialog::new()
            .set_file_name(format!("ollama-panel-settings-{stamp}.json"))
            .add_filter("JSON", &["json"]);
        if dl_dir.is_dir() {
            dlg = dlg.set_directory(&dl_dir);
        }
        if let Some(path) = dlg.save_file() {
            match settings::export_settings(&path) {
                Ok(()) => {
                    let keys = settings::secret_env_keys(&lock(&state_c).settings);
                    let msg = if keys.is_empty() {
                        l(en, &format!("配置已导出：{}", path.display()), &format!("Settings exported: {}", path.display()))
                    } else {
                        let joined = keys.join(", ");
                        l(en,
                            &format!("配置已导出：{}（注意：文件里明文包含环境变量 {joined}，可能含凭据，分享前请先删掉）", path.display()),
                            &format!("Settings exported: {} (note: plaintext env {joined} may contain credentials — remove them before sharing)", path.display()))
                    };
                    ui_c.set_notice(msg.into());
                }
                Err(e) => ui_c.set_notice(format!("{}: {e}", l(en, "导出配置失败", "Export failed")).into()),
            }
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_settings_import_config(move || {
        let old = lock(&state_c).settings.clone();
        let en = old.en;
        let dl_dir = old.effective_download_dir();
        let mut dlg = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .add_filter("All files", &["*"]);
        if dl_dir.is_dir() {
            dlg = dlg.set_directory(&dl_dir);
        }
        let Some(path) = dlg.pick_file() else {
            return;
        };
        match settings::import_settings_file(&path) {
            Ok(mut new_s) => {
                // 界面语言不跟着配置跳变，导入后仍然是当前语言
                new_s.en = old.en;
                logging::info(&format!("importing settings from {}; restarting engine", path.display()));
                let ui_weak = ui_c.as_weak();
                spawn_settings_task(
                    ui_weak,
                    state_c.clone(),
                    new_s,
                    old,
                    true,
                    "配置已导入并应用".into(),
                    "Settings imported and applied".into(),
                    "正在导入配置并重启 Ollama…".into(),
                    "Importing settings and restarting Ollama…".into(),
                );
            }
            Err(e) => {
                logging::warn(&format!("import settings failed: {e}"));
                let why = if e.contains("not a settings file") {
                    l(en, "这不是本程序的配置文件（没有可识别的设置字段）", "Not a settings export from this app (no recognizable settings fields)")
                } else if e.contains("not a settings object") {
                    l(en, "文件内容不是 JSON 对象，不是配置文件", "File is not a JSON object; not a settings export")
                } else if e.contains("expected") || e.contains("line ") && e.contains("column ") {
                    l(en, &format!("不是有效的 JSON 文件（{e}）"), &format!("Not valid JSON ({e})"))
                } else {
                    e.clone()
                };
                ui_c.set_notice(format!("{}: {why}", l(en, "导入配置失败", "Import failed")).into());
            }
        }
    });
}
}
