//! Auto-hide for the dock and the top bar: with it on, a bar gives its strip back to other windows, slides off its edge,
//! and slides back while the mouse touches that edge or is over the bar (or a panel opened from it is open).
//!
//! A bar with nothing on it is hidden the same way, with no edge to touch: it comes out only while something is being
//! dragged, to take it. While something is dragged both bars are out, whatever the settings.
//!
//! A strip two pixels thick, invisible, lies along each hidden bar's edge: the pointer touching it wakes the polling
//! (every 40 ms; every 15 for a bar that comes and goes at once) that shows the bar and hides it again; once both bars are
//! hidden and still, the polling stops, so an auto-hidden bar costs nothing while the pointer is elsewhere. Opening the
//! launcher or a panel by key wakes it too.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{Curve, Tween};
use super::config::Edge;
use super::screens::Host;
use super::{App, gdi, with_app};

pub const TIMER_AUTOHIDE: usize = 41;

pub struct Reveal {
    pub enabled: bool,
    pub t: Tween,
    out_since: Option<Instant>,
}

impl Reveal {
    pub fn new() -> Reveal {
        Reveal { enabled: false, t: Tween::new(1.0), out_since: None }
    }

    /// 1 shown, 0 hidden.
    pub fn value(&self) -> f32 {
        if self.enabled { self.t.value() } else { 1.0 }
    }

    pub fn moving(&self) -> bool {
        self.enabled && !self.t.done()
    }

    /// `instant`: at once, with no slide and no wait.
    fn want(&mut self, show: bool, linger_ms: u32, instant: bool) -> bool {
        if show {
            self.out_since = None;
            if self.t.target() < 0.5 {
                if instant { self.t.set(1.0) } else { self.t.to(1.0, 200, Curve::Out) }
                return true;
            }
            return false;
        }
        let since = *self.out_since.get_or_insert_with(Instant::now);
        if self.t.target() > 0.5 && (instant || since.elapsed() >= Duration::from_millis(linger_ms as u64)) {
            if instant { self.t.set(0.0) } else { self.t.to(0.0, 160, Curve::Out) }
            return true;
        }
        false
    }
}

impl Default for Reveal {
    fn default() -> Self {
        Reveal::new()
    }
}

thread_local! {
    /// The edge strips, made as needed and kept: one for each auto-hidden dock and bar, on its screen's edge.
    static EDGES: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
    static POLLING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The screen a full-screen app covers: no strips there.
    static FULL: std::cell::Cell<Option<RECT>> = const { std::cell::Cell::new(None) };
}

/// A full-screen app came to the front of a screen (or went).
pub fn set_fullscreen(on: Option<RECT>) {
    FULL.with(|f| f.set(on));
}

/// The screens with a dock (`bottom`) or a top bar: the main one, and the others when the settings ask.
fn screens_with(bottom: bool) -> Vec<RECT> {
    let c = super::config::get();
    if (bottom && c.dock_all_monitors) || (!bottom && c.bar_all_monitors) { gdi::monitors() } else { vec![gdi::screen()] }
}

unsafe extern "system" fn edge_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            // Looked at now, not at the next turn of the polling: the bar starts to move as the pointer arrives.
            wake();
            poll();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Something is being dragged along an edge strip: at the dock's edge, the dock comes out. Not the top bar, which has nowhere
/// to drop it and would be in the way of what is there.
pub fn dragged_to(x: i32, y: i32) {
    let c = super::config::get();
    let s = if c.dock_all_monitors { gdi::monitor_at(x, y) } else { gdi::screen() };
    if c.dock_auto_hide && at_edge(&s, c.dock_edge, &POINT { x, y }, 2) {
        wake();
        poll();
    }
}

fn edge_window() -> HWND {
    let class = gdi::register_class("HullEdge", Some(edge_proc));
    let h = super::draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
    // Nearly clear: unseen, but the pointer still finds it.
    unsafe {
        let _ = SetLayeredWindowAttributes(h, windows::Win32::Foundation::COLORREF(0), 1, LWA_ALPHA);
    }
    super::drop::register_strip(h);
    h
}

