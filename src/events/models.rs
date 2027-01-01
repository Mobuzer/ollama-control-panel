//! 模型库、模型参数、扫描导入与对话框相关的 UI 事件。

use crate::*;
use std::rc::Rc;

/// Ollama 会把不带标签的名称规范成 `name:latest`。改名/复制后应返回实际存在的模型名；
/// 若目标名与当前列表都不匹配（列表延迟刷新等），退回原始输入名。
pub(crate) fn canonical_model_name(candidate: &str, names: &[String]) -> String {
    if names.iter().any(|n| n == candidate) {
        return candidate.to_string();
    }
    let latest = format!("{candidate}:latest");
    if names.iter().any(|n| n == &latest) {
        return latest;
    }
    candidate.to_string()
}

#[cfg(test)]
mod rename_tests {
    use super::canonical_model_name;

    #[test]
    fn canonical_resolves_latest_tag() {
        let names = vec!["qwen25-test:latest".to_string(), "qwen2.5:0.5b".to_string()];
        assert_eq!(canonical_model_name("qwen25-test", &names), "qwen25-test:latest");
        assert_eq!(canonical_model_name("qwen2.5:0.5b", &names), "qwen2.5:0.5b");
        assert_eq!(canonical_model_name("missing", &names), "missing");
    }
}

