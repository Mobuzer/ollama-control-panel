//! UI 事件回调，按页面拆成独立模块。

mod chat;
mod models;
mod nav;
mod service;
mod settings;
mod system;

use crate::{AppState, AppWindow};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub fn bind_all(ui: &Rc<AppWindow>, state: &Arc<Mutex<AppState>>) {
    nav::bind(ui, state);
    models::bind(ui, state);
    chat::bind(ui, state);
    service::bind(ui, state);
    settings::bind(ui, state);
    system::bind(ui, state);
}
