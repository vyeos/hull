//! Pop-ups apart from the bar: volume and brightness levels and short confirmations (the OSD), and notifications when they
//! are not shown from the island. Two windows, so a level never waits behind a notification.
//!
//! Volume and brightness keep one place on the screen: clear of where the bar or the dock is when it shows, also while it
//! is hidden. Each floats a little away from what it is anchored to (below the bar, above the dock, in a corner), in the island's
//! colour, and slides 8 DIPs in from that side while it fades in (220 ms, strong ease-out; out faster, 160 ms).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, theme};
use super::island::Show;
use super::notif::Item;
use super::{App, gdi, with_app};
use crate::util;

/// Room around the pill for its shadow and the slide.
const M: f32 = 28.0;
/// The gap to what the pop-up is anchored to.
const GAP: f32 = super::screens::GAP;
const TIMER_HIDE: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Osd,
    Toast,
}

pub struct Popup {
    pub hwnd: HWND,
    surf: Surface,
    show: Option<Show>,
    t: Tween,
    level: Tween,
    queue: Vec<Item>,
    pill: R,
}

impl Popup {
    pub fn create(kind: Kind) -> Popup {
        let class = gdi::register_class(if kind == Kind::Osd { "HullOsd" } else { "HullToast" }, Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
        Popup { hwnd, surf: Surface::new(hwnd), show: None, t: Tween::new(0.0), level: Tween::new(0.0), queue: Vec::new(), pill: R::default() }
    }
}

fn of(a: &mut App, kind: Kind) -> &mut Popup {
    if kind == Kind::Osd { &mut a.osd } else { &mut a.toast }
}

fn kind_of(a: &App, hwnd: HWND) -> Kind {
    if hwnd == a.toast.hwnd { Kind::Toast } else { Kind::Osd }
}

/// The pill's size for what it shows. Pure.
fn size_of(s: &Show) -> (f32, f32) {
    match s {
        Show::Level(..) => (300.0, 36.0),
        Show::Note(_) => (380.0, 64.0),
        Show::Hint(_, text) => (draw::measure(text, &Text::new(12.5, theme::text()).w(500)) + 16.0 + 10.0 + 36.0, 34.0),
        Show::Idle => (0.0, 0.0),
    }
}

/// Where it is anchored: (top: below the bar / false: above the dock, horizontal: -1 left... 0 centre, 1 right).
fn anchor(kind: Kind) -> (bool, i32) {
    let c = super::config::get();
    match kind {
        Kind::Osd => (c.osd_pos != "bottom", 0),
        Kind::Toast => match c.note_pos.as_str() {
            "bottom-right" => (false, 1),
            _ => (true, 1),
        },
    }
}

/// Volume, brightness or a confirmation, in the OSD pop-up.
pub fn show(s: Show) {
    with_app(|a| {
        let p = &mut a.osd;
        match (&p.show, &s) {
            (Some(Show::Level(k0, _)), Show::Level(k, v)) if k0 == k && p.t.target() > 0.5 => p.level.to(v.unwrap_or(0.0), 120, Curve::Out),
            (_, Show::Level(_, v)) => p.level.set(v.unwrap_or(0.0)),
            _ => {}
        }
        let ms = match s {
            Show::Level(..) => 1500,
            // What went wrong takes longer to read than what was done.
            Show::Hint(super::draw::icon::WARN, _) => 2800,
            _ => 1400,
        };
        super::island::MODE.store(if matches!(s, Show::Level(..)) { 1 } else { 3 }, std::sync::atomic::Ordering::SeqCst);
        p.show = Some(s);
        present_in(a, Kind::Osd, ms);
    });
}

/// A notification in the toast pop-up: queued, 5 s each.
pub fn note(item: Item) {
    let first = with_app(|a| {
        a.toast.queue.push(item);
        a.toast.queue.len() == 1
    })
    .unwrap_or(false);
    if first {
        next_note();
    }
}

fn next_note() {
    with_app(|a| {
        let Some(item) = a.toast.queue.first().cloned() else {
            hide(a, Kind::Toast);
            return;
        };
        if let Ok(mut t) = super::notif::LAST_BANNER.lock() {
            *t = item.title.clone();
        }
        super::notif::BANNERS_SHOWN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        super::island::MODE.store(2, std::sync::atomic::Ordering::SeqCst);
        a.toast.show = Some(Show::Note(item));
        present_in(a, Kind::Toast, 5000);
    });
}

/// Whether the pop-up is on screen (or on its way).
pub fn visible(p: &Popup) -> bool {
    p.t.target() > 0.0 || !p.t.done()
}

/// Puts both away at once (screenshot mode, a change of where they go).
pub fn clear() {
    with_app(|a| {
        for k in [Kind::Osd, Kind::Toast] {
            let p = of(a, k);
            p.queue.clear();
            p.t.set(0.0);
            p.show = None;
            gdi::hide(p.hwnd);
        }
    });
}

/// Keeps what is showing (screenshot mode).
pub fn hold() {
    with_app(|a| unsafe {
        let _ = KillTimer(Some(a.osd.hwnd), TIMER_HIDE);
        let _ = KillTimer(Some(a.toast.hwnd), TIMER_HIDE);
    });
}

/// Filming: the volume pop-up leaves.
pub fn film_fade() {
    on_timer(Kind::Osd);
}

fn present_in(a: &mut App, kind: Kind, ms: u32) {
    let p = of(a, kind);
    if anim::reduced() {
        p.t.set(1.0);
    } else if p.t.target() < 1.0 {
        p.t.to(1.0, 220, Curve::Out);
    }
    unsafe {
        let _ = SetTimer(Some(p.hwnd), TIMER_HIDE, ms, None);
    }
    let h = p.hwnd;
    render(a, kind);
    draw::show(h, true, false);
}

fn hide(a: &mut App, kind: Kind) {
    let p = of(a, kind);
    if anim::reduced() {
        p.t.set(0.0);
    } else {
        p.t.to(0.0, 160, Curve::Out);
    }
    render(a, kind);
}

fn on_timer(kind: Kind) {
    let more = with_app(|a| {
        let p = of(a, kind);
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_HIDE);
        }
        if kind == Kind::Toast && !p.queue.is_empty() {
            p.queue.remove(0);
        }
        kind == Kind::Toast && !p.queue.is_empty()
    })
    .unwrap_or(false);
    if more {
        next_note();
    } else {
        with_app(|a| hide(a, kind));
        if kind == Kind::Osd || with_app(|a| a.toast.queue.is_empty()).unwrap_or(true) {
            super::island::MODE.store(0, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

fn render(a: &mut App, kind: Kind) {
    let (top, side) = anchor(kind);
    // Below the island while it shows a notification (it hangs from the bar), so the two never overlap.
    let island_bottom = if matches!(a.island.show, Show::Note(_)) {
        let top = if super::config::get().bar_is_bar() { super::topbar::HEIGHT - 1.0 } else { super::island::TOP };
        top + a.island.h.value()
    } else {
        0.0
    };
    // Past whichever bar is on that side now.
    use super::config::Edge;
    let osd = kind == Kind::Osd;
    let inset = |a: &App, e: Edge| if osd { super::screens::inset_at_rest(e) } else { super::screens::inset(a, e) };
    let (in_top, in_bottom, in_right) = (inset(a, Edge::Top), inset(a, Edge::Bottom), inset(a, Edge::Right));
    let p = of(a, kind);
    let Some(show) = p.show.clone() else { return };
    let (t, lv) = (p.t.value(), p.level.value());
    let moving = !p.t.done() || !p.level.done();
    let (w, h) = size_of(&show);
    let (cw, ch) = (w + M * 2.0, h + M * 2.0);
    let pill = R::new(M, M, w, h);
    p.pill = pill;
    // Slides in from the side it is anchored to.
    let slide = (1.0 - t) * GAP * if top { -1.0 } else { 1.0 };
    p.surf.draw(cw, ch, |c| {
        if t <= 0.001 {
            return;
        }
        c.with_transform(1.0, 0.0, 0.0, 0.0, slide, |c| {
            let r = if matches!(show, Show::Note(_)) { 18.0 } else { h / 2.0 };
            c.shadow(pill.x, pill.y, pill.w, pill.h, r, 0.8);
            c.ground(pill.x, pill.y, pill.w, pill.h, r);
            c.rrect_line(pill.x, pill.y, pill.w, pill.h, r, theme::border(), 1.0);
            c.with_clip(pill.x, pill.y, pill.w, pill.h, r, 1.0, |c| super::island::draw_content(c, pill, &show, lv));
        });
    });
    // Its place on the screen, in pixels.
    let s = gdi::screen();
    let k = p.surf.scale;
    let px = |v: f32| (v * k).round() as i32;
    let x = match side {
        0 => (s.left + s.right) / 2 - px(cw) / 2,
        _ => s.right - px(in_right + GAP + w) - px(M),
    };
    let y = if top {
        s.top + px(in_top.max(if side == 0 { island_bottom } else { 0.0 }) + GAP) - px(M)
    } else {
        s.bottom - px(in_bottom + GAP) - px(h) - px(M)
    };
    p.surf.present(x, y, t.clamp(0.0, 1.0));
    let hwnd = p.hwnd;
    if moving {
        anim::frame(hwnd);
    } else if t <= 0.001 {
        gdi::hide(hwnd);
    }
}

fn on_click(kind: Kind, x: i32, y: i32, right: bool) {
    let note = with_app(|a| {
        let p = of(a, kind);
        let (dx, dy) = p.surf.dip(x, y);
        match &p.show {
            Some(Show::Note(it)) if p.pill.contains(dx, dy) => Some(it.clone()),
            _ => None,
        }
    })
    .flatten();
    // Its app comes forward and the card goes (the next one waiting shows); one with no app to open stays as it is.
    if let Some(it) = note {
        let opened = if right { super::notif::edit(&it) } else { super::notif::open(&it) };
        if opened {
            on_timer(kind);
        }
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let kind = with_app(|a| kind_of(a, hwnd)).unwrap_or(Kind::Osd);
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(|a| render(a, kind));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_HIDE => {
            on_timer(kind);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            on_click(kind, x, y, msg == WM_RBUTTONUP);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            super::request_quit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
