//! What a tray icon opened (its menu, or a small panel of its program's), followed until it closes: meanwhile the dock and
//! the bar stay out, and so does the tray's panel when the icon is in it, as on Windows' taskbar.
//!
//! Programs draw these themselves, as a standard menu or as any window of their own, so it is found by what is new: right
//! after the click, a window that was not on the screen before and is no window with a button on the dock.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::sys::tasks;
use crate::util;

/// How long after the click a program has to open something.
const GRACE_MS: u128 = 700;

struct Hold {
    pid: u32,
    /// The windows that were showing already.
    before: Vec<isize>,
    since: Instant,
    /// What it opened.
    open: Option<isize>,
    flyout: bool,
}

thread_local! {
    static HOLD: RefCell<Option<Hold>> = const { RefCell::new(None) };
}

/// Every window that could be a menu or panel: showing, with a size. Standard menus of any program, else `pid`'s own.
fn candidates(pid: u32) -> Vec<HWND> {
    struct Find {
        pid: u32,
        out: Vec<HWND>,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let f = unsafe { &mut *(l.0 as *mut Find) };
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                if r.right - r.left > 8 && r.bottom - r.top > 8 {
                    let class = util::class_name(h);
                    if class == "#32768" || (util::window_pid(h) == f.pid && class != "tooltips_class32" && !tasks::is_cloaked(h)) {
                        f.out.push(h);
                    }
                }
            }
        }
        windows::core::BOOL(1)
    }
    let mut f = Find { pid, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.out
}

/// A tray icon of the program `pid` is about to be told of a click. `flyout`: the icon is in the tray's panel.
pub fn begin(pid: u32, flyout: bool) {
    let before = candidates(pid).into_iter().map(|h| h.0 as isize).collect();
    HOLD.with(|h| *h.borrow_mut() = Some(Hold { pid, before, since: Instant::now(), open: None, flyout }));
    super::autohide::wake();
}

/// Whether what a tray icon opened is still open (or may be about to).
pub fn showing() -> bool {
    HOLD.with(|h| {
        let mut h = h.borrow_mut();
        let Some(x) = h.as_mut() else { return false };
        if let Some(w) = x.open {
            let w = HWND(w as *mut _);
            if unsafe { IsWindowVisible(w).as_bool() } && !tasks::is_cloaked(w) {
                return true;
            }
        }
        let new: Vec<HWND> = candidates(x.pid).into_iter().filter(|w| !x.before.contains(&(w.0 as isize))).collect();
        // A window of the program's came up: that is where the click led.
        let led_away = new.iter().any(|w| tasks::is_task(*w));
        x.open = new.into_iter().find(|w| !tasks::is_task(*w)).map(|w| w.0 as isize);
        let on = x.open.is_some() || (!led_away && x.since.elapsed().as_millis() < GRACE_MS);
        if !on {
            *h = None;
        }
        on
    })
}

/// The same, for an icon in the tray's panel.
pub fn showing_from_flyout() -> bool {
    HOLD.with(|h| h.borrow().as_ref().is_some_and(|h| h.flyout)) && showing()
}
