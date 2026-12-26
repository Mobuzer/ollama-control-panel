//! 记住并恢复窗口位置 / 大小（Win32，物理像素）。
//!
//! 窗口是 Slint 自建的无边框窗口，这里按进程 PID 找到顶层可见窗口，
//! 关闭时读出矩形写进 settings.json，下次启动后恢复。

#![cfg(target_os = "windows")]

use slint::Timer;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

type Hwnd = isize;

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;

static FOUND: AtomicIsize = AtomicIsize::new(0);
static WANT_PID: AtomicIsize = AtomicIsize::new(0);

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> i32, param: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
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

fn current_hwnd() -> Option<Hwnd> {
    WANT_PID.store(std::process::id() as isize, Ordering::Relaxed);
    FOUND.store(0, Ordering::Relaxed);
    unsafe { EnumWindows(enum_cb, 0) };
    let h = FOUND.load(Ordering::Relaxed);
    if h == 0 {
        None
    } else {
        Some(h)
    }
}

/// 当前主窗口的物理像素矩形 (x, y, w, h)；窗口未显示时返回 None。
pub fn capture() -> Option<(i32, i32, i32, i32)> {
    let hwnd = current_hwnd()?;
    let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { GetWindowRect(hwnd, &mut r) };
    if ok == 0 {
        return None;
    }
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w < 200 || h < 200 {
        return None;
    }
    Some((r.left, r.top, w, h))
}

/// 校验后恢复：尺寸至少 800×560；标题栏不在虚拟桌面内时只恢复尺寸、位置不动。
fn apply_to(hwnd: Hwnd, x: i32, y: i32, w: i32, h: i32) -> bool {
    let w = w.max(800);
    let h = h.max(560);
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let on_screen = x + w - 160 >= vx && x + 160 <= vx + vw && y >= vy - 8 && y + 60 <= vy + vh;
    let r = unsafe {
        if on_screen {
            SetWindowPos(hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE)
        } else {
            SetWindowPos(hwnd, 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)
        }
    };
    r != 0
}

/// 窗口创建后再恢复（每 50ms 重试，最多约 3 秒）。
pub fn schedule_restore(x: i32, y: i32, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    fn attempt(tries: Rc<Cell<u32>>, x: i32, y: i32, w: i32, h: i32) {
        if let Some(hwnd) = current_hwnd() {
            if apply_to(hwnd, x, y, w, h) {
                return;
            }
        }
        let n = tries.get() + 1;
        tries.set(n);
        if n < 60 {
            let t = tries.clone();
            Timer::single_shot(Duration::from_millis(50), move || attempt(t, x, y, w, h));
        }
    }
    attempt(Rc::new(Cell::new(0)), x, y, w, h);
}