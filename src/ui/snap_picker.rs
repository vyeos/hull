//! Snap layouts (Win+Z): six layouts as small diagrams; clicking a zone places the window that was in front there.
//! Keys: 1..6 pick a layout's first zone, Esc closes.
//!
//! The same layouts come up while a window is dragged near the top of the screen (Windows' snap bar, which Hull turns
//! off): the zone under the pointer lights up, and letting go there places the window. The drag itself stays Windows':
//! the picker is shown without taking the keyboard, and follows the pointer on a timer.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw::{self, R, Surface, theme};
use super::{App, gdi, with_app};
use crate::sys::snap::{self, LAYOUTS};
use crate::util;

const W: f32 = 420.0;
const H: f32 = 196.0;
const M: f32 = 28.0;

pub struct SnapPicker {
    pub hwnd: HWND,
    pub open: bool,
    target: HWND,
    zones: Vec<(R, usize, usize)>,
    hover: Option<(usize, usize)>,
    surf: Surface,
    origin: (i32, i32),
    /// A window being dragged: (window, its size when the drag began). Its picker opens near the top.
    drag: Option<(HWND, (i32, i32))>,
}

const TIMER_DRAG: usize = 1;

impl SnapPicker {
    pub fn create() -> SnapPicker {
        let class = gdi::register_class("HullSnap", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST);
        SnapPicker { hwnd, open: false, target: HWND::default(), zones: Vec::new(), hover: None, surf: Surface::new(hwnd), origin: (0, 0), drag: None }
    }
}

pub fn open(target: HWND) {
    // Only real windows (not the desktop or our own).
    if target.is_invalid() || util::window_pid(target) == std::process::id() || !crate::sys::tasks::is_task(target) {
        return;
    }
    let Some(hwnd) = with_app(|a| {
        a.snap.target = target;
        a.snap.hwnd
    }) else {
        return;
    };
    super::close_popups_except(hwnd);
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(target, &mut wr);
    }
    with_app(|a| {
        let sp = &mut a.snap;
        let (w, h) = (sp.surf.px(W + M * 2.0), sp.surf.px(H + M * 2.0));
        let s = gdi::screen();
        let x = ((wr.left + wr.right) / 2 - w / 2).clamp(0, s.right - w);
        let y = (wr.top + sp.surf.px(8.0) - sp.surf.px(M)).clamp(gdi::work_area().top.max(s.top) - sp.surf.px(M), s.bottom - h);
        sp.origin = (x, y);
        sp.open = true;
        sp.hover = None;
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
}

fn size_of(h: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    (r.right - r.left, r.bottom - r.top)
}

/// A window began to move or be resized (EVENT_SYSTEM_MOVESIZESTART).
pub fn drag_start(target: HWND) {
    if target.is_invalid() || util::window_pid(target) == std::process::id() || !crate::sys::tasks::is_task(target) {
        return;
    }
    let size = size_of(target);
    with_app(|a| {
        a.snap.drag = Some((target, size));
        unsafe {
            let _ = SetTimer(Some(a.snap.hwnd), TIMER_DRAG, 30, None);
        }
    });
}

/// The move or resize ended. True when the window was dropped on a zone (and placed there).
pub fn drag_end(target: HWND) -> bool {
    let Some((drag, open, hover, hwnd)) = with_app(|a| (a.snap.drag.take(), a.snap.open, a.snap.hover, a.snap.hwnd)) else { return false };
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_DRAG);
    }
    let Some((dragged, _)) = drag else { return false };
    if !open {
        return false;
    }
    close();
    if dragged != target {
        return false;
    }
    let Some((l, z)) = hover else { return false };
    if let Some(zone) = LAYOUTS.get(l).and_then(|x| x.zones.get(z)) {
        snap::snap(target, *zone);
        return true;
    }
    false
}

