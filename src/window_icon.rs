//! 把 exe 里内嵌的应用图标挂到窗口上（标题栏 / 任务栏缩略图左上角 / Alt-Tab 都用这个）。

#![cfg(target_os = "windows")]

use slint::Timer;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

type Hwnd = isize;

const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const IMAGE_ICON: u32 = 1;
const SM_CXICON: i32 = 11;
const SM_CYICON: i32 = 12;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const GCLP_HICON: i32 = -14;
const GCLP_HICONSM: i32 = -34;
const LR_LOADFROMFILE: u32 = 0x0000_0010;
/// build.rs 里 winresource 把 assets/app.ico 编成 IDI_ICON1，资源 id 就是 1
const ICON_RESOURCE_ID: usize = 1;

static FOUND: AtomicIsize = AtomicIsize::new(0);
static WANT_PID: AtomicIsize = AtomicIsize::new(0);

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> i32, param: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn SendMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn SetClassLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn LoadImageW(inst: isize, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

extern "system" fn enum_cb(hwnd: Hwnd, _param: isize) -> i32 {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid as isize != WANT_PID.load(Ordering::Relaxed) {
        return 1;
    }
    unsafe {
        if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) <= 0 {
            return 1;
        }
    }
    FOUND.store(hwnd, Ordering::Relaxed);
    0
}

fn metric(hwnd: Hwnd, index: i32, fallback_index: i32) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            let v = GetSystemMetricsForDpi(index, dpi);
            if v > 0 {
                return v;
            }
        }
        GetSystemMetrics(fallback_index)
    }
}

fn load_icon(hwnd: Hwnd, cx_key: i32, cy_key: i32) -> isize {
    unsafe {
        let cx = metric(hwnd, cx_key, cx_key);
        let cy = metric(hwnd, cy_key, cy_key);
        let inst = GetModuleHandleW(std::ptr::null());
        let from_res = LoadImageW(inst, ICON_RESOURCE_ID as *const u16, IMAGE_ICON, cx, cy, 0);
        if from_res != 0 {
            return from_res;
        }
        // 资源没编进 exe 时（例如用 GNU 工具链、windres 没跑通），退回随包的 ico 文件
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for rel in [r"assets\app.ico", r"source\assets\app.ico", "app.ico"] {
                    let p = dir.join(rel);
                    if !p.exists() {
                        continue;
                    }
                    let mut w: Vec<u16> = p.to_string_lossy().encode_utf16().collect();
                    w.push(0);
                    let h = LoadImageW(0, w.as_ptr(), IMAGE_ICON, cx, cy, LR_LOADFROMFILE);
                    if h != 0 {
                        return h;
                    }
                }
            }
        }
        0
    }
}

/// 找到本进程的主窗口并设上图标；窗口还没创建时返回 false，交给调用方稍后重试。
pub fn apply() -> bool {
    WANT_PID.store(std::process::id() as isize, Ordering::Relaxed);
    FOUND.store(0, Ordering::Relaxed);
    unsafe { EnumWindows(enum_cb, 0) };
    let hwnd = FOUND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let big = load_icon(hwnd, SM_CXICON, SM_CYICON);
        let small = load_icon(hwnd, SM_CXSMICON, SM_CYSMICON);
        if big != 0 {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, big);
            SetClassLongPtrW(hwnd, GCLP_HICON, big);
        }
        if small != 0 {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, small);
            SetClassLongPtrW(hwnd, GCLP_HICONSM, small);
        }
    }
    true
}

/// 窗口是 slint 内部创建的，创建时机不确定：先试，没建好就每 120ms 再试，最多约 7 秒。
pub fn schedule(tries: Rc<std::cell::Cell<u32>>) {
    Timer::single_shot(Duration::from_millis(120), move || {
        if apply() {
            return;
        }
        let n = tries.get() + 1;
        tries.set(n);
        if n < 60 {
            schedule(tries);
        }
    });
}