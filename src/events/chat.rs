//! 对话页的 UI 事件。

use crate::*;
use std::rc::Rc;

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_chat_model_select(move |val| {
        let mut st = lock(&state_c);
        let names: Vec<String> = st.models.iter().map(|m| m.name.clone()).collect();
        let val_s = val.as_str();
        if let Some(i) = names.iter().position(|n| n == val_s) {
            st.chat_model_idx = i;
            st.settings.chat_model = names[i].clone();
            let _ = settings::save_settings(&st.settings);
            ui_c.set_chat_model_index(i as i32);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_chat_clear(move || {
        let mut st = lock(&state_c);
        if st.chat_busy {
            return;
        }
        st.chat.clear();
        render_chat(&ui_c, &st);
        ui_c.set_chat_status(SharedString::default());
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_chat_stop(move || {
        let st = lock(&state_c);
        if st.chat_busy {
            st.chat_cancel.store(true, Ordering::Relaxed);
            let en = st.settings.en;
            drop(st);
            ui_c.set_chat_status(l(en, "正在停止…", "Stopping…").into());
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_chat_send(move || {
        let input = ui_c.get_chat_input().trim().to_string();
        if input.is_empty() {
            return;
        }
        let (model, host, messages, options, cancel, buf, _en) = {
            let mut st = lock(&state_c);
            if st.chat_busy {
                return;
            }
            let names: Vec<String> = st.models.iter().map(|m| m.name.clone()).collect();
            if names.is_empty() {
                let en = st.settings.en;
                drop(st);
                ui_c.set_chat_status(l(en, "没有可用模型，先下载一个本地模型", "No model available; pull a local model first").into());
                return;
            }
            let idx = (ui_c.get_chat_model_index().max(0) as usize).min(names.len() - 1);
            let model = names[idx].clone();
            st.chat_model_idx = idx;
            st.settings.chat_model = model.clone();
            let _ = settings::save_settings(&st.settings);
            st.chat.push(("user".to_string(), input.clone()));
            st.chat.push(("assistant".to_string(), String::new()));
            let messages: Vec<Value> = st.chat[..st.chat.len() - 1]
                .iter()
                .filter(|(_, c)| !c.is_empty())
                .map(|(role, content)| json!({"role": role, "content": content}))
                .collect();
            let options = spawn_chat_options(&st, &model);
            let cancel = Arc::new(AtomicBool::new(false));
            let buf = Arc::new(Mutex::new(String::new()));
            st.chat_cancel = cancel.clone();
            st.chat_buf = buf.clone();
            st.chat_busy = true;
            let en = st.settings.en;
            ui_c.set_chat_input(SharedString::default());
            ui_c.set_chat_busy(true);
            ui_c.set_chat_status(l(en, "请求中…", "Requesting…").into());
            render_chat(&ui_c, &st);
            (model, st.settings.effective_host(), messages, options, cancel, buf, en)
        };
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let buf_cb = buf.clone();
            let res = ollama::chat_stream(&host, &model, &messages, &options, &cancel, |delta| {
                if let Ok(mut b) = buf_cb.lock() {
                    b.push_str(delta);
                }
            });
            post(ui_weak, state_t, move |ui, st, _| {
                if let Ok(mut b) = st.chat_buf.lock() {
                    let rest = std::mem::take(&mut *b);
                    if !rest.is_empty() {
                        if let Some(last) = st.chat.last_mut() {
                            last.1.push_str(&rest);
                        }
                    }
                }
                st.chat_busy = false;
                ui.set_chat_busy(false);
                let en = st.settings.en;
                let stopped = st.chat_cancel.load(Ordering::Relaxed);
                if stopped {
                    ui.set_chat_status(l(en, "已停止", "Stopped").into());
                } else {
                    match res {
                        Ok(_) => {
                            ui.set_chat_status(l(en, "完成", "Done").into());
                            if let Some(last) = st.chat.last() {
                                if last.1.trim().is_empty() {
                                    ui.set_chat_status(l(en, "模型没有返回内容", "Model returned no content").into());
                                }
                            }
                        }
                        Err(e) => {
                            let why = explain_error(en, &e);
                            ui.set_chat_status(format!("{}: {why}", l(en, "出错", "Error")).into());
                            if let Some(last) = st.chat.last_mut() {
                                if last.1.trim().is_empty() {
                                    last.1 = format!("{}: {why}", l(en, "请求失败", "Request failed"));
                                }
                            }
                        }
                    }
                }
                render_chat(ui, st);
                let _ = en;
            });
        });
    });
}
}