/// Puts a strip along each auto-hidden bar's edge, on every screen it is on (none where a full-screen app is, none for a
/// bar with nothing on it).
fn place_edges() {
    let c = super::config::get();
    let (dock_empty, bar_empty) = super::config::empty();
    let (dock, bar) = (c.dock_auto_hide && !dock_empty, c.bar_auto_hide && !bar_empty);
    let full = FULL.with(|f| f.get());
    let not_full = |m: &RECT| !full.is_some_and(|f| f.left == m.left && f.top == m.top && f.right == m.right && f.bottom == m.bottom);
    let mut want: Vec<RECT> = Vec::new();
    if dock {
        want.extend(screens_with(true).into_iter().filter(not_full).map(|m| crate::sys::appbar::strip(m, c.dock_edge, 2)));
    }
    if bar {
        want.extend(screens_with(false).into_iter().filter(not_full).map(|m| crate::sys::appbar::strip(m, c.bar_edge, 2)));
    }
    EDGES.with(|e| {
        let mut e = e.borrow_mut();
        while e.len() < want.len() {
            e.push(edge_window());
        }
        for (i, h) in e.iter().enumerate() {
            unsafe {
                match want.get(i) {
                    Some(r) => {
                        let _ = SetWindowPos(*h, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    }
                    None => {
                        let _ = ShowWindow(*h, SW_HIDE);
                    }
                }
            }
        }
    });
}

/// How often the pointer is looked at while a hidden bar is out, in ms: every frame for one that goes at once.
fn pace() -> u32 {
    let c = super::config::get();
    if (c.dock_auto_hide && c.dock_instant) || (c.bar_auto_hide && c.bar_instant) { 15 } else { 40 }
}

/// Starts the polling (the pointer reached an edge, or a key opened something a hidden bar belongs to).
pub fn wake() {
    if POLLING.with(|p| p.replace(true)) {
        return;
    }
    let on = with_app(|a| {
        let on = a.dock_reveal.enabled || a.bar_reveal.enabled;
        on && unsafe { SetTimer(Some(a.taskbar.hwnd), TIMER_AUTOHIDE, pace(), None) } != 0
    });
    // Not started (nothing hides, or Hull was in the middle of something): the next touch of the edge tries again.
    if on != Some(true) {
        POLLING.with(|p| p.set(false));
    }
}

fn sleep_(a: &App) {
    POLLING.with(|p| p.set(false));
    unsafe {
        let _ = KillTimer(Some(a.taskbar.hwnd), TIMER_AUTOHIDE);
    }
}

/// Turns hiding on or off for each bar (auto-hide, or nothing on it), and starts or stops the polling.
pub fn configure(a: &mut App) {
    let c = super::config::get();
    let (dock_empty, bar_empty) = super::config::empty();
    let (dock, bar) = (c.dock_auto_hide || dock_empty, c.bar_auto_hide || bar_empty);
    for (r, on) in [(&mut a.dock_reveal, dock), (&mut a.bar_reveal, bar)] {
        if r.enabled != on {
            r.enabled = on;
            r.out_since = None;
            if on {
                r.t.to(0.0, 160, Curve::Out);
            } else {
                r.t.set(1.0);
            }
        }
    }
    place_edges();
    POLLING.with(|p| p.set(false));
    unsafe {
        if dock || bar {
            POLLING.with(|p| p.set(true));
            let _ = SetTimer(Some(a.taskbar.hwnd), TIMER_AUTOHIDE, pace(), None);
        } else {
            let _ = KillTimer(Some(a.taskbar.hwnd), TIMER_AUTOHIDE);
        }
    }
}

/// The screen changed size: the strips follow.
pub fn screen_changed() {
    place_edges();
}

/// Whether `pt` is at an edge of `s` (within `d` pixels of it). Pure.
fn at_edge(s: &RECT, edge: Edge, pt: &POINT, d: i32) -> bool {
    let r = crate::sys::appbar::strip(*s, edge, d);
    // The pointer stops a pixel short of the far edges: count those, and the pixel past them.
    pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
}

/// A menu another program opened (a tray icon's) is showing.
fn foreign_menu() -> bool {
    unsafe { FindWindowW(windows::core::w!("#32768"), None).is_ok_and(|h| IsWindowVisible(h).as_bool()) }
}

pub fn poll() {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let cfg = super::config::get();
    let (dock_empty, bar_empty) = super::config::empty();
    let dragging = super::itemdrag::moving().is_some();
    // The screen the pointer is on, when it has a dock or bar of its own; else the main screen.
    let here = gdi::monitor_at(pt.x, pt.y);
    let ds = if cfg.dock_all_monitors { here } else { gdi::screen() };
    let bs = if cfg.bar_all_monitors { here } else { gdi::screen() };
    let menu = super::trayhold::showing() || foreign_menu();
    with_app(|a| {
        let dragging = dragging || a.topbar.dragging();
        // The bar an open panel belongs to stays as long as the panel.
        let panel = a.quick.pres.open || a.notif.pres.open || a.calendar.open || a.topbar.flyout_open() || a.menu.open || a.power.open || a.shelf.open;
        let host = super::screens::host().filter(|_| panel);
        let mut held = false;
        if a.dock_reveal.enabled {
            let t = gdi::px(a.taskbar.hwnd, super::taskbar::thickness() as i32);
            let shown = a.dock_reveal.t.target() > 0.5;
            let over = at_edge(&ds, cfg.dock_edge, &pt, 2) || (shown && at_edge(&ds, cfg.dock_edge, &pt, t));
            let keep = a.launcher.open || a.peek.showing() || host == Some(Host::Dock) || (shown && menu);
            held |= dragging || (!dock_empty && keep);
            if a.dock_reveal.want(dragging || (!dock_empty && (over || keep)), cfg.dock_hide_delay, cfg.dock_instant) {
                gdi::invalidate(a.taskbar.hwnd);
            }
        }
        if a.bar_reveal.enabled {
            let t = gdi::px(a.topbar.hwnd, super::topbar::thickness() as i32);
            let shown = a.bar_reveal.t.target() > 0.5;
            let over = at_edge(&bs, cfg.bar_edge, &pt, 2) || (shown && at_edge(&bs, cfg.bar_edge, &pt, t));
            let keep = host == Some(Host::Bar) || (shown && menu);
            held |= dragging || (!bar_empty && keep);
            if a.bar_reveal.want(dragging || (!bar_empty && (over || keep)), cfg.bar_hide_delay, cfg.bar_instant) {
                gdi::invalidate(a.topbar.hwnd);
                gdi::invalidate(a.island.hwnd);
            }
        }
        // Both hidden and still, the pointer away and nothing open that needs them: sleep until an edge is touched.
        let still = |r: &Reveal| !r.enabled || (r.t.target() < 0.5 && r.t.done());
        if still(&a.dock_reveal) && still(&a.bar_reveal) && !held {
            sleep_(a);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_once_or_after_a_while() {
        let mut r = Reveal { enabled: true, ..Reveal::new() };
        assert!(!r.want(false, 60_000, false), "it stays for a while");
        assert!(r.want(false, 60_000, true) && r.value() == 0.0 && !r.moving(), "gone, with nothing in between");
        assert!(r.want(true, 60_000, true) && r.value() == 1.0 && !r.moving());
    }

    #[test]
    fn edges() {
        let s = RECT { left: 0, top: 0, right: 100, bottom: 50 };
        let p = |x, y| POINT { x, y };
        assert!(at_edge(&s, Edge::Top, &p(50, 0), 1));
        assert!(!at_edge(&s, Edge::Top, &p(50, 10), 1));
        assert!(at_edge(&s, Edge::Bottom, &p(50, 49), 1), "the last row the pointer reaches");
        assert!(at_edge(&s, Edge::Right, &p(99, 20), 1));
        assert!(at_edge(&s, Edge::Left, &p(30, 20), 34));
        assert!(!at_edge(&s, Edge::Left, &p(50, 20), 34));
    }
}
