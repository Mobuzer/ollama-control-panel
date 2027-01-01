//! 窗口关闭、刷新、语言切换、切页与首次引导的 UI 事件。

use crate::*;
use std::rc::Rc;

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let state_c = state.clone();
    let ui_weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        let (stop, tray_on, hint_ack, dialog_kind, onboard) = {
            let st = lock(&state_c);
            let ui_ref = match ui_weak.upgrade() {
                Some(u) => u,
                None => return slint::CloseRequestResponse::HideWindow,
            };
            (
                st.settings.stop_engine_on_close,
                st.settings.tray_on_close,
                st.settings.tray_close_hint_ack,
                ui_ref.get_dialog_kind(),
                ui_ref.get_onboard_show(),
            )
        };
        if tray_on {
            // 第一次关闭：先在窗口里说清楚「关闭 = 最小化到托盘」，
            // 用户点「确认并最小化到托盘」才真的隐藏，之后不再提示。
            if !hint_ack && dialog_kind == 0 && !onboard {
                if let Some(u) = ui_weak.upgrade() {
                    crate::show_tray_close_hint(&u, &state_c);
                }
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            logging::info("close requested -> hidden to tray");
            save_window_geometry(&state_c);
            #[cfg(target_os = "windows")]
            tray::notify_hidden();
            return slint::CloseRequestResponse::HideWindow;
        }
        logging::info(&format!("close requested (stop_engine_on_close={stop})"));
        save_window_geometry(&state_c);
        if stop {
            settings::stop_ollama();
        }
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_refresh_all(move || {
        refresh_async(&ui_c, &state_c, true);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_lang_toggle(move || {
        let mut st = lock(&state_c);
        st.settings.en = !st.settings.en;
        let en = st.settings.en;
        let _ = settings::save_settings(&st.settings);
        #[cfg(target_os = "windows")]
        tray::set_lang(en);
        let old_status = ui_c.get_chat_status().to_string();
        render_all(&ui_c, &mut st);
        if ui_c.get_page() == 4 {
            let (meta, text) = sysinfo::read_logs(en, st.settings.debug_log);
            ui_c.set_log_meta(meta.into());
            ui_c.set_log_text(text.into());
        }
        let new_status = chat_status(en, &old_status);

        ui_c.set_chat_status(new_status.into());
        let notice = l(en, "已切换为中文界面", "Switched to English");
        ui_c.set_notice(notice.into());
    });
}

{
    let state_c = state.clone();
    let ui_c = ui.clone();
    ui.on_set_tab(move |i| {
        ui_c.set_page(i);
        if i == 4 {
            let (en, verbose) = { let s = lock(&state_c).settings.clone(); (s.en, s.debug_log) };
            let (meta, text) = sysinfo::read_logs(en, verbose);
            ui_c.set_log_meta(meta.into());
            ui_c.set_log_text(text.into());
        } else if i == 3 || i == 5 || i == 2 {
            let mut st = lock(&state_c);
            if i == 3 {
                render_settings(&ui_c, &mut st);
            } else if i == 5 {
                render_engine(&ui_c, &mut st);
            } else {
                render_service(&ui_c, &mut st);
            }
        } else if i == 6 {
            let mut st = lock(&state_c);
            render_settings(&ui_c, &mut st);
            render_engine(&ui_c, &mut st);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_onboard_close(move |target| {
        {
            let mut st = lock(&state_c);
            if !st.settings.onboarded {
                st.settings.onboarded = true;
                let _ = settings::save_settings(&st.settings);
            }
        }
        ui_c.set_onboard_show(false);
        if target >= 0 {
            ui_c.invoke_set_tab(target);
        }
        // 引导看完后，AMD 版再补一次 ROCm 未实机验证提示
        crate::maybe_show_rocm_notice(&ui_c, &state_c);
    });
}
}
