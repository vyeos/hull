//! The taskbar's place on the screen, and Explorer's taskbar.
//!
//! Beside Explorer our taskbar is an appbar: `SHAppBarMessage` asks Explorer for a strip of the screen and Explorer shrinks the
//! work area around it. In Shell mode nobody answers those messages, so the work area is set directly (`mode::set_work_area`).
//!
//! Hiding Explorer's taskbar is optional and always undone: on exit, on Ctrl+C, from the panic hook, and by `hull --restore`
//! when Hull was killed. Explorer sometimes shows its taskbar again by itself (RustyFiles' `taskbar-hide.md`), so `keep_hidden`
//! is called on a timer.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

/// Whether Hull hid Explorer's taskbar and still owes showing it.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether Hull has hidden Explorer's taskbar.
pub fn is_hidden() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}

pub use crate::ui::config::Edge;

/// The strip of `size` pixels along one edge of a screen. Pure.
pub fn strip(m: RECT, edge: Edge, size: i32) -> RECT {
    let mut r = m;
    match edge {
        Edge::Top => r.bottom = m.top + size,
        Edge::Bottom => r.top = m.bottom - size,
        Edge::Left => r.right = m.left + size,
        Edge::Right => r.left = m.right - size,
    }
    r
}

fn appbar_data(hwnd: HWND, rc: RECT, callback: u32, edge: Edge) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: callback,
        uEdge: match edge {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
            Edge::Left => ABE_LEFT,
            Edge::Right => ABE_RIGHT,
        },
        rc,
        lParam: LPARAM(0),
    }
}

/// Registers `hwnd` as an appbar of `size` on an edge of one screen (`monitor`, pixels) and returns its rectangle.
pub fn register_on(hwnd: HWND, edge: Edge, size: i32, callback: u32, monitor: RECT) -> RECT {
    // Registered afresh: its strip is set again.
    GIVEN.with(|g| g.borrow_mut().remove(&(hwnd.0 as isize)));
    unsafe {
        let mut abd = appbar_data(hwnd, RECT::default(), callback, edge);
        SHAppBarMessage(ABM_NEW, &mut abd);
    }
    place_on(hwnd, edge, size, callback, monitor)
}

thread_local! {
    /// The strip each appbar of ours was last given.
    static GIVEN: std::cell::RefCell<std::collections::HashMap<isize, (i32, i32, i32, i32)>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Asks again for the strip on one screen. Setting a strip tells every appbar that one moved, and each asks again: so
/// a strip that would not change is not set again (else two appbars answer each other forever).
pub fn place_on(hwnd: HWND, edge: Edge, size: i32, callback: u32, m: RECT) -> RECT {
    unsafe {
        let want = strip(m, edge, size);
        let mut abd = appbar_data(hwnd, want, callback, edge);
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        // Windows may have moved the outer side past another appbar; ours stays as thick as asked.
        abd.rc = strip(abd.rc, edge, size);
        let key = (abd.rc.left, abd.rc.top, abd.rc.right, abd.rc.bottom);
        if GIVEN.with(|g| g.borrow().get(&(hwnd.0 as isize)) == Some(&key)) {
            return abd.rc;
        }
        SHAppBarMessage(ABM_SETPOS, &mut abd);
        GIVEN.with(|g| g.borrow_mut().insert(hwnd.0 as isize, (abd.rc.left, abd.rc.top, abd.rc.right, abd.rc.bottom)));
        abd.rc
    }
}

pub fn unregister(hwnd: HWND) {
    GIVEN.with(|g| g.borrow_mut().remove(&(hwnd.0 as isize)));
    unsafe {
        let mut abd = appbar_data(hwnd, RECT::default(), 0, Edge::Bottom);
        SHAppBarMessage(ABM_REMOVE, &mut abd);
    }
}

/// Explorer's taskbar windows: the main one and one per extra monitor. Other `Shell_TrayWnd`s (Hull's own, RustyFiles' tray
/// host) are mailboxes, not taskbars, and are left out.
pub fn explorer_taskbars() -> Vec<HWND> {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        let class = crate::util::class_name(hwnd);
        if (class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd") && crate::util::is_explorer_window(hwnd) {
            v.push(hwnd);
        }
        BOOL(1)
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Explorer's taskbar keeps its strip of the screen while hidden: maximized windows would stop above the empty space.
/// Switching it to auto-hide (what Settings' "Automatically hide the taskbar" does) gives the strip back. The user's own
/// setting is written to a marker file first, so every exit path (and `hull --restore` after a crash) puts it back.
const ABS_AUTOHIDE: isize = 1;

fn marker() -> std::path::PathBuf {
    std::env::temp_dir().join("hull").join("explorer-taskbar-state")
}

fn explorer_state(set: Option<isize>) -> Option<isize> {
    use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE};
    // Explorer's own taskbar: other `Shell_TrayWnd`s (Hull's tray host, another dock's) may be first in line.
    let tray = explorer_taskbars().into_iter().find(|h| crate::util::class_name(*h) == "Shell_TrayWnd")?;
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray, ..Default::default() };
    unsafe {
        match set {
            Some(v) => {
                abd.lParam = LPARAM(v);
                SHAppBarMessage(ABM_SETSTATE, &mut abd);
                Some(v)
            }
            None => Some(SHAppBarMessage(ABM_GETSTATE, &mut abd) as isize),
        }
    }
}

