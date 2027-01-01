//! 服务页（启停、端口、自启、已加载模型）的 UI 事件。

use crate::*;
use std::rc::Rc;

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_start(move || {
        let settings_clone = lock(&state_c).settings.clone();
        // 探测放到后台：服务还不在线、端口又被别的程序占着时，直接说清楚是谁占的，不白白等超时也不卡界面
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let en = settings_clone.en;
            let host = settings_clone.effective_host();
            let port = settings_clone.port();
            if ollama::http_json(&host, "GET", "/api/version", None).is_err() && !settings::port_free(port) {
                if let Some((image, pid)) = settings::port_owner(port) {
                    let is_ollama = image.eq_ignore_ascii_case("ollama.exe") || image.eq_ignore_ascii_case("ollama app.exe");
                    if !is_ollama {
                        let msg = if en {
                            format!("Port {port} is in use by {image} (PID {pid}); choose another port on the Service page")
                        } else {
                            format!("端口 {port} 被 {image}（PID {pid}）占用，请在「服务」页换一个端口")
                        };
                        logging::warn(&msg);
                        let u = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = u.upgrade() {
                                ui.set_notice(msg.into());
                            }
                        });
                        return;
                    }
                }
            }
            let u = ui_weak.clone();
            let st2 = state_t.clone();
            let s2 = settings_clone.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = u.upgrade() {
                    spawn_settings_task(
                        ui.as_weak(),
                        st2,
                        s2.clone(),
                        s2,
                        false,
                        "Ollama 已启动".into(),
                        "Ollama started".into(),
                        "正在启动 Ollama…".into(),
                        "Starting Ollama…".into(),
                    );
                }
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_restart(move || {
        let settings_clone = lock(&state_c).settings.clone();
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        spawn_settings_task(ui_weak, state_t, settings_clone.clone(), settings_clone, true, "Ollama 已重启".into(), "Ollama restarted".into(), "正在重启 Ollama…".into(), "Restarting Ollama…".into());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_stop(move || {
        let en = lock(&state_c).settings.en;
        {
            let mut st = lock(&state_c);
            st.svc_busy = true;
            st.svc_task = l(en, "正在停止 Ollama…", "Stopping Ollama…");
        }
        ui_c.set_svc_busy(true);
        ui_c.set_svc_task(l(en, "正在停止 Ollama…", "Stopping Ollama…").into());
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            settings::stop_ollama();
            let snap = take_snapshot(&lock(&state_t).settings);
            post(ui_weak, state_t, move |ui, st, _| {
                st.svc_busy = false;
                st.svc_task.clear();
                apply_snapshot(ui, st, snap);
                render_all(ui, st);
                let en = st.settings.en;
                ui.set_notice(l(en, "已停止 Ollama", "Ollama stopped").into());
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_autostart_toggle(move |v| {
        let (mut st, en) = {
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.autostart = v;
            (st, en)
        };
        let res = settings::set_autostart(&st.settings);
        if let Err(e) = &res {
            st.settings.autostart = !v;
            ui_c.set_autostart(!v);
            ui_c.set_notice(format!("{}: {e}", l(en, "设置开机自启失败", "Failed to update autostart")).into());
        } else {
            let _ = settings::save_settings(&st.settings);
            ui_c.set_autostart(v);
            ui_c.set_notice(
                l(
                    en,
                    if v { "已开启开机自启（启动文件夹快捷方式）" } else { "已关闭开机自启" },
                    if v { "Autostart enabled (Startup folder shortcut)" } else { "Autostart disabled" },
                )
                .into(),
            );
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_startmode_toggle(move |v| {
        let mut st = lock(&state_c);
        st.settings.start_desktop_window = v;
        let _ = settings::save_settings(&st.settings);
        let en = st.settings.en;
        ui_c.set_start_desktop(v);
        ui_c.set_notice(
            l(
                en,
                if v { "启动方式：桌面窗口（重启 Ollama 后生效）" } else { "启动方式：后台 ollama serve（重启 Ollama 后生效）" },
                if v { "Start mode: desktop window (takes effect after restarting Ollama)" } else { "Start mode: background ollama serve (takes effect after restarting Ollama)" },
            )
            .into(),
        );
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_auto_start_open_toggle(move |v| {
        let mut st = lock(&state_c);
        st.settings.auto_start_open = v;
        let _ = settings::save_settings(&st.settings);
        let en = st.settings.en;
        ui_c.set_notice(
            l(
                en,
                if v { "打开面板时会自动启动 Ollama" } else { "打开面板时不再自动启动 Ollama" },
                if v { "Ollama will start automatically when the panel opens" } else { "Ollama will no longer start automatically when the panel opens" },
            )
            .into(),
        );
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_stop_on_close_toggle(move |v| {
        let mut st = lock(&state_c);
        st.settings.stop_engine_on_close = v;
        let _ = settings::save_settings(&st.settings);
        let en = st.settings.en;
        ui_c.set_notice(
            l(
                en,
                if v { "关闭面板时会同时关闭 Ollama 服务" } else { "关闭面板时保留 Ollama 服务在后台运行" },
                if v { "Closing the panel will also stop the Ollama service" } else { "Closing the panel will keep the Ollama service running in the background" },
            )
            .into(),
        );
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_unload_all(move || {
        let (host, names) = {
            let mut st = lock(&state_c);
            if st.svc_busy {
                return;
            }
            let names: Vec<String> = st.running.iter().map(|r| r.name.clone()).collect();
            if names.is_empty() {
                return;
            }
            st.svc_busy = true;
            (st.settings.effective_host(), names)
        };
        ui_c.set_svc_busy(true);
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let mut ok = 0usize;
            let mut last_err = String::new();
            for n in &names {
                match ollama::unload_model(&host, n) {
                    Ok(()) => ok += 1,
                    Err(e) => last_err = e,
                }
            }
            post(ui_weak, state_t, move |ui, st, state_arc| {
                st.svc_busy = false;
                ui.set_svc_busy(false);
                let en = st.settings.en;
                let msg = if last_err.is_empty() {
                    l(en, &format!("已卸下 {} 个已加载模型", ok), &format!("Unloaded {} loaded model(s)", ok))
                } else {
                    format!("{}: {last_err}", l(en, "全部卸载部分失败", "Unload all partially failed"))
                };
                ui.set_notice(msg.into());
                refresh_async_soon(ui, state_arc, false);
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_svc_autostart_minimized_toggle(move |v| {
        let (mut st, en) = {
            let mut st = lock(&state_c);
            let en = st.settings.en;
            st.settings.autostart_minimized = v;
            (st, en)
        };
        let mut ok = true;
        let mut err = String::new();
        if st.settings.autostart {
            if let Err(e) = settings::set_autostart(&st.settings) {
                st.settings.autostart_minimized = !v;
                ok = false;
                err = e;
            }
        }
        if ok {
            let _ = settings::save_settings(&st.settings);
            ui_c.set_autostart_minimized(v);
            ui_c.set_notice(
                l(
                    en,
                    if v { "开机自启会在托盘静默启动，不弹窗" } else { "开机自启会正常打开面板窗口" },
                    if v { "Autostart will start silently in the tray" } else { "Autostart will open the panel window" },
                )
                .into(),
            );
        } else {
            ui_c.set_autostart_minimized(!v);
            ui_c.set_notice(format!("{}: {err}", l(en, "更新开机自启失败", "Failed to update autostart")).into());
        }
    });
}
}