pub(crate) fn bind(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_search_edited(move || {
        let mut st = lock(&state_c);
        render_sidebar(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_sort_toggle(move || {
        let mut st = lock(&state_c);
        st.sort_mode = (st.sort_mode + 1) % 6;
        if st.sort_mode == 5 {
            let order = normalized_model_order(&st);
            st.settings.model_order = order;
        }
        st.settings.model_sort = st.sort_mode;
        let _ = settings::save_settings(&st.settings);
        render_sidebar(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_batch_toggle(move || {
        let mut st = lock(&state_c);
        st.batch_mode = !st.batch_mode;
        if !st.batch_mode {
            st.checked.clear();
        }
        render_sidebar(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_model_check(move |idx| {
        let mut st = lock(&state_c);
        if let Some(n) = st.rows.get(idx as usize).cloned() {
            if !st.checked.remove(&n) {
                st.checked.insert(n);
            }
        }
        render_sidebar(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_model_move(move |idx, delta| {
        let mut st = lock(&state_c);
        if let Some(n) = st.rows.get(idx as usize).cloned() {
            let mut order = normalized_model_order(&st);
            if let Some(pos) = order.iter().position(|x| x == &n) {
                let np = pos as i32 + delta;
                if np >= 0 && (np as usize) < order.len() {
                    order.swap(pos, np as usize);
                }
            }
            st.settings.model_order = order;
            let _ = settings::save_settings(&st.settings);
        }
        render_sidebar(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_batch_unload(move || {
        let (host, en, names) = {
            let mut st = lock(&state_c);
            if st.batch_busy {
                return;
            }
            let names: Vec<String> = st.checked.iter().cloned().collect();
            if names.is_empty() {
                return;
            }
            st.batch_busy = true;
            (st.settings.effective_host(), st.settings.en, names)
        };
        ui_c.set_notice(
            l(
                en,
                &format!("正在卸下 {} 个模型…", names.len()),
                &format!("Unloading {} model(s)…", names.len()),
            )
            .into(),
        );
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
                st.batch_busy = false;
                st.checked.clear();
                let en = st.settings.en;
                let msg = if last_err.is_empty() {
                    l(en, &format!("已卸下 {} 个模型", ok), &format!("Unloaded {} model(s)", ok))
                } else {
                    format!("{}: {last_err}", l(en, "批量卸下部分失败", "Batch unload failed"))
                };
                ui.set_notice(msg.into());
                render_sidebar(ui, st);
                refresh_async_soon(ui, &state_arc, false);
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_batch_delete(move || {
        let (host, en, names) = {
            let mut st = lock(&state_c);
            if st.batch_busy {
                return;
            }
            let names: Vec<String> = st.checked.iter().cloned().collect();
            if names.is_empty() {
                return;
            }
            st.batch_busy = true;
            (st.settings.effective_host(), st.settings.en, names)
        };
        ui_c.set_notice(
            l(
                en,
                &format!("正在删除 {} 个模型…", names.len()),
                &format!("Deleting {} model(s)…", names.len()),
            )
            .into(),
        );
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let mut deleted: Vec<String> = Vec::new();
            let mut last_err = String::new();
            for n in &names {
                match ollama::delete_model(&host, n) {
                    Ok(()) => deleted.push(n.clone()),
                    Err(e) => last_err = e,
                }
            }
            let snap = take_snapshot(&lock(&state_t).settings);
            post(ui_weak, state_t, move |ui, st, state_arc| {
                st.batch_busy = false;
                for n in &deleted {
                    st.settings.model_params.remove(n);
                    st.settings.model_caps.remove(n);
                    st.settings.model_order.retain(|x| x != n);
                    if st.settings.last_model == *n {
                        st.settings.last_model.clear();
                    }
                    if st.settings.chat_model == *n {
                        st.settings.chat_model.clear();
                    }
                    if st.selected == *n {
                        st.selected.clear();
                        st.show = None;
                        st.show_error.clear();
                    }
                }
                let _ = settings::save_settings(&st.settings);
                st.checked.clear();
                apply_snapshot(ui, st, snap);
                let en = st.settings.en;
                let ok = deleted.len();
                let msg = if last_err.is_empty() {
                    l(en, &format!("已删除 {} 个模型", ok), &format!("Deleted {} model(s)", ok))
                } else {
                    format!("{}: {last_err}", l(en, "批量删除部分失败", "Batch delete failed"))
                };
                ui.set_notice(msg.into());
                render_all(ui, st);
                refresh_async_soon(ui, &state_arc, false);
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_select_model(move |idx| {
        let name = {
            let st = lock(&state_c);
            let q = ui_c.get_search_text().to_string().trim().to_ascii_lowercase();
            visible_models(&st, &q).get(idx as usize).map(|m| m.name.clone()).unwrap_or_default()
        };
        if !name.is_empty() {
            select_model(&ui_c, &state_c, name);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_model_load(move || {
        let (name, host, keep, en) = {
            let mut st = lock(&state_c);
            if st.selected.is_empty() || st.busy {
                return;
            }
            let name = st.selected.clone();
            let keep = st
                .settings
                .model_params
                .get(&name)
                .and_then(|m| m.get("keep_alive"))
                .cloned()
                .unwrap_or_else(|| "30m".to_string());
            let en = st.settings.en;
            st.busy = true;
            render_selected(&ui_c, &mut st);
            (name, st.settings.effective_host(), keep, en)
        };
        set_notice(&ui_c, en, "正在载入模型…", "Loading model…");
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let res = ollama::load_model(&host, &name, &keep);
            let snap = take_snapshot(&lock(&state_t).settings);
            post(ui_weak, state_t, move |ui, st, _| {
                st.busy = false;
                apply_snapshot(ui, st, snap);
                render_all(ui, st);
                let en = st.settings.en;
                match res {
                    Ok(()) => {
                        let m = if en { format!("Loaded {name}") } else { format!("已载入 {name}") };
                        ui.set_notice(m.into());
                    }
                    Err(e) => {
                        let m = format!("{}: {e}", l(en, "载入失败", "Load failed"));
                        ui.set_notice(m.into());
                    }
                }
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_model_unload(move || {
        let (name, host) = {
            let mut st = lock(&state_c);
            if st.selected.is_empty() || st.busy {
                return;
            }
            let name = st.selected.clone();
            st.busy = true;
            render_selected(&ui_c, &mut st);
            (name, st.settings.effective_host())
        };
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let res = ollama::unload_model(&host, &name);
            let snap = take_snapshot(&lock(&state_t).settings);
            post(ui_weak, state_t, move |ui, st, _| {
                st.busy = false;
                apply_snapshot(ui, st, snap);
                render_all(ui, st);
                let en = st.settings.en;
                match res {
                    Ok(()) => ui.set_notice(l(en, &format!("已卸下 {name}"), &format!("Unloaded {name}")).into()),
                    Err(e) => ui.set_notice(format!("{}: {e}", l(en, "卸下失败", "Unload failed")).into()),
                }
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_running_unload(move |name_sh| {
        let name = name_sh.to_string();
        let host = lock(&state_c).settings.effective_host();
        let ui_weak = ui_c.as_weak();
        let state_t = state_c.clone();
        thread::spawn(move || {
            let res = ollama::unload_model(&host, &name);
            let snap = take_snapshot(&lock(&state_t).settings);
            post(ui_weak, state_t, move |ui, st, _| {
                apply_snapshot(ui, st, snap);
                render_all(ui, st);
                let en = st.settings.en;
                match res {
                    Ok(()) => ui.set_notice(l(en, &format!("已卸下 {name}"), &format!("Unloaded {name}")).into()),
                    Err(e) => ui.set_notice(format!("{}: {e}", l(en, "卸下失败", "Unload failed")).into()),
                }
            });
        });
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_pull(move || {
        spawn_dialog_open(&ui_c, &state_c, 1, "下载模型", "Pull model", "输入 Ollama 库里的模型名，例如 qwen3:8b、llama3.2:3b。可以用逗号、分号、空格或换行一次填多个名字排成下载队列，下完一个自动开始下一个。", "Enter one or more model names from the Ollama library, e.g. qwen3:8b, llama3.2:3b — separate with commas, semicolons, spaces or newlines to queue them; the next starts automatically.", "", "例如 qwen3:8b", "e.g. qwen3:8b", true);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_copy(move || {
        let name = lock(&state_c).selected.clone();
        let def = if name.is_empty() { String::new() } else { format!("{name}-copy") };
        spawn_dialog_open(&ui_c, &state_c, 2, "复制模型", "Copy model", "会复制当前模型的文件与参数到新名称，不重新下载；仅允许字母、数字与 . _ - / :。", "Copies the model's files and parameters to a new name without re-downloading. Allowed: letters, digits and . _ - / :", &def, "新模型名", "New model name", true);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_rename(move || {
        let name = lock(&state_c).selected.clone();
        spawn_dialog_open(&ui_c, &state_c, 3, "改名模型", "Rename model", "先复制到新名称，验证后再删除旧名称；正在使用的模型请先卸下；仅允许字母、数字与 . _ - / :。", "Copies to the new name, verifies, then removes the old one. Unload a running model first. Allowed: letters, digits and . _ - / :", &name, "新名称", "New name", true);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_delete(move || {
        let name = lock(&state_c).selected.clone();
        if name.is_empty() {
            return;
        }
        let hint = format!(
            "{}{}",
            if lock(&state_c).settings.en { "Delete model permanently? Disk files will be removed; cannot undo:\n" } else { "确定永久删除这个模型？磁盘文件会被删掉，无法恢复：\n" },
            name
        );
        // dialog hint uses bilingual fields; encode both with newline inside helper strings
        let en = lock(&state_c).settings.en;
        if en {
            spawn_dialog_open(&ui_c, &state_c, 4, "删除模型", "Delete model", "", &format!("Delete model permanently? Disk files will be removed; cannot undo:\n{name}"), "", "", "", false);
        } else {
            spawn_dialog_open(&ui_c, &state_c, 4, "删除模型", "Delete model", &format!("确定永久删除这个模型？磁盘文件会被删掉，无法恢复：\n{name}"), "", "", "", "", false);
        }
        let _ = hint;
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_import(move || {
        spawn_dialog_open(&ui_c, &state_c, 5, "导入 GGUF", "Import GGUF", "把本地 .gguf 文件注册成 Ollama 模型：先选文件，再填新模型名（留空则按文件名）。文件不复制，仍留在原位置。", "Register a local .gguf file as an Ollama model: choose the file and enter a new model name (blank = file name). The file stays where it is.", "", "例如 my-model:q4", "e.g. my-model:q4", true);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_scan_import(move || {
        spawn_dialog_open(
            &ui_c,
            &state_c,
            6,
            "扫描磁盘导入",
            "Scan disk to import",
            "扫描本机磁盘里已有的 Ollama 模型和 GGUF 文件；导入只会复制到本程序的 models 文件夹，源文件夹和原文件不会改动。",
            "Scan local disks for existing Ollama models and GGUF files. Importing copies them into this program's models folder; the source folders and files stay untouched.",
            "",
            "",
            "",
            false,
        );
        start_scan_disk(&ui_c, &state_c);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_scan_rescan(move || {
        let ok = {
            let st = lock(&state_c);
            ui_c.get_dialog_kind() == 6 && !st.dialog_busy && !st.scan_scanning
        };
        if ok {
            start_scan_disk(&ui_c, &state_c);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_scan_import_item(move |idx| {
        start_scan_import(&ui_c, &state_c, idx.max(0) as usize);
    });
}

{
    let ui_c = ui.clone();
    ui.on_dialog_browse(move || {
        if let Some(p) = rfd::FileDialog::new().add_filter("GGUF", &["gguf"]).pick_file() {
            ui_c.set_import_path(p.to_string_lossy().to_string().into());
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_dialog_cancel(move || {
        let kind = ui_c.get_dialog_kind();
        let busy = {
            let st = lock(&state_c);
            st.dialog_busy
        };
        if busy {
            lock(&state_c).dialog_cancel.store(true, Ordering::Relaxed);
            ui_c.set_dialog_status(l(lock(&state_c).settings.en, "正在取消…", "Cancelling…").into());
        } else {
            if kind == 7 {
                ui_c.set_set_lan(false);
            }
            // 关掉 AMD 提示也算看过，下次不再打扰
            if kind == 8 {
                let mut st = lock(&state_c);
                if !st.settings.rocm_notice_ack {
                    st.settings.rocm_notice_ack = true;
                    let _ = settings::save_settings(&st.settings);
                }
            }
            close_dialog(&ui_c, &state_c);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_dialog_confirm(move || {
        let (kind, selected, en) = {
            let st = lock(&state_c);
            if st.dialog_busy {
                return;
            }
            (ui_c.get_dialog_kind(), st.selected.clone(), st.settings.en)
        };
        let set_status = |msg: String| {
            ui_c.set_dialog_status(msg.into());
        };
        match kind {
            1 => {
                let raw = ui_c.get_dialog_input().trim().to_string();
                let names: Vec<String> = raw
                    .split(|c: char| c == ',' || c == '，' || c == '\n' || c == '\r' || c == ' ' || c == ';' || c == '；')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if names.is_empty() {
                    set_status(l(en, "请填写模型名称", "Please enter a model name"));
                    return;
                }
                let mut it = names.into_iter();
                let first = it.next().unwrap();
                lock(&state_c).pull_queue = it.collect();
                start_pull(&ui_c, &state_c, first);
            }
            2 | 3 => {
                let name = ui_c.get_dialog_input().trim().to_string();
                if !model_name_ok(&name) || (kind == 3 && name == selected) {
                    set_status(l(en, "名称不合法或与原名相同（仅允许字母、数字与 . _ - / :）", "Invalid or unchanged name (letters, digits and . _ - / : only)"));
                    return;
                }
                if kind == 2 && name == selected {
                    set_status(l(en, "新名称不能与原名称相同", "New name must differ from the source"));
                    return;
                }
                if kind == 3 && lock(&state_c).running.iter().any(|r| r.name == selected) {
                    set_status(l(en, "模型正在运行，请先卸下再改名", "Model is running; unload it before renaming"));
                    return;
                }
                let (host, ui_weak, state_t) = {
                    let mut st = lock(&state_c);
                    st.dialog_busy = true;
                    (st.settings.effective_host(), ui_c.as_weak(), state_c.clone())
                };
                ui_c.set_dialog_busy(true);
                set_status(l(en, if kind == 2 { "正在复制…" } else { "正在改名…" }, if kind == 2 { "Copying…" } else { "Renaming…" }));
                let from = selected.clone();
                thread::spawn(move || {
                    let mut canonical_name = String::new();
                    let res = if kind == 2 {
                        ollama::copy_model(&host, &from, &name)
                    } else {
                        ollama::rename_model(&host, &from, &name, en)
                    };
                    let snap = take_snapshot(&lock(&state_t).settings);
                    let mut settings_updated = false;
                    if res.is_ok() {
                        // Ollama 会把不带标签的名称规范成 `name:latest`，设置项与选中项必须用规范名，否则改名/复制后参数与能力覆盖会失配。
                        let names: Vec<String> = ollama::list_models(&host)
                            .map(|ms| ms.into_iter().map(|m| m.name).collect())
                            .unwrap_or_default();
                        let canonical = canonical_model_name(&name, &names);
                        let mut st = lock(&state_t);
                        if let Some(v) = st.settings.model_params.get(&from).cloned() {
                            st.settings.model_params.insert(canonical.clone(), v);
                            if kind == 3 {
                                st.settings.model_params.remove(&from);
                            }
                            settings_updated = true;
                        }
                        if let Some(v) = st.settings.model_caps.get(&from).cloned() {
                            st.settings.model_caps.insert(canonical.clone(), v);
                            if kind == 3 {
                                st.settings.model_caps.remove(&from);
                            }
                            settings_updated = true;
                        }
                        if kind == 3 {
                            if st.settings.last_model == from {
                                st.settings.last_model = canonical.clone();
                                settings_updated = true;
                            }
                            if st.settings.chat_model == from {
                                st.settings.chat_model = canonical.clone();
                                settings_updated = true;
                            }
                        }
                        if settings_updated {
                            let _ = settings::save_settings(&st.settings);
                        }
                        canonical_name = canonical;
                    }
                    let want = if res.is_ok() { Some(canonical_name.clone()) } else { None };
                    post(ui_weak, state_t, move |ui, st, state_arc| {
                        st.dialog_busy = false;
                        ui.set_dialog_busy(false);
                        apply_snapshot(ui, st, snap);
                        ui.set_dialog_kind(0);
                        let en = st.settings.en;
                        match res {
                            Ok(()) => {
                                if kind == 2 {
                                    ui.set_notice(l(en, &format!("已复制为 {canonical_name}"), &format!("Copied to {canonical_name}")).into());
                                } else {
                                    ui.set_notice(l(en, &format!("已改名为 {canonical_name}"), &format!("Renamed to {canonical_name}")).into());
                                }
                                if let Some(w) = want {
                                    if st.models.iter().any(|m| m.name == w) {
                                        st.selected = w.clone();
                                        st.show = None;
                                        st.show_error.clear();
                                        st.show_req += 1;
                                        st.settings.last_model = w.clone();
                                        let _ = settings::save_settings(&st.settings);
                                        let req = st.show_req;
                                        let host = st.settings.effective_host();
                                        render_all(ui, st);
                                        spawn_show_fetch(ui.as_weak(), state_arc.clone(), host, w, req);
                                        return;
                                    }
                                }
                                render_all(ui, st);
                            }
                            Err(e) => {
                                ui.set_notice(format!("{}: {}", l(en, "操作失败", "Failed"), explain_error(en, &e)).into());
                                render_all(ui, st);
                            }
                        }
                    });
                });
            }
            4 => {
                let name = selected.clone();
                if name.is_empty() {
                    close_dialog(&ui_c, &state_c);
                    return;
                }
                let (host, ui_weak, state_t) = {
                    let mut st = lock(&state_c);
                    st.dialog_busy = true;
                    (st.settings.effective_host(), ui_c.as_weak(), state_c.clone())
                };
                ui_c.set_dialog_busy(true);
                set_status(l(en, "正在删除…", "Deleting…"));
                thread::spawn(move || {
                    let res = ollama::delete_model(&host, &name);
                    if res.is_ok() {
                        let mut st = lock(&state_t);
                        st.settings.model_params.remove(&name);
                        st.settings.model_caps.remove(&name);
                        if st.settings.last_model == name {
                            st.settings.last_model.clear();
                        }
                        if st.settings.chat_model == name {
                            st.settings.chat_model.clear();
                        }
                        let _ = settings::save_settings(&st.settings);
                    }
                    let snap = take_snapshot(&lock(&state_t).settings);
                    post(ui_weak, state_t, move |ui, st, state_arc| {
                        st.dialog_busy = false;
                        ui.set_dialog_busy(false);
                        apply_snapshot(ui, st, snap);
                        if res.is_ok() {
                            if st.selected == name {
                                st.selected.clear();
                                st.show = None;
                                st.show_error.clear();
                            }
                        }
                        ui.set_dialog_kind(0);
                        let en = st.settings.en;
                        let ok = res.is_ok();
                        match res {
                            Ok(()) => ui.set_notice(l(en, &format!("已删除 {name}"), &format!("Deleted {name}")).into()),
                            Err(e) => ui.set_notice(format!("{}: {e}", l(en, "删除失败", "Delete failed")).into()),
                        }
                        render_all(ui, st);
                        if ok {
                            refresh_async_soon(ui, &state_arc, false);
                        }
                    });
                });
            }
            5 => {
                let path = ui_c.get_import_path().trim().to_string();
                let mut name = ui_c.get_dialog_input().trim().to_string();
                if path.is_empty() {
                    set_status(l(en, "先选择 .gguf 文件", "Choose a .gguf file first"));
                    return;
                }
                if !Path::new(&path).is_file() {
                    set_status(l(en, "文件不存在", "File does not exist"));
                    return;
                }
                if name.is_empty() {
                    name = Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_else(|| "imported".to_string());
                    name = name
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' })
                        .collect();
                }
                if !model_name_ok(&name) {
                    set_status(l(en, "模型名不合法（仅允许字母、数字与 . _ - / :）", "Invalid model name (letters, digits and . _ - / : only)"));
                    return;
                }
                let (settings_clone, ui_weak, state_t) = {
                    let mut st = lock(&state_c);
                    st.dialog_busy = true;
                    (st.settings.clone(), ui_c.as_weak(), state_c.clone())
                };
                ui_c.set_dialog_busy(true);
                set_status(l(en, "正在导入…", "Importing…"));
                thread::spawn(move || {
                    let res = import_gguf(&settings_clone, &name, &path);
                    let snap = take_snapshot(&lock(&state_t).settings);
                    post(ui_weak, state_t, move |ui, st, state_arc| {
                        st.dialog_busy = false;
                        ui.set_dialog_busy(false);
                        apply_snapshot(ui, st, snap);
                        let en = st.settings.en;
                        match res {
                            Ok(()) => {
                                ui.set_dialog_kind(0);
                                ui.set_notice(l(en, &format!("导入完成：{name}"), &format!("Imported {name}")).into());
                                st.selected = name.clone();
                                st.show = None;
                                st.show_error.clear();
                                st.show_req += 1;
                                st.settings.last_model = name.clone();
                                let _ = settings::save_settings(&st.settings);
                                render_all(ui, st);
                                refresh_async_soon(ui, &state_arc, false);
                                return;
                            }
                            Err(e) => {
                                ui.set_dialog_status(format!("{}: {}", l(en, "导入失败", "Import failed"), explain_error(en, &e)).into());
                                render_all(ui, st);
                            }
                        }
                    });
                });
            }
            7 => {
                let (old, port, ui_weak, state_t) = {
                    let mut st = lock(&state_c);
                    st.dialog_busy = true;
                    (st.settings.clone(), st.settings.port(), ui_c.as_weak(), state_c.clone())
                };
                ui_c.set_dialog_busy(true);
                set_status(l(en, "正在请求管理员权限并设置防火墙规则…", "Requesting administrator approval and configuring the firewall rule…"));
                thread::spawn(move || {
                    let res = firewall_apply_lan(port);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            ui.set_dialog_busy(false);
                            let en = lock(&state_t).settings.en;
                            match res {
                                Ok(()) => {
                                    {
                                        let mut st = lock(&state_t);
                                        st.dialog_busy = false;
                                    }
                                    ui.set_dialog_kind(0);
                                    let mut new_s = old.clone();
                                    new_s.lan = true;
                                    new_s.env.remove("OLLAMA_HOST");
                                    new_s.env.remove("OLLAMA_ORIGINS");
                                    let port = new_s.port();
                                    let task_zh = format!("正在开启局域网访问（仅限本机网段，端口 {port}）…");
                                    let task_en = format!("Enabling LAN access (local subnet only, port {port})…");
                                    let success_zh = format!("局域网访问已开启：{}（仅限本机网段；无密码，用完请关闭）", lan_url_of(&new_s).replace('\n', " · "));
                                    let success_en = format!("LAN access enabled: {} (local subnet only; no password; turn it off after use)", lan_url_of(&new_s).replace('\n', " · "));
                                    spawn_settings_task(ui.as_weak(), state_t.clone(), new_s, old, true, success_zh, success_en, task_zh, task_en);
                                }
                                Err(e) => {
                                    {
                                        let mut st = lock(&state_t);
                                        st.dialog_busy = false;
                                    }
                                    ui.set_set_lan(false);
                                    let msg = l(
                                        en,
                                        &format!("未能开启：没有拿到管理员权限，或防火墙规则创建失败（{e}）。局域网仍保持关闭。"),
                                        &format!("Could not enable LAN access: administrator approval was denied or firewall rule creation failed ({e}). LAN access remains off."),
                                    );
                                    ui.set_dialog_status(msg.into());
                                }
                            }
                        }
                    });
                });
            }
            8 => {
                // AMD ROCm 提示：点「我知道了」= 已读，不再出现
                {
                    let mut st = lock(&state_c);
                    st.settings.rocm_notice_ack = true;
                    let _ = settings::save_settings(&st.settings);
                }
                close_dialog(&ui_c, &state_c);
            }
            9 => {
                // 首次「关闭窗口 = 最小化到托盘」提示：确认后记住并真的缩到托盘
                {
                    let mut st = lock(&state_c);
                    st.settings.tray_close_hint_ack = true;
                    let _ = settings::save_settings(&st.settings);
                }
                close_dialog(&ui_c, &state_c);
                save_window_geometry(&state_c);
                let _ = ui_c.hide();
                #[cfg(target_os = "windows")]
                tray::notify_hidden();
            }
            10 => {
                // 引擎已是最新版本时的「重新下载并更新」确认框
                let _ = en;
                close_dialog(&ui_c, &state_c);
                super::system::start_engine_update(&ui_c, &state_c);
            }
            _ => {}
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_cap_toggle(move |idx| {
        let mut st = lock(&state_c);
        if st.selected.is_empty() {
            return;
        }
        let name = st.selected.clone();
        let base = auto_caps(st.show.as_ref(), model_by_name(&st.models, &name));
        let keys = ["vision", "tools", "thinking"];
        let i = idx as usize;
        if i >= keys.len() {
            return;
        }
        let key = keys[i];
        let ov_map = st.settings.model_caps.entry(name.clone()).or_default();
        let cur = ov_map.get(key).copied().unwrap_or(base[i]);
        let next = !cur;
        if next == base[i] {
            ov_map.remove(key);
        } else {
            ov_map.insert(key.to_string(), next);
        }
        if ov_map.is_empty() {
            st.settings.model_caps.remove(&name);
        }
        let _ = settings::save_settings(&st.settings);
        render_selected(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_param_edit(move |key_sh, val_sh| {
        let key = key_sh.to_string();
        let val = val_sh.to_string();
        let mut st = lock(&state_c);
        if st.selected.is_empty() {
            return;
        }
        let name = st.selected.clone();
        let schema = param_schema();
        let Some(def) = schema.iter().find(|d| d.key == key) else { return; };
        let raw = selected_raw_params(&st);
        let ci = context_info(st.show.as_ref(), &st.settings);
        let orig = param_original(def, &raw, &ci);
        let v = val.trim().to_string();
        if key == "num_ctx" {
            if v.parse::<u64>().is_ok() {
                let stat = sysinfo::system_stat();
                let size_bytes = model_by_name(&st.models, &name).map(|m| m.size).unwrap_or(0);
                let lim = hw_ctx_limit(st.show.as_ref(), size_bytes, &ci, &st.settings, &stat);
                if let Err(rej) = check_num_ctx_save(&v, lim.model_fits, lim.ctx_max) {
                    let en = st.settings.en;
                    let msg = match rej {
                        NumCtxReject::NoMemory => {
                            l(en, "可用内存不足，无法保存这个上下文设置", "Not enough usable memory; this context value was not saved").to_string()
                        }
                        NumCtxReject::OutOfRange { n, cap } => l(
                            en,
                            &format!("上下文 {} 超过当前硬件允许的上限 {}（可用 {:.1} GB），未保存", n, cap, lim.usable_gb),
                            &format!("Context {} exceeds the hardware limit {} (usable {:.1} GB); not saved", n, cap, lim.usable_gb),
                        )
                        .to_string(),
                    };
                    drop(st);
                    ui_c.set_notice(msg.into());
                    return;
                }
            }
        }
        let v_ui = val.clone();
        let overlaps = {
            let m = st.settings.model_params.entry(name.clone()).or_default();
            if v == orig {
                m.remove(&key);
            } else {
                m.insert(key.clone(), v.clone());
            }
            m.is_empty()
        };
        if overlaps {
            st.settings.model_params.remove(&name);
        }
        let _ = settings::save_settings(&st.settings);
        let changed = st
            .settings
            .model_params
            .get(&name)
            .and_then(|m| m.get(&key))
            .map(|cur| cur != &orig)
            .unwrap_or(false);
        drop(st);
        // Update only the edited row in place so the TextInput keeps focus and caret.
        let params = ui_c.get_params();
        let count = params.row_count();
        let mut target: Option<(usize, ParamRow)> = None;
        let mut changed_count = 0i32;
        for i in 0..count {
            if let Some(mut row) = params.row_data(i) {
                if row.key == key {
                    row.value = v_ui.clone().into();
                    row.changed = changed;
                    row.original = orig.clone().into();
                    target = Some((i, row));
                } else if row.changed {
                    changed_count += 1;
                }
            }
        }
        if let Some((i, row)) = target {
            if row.changed {
                changed_count += 1;
            }
            if let Some(vm) = params.as_any().downcast_ref::<VecModel<ParamRow>>() {
                vm.set_row_data(i, row);
            } else {
                let mut st = lock(&state_c);
                render_selected(&ui_c, &mut st);
                return;
            }
        }
        ui_c.set_params_changed(changed_count);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_param_revert(move |key_sh| {
        let key = key_sh.to_string();
        let mut st = lock(&state_c);
        if st.selected.is_empty() {
            return;
        }
        let name = st.selected.clone();
        if let Some(m) = st.settings.model_params.get_mut(&name) {
            m.remove(&key);
            if m.is_empty() {
                st.settings.model_params.remove(&name);
            }
        }
        let _ = settings::save_settings(&st.settings);
        render_selected(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_params_revert_all(move || {
        let mut st = lock(&state_c);
        let selected = st.selected.clone();
        if !selected.is_empty() {
            st.settings.model_params.remove(&selected);
            let _ = settings::save_settings(&st.settings);
            render_selected(&ui_c, &mut st);
        }
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_param_desc_toggle(move |v| {
        let mut st = lock(&state_c);
        st.show_param_desc = v;
        ui_c.set_show_param_desc(v);
        render_selected(&ui_c, &mut st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_open_recommend(move || {
        let mut st = lock(&state_c);
        if st.selected.is_empty() {
            let en = st.settings.en;
            ui_c.set_notice(l(en, "先选择一个本地模型", "Select a local model first").into());
            return;
        }
        compute_recs(&mut st);
        ui_c.set_show_recommend(true);
        render_recs(&ui_c, &st);
    });
}

{
    let ui_c = ui.clone();
    ui.on_close_recommend(move || {
        ui_c.set_show_recommend(false);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_recalc_recommend(move || {
        let mut st = lock(&state_c);
        compute_recs(&mut st);
        render_recs(&ui_c, &st);
    });
}

{
    let ui_c = ui.clone();
    let state_c = state.clone();
    ui.on_apply_rec(move |key_sh| {
        let key = key_sh.to_string();
        let mut st = lock(&state_c);
        if st.selected.is_empty() {
            return;
        }
        let name = st.selected.clone();
        let Some(rec) = st.recs.iter().find(|r| r.key == key).cloned() else { return; };
        if rec.blocked {
            let en = st.settings.en;
            ui_c.set_notice(l(en, "该档位超出当前可用内存，无法应用", "This tier exceeds usable memory and cannot be applied").into());
            return;
        }
        {
            let m = st.settings.model_params.entry(name.clone()).or_default();
            for (k, v) in &rec.values {
                m.insert(k.clone(), v.clone());
            }
        }
        let _ = settings::save_settings(&st.settings);
        render_selected(&ui_c, &mut st);
        let en = st.settings.en;
        let tier_name = if en { rec.name_en.clone() } else { rec.name_zh.clone() };
        ui_c.set_notice(
            l(
                en,
                &format!("已应用「{}」到 {}，下次发送会自动重载模型（约十几秒）", tier_name, name),
                &format!("Applied \"{}\" to {}. Next request reloads the model (~10s).", tier_name, name),
            )
            .into(),
        );
    });
}
}

pub(crate) fn start_pull(ui: &AppWindow, state: &Arc<Mutex<AppState>>, name: String) {
    let (host, cancel, ui_weak, state_t, en) = {
        let mut st = lock(state);
        st.dialog_busy = true;
        st.dialog_cancel = Arc::new(AtomicBool::new(false));
        (st.settings.effective_host(), st.dialog_cancel.clone(), ui.as_weak(), state.clone(), st.settings.en)
    };
    ui.set_dialog_busy(true);
    ui.set_dialog_progress(0.0);
    ui.set_dialog_status(l(en, "正在连接 Ollama…", "Connecting to Ollama…").into());
    let name_for_thread = name.clone();
    thread::spawn(move || {
        let mut last_emit = Instant::now();
        let mut last_done = 0u64;
        let mut last_tick = Instant::now();
        let mut speed = 0.0f64;
        let mut progress_buf = (0.0f32, String::new());
        let ui_weak2 = ui_weak.clone();
        let res = ollama::pull_model(&host, &name_for_thread, &cancel, |p| {
            // 已点「取消」：保留「正在取消…」提示，不让后续进度文本把它冲掉
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if p.completed.saturating_sub(last_done) > 0 && last_tick.elapsed().as_secs_f64() > 0.4 {
                let dt = last_tick.elapsed().as_secs_f64();
                speed = p.completed.saturating_sub(last_done) as f64 / dt;
                last_done = p.completed;
                last_tick = Instant::now();
            }
            let ratio = if p.total > 0 { (p.completed as f32 / p.total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let eta = if speed > 1.0 && p.total > p.completed {
                let secs = ((p.total - p.completed) as f64 / speed).round() as u64;
                Some(format!(" · {} {}:{:02}", l(en, "剩余", "ETA"), secs / 60, secs % 60))
            } else {
                None
            };
            let text = format!(
                "{} {}{} · {}{}{}",
                p.status,
                p.digest,
                if p.total > 0 { format!(" · {:.1}%", ratio * 100.0) } else { String::new() },
                format!("{}/{}", ollama::fmt_bytes(p.completed), ollama::fmt_bytes(p.total)),
                if speed > 0.0 { format!(" · {}/s", ollama::fmt_bytes(speed as u64)) } else { String::new() },
                eta.unwrap_or_default()
            );
            progress_buf = (ratio, text);
            if last_emit.elapsed() > Duration::from_millis(180) || p.done {
                last_emit = Instant::now();
                let (r, t) = progress_buf.clone();
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_dialog_progress(r);
                        ui.set_dialog_status(t.into());
                    }
                });
            }
        });
        let settings_clone = lock(&state_t).settings.clone();
        let snap = take_snapshot(&settings_clone);
        post(ui_weak, state_t, move |ui, st, state_arc| {
            // 注意：post 回调执行期间状态锁由 post 持有，这里只能通过 `st` 访问状态，
            // 不能再 lock(&state_arc)（同一把非重入锁会自锁，界面会永久未响应）。
            st.dialog_busy = false;
            ui.set_dialog_busy(false);
            apply_snapshot(ui, st, snap);
            render_all(ui, st);
            let en = st.settings.en;
            match res {
                Ok(()) => {
                    let next = if st.pull_queue.is_empty() { None } else { Some(st.pull_queue.remove(0)) };
                    match next {
                        Some(nx) => {
                            ui.set_dialog_status(
                                l(en, &format!("下载完成：{name}；队列继续：{nx}"), &format!("Pulled {name}; next in queue: {nx}")).into(),
                            );
                            // start_pull 自己会加锁，必须等 post 回调返回、锁释放后的下一轮事件循环再启动
                            let uw = ui.as_weak();
                            let state_next = state_arc.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = uw.upgrade() {
                                    start_pull(&ui, &state_next, nx);
                                }
                            });
                        }
                        None => {
                            ui.set_dialog_kind(0);
                            ui.set_notice(l(en, &format!("下载完成：{name}"), &format!("Pulled {name}")).into());
                        }
                    }
                }
                Err(e) => {
                    if e.contains("取消") || e.eq_ignore_ascii_case("cancelled") {
                        // 用户主动取消：按原设计清空剩下的队列，进度条复位
                        st.pull_queue.clear();
                        ui.set_dialog_progress(0.0);
                        ui.set_dialog_status(l(en, "已取消", "Cancelled").into());
                    } else {
                        // 断网 / 服务端错误：不清队列，把失败的模型放回队首，
                        // 输入框填回「失败模型 + 队列剩余」，再点「确认」即可重试
                        let plan = pull_retry_plan(&name, &mut st.pull_queue);
                        let total = plan.len();
                        ui.set_dialog_input(plan.join(", ").into());
                        ui.set_dialog_progress(0.0);
                        let why = explain_error(en, &e);
                        ui.set_dialog_status(
                            l(
                                en,
                                &format!(
                                    "下载中断：{why}\n点「确认」重试，队列还剩 {total} 项。（短暂断网时 Ollama 会在同一次下载里自动续传；重启过程序或手动取消后重新下载会从头开始）"
                                ),
                                &format!(
                                    "Interrupted: {why}\nClick Confirm to retry; {total} item(s) left in queue. (Ollama resumes within the same download after brief dropouts; after an app restart or manual cancel it starts over.)"
                                ),
                            )
                            .into(),
                        );
                    }
                }
            }
        });
    });
}

fn start_scan_disk(ui: &AppWindow, state: &Arc<Mutex<AppState>>) {
    let (settings_clone, ui_weak, cancel) = {
        let mut st = lock(state);
        if st.dialog_busy || st.scan_scanning {
            return;
        }
        st.scan_items.clear();
        st.scan_scanning = true;
        st.dialog_busy = true;
        st.dialog_cancel.store(false, Ordering::Relaxed);
        let cancel = st.dialog_cancel.clone();
        let en = st.settings.en;
        ui.set_dialog_busy(true);
        ui.set_dialog_progress(0.0);
        ui.set_dialog_status(l(en, "正在扫描本机磁盘…", "Scanning local disks…").into());
        render_scan(ui, &st);
        (st.settings.clone(), ui.as_weak(), cancel)
    };
    let state_c = state.clone();
    thread::spawn(move || {
        let en = settings_clone.en;
        let target = PathBuf::from(settings_clone.effective_models_dir());
        let ui_weak2 = ui_weak.clone();
        let mut last_emit = Instant::now();
        let cancel_scan = cancel.clone();
        let entries = scan_disk(&target, &cancel, &mut |dirs: usize, path: &Path| {
            if last_emit.elapsed() > Duration::from_millis(180) {
                last_emit = Instant::now();
                let msg = if en {
                    format!("Scanning disks… {dirs} folders checked · {}", path.to_string_lossy())
                } else {
                    format!("正在扫描磁盘… 已检查 {dirs} 个文件夹 · {}", path.to_string_lossy())
                };
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ui.get_dialog_kind() == 6 && ui.get_scan_scanning() {
                            let cur = ui.get_dialog_status().to_string();
                            if !cur.contains("取消") && !cur.contains("Cancel") {
                                ui.set_dialog_status(msg.into());
                            }
                        }
                    }
                });
            }
        });
        let cancelled = cancel_scan.load(Ordering::Relaxed);
        post(ui_weak, state_c, move |ui, st, _| {
            let was_dialog = ui.get_dialog_kind() == 6;
            st.scan_scanning = false;
            st.dialog_busy = false;
            st.scan_items = entries;
            ui.set_dialog_busy(false);
            ui.set_dialog_progress(0.0);
            render_scan(ui, st);
            let en = st.settings.en;
            let count = st.scan_items.len();
            let msg = if cancelled {
                if en { format!("Scan stopped · {count} items found") } else { format!("扫描已停止 · 找到 {count} 项") }
            } else if count == 0 {
                l(en, "扫描完成：没有找到可导入的模型", "Scan complete: no importable models found").to_string()
            } else if en {
                format!("Scan complete · found {count} items")
            } else {
                format!("扫描完成 · 找到 {count} 项")
            };
            if was_dialog {
                ui.set_dialog_status(msg.into());
            }
        });
    });
}

fn start_scan_import(ui: &AppWindow, state: &Arc<Mutex<AppState>>, idx: usize) {
    let (entry, settings_clone, en, ui_weak, cancel) = {
        let mut st = lock(state);
        if st.dialog_busy || st.scan_scanning {
            return;
        }
        if idx >= st.scan_items.len() {
            return;
        }
        let state_str = st.scan_items[idx].state.clone();
        if state_str != "ready" && state_str != "error" {
            return;
        }
        st.dialog_busy = true;
        st.dialog_cancel.store(false, Ordering::Relaxed);
        st.scan_items[idx].state = "busy".to_string();
        st.scan_items[idx].note.clear();
        let en = st.settings.en;
        let entry = st.scan_items[idx].clone();
        let name = entry.name.clone();
        ui.set_dialog_busy(true);
        ui.set_dialog_progress(0.0);
        ui.set_dialog_status(l(en, &format!("正在导入 {name}…"), &format!("Importing {name}…")).into());
        render_scan(ui, &st);
        (entry, st.settings.clone(), en, ui.as_weak(), st.dialog_cancel.clone())
    };
    let state_c = state.clone();
    thread::spawn(move || {
        let target = PathBuf::from(settings_clone.effective_models_dir());
        let item_name = entry.name.clone();
        let ui_weak2 = ui_weak.clone();
        let mut last_emit = Instant::now();
        let mut progress_cb = |ratio: f32| {
            if last_emit.elapsed() > Duration::from_millis(140) || ratio >= 1.0 {
                last_emit = Instant::now();
                let msg = if en {
                    format!("Importing {item_name}… {:.0}%", ratio * 100.0)
                } else {
                    format!("正在导入 {item_name}… {:.0}%", ratio * 100.0)
                };
                let uw = ui_weak2.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ui.get_dialog_kind() == 6 {
                            ui.set_dialog_progress(ratio);
                            let cur = ui.get_dialog_status().to_string();
                            if !cur.contains("取消") && !cur.contains("Cancel") {
                                ui.set_dialog_status(msg.into());
                            }
                        }
                    }
                });
            }
        };
        let res: Result<(), String> = if entry.kind == "ollama" {
            import_store_entry(&entry, &target, &cancel, en, &mut progress_cb)
        } else {
            let path_s = entry.gguf_path.to_string_lossy().to_string();
            let need = entry.size;
            let free = free_space_bytes(&target);
            let mut pre_err: Option<String> = None;
            if let Some(f) = free {
                let required = required_space_bytes(need);
                if !space_allows(need, f) {
                    pre_err = Some(space_error_msg(en, required, f));
                }
            }
            if let Some(e) = pre_err {
                Err(e)
            } else {
                import_gguf_cancellable(&settings_clone, &entry.name, &path_s, Some(&cancel))
            }
        };
        let snap = take_snapshot(&lock(&state_c).settings);
        post(ui_weak, state_c, move |ui, st, state_arc| {
            st.dialog_busy = false;
            ui.set_dialog_busy(false);
            ui.set_dialog_progress(0.0);
            apply_snapshot(ui, st, snap);
            let en = st.settings.en;
            let ok = res.is_ok();
            if idx < st.scan_items.len() {
                match &res {
                    Ok(()) => {
                        st.scan_items[idx].state = "done".to_string();
                        st.scan_items[idx].note.clear();
                    }
                    Err(e) if e == "cancelled" => {
                        st.scan_items[idx].state = "ready".to_string();
                        st.scan_items[idx].note = l(en, "已取消", "Cancelled").to_string();
                    }
                    Err(_) => {
                        st.scan_items[idx].state = "error".to_string();
                        st.scan_items[idx].note = l(en, "失败", "Failed").to_string();
                    }
                }
            }
            let status = match &res {
                Ok(()) => l(en, &format!("已导入：{}", entry.name), &format!("Imported {}", entry.name)).to_string(),
                Err(e) if e == "cancelled" => l(en, "已取消", "Cancelled").to_string(),
                Err(e) => format!("{}: {}", l(en, "导入失败", "Import failed"), explain_error(en, &e)),
            };
            ui.set_dialog_status(status.into());
            if ok {
                let name = entry.name.clone();
                ui.set_notice(l(en, &format!("已导入：{name}"), &format!("Imported {name}")).into());
                st.selected = name.clone();
                st.show = None;
                st.show_error.clear();
                st.show_req += 1;
                st.settings.last_model = name.clone();
                let _ = settings::save_settings(&st.settings);
                render_scan(ui, st);
                render_all(ui, st);
                refresh_async_soon(ui, &state_arc, false);
            } else {
                render_scan(ui, st);
            }
        });
    });
}
