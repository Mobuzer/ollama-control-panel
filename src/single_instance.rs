//! 只允许开一个面板：第二个实例直接把已有窗口叫到前台，然后自己退出。

#![cfg(target_os = "windows")]

use std::cell::{Cell, RefCell};

type Hwnd = isize;

const ERROR_ALREADY_EXISTS: u32 = 183;
const SW_RESTORE: i32 = 9;
const SW_SHOW: i32 = 5;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

thread_local! {
    /// 目标窗口所属进程的 exe 名（小写 UTF-16）
    static TARGET: RefCell<Vec<u16>> = RefCell::new(Vec::new());
    static FOUND: Cell<Hwnd> = Cell::new(0);
    static SELF_PID: Cell<u32> = Cell::new(0);
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attr: *const u8, owner: i32, name: *const u16) -> isize;
    fn GetLastError() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, len: *mut u32) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> i32, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
}

/// 拿到手就一直留着，进程退出时系统自动回收
#[allow(dead_code)]
pub struct Guard(isize);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn acquire() -> Option<Guard> {
    let name = wide("Local\\OllamaControlPanel_SingleInstance");
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h == 0 {
            // 名字拿不到就当作首次启动，别把程序卡死
            return Some(Guard(0));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            None
        } else {
            Some(Guard(h))
        }
    }
}

fn activate(hwnd: Hwnd) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
    }
}

extern "system" fn enum_cb(hwnd: Hwnd, _lp: isize) -> i32 {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let me = SELF_PID.with(|c| c.get());
        if pid == 0 || pid == me {
            return 1;
        }
        if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) <= 0 {
            return 1;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return 1;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return 1;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let base: Vec<u16> = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_lowercase()
            .encode_utf16()
            .collect();
        let hit = TARGET.with(|t| t.borrow().as_slice() == base.as_slice());
        if hit {
            FOUND.with(|f| f.set(hwnd));
            return 0;
        }
        1
    }
}

/// 把已经开着的那个窗口叫出来：
/// 先按“同一 exe 名的进程所拥有的可见顶层窗口”找（改标题也不怕），再退回按标题找。
pub fn focus_existing() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(name) = exe.file_name().and_then(|s| s.to_str()) {
            let target: Vec<u16> = name.to_lowercase().encode_utf16().collect();
            TARGET.with(|t| *t.borrow_mut() = target);
            FOUND.with(|f| f.set(0));
            SELF_PID.with(|c| c.set(unsafe { GetCurrentProcessId() }));
            unsafe {
                EnumWindows(enum_cb, 0);
            }
            let hwnd = FOUND.with(|f| f.get());
            if hwnd != 0 {
                activate(hwnd);
                return;
            }
        }
    }
    for title in ["Ollama 控制面板", "Ollama Control Panel"] {
        let w = wide(title);
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), w.as_ptr());
            if hwnd != 0 {
                activate(hwnd);
                return;
            }
        }
    }
}