fn release_strip() {
    let Some(state) = explorer_state(None) else { return };
    if state & ABS_AUTOHIDE != 0 {
        return;
    }
    let m = marker();
    if let Some(d) = m.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::write(&m, state.to_string()).is_ok() {
        explorer_state(Some(state | ABS_AUTOHIDE));
        crate::log!("appbar: Explorer's taskbar set to auto-hide while Hull runs (was {state})");
    }
}

fn restore_strip() {
    let m = marker();
    let Ok(text) = std::fs::read_to_string(&m) else { return };
    if let Ok(state) = text.trim().parse::<isize>() {
        explorer_state(Some(state));
        crate::log!("appbar: Explorer's taskbar setting put back ({state})");
    }
    let _ = std::fs::remove_file(&m);
}

/// Hides Explorer's taskbars. Remembered, so every exit path shows them again.
pub fn hide_explorer_taskbar() {
    HIDDEN.store(true, Ordering::SeqCst);
    release_strip();
    install_panic_restore();
    keep_hidden();
    crate::log!("appbar: Explorer's taskbar hidden");
}

/// Hides them again if Explorer brought one back. Call on a timer while hidden.
pub fn keep_hidden() {
    if !HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    // Run every second, so it stays cheap: Explorer's taskbars are looked up again only when one has gone (Explorer
    // restarted) or every 30 seconds (a screen was added), and Explorer is asked for its auto-hide state every 15.
    thread_local! {
        static BARS: std::cell::RefCell<(Vec<HWND>, u32)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
    }
    let (bars, n) = BARS.with(|b| {
        let mut b = b.borrow_mut();
        b.1 = b.1.wrapping_add(1);
        if b.0.is_empty() || b.1 % 30 == 0 || b.0.iter().any(|h| !unsafe { IsWindow(Some(*h)) }.as_bool()) {
            b.0 = explorer_taskbars();
        }
        (b.0.clone(), b.1)
    });
    // Explorer can drop the auto-hide state (when told a tray was created): give the strip back again.
    if n % 15 == 1 && marker().exists() && explorer_state(None).is_some_and(|s| s & ABS_AUTOHIDE == 0) {
        let s = explorer_state(None).unwrap_or(0);
        explorer_state(Some(s | ABS_AUTOHIDE));
        crate::log!("appbar: Explorer's taskbar was set back from auto-hide; set again");
    }
    for h in bars {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                set_visible(h, false);
            }
        }
    }
}

/// Hides or shows one of Explorer's taskbar windows, queued in Explorer's own thread (`SWP_ASYNCWINDOWPOS`): a plain call
/// waits for Explorer, which may be hung or restarting, and would hang Hull's thread with it (RustyFiles' `tbwin.rs`).
fn set_visible(h: HWND, on: bool) {
    let show = if on { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
    unsafe {
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, show | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
    }
}

/// Shows Explorer's taskbars again (also safe to call when Hull never hid them).
pub fn show_explorer_taskbar() {
    HIDDEN.store(false, Ordering::SeqCst);
    restore_strip();
    for h in explorer_taskbars() {
        set_visible(h, true);
    }
    // Explorer re-applies its work area when told the taskbar was (re)created.
    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            let _ = SendNotifyMessageW(tray, WM_SETTINGCHANGE, windows::Win32::Foundation::WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
        }
        let _ = msg;
    }
}

/// Restores on panic, before the process ends (the release profile aborts on panic, which still runs the hook).
fn install_panic_restore() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if HIDDEN.load(Ordering::SeqCst) {
                show_explorer_taskbar();
            }
            prev(info);
        }));
    });
}

pub fn owes_restore() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}