/// Pointer over the work area's top, while dragging: open the picker there, light the zone under the pointer.
fn drag_tick() {
    let Some(Some((target, size))) = with_app(|a| a.snap.drag) else { return };
    let mut pt = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    // A resize is not a drag: the size changed.
    if size_of(target) != size {
        with_app(|a| {
            a.snap.drag = None;
            unsafe {
                let _ = KillTimer(Some(a.snap.hwnd), TIMER_DRAG);
            }
        });
        close();
        return;
    }
    let mon = monitor_at(pt.x, pt.y);
    let Some(hwnd) = with_app(|a| a.snap.hwnd) else { return };
    let near_top = pt.y <= mon.top + gdi::px(hwnd, 48);
    let open = with_app(|a| a.snap.open).unwrap_or(false);
    if !open {
        if near_top {
            with_app(|a| {
                let sp = &mut a.snap;
                let (w, _) = (sp.surf.px(W + M * 2.0), sp.surf.px(H + M * 2.0));
                sp.target = target;
                sp.origin = ((mon.left + mon.right) / 2 - w / 2, gdi::work_area().top.max(mon.top) + gdi::px(hwnd, 10) - sp.surf.px(M));
                sp.open = true;
                sp.hover = None;
                render(a);
            });
            draw::show(hwnd, true, false);
        }
        return;
    }
    // Open: follow the pointer; far below it, the picker goes away (the drag goes on).
    let (ox, oy, bottom) = with_app(|a| (a.snap.origin.0, a.snap.origin.1, a.snap.origin.1 + a.snap.surf.px(H + M * 2.0))).unwrap_or_default();
    if pt.y > bottom + gdi::px(hwnd, 60) {
        close();
        return;
    }
    let h = zone_at(pt.x - ox, pt.y - oy);
    let changed = with_app(|a| {
        let c = h != a.snap.hover;
        a.snap.hover = h;
        c
    });
    if changed == Some(true) {
        with_app(render);
    }
}

fn monitor_at(x: i32, y: i32) -> RECT {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    unsafe {
        let m = MonitorFromPoint(windows::Win32::Foundation::POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut mi).as_bool() { mi.rcMonitor } else { gdi::screen() }
    }
}

pub fn close() {
    with_app(|a| {
        if a.snap.open {
            a.snap.open = false;
            gdi::hide(a.snap.hwnd);
            a.snap.surf.release();
            super::idle::trim_soon();
        }
    });
}

fn render(a: &mut App) {
    let sp = &mut a.snap;
    let hover = sp.hover;
    let mut zones = Vec::new();
    sp.surf.draw(W + M * 2.0, H + M * 2.0, |c| {
        c.panel(M, M, W, H, 16.0);
        let pad = 14.0;
        let cols = 3;
        let cw = (W - pad * (cols as f32 + 1.0)) / cols as f32;
        let ch = (H - pad * 3.0) / 2.0;
        for (li, l) in LAYOUTS.iter().enumerate() {
            let cell = R::new(M + pad + (li % cols) as f32 * (cw + pad), M + pad + (li / cols) as f32 * (ch + pad), cw, ch);
            c.rrect(cell.x, cell.y, cell.w, cell.h, 10.0, theme::fill());
            let cr = gdi::rect(0, 0, 10_000, 10_000);
            for (zi, z) in l.zones.iter().enumerate() {
                let zr = snap::zone_rect(cr, *z);
                let g = 3.0;
                let r = R::new(
                    cell.x + g + (cell.w - g * 2.0) * zr.left as f32 / 10_000.0 + g / 2.0,
                    cell.y + g + (cell.h - g * 2.0) * zr.top as f32 / 10_000.0 + g / 2.0,
                    (cell.w - g * 2.0) * (zr.right - zr.left) as f32 / 10_000.0 - g,
                    (cell.h - g * 2.0) * (zr.bottom - zr.top) as f32 / 10_000.0 - g,
                );
                let on = hover == Some((li, zi));
                c.rrect(r.x, r.y, r.w, r.h, 6.0, if on { theme::accent() } else { theme::fill_hover().alpha(1.4) });
                zones.push((r, li, zi));
            }
        }
    });
    sp.zones = zones;
    sp.surf.present(sp.origin.0, sp.origin.1, 1.0);
}

fn pick(layout: usize, zone: usize) {
    let Some(target) = with_app(|a| a.snap.target) else { return };
    close();
    if let Some(z) = LAYOUTS.get(layout).and_then(|l| l.zones.get(zone)) {
        snap::snap(target, *z);
        crate::sys::tasks::activate(target);
    }
}

fn zone_at(x: i32, y: i32) -> Option<(usize, usize)> {
    with_app(|a| {
        let (dx, dy) = a.snap.surf.dip(x, y);
        a.snap.zones.iter().find(|(r, _, _)| r.contains(dx, dy)).map(|(_, l, z)| (*l, *z))
    })
    .flatten()
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_DRAG => {
            drag_tick();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE if with_app(|a| a.snap.drag.is_some()).unwrap_or(false) => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = zone_at(x, y);
            let changed = with_app(|a| {
                let c = h != a.snap.hover;
                a.snap.hover = h;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            if let Some((l, z)) = zone_at(x, y) {
                pick(l, z);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close(),
                k @ 0x31..=0x36 => pick(k - 0x31, 0),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE && !super::shots::holding() {
                close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            super::request_quit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
