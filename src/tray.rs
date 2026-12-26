//! 系统托盘常驻 + 右键菜单：显示面板 / 启动 Ollama / 停止 Ollama / 退出。

#![cfg(target_os = "windows")]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::thread;

type Hwnd = isize;
type Hmenu = isize;
type Hicon = isize;
type Hinst = isize;

const WM_APP: u32 = 0x8000;
const WM_TRAY: u32 = WM_APP + 1;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_INFO: u32 = 0x0010;
const NIIF_INFO: u32 = 0x0001;
const IMAGE_ICON: u32 = 1;
const LR_SHARED: u32 = 0x8000;
const MF_STRING: u32 = 0;
const MF_SEPARATOR: u32 = 0x0800;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_RIGHTBUTTON: u32 = 0x0002;

#[derive(Clone, Copy)]
pub enum TrayAction {
    Show,
    StartEngine,
    StopEngine,
    Quit,
}

static CALLBACK: OnceLock<Box<dyn Fn(TrayAction) + Send + Sync>> = OnceLock::new();
static EN: AtomicBool = AtomicBool::new(false);
static ICON: AtomicIsize = AtomicIsize::new(0);
static HWND: AtomicIsize = AtomicIsize::new(0);
static HIDDEN_TIP_SHOWN: AtomicBool = AtomicBool::new(false);

pub fn set_lang(en: bool) {
    EN.store(en, Ordering::Relaxed);
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    lprivate: u32,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: Hwnd,
    uid: u32,
    uflags: u32,
    ucallback: u32,
    hicon: Hicon,
    tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    hballoon: Hicon,
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Hinst,
    icon: Hicon,
    cursor: Hicon,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
    icon_small: Hicon,
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NotifyIconDataW) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: Hmenu,
        instance: Hinst,
        param: *mut u8,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn CreatePopupMenu() -> Hmenu;
    fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(menu: Hmenu, flags: u32, x: i32, y: i32, reserved: i32, hwnd: Hwnd, rect: *const u8) -> i32;
    fn DestroyMenu(menu: Hmenu) -> i32;
    fn PostMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn LoadImageW(inst: Hinst, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> Hicon;
    fn SetTimer(hwnd: Hwnd, id: usize, ms: u32, func: Option<extern "system" fn(Hwnd, u32, usize, u32)>) -> usize;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinst;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn make_nid(hwnd: Hwnd, icon: Hicon) -> NotifyIconDataW {
    let mut nid: NotifyIconDataW = unsafe { std::mem::zeroed() };
    nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    nid.hwnd = hwnd;
    nid.uid = 1;
    nid.uflags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.ucallback = WM_TRAY;
    nid.hicon = icon;
    let tip = wide("Ollama 控制面板");
    let n = tip.len().min(nid.tip.len());
    nid.tip[..n].copy_from_slice(&tip[..n]);
    nid
}

fn fire(a: TrayAction) {
    if let Some(cb) = CALLBACK.get() {
        cb(a);
    }
}

fn act_by_id(id: usize) {
    match id {
        1 => fire(TrayAction::Show),
        2 => fire(TrayAction::StartEngine),
        3 => fire(TrayAction::StopEngine),
        4 => fire(TrayAction::Quit),
        _ => {}
    }
}

unsafe fn popup_menu(hwnd: Hwnd) -> isize {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return 0;
    }
    let en = EN.load(Ordering::Relaxed);
    let t_show = wide(if en { "Show panel" } else { "显示面板" });
    let t_start = wide(if en { "Start Ollama" } else { "启动 Ollama" });
    let t_stop = wide(if en { "Stop Ollama" } else { "停止 Ollama" });
    let t_quit = wide(if en { "Exit" } else { "退出" });
    AppendMenuW(menu, MF_STRING, 1, t_show.as_ptr());
    AppendMenuW(menu, MF_STRING, 2, t_start.as_ptr());
    AppendMenuW(menu, MF_STRING, 3, t_stop.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, 4, t_quit.as_ptr());
    let mut pt = Point { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
    DestroyMenu(menu);
    PostMessageW(hwnd, 0, 0, 0);
    cmd as isize
}

extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_TRAY => {
            let ev = lp as u32 & 0xFFFF;
            if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                fire(TrayAction::Show);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                let cmd = unsafe { popup_menu(hwnd) };
                if cmd > 0 {
                    act_by_id(cmd as usize);
                }
            }
            0
        }
        WM_COMMAND => {
            act_by_id(wp & 0xFFFF);
            0
        }
        WM_TIMER => {
            // 资源管理器重启后托盘图标会丢失：先尝试改状态，失败就重新添加
            unsafe {
                let nid = make_nid(hwnd, ICON.load(Ordering::Relaxed));
                if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
                    Shell_NotifyIconW(NIM_ADD, &nid);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// 隐藏到托盘时弹一次气泡提示，告诉用户面板还在后台运行、图标在右下角。
pub fn notify_hidden() {
    if HIDDEN_TIP_SHOWN.swap(true, Ordering::Relaxed) {
        return;
    }
    let hwnd = HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    unsafe {
        let icon = ICON.load(Ordering::Relaxed);
        let mut nid = make_nid(hwnd, icon);
        nid.uflags = NIF_INFO | NIF_ICON | NIF_TIP;
        let en = EN.load(Ordering::Relaxed);
        let title = wide(if en { "Ollama Control Panel" } else { "Ollama 控制面板" });
        let body = wide(if en {
            "Minimized to the system tray; the icon is under ^ in the taskbar (bottom-right). Click it to restore the panel."
        } else {
            "已最小化到系统托盘；图标在右下角 ^ 里，点击即可恢复面板。"
        });
        let tn = title.len().min(nid.info_title.len());
        nid.info_title[..tn].copy_from_slice(&title[..tn]);
        let bn = body.len().min(nid.info.len());
        nid.info[..bn].copy_from_slice(&body[..bn]);
        nid.info_flags = NIIF_INFO;
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// 启动托盘线程（只调一次）。回调在托盘线程执行，调用方要自己切回 UI 线程。
pub fn init(cb: Box<dyn Fn(TrayAction) + Send + Sync>) {
    let _ = CALLBACK.set(cb);
    let _ = thread::Builder::new().name("panel-tray".into()).spawn(|| unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("OllamaPanelTrayWindow");
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            wnd_proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance: hinst,
            icon: 0,
            cursor: 0,
            background: 0,
            menu_name: std::ptr::null(),
            class_name: class.as_ptr(),
            icon_small: 0,
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, 0, 0, hinst, std::ptr::null_mut());
        if hwnd == 0 {
            return;
        }
        HWND.store(hwnd, Ordering::Relaxed);
        let mut cx = GetSystemMetrics(49); // SM_CXSMICON
        let mut cy = GetSystemMetrics(50); // SM_CYSMICON
        if cx <= 0 { cx = 16; }
        if cy <= 0 { cy = 16; }
        let icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, cx, cy, LR_SHARED);
        ICON.store(icon, Ordering::Relaxed);
        let nid = make_nid(hwnd, icon);
        Shell_NotifyIconW(NIM_ADD, &nid);
        SetTimer(hwnd, 1, 5000, None);
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}