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

const WIN_W: f32 = 520.0;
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
    /// What is beside the clock now, and where each was drawn last.
    row: Vec<Part>,
    hits: Vec<(R, &'static str)>,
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
            row: Vec::new(),
            hits: Vec::new(),
            dx: 0.0,
            idle_shown: true,
        }
    }
}

impl Island {
    /// See `Surface::rest_when_still`.
    pub fn rest_when_still(&mut self) {
        self.surf.rest_when_still();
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

/// One thing in the idle island: the clock, or what is live beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// "clock", or an id of `config::ISLAND_SHOWS`.
    pub id: &'static str,
    icon: &'static str,
    text: String,
    colour: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tone {
    Plain,
    Accent,
    Warn,
    Good,
}

/// The longest a title gets in there (DIPs).
const PART_W: f32 = 130.0;
const PART_GAP: f32 = 12.0;

/// What the idle island shows, from left to right: at most one thing before the clock and one after it, the most pressing
/// first, then what uses the microphone or the camera.
pub fn parts(a: &App) -> Vec<Part> {
    let c = super::config::get();
    let x = &a.extras;
    let part = |id, icon, text: String, colour| Part { id, icon, text, colour };
    let mut v = Vec::new();
    if let Some(k) = x.code.as_ref().filter(|_| c.island_shows("codes")) {
        v.push(part("codes", icon::KEY, k.code.clone(), Tone::Accent));
    }
    if let Some(t) = x.timer.as_ref().filter(|_| c.island_shows("timer")) {
        v.push(part("timer", if t.running() { icon::TIMER } else { icon::PAUSE }, crate::sys::when::countdown(t.left()), if t.running() { Tone::Accent } else { Tone::Plain }));
    }
    if c.island_shows("event") {
        let now = super::extras::now();
        if let Some(e) = x.next(now).filter(|e| e.start - now <= 30) {
            let said = if e.start <= now { "now".to_string() } else { format!("{} min", e.start - now) };
            v.push(part("event", icon::CALENDAR, format!("{said}  {}", e.title), if e.start - now <= 5 { Tone::Warn } else { Tone::Plain }));
        }
    }
    if let Some(m) = a.quick.media.as_ref().filter(|m| c.island_shows("media") && m.playing) {
        v.push(part("media", icon::MUSIC, m.title.clone(), Tone::Plain));
    }
    v.truncate(2);
    let clock = part("clock", "", String::new(), Tone::Plain);
    let at = v.len().min(1);
    v.insert(at, clock);
    if c.island_shows("in-use") {
        if !x.in_use.camera.is_empty() {
            v.push(part("in-use", icon::CAMERA, String::new(), Tone::Good));
        }
        if !x.in_use.mic.is_empty() {
            v.push(part("in-use", icon::MIC, String::new(), Tone::Warn));
        }
    }
    v
}

fn part_t(p: &Part) -> Text {
    Text::new(12.5, tone(p.colour)).w(600).num()
}

fn tone(t: Tone) -> draw::Color {
    match t {
        Tone::Plain => theme::text_2(),
        Tone::Accent => theme::accent(),
        Tone::Warn => theme::low(),
        Tone::Good => theme::good(),
    }
}

fn part_width(p: &Part) -> f32 {
    match p.id {
        "clock" => {
            let (d, t) = clock();
            draw::measure(&d, &date_t()) + draw::measure(&t, &time_t()) + 10.0
        }
        _ if p.text.is_empty() => 14.0,
        _ => 14.0 + 6.0 + draw::measure(&p.text, &part_t(p)).min(PART_W),
    }
}

/// How wide the idle island is with these.
pub fn row_width(v: &[Part]) -> f32 {
    v.iter().map(part_width).sum::<f32>() + PART_GAP * v.len().saturating_sub(1) as f32 + 32.0
}

/// Draws them in the middle of `r`; returns where each is.
pub fn draw_row(c: &mut draw::Canvas, r: R, v: &[Part]) -> Vec<(R, &'static str)> {
    let mut x = r.cx() - (row_width(v) - 32.0) / 2.0;
    let mut hits = Vec::new();
    for p in v {
        let w = part_width(p);
        if p.id == "clock" {
            let (d, t) = clock();
            let dw = draw::measure(&d, &date_t());
            c.text(&d, x, r.y, dw + 2.0, r.h, &date_t());
            c.text(&t, x + dw + 10.0, r.y, w - dw - 8.0, r.h, &time_t());
        } else {
            c.icon(p.icon, x + 7.0, r.cy(), 14.0, tone(p.colour), 1.9);
            c.text(&p.text, x + 20.0, r.y, w - 18.0, r.h, &part_t(p));
        }
        hits.push((R::new(x - PART_GAP / 2.0, r.y, w + PART_GAP, r.h), p.id));
        x += w + PART_GAP;
    }
    hits
}

/// What the tip of one says.
pub fn part_said(a: &App, id: &str) -> String {
    let x = &a.extras;
    match id {
        "codes" => x.code.as_ref().map(|c| format!("Copy the code from {}", c.from)).unwrap_or_default(),
        "timer" => x.timer.as_ref().map(|t| if t.name.is_empty() { format!("Timer of {}", crate::sys::when::length_said(t.total)) } else { t.name.clone() }).unwrap_or_default(),
        "event" => x.tell("event", super::config::get().clock_24h).sub,
        "media" => a.quick.media.as_ref().map(|m| if m.artist.is_empty() { m.title.clone() } else { format!("{}\n{}", m.title, m.artist) }).unwrap_or_default(),
        "in-use" => x.tell("in-use", true).sub,
        _ => String::new(),
    }
}

/// A click on one.
pub fn part_click(id: &'static str) {
    match id {
        "codes" => super::extras::code_take(),
        "timer" => super::quick::toggle_detail("timer"),
        "media" => super::quick::toggle_animated(),
        "in-use" => super::opening::uri(if with_app(|a| a.extras.in_use.mic.is_empty()).unwrap_or(false) { "ms-settings:privacy-webcam" } else { "ms-settings:privacy-microphone" }),
        _ => super::calendar::toggle(),
    }
}

fn idle_size(a: &App) -> (f32, f32) {
    // The Bar style: idle, the sheet is folded away under the bar (the bar shows the date and time itself).
    (row_width(&parts(a)).min(WIN_W), if super::config::get().bar_is_bar() { 0.0 } else { 26.0 })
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
        // A timer or an event beside the clock: they change by themselves.
        let row = parts(a);
        if m != a.island.minute || row != a.island.row {
            a.island.minute = m;
            if super::config::get().bar_is_bar() || (row_width(&row) - row_width(&a.island.row)).abs() > 0.5 {
                gdi::invalidate(a.topbar.hwnd);
            }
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
        // The bar keeps its place free.
        gdi::invalidate(a.topbar.hwnd);
    });
}

pub fn hidden(on: bool) {
    with_app(|a| unsafe {
        let _ = ShowWindow(a.island.hwnd, if on { SW_HIDE } else { SW_SHOWNOACTIVATE });
    });
}

fn render(a: &mut App) {
    let hwnd = a.island.hwnd;
    let row = parts(a);
    let is = &mut a.island;
    is.row = row;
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
    let row = std::mem::take(&mut is.row);
    let mut hits = Vec::new();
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
        c.with_clip(pill.x, pill.y, pill.w, pill.h, r, k, |c| match &show {
            Show::Idle => hits = draw_row(c, pill, &row),
            s => draw_content(c, pill, s, lv),
        });
    });
    (is.row, is.hits) = (row, hits);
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

/// What a pill shows when it is not idle, drawn inside `pill` (the island, and the pop-up for volume, hints and notifications).
pub fn draw_content(c: &mut draw::Canvas, pill: R, show: &Show, lv: f32) {
    match show {
            Show::Idle => {}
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
                super::notif::tile(c, it, tile);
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
    let mut live = None;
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
            Show::Idle if !right => {
                live = a.island.hits.iter().find(|h| h.0.contains(dx, dy)).map(|h| h.1).filter(|id| *id != "clock");
                1
            }
            Show::Idle => 3,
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
            match live {
                Some(id) => part_click(id),
                None => super::calendar::toggle(),
            }
        }
        3 => {
            let at = with_app(|a| (a.topbar.hwnd, gdi::window_rect(a.island.hwnd)));
            if let Some((h, r)) = at {
                super::item_menu::for_item("island", super::screens::anchor_of(h, r, false));
            }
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
