//! The island: one black pill at the top centre. Idle it shows the date and time; it morphs wider for volume and brightness,
//! taller for a notification, and back. It replaces both the volume pop-up and the notification banners, so nothing else
//! pops up on screen.
//!
//! The window is fixed in size and mostly transparent: clicks pass through every pixel the pill does not cover.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::notif::Item;
use super::{App, gdi, with_app};
use crate::util;

pub const TIMER_ISLAND: usize = 10;

/// What the island shows now (0 idle, 1 level, 2 notification, 3 hint), for the self-tests.
pub static MODE: AtomicU8 = AtomicU8::new(0);

const WIN_W: f32 = 460.0;
const WIN_H: f32 = 100.0;
pub const TOP: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Volume,
    Brightness,
}

#[derive(Clone, Debug)]
pub enum Show {
    Idle,
    /// `None`: muted.
    Level(Level, Option<f32>),
    Note(Item),
    Hint(&'static str, String),
}

impl Show {
    fn code(&self) -> u8 {
        match self {
            Show::Idle => 0,
            Show::Level(..) => 1,
            Show::Note(_) => 2,
            Show::Hint(..) => 3,
        }
    }
}

pub struct Island {
    pub hwnd: HWND,
    surf: Surface,
    pub show: Show,
    pub w: Tween,
    pub h: Tween,
    content: Tween,
    level: Tween,
    queue: Vec<Item>,
    pill: R,
    minute: String,
    /// Where the top bar's layout puts the island: its centre's offset from the screen's centre (DIPs), and whether the
    /// idle clock shows at all (it still appears for volume and notifications).
    pub dx: f32,
    pub idle_shown: bool,
}

impl Island {
    pub fn create() -> Island {
        let class = gdi::register_class("HullIsland", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        Island {
            hwnd,
            surf: Surface::new(hwnd),
            show: Show::Idle,
            w: Tween::new(140.0),
            h: Tween::new(26.0),
            content: Tween::new(1.0),
            level: Tween::new(0.0),
            queue: Vec::new(),
            pill: R::default(),
            minute: String::new(),
            dx: 0.0,
            idle_shown: true,
        }
    }
}

pub fn start() {
    with_app(|a| {
        let s = idle_size(a);
        a.island.w.set(s.0);
        a.island.h.set(s.1);
        render(a);
        draw::show(a.island.hwnd, true, false);
    });
}

pub fn clock() -> (String, String) {
    let t = super::film::local_time();
    let h24 = super::config::get().clock_24h;
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    (
        format!("{} {} {}", DAYS[t.wDayOfWeek as usize % 7], t.wDay, MONTHS[(t.wMonth as usize).saturating_sub(1) % 12]),
        if h24 { format!("{:02}:{:02}", t.wHour, t.wMinute) } else { format!("{}:{:02} {}", (t.wHour + 11) % 12 + 1, t.wMinute, if t.wHour < 12 { "AM" } else { "PM" }) },
    )
}

pub fn date_t() -> Text {
    Text::new(12.5, theme::text_2()).w(500).num()
}
pub fn time_t() -> Text {
    Text::new(12.5, theme::text()).w(600).num()
}

pub fn idle_size_now() -> f32 {
    let (d, t) = clock();
    draw::measure(&d, &date_t()) + draw::measure(&t, &time_t()) + 10.0 + 32.0
}

fn idle_size(_: &App) -> (f32, f32) {
    let (d, t) = clock();
    let w = draw::measure(&d, &date_t()) + draw::measure(&t, &time_t()) + 10.0 + 32.0;
    // The Bar style: idle, the sheet is folded away under the bar (the bar shows the date and time itself).
    (w, if super::config::get().bar_is_bar() { 0.0 } else { 26.0 })
}

fn size_for(a: &App, s: &Show) -> (f32, f32) {
    match s {
        Show::Idle => idle_size(a),
        Show::Level(..) => (300.0, 36.0),
        Show::Note(_) => (380.0, 64.0),
        Show::Hint(_, text) => (draw::measure(text, &Text::new(12.5, theme::text()).w(500)) + 16.0 + 10.0 + 36.0, 34.0),
    }
}

fn set_show(a: &mut App, s: Show) {
    let same_kind = std::mem::discriminant(&a.island.show) == std::mem::discriminant(&s);
    let (w, h) = size_for(a, &s);
    MODE.store(s.code(), Ordering::SeqCst);
    a.island.w.to(w, 300, Curve::Drawer);
    a.island.h.to(h, 300, Curve::Drawer);
    if !same_kind || matches!(s, Show::Note(_)) {
        a.island.content.set(0.0);
        a.island.content.to(1.0, 220, Curve::Out);
    }
    a.island.show = s;
    gdi::invalidate(a.island.hwnd);
    // Keep it above the top bar and other always-on-top windows.
    draw::show(a.island.hwnd, true, false);
}

fn arm(a: &App, ms: u32) {
    unsafe {
        let _ = SetTimer(Some(a.taskbar.hwnd), TIMER_ISLAND, ms, None);
    }
}

/// Volume or brightness changed: the pop-up shows a level meter for a moment (apart from the bar).
pub fn level(kind: Level, value: Option<f32>) {
    super::popup::show(Show::Level(kind, value));
}

/// A short confirmation ("Wi-Fi off"), in the pop-up.
pub fn hint(icon: &'static str, text: impl Into<String>) {
    super::popup::show(Show::Hint(icon, text.into()));
}

/// A notification: queued, shown one at a time for 5 s each; from the island (joined to the bar), or in the pop-up at the
/// corner the settings name.
pub fn note(item: Item) {
    // It hangs from a bar on the top edge; with the bar elsewhere (or nothing on it), a card in the corner.
    let c = super::config::get();
    if c.note_pos != "top" || c.bar_edge != super::config::Edge::Top || super::config::empty().1 {
        super::popup::note(item);
        return;
    }
    let first = with_app(|a| {
        a.island.queue.push(item);
        !matches!(a.island.show, Show::Note(_))
    })
    .unwrap_or(false);
    if first {
        next_note();
    }
}

fn next_note() {
    with_app(|a| {
        let Some(item) = a.island.queue.first().cloned() else {
            set_show(a, Show::Idle);
            return;
        };
        if let Ok(mut t) = super::notif::LAST_BANNER.lock() {
            *t = item.title.clone();
        }
        super::notif::BANNERS_SHOWN.fetch_add(1, Ordering::SeqCst);
        set_show(a, Show::Note(item));
        arm(a, 5000);
    });
}

/// Keeps what is showing until the next change (screenshot mode).
pub fn hold() {
    with_app(|a| unsafe {
        let _ = KillTimer(Some(a.taskbar.hwnd), TIMER_ISLAND);
    });
}

pub fn on_timer() {
    let was_note = with_app(|a| {
        unsafe {
            let _ = KillTimer(Some(a.taskbar.hwnd), TIMER_ISLAND);
        }
        let n = matches!(a.island.show, Show::Note(_));
        if n && !a.island.queue.is_empty() {
            a.island.queue.remove(0);
        }
        n
    })
    .unwrap_or(false);
    let more = with_app(|a| !a.island.queue.is_empty()).unwrap_or(false);
    if was_note && more {
        next_note();
    } else {
        with_app(|a| set_show(a, Show::Idle));
    }
}

/// Once a second: redraw when the minute changes.
pub fn tick() {
    with_app(|a| {
        let (d, t) = clock();
        let m = format!("{d}{t}");
        if m != a.island.minute {
            a.island.minute = m;
            if matches!(a.island.show, Show::Idle) {
                let (w, h) = idle_size(a);
                a.island.w.to(w, 300, Curve::Drawer);
                a.island.h.to(h, 300, Curve::Drawer);
            }
            gdi::invalidate(a.island.hwnd);
        }
    });
}

/// The settings changed (font, size, clock): the idle pill takes its new size.
pub fn refit() {
    with_app(|a| {
        if matches!(a.island.show, Show::Idle) {
            let (w, h) = idle_size(a);
            a.island.w.to(w, 200, Curve::Drawer);
            a.island.h.to(h, 200, Curve::Drawer);
        }
        gdi::invalidate(a.island.hwnd);
    });
}

pub fn hidden(on: bool) {
    with_app(|a| unsafe {
        let _ = ShowWindow(a.island.hwnd, if on { SW_HIDE } else { SW_SHOWNOACTIVATE });
    });
}

fn render(a: &mut App) {
    let hwnd = a.island.hwnd;
    let is = &mut a.island;
    let (w, h, k) = (is.w.value(), is.h.value(), is.content.value());
    let lv = is.level.value();
    let show = is.show.clone();
    let cfg = super::config::get();
    let bar = cfg.bar_is_bar();
    // The Bar style: a sheet hanging from the bar's lower edge, growing down from it.
    let pill = R::new((WIN_W - w) / 2.0, if bar { 0.0 } else { TOP }, w, h);
    is.pill = pill;
    // With the top bar auto-hidden, the idle clock hides with it. The Bar style folds the sheet away instead.
    let reveal = if bar { 1.0 } else if matches!(is.show, Show::Idle) { if is.idle_shown { a.bar_reveal.value() } else { 0.0 } } else { 1.0 };
    let moving = !is.w.done() || !is.h.done() || !is.content.done() || !is.level.done() || a.bar_reveal.moving();
    let a_bar_reveal = a.bar_reveal.value();
    let is = &mut a.island;
    is.surf.draw(WIN_W, WIN_H, |c| {
        if bar && h < 1.0 {
            return;
        }
        let r = if bar { (h / 2.0).min(16.0) } else { (h / 2.0).min(22.0) };
        let lift = ((h - 26.0) / 38.0).clamp(0.0, 1.0);
        if lift > 0.0 {
            c.shadow(pill.x, pill.y, pill.w, pill.h, r, lift * 0.9);
        }
        if bar {
            // Square at the top, where it meets the bar; the bar's own colour.
            c.push_clip(pill);
            c.ground(pill.x, pill.y - 24.0, pill.w, pill.h + 24.0, r);
            c.pop_clip();
            c.push_clip(R::new(pill.x - 1.0, pill.y + 0.5, pill.w + 2.0, pill.h + 1.0));
            c.rrect_line(pill.x + 0.5, pill.y - 24.0, pill.w - 1.0, pill.h + 24.0 - 0.5, r, theme::border(), 1.0);
            c.pop_clip();
        } else {
            c.ground(pill.x, pill.y, pill.w, pill.h, r);
            c.rrect_line(pill.x, pill.y, pill.w, pill.h, r, theme::border(), 1.0);
        }
        c.with_clip(pill.x, pill.y, pill.w, pill.h, r, k, |c| draw_content(c, pill, &show, lv));
    });
    let (sx, sy) = origin(&is.surf);
    let sx = sx + (is.dx * is.surf.scale) as i32;
    // Under the bar (over its border line), where the bar is now.
    let sy = if bar { sy + ((super::topbar::HEIGHT - 1.0) * is.surf.scale) as i32 - ((1.0 - a_bar_reveal) * (super::topbar::HEIGHT + 4.0) * is.surf.scale) as i32 } else { sy };
    let off = ((1.0 - reveal) * 44.0 * is.surf.scale) as i32;
    is.surf.present(sx, sy - off, 1.0);
    if moving {
        anim::frame(hwnd);
        // The volume pop-up keeps below a notification as it grows.
        if super::popup::visible(&a.osd) {
            gdi::invalidate(a.osd.hwnd);
        }
    }
}

/// What a pill shows, drawn inside `pill` (the island, and the pop-up for volume, hints and notifications).
pub fn draw_content(c: &mut draw::Canvas, pill: R, show: &Show, lv: f32) {
    match show {
            Show::Idle => {
                let (d, t) = clock();
                let (dw, tw) = (draw::measure(&d, &date_t()), draw::measure(&t, &time_t()));
                let x = pill.cx() - (dw + tw + 10.0) / 2.0;
                c.text(&d, x, pill.y, dw + 2.0, pill.h, &date_t());
                c.text(&t, x + dw + 10.0, pill.y, tw + 2.0, pill.h, &time_t());
            }
            Show::Level(kind, value) => {
                let cy = pill.cy();
                let ix = pill.x + 22.0;
                match kind {
                    Level::Volume => speaker(c, ix, cy, 16.0, *value, theme::text()),
                    Level::Brightness => c.icon(icon::SUN, ix, cy, 16.0, theme::text(), 1.8),
                }
                let (tx, tw) = (pill.x + 42.0, pill.w - 42.0 - 52.0);
                c.rrect(tx, cy - 2.5, tw, 5.0, 2.5, theme::fill_sel().alpha(1.6));
                if value.is_some() {
                    c.rrect(tx, cy - 2.5, (tw * lv).max(5.0), 5.0, 2.5, theme::white_fill());
                }
                let label = value.map(|v| format!("{:.0}", v * 100.0)).unwrap_or_else(|| "Muted".into());
                c.text(&label, pill.right() - 50.0, pill.y, 36.0, pill.h, &Text::new(12.0, theme::text_2()).mono().num().right());
            }
            Show::Note(it) => {
                // In the middle of the pill's full height (it grows from the top).
                let side = super::notif::ICON;
                let tile = R::new(pill.x + 12.0, pill.y + (64.0 - side) / 2.0, side, side);
                match &it.logo {
                    Some(img) => c.image(img, tile, 10.0, 1.0),
                    None => c.letter_tile(&it.app, tile, 10.0),
                }
                let tx = tile.right() + 12.0;
                let tw = pill.right() - tx - 16.0;
                let head = if it.title.is_empty() { it.app.as_str() } else { it.title.as_str() };
                c.text(head, tx, pill.y + 12.0, tw, 20.0, &Text::new(13.0, theme::text()).w(600));
                let body = if it.body.is_empty() { it.app.as_str() } else { it.body.as_str() };
                c.text(body, tx, pill.y + 32.0, tw, 18.0, &Text::new(12.0, theme::text_2()));
            }
            Show::Hint(ic, text) => {
                let t = Text::new(12.5, theme::text()).w(500);
                let tw = draw::measure(text, &t);
                let x = pill.cx() - (16.0 + 10.0 + tw) / 2.0;
                c.icon(ic, x + 8.0, pill.cy(), 16.0, theme::text(), 1.8);
                c.text(text, x + 26.0, pill.y, tw + 2.0, pill.h, &t);
            }
    }
}

/// The speaker icon with as many waves as the level calls for (a cross when muted).
pub fn speaker(c: &mut draw::Canvas, cx: f32, cy: f32, size: f32, value: Option<f32>, col: draw::Color) {
    c.icon(icon::SPEAKER, cx, cy, size, col, 1.8);
    match value {
        None => c.icon(icon::MUTE_X, cx, cy, size, col, 1.8),
        Some(v) => {
            if v > 0.01 {
                c.icon(icon::WAVE1, cx, cy, size, col, 1.8);
            }
            if v > 0.5 {
                c.icon(icon::WAVE2, cx, cy, size, col, 1.8);
            }
        }
    }
}

fn origin(s: &Surface) -> (i32, i32) {
    let scr = gdi::screen();
    (scr.left + (scr.right - scr.left - s.px(WIN_W)) / 2, scr.top)
}

thread_local! {
    static NOTE: std::cell::RefCell<Option<Item>> = const { std::cell::RefCell::new(None) };
}

fn on_click(x: i32, y: i32, right: bool) {
    let what = with_app(|a| {
        let (dx, dy) = a.island.surf.dip(x, y);
        if !a.island.pill.contains(dx, dy) {
            return 0;
        }
        match &a.island.show {
            Show::Note(it) => {
                NOTE.with(|n| *n.borrow_mut() = Some(it.clone()));
                2
            }
            Show::Idle if !right => 1,
            _ => 0,
        }
    })
    .unwrap_or(0);
    match what {
        // The idle island is the clock: the calendar, under it.
        1 => {
            // As the bar's own item: the same place as a click on a clock, or a key.
            let at = with_app(|a| {
                let s = a.island.surf.scale;
                let w = gdi::window_rect(a.island.hwnd);
                let p = a.island.pill;
                (a.topbar.hwnd, gdi::rect(w.left + (p.x * s) as i32, w.top + (p.y * s) as i32, w.left + (p.right() * s) as i32, w.top + (p.bottom() * s) as i32))
            });
            if let Some((h, r)) = at {
                super::screens::anchor_at(h, r, false);
            }
            super::calendar::toggle();
        }
        2 => {
            // Its app comes forward and it goes; one with no app to open stays as it is.
            if let Some(it) = NOTE.with(|n| n.borrow_mut().take()) {
                let opened = if right { super::notif::edit(&it) } else { super::notif::open(&it) };
                if opened {
                    on_timer();
                }
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            on_click(x, y, msg == WM_RBUTTONUP);
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            gdi::invalidate(hwnd);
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
