//! The top bar: a thin strip on one edge of the screen (the top, unless the settings say otherwise).
//!
//! [1 2 3 4]  App in front                 ( island )            [tray] [⌃] [Wi-Fi] [speaker] [87%] [bell]
//!
//! The island (`island`) is a window of its own over the bar's centre, while the bar is on the top edge; elsewhere the bar
//! shows the date and time itself. Network, sound and battery open the control centre, the bell the notifications panel.
//! Tray icons that Windows shows on its own taskbar sit on the bar (or all of them, per the settings); the rest are behind
//! the chevron, in a small flyout. A right click on an item opens its menu (`item_menu`).
//!
//! Items are drawn along the bar: `x` runs left to right, or top to bottom on a side edge, where each item stacks what it
//! shows and leaves out long text. The dock draws the same items (`draw_row`).

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::anim::{self, Curve, Presence, Tween};
use super::autohide::Reveal;
use super::draw::{self, R, Surface, Text, icon, theme};
use super::config::{BarForm, Edge, Size};
use super::extras::{self, Tell};
use super::screens::Anchor;
use super::{App, config, gdi, with_app};
use crate::sys::{self, picture::Picture, status::Battery, tray};
use crate::util;

/// The bar's measures, for its form, its size and its edge. In the bar's own DIPs, which its size makes larger or smaller
/// (`Surface::zoom`), with everything on it: so what is right in one size is right in each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geo {
    pub form: BarForm,
    pub zoom: f32,
    /// From the screen's edge to what the bar draws.
    pub gap: f32,
    /// How thick that is.
    pub tall: f32,
    /// How thick the strip is that windows keep out of.
    pub strip: f32,
    /// Half an item's size across the bar.
    half: f32,
    /// From the screen's side to the first part.
    end: f32,
    /// From a part's end to its first item, and from the bar's end where it is one piece.
    pad: f32,
}

impl Geo {
    /// Pure.
    pub fn of(form: BarForm, zoom: f32, vertical: bool) -> Geo {
        // A side edge needs room for the time.
        let (gap, tall, after, half) = match (form, vertical) {
            (BarForm::Islands | BarForm::Clear, false) => (4.0, 26.0, 4.0, 13.0),
            (BarForm::Islands | BarForm::Clear, true) => (5.0, 36.0, 5.0, 18.0),
            (BarForm::Floating, false) => (5.0, 30.0, 3.0, 12.0),
            (BarForm::Floating, true) => (5.0, 42.0, 3.0, 18.0),
            (BarForm::Hanging, false) => (0.0, 30.0, 4.0, 15.0),
            (BarForm::Hanging, true) => (0.0, 42.0, 4.0, 21.0),
            (BarForm::Bar, false) => (0.0, 34.0, 0.0, 13.0),
            (BarForm::Bar, true) => (0.0, 46.0, 0.0, 18.0),
        };
        // An item's lit ground is as far from the end as from the sides (3), so that round ends run alongside each other.
        let (end, pad) = match form {
            BarForm::Islands => (6.0, 2.0),
            BarForm::Hanging => (10.0, 2.0),
            BarForm::Floating => (6.0, 3.0),
            BarForm::Bar | BarForm::Clear => (0.0, 6.0),
        };
        // The strip is whole DIPs of the screen's: Windows is told of it in pixels.
        let strip = ((gap + tall + after) * zoom).round() / zoom;
        let tall = if form == BarForm::Bar { strip } else { tall };
        Geo { form, zoom, gap, tall, strip, half, end, pad }
    }

    pub fn now() -> Geo {
        let c = config::get();
        Geo::of(c.bar_form(), c.bar_zoom(), c.bar_edge.vertical())
    }

    /// The same with its lines on whole pixels, `scale` to one of its DIPs. Pure.
    pub fn sharp(self, scale: f32) -> Geo {
        let on = |v: f32| (v * scale).round() / scale;
        Geo { gap: on(self.gap), tall: on(self.gap + self.tall) - on(self.gap), ..self }
    }

    /// How far the bar's window reaches past its strip: the corners it gives the screen.
    fn over(&self) -> f32 {
        if self.form == BarForm::Bar { draw::screen_corner() } else { 0.0 }
    }

    /// Between the screen's side and the first item of the bar's ends.
    fn side(&self) -> f32 {
        if self.form.whole() { self.end + self.pad } else { self.end }
    }
}

/// How thick the bar's strip is now, in the screen's DIPs.
pub fn thickness() -> f32 {
    let g = Geo::now();
    (g.strip * g.zoom).round()
}

/// How far in from the screen's edge the bar's picture reaches (its pills end before its strip does).
pub fn visible_thickness() -> f32 {
    let g = Geo::now();
    (g.gap + g.tall) * g.zoom
}

/// What is kept free along the top of the screen for a bar there.
pub fn height() -> f32 {
    if config::get().bar_edge == Edge::Top { thickness() } else { 34.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Desk(usize),
    Tray(usize),
    More,
    Awake,
    Net,
    Sound,
    Battery,
    Bell,
    Search,
    /// The start button, where it is one of the items.
    Start,
    Media,
    Clock,
    App,
    /// One of the control centre's controls, on the bar.
    Ctl(&'static str),
    /// The track before or after, beside what is playing.
    Skip(bool),
    /// The name of what is playing: to where it plays.
    MediaGo,
    /// The slider of a large volume or brightness item.
    Slide(&'static str),
    /// Something the island shows beside the clock (see `config::ISLAND_SHOWS`).
    Live(&'static str),
    /// One of the items that tell something (see `extras`).
    Extra(&'static str),
    /// Where dragged files wait (see `shelf`).
    Shelf,
}

/// The control centre's controls that can sit on the bar (or the dock), and their icons.
pub const BAR_CONTROLS: [&str; 19] = [
    "wifi", "bluetooth", "airplane", "dnd", "dark", "nightlight", "volume", "brightness", "mic", "mixer", "project", "cast", "keyboard", "hotspot", "screenshot", "record", "color-picker", "lock", "battery",
];

fn ctl_id(name: &str) -> Option<&'static str> {
    BAR_CONTROLS.iter().find(|c| **c == name).copied()
}

/// The item a hit belongs to (what is dragged when it is pressed and moved).
pub fn item_of(hit: Hit) -> Option<&'static str> {
    Some(match hit {
        Hit::Desk(_) => "desktops",
        Hit::Clock => {
            if config::get().zone_of("clock").is_some() { "clock" } else { "island" }
        }
        Hit::Search => "search",
        Hit::Start => "start",
        Hit::Media => "media",
        Hit::More => "tray",
        Hit::Awake => "awake",
        Hit::Net | Hit::Sound | Hit::Battery => "status",
        Hit::Bell => "bell",
        Hit::Shelf => "shelf",
        Hit::App => "app",
        Hit::Ctl(id) | Hit::Slide(id) | Hit::Extra(id) => id,
        Hit::Skip(_) | Hit::MediaGo => "media",
        Hit::Live(_) => "island",
        Hit::Tray(_) => return None,
    })
}

/// The start button's icon, by what it shows (`start_button`). Hull's logo is no icon: where it can be drawn, it is.
pub fn start_icon(kind: &str) -> &'static str {
    match kind {
        "search" => icon::SEARCH,
        "image" => icon::PERSON,
        _ => icon::WINDOWS,
    }
}

/// An item's icon, for what is dragged.
pub fn icon_of(item: &str) -> &'static str {
    match item {
        "desktops" => icon::GRID,
        "app" => icon::WINDOW,
        "island" | "clock" => icon::CLOCK,
        "search" => icon::SEARCH,
        "start" => start_icon(&config::get().start_button),
        "media" => icon::PLAY,
        "tray" => icon::CHEVRON_UP,
        "awake" => icon::CUP,
        "status" => icon::CONTROLS,
        "bell" => icon::BELL,
        "shelf" => icon::SHELF,
        "wifi" => icon::WIFI,
        "bluetooth" => icon::BLUETOOTH,
        "airplane" => icon::PLANE,
        "dnd" => icon::DND,
        "dark" => icon::CONTRAST,
        "nightlight" => icon::SUNSET,
        "volume" => icon::VOLUME,
        "brightness" => icon::SUN,
        "power" => icon::BOLT,
        "hullsettings" => icon::SLIDERS,
        "mic" => icon::MIC,
        "mixer" => icon::MIXER,
        "project" => icon::PROJECT,
        "cast" => icon::CAST,
        "keyboard" => icon::KEYBOARD,
        "hotspot" => icon::HOTSPOT,
        "screenshot" => icon::CROP,
        "record" => icon::RECORD,
        "color-picker" => icon::DROPPER,
        "lock" => icon::LOCK,
        "battery" => icon::BATTERY,
        "accessibility" => icon::PERSON,
        "cpu" => icon::CPU,
        "gpu" => icon::GPU,
        "memory" => icon::MEMORY,
        "disk" => icon::DISK,
        "network" => icon::TRAFFIC,
        "weather" => icon::CLOUD_SUN,
        "timer" => icon::TIMER,
        "event" => icon::CALENDAR,
        "todo" => icon::TODO,
        "in-use" => icon::SHIELD,
        "limits" => icon::GAUGE,
        _ => icon::SLIDERS,
    }
}

/// One screen's bar: its window, picture and pointer state. The main screen's is `views[0]`.
pub struct BarView {
    pub hwnd: HWND,
    /// Its screen, in pixels.
    pub monitor: RECT,
    pub surf: Surface,
    hits: Vec<(R, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    /// Its strip on the screen while it shows (pixels).
    pub rest: RECT,
    hidden_for_fullscreen: bool,
    /// Where each item was drawn: (zone, its place in the zone, rectangle), for dropping items between them.
    slots: Vec<(usize, usize, R)>,
    /// How far left of `rest`, and above it, the picture begins (in the bar's DIPs).
    lead: (f32, f32),
    /// Whether it is out, when it hides; and whether it was drawn since it slid away (false makes it be drawn again).
    pub reveal: Reveal,
    away: bool,
}

impl BarView {
    fn new(hwnd: HWND, monitor: RECT) -> BarView {
        BarView { hwnd, monitor, surf: Surface::new(hwnd), hits: Vec::new(), hover: None, pressed: None, rest: RECT::default(), hidden_for_fullscreen: false, slots: Vec::new(), lead: (0.0, 0.0), reveal: Reveal::new(), away: false }
    }

    /// Hidden under a full-screen app, or back from under it.
    fn cover(&mut self, hide: bool) {
        if self.hidden_for_fullscreen != hide {
            self.hidden_for_fullscreen = hide;
            unsafe {
                let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            gdi::invalidate(self.hwnd);
        }
    }
}

pub struct Topbar {
    /// The main screen's bar.
    pub hwnd: HWND,
    /// One per screen with a bar; the main one first.
    pub views: Vec<BarView>,
    pub desks: (usize, usize),
    desk_x: Tween,
    /// The tray arrow: 0 pointing down (closed), 1 up (open).
    arrow: Tween,
    pub title: String,
    /// Tray icon owners' program names (lower case), and which programs Windows promotes.
    exes: HashMap<u32, String>,
    promoted: Vec<String>,
    promoted_read: Option<std::time::Instant>,
    /// The tray's icons as they were when the bar was last told to draw them.
    pub tray_seen: Vec<(u32, u32, Option<u64>, bool)>,
    /// When the desktops were.
    desks_read: Option<std::time::Instant>,
    flyout: Flyout,
    /// A tray icon being dragged: between the bar and the flyout, or to another place among the others.
    drag: Option<TrayDrag>,
    /// The bar's tray would take the icon being dragged, in front of the one at this place (drawn with the accent).
    tray_drop: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct TrayDrag {
    /// The icon's window and number: its place in the tray changes when another program adds or removes one.
    who: (u32, u32),
    from_bar: bool,
    /// Where the press was (screen pixels); the drag starts once the pointer has moved a little.
    start: (i32, i32),
    active: bool,
}

struct Flyout {
    hwnd: HWND,
    surf: Surface,
    pres: Presence,
    hits: Vec<(R, usize)>,
    hover: Option<usize>,
    anchor: Anchor,
    icons: Vec<usize>,
    /// The panel on screen (pixels), and the place in it an icon being dragged over it would take.
    panel: RECT,
    drop_at: Option<usize>,
    /// The last press was the second of a double click.
    dbl: bool,
}

impl Topbar {
    pub fn create() -> Topbar {
        let class = gdi::register_class("HullTopbar", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        unsafe {
            let _ = SetWindowTextW(hwnd, w!("Hull top bar"));
        }
        let fclass = gdi::register_class("HullTrayFlyout", Some(flyout_proc));
        let fh = draw::layered_popup(fclass, WS_EX_TOPMOST);
        Topbar {
            hwnd,
            views: vec![BarView::new(hwnd, gdi::screen())],
            desks: (1, 0),
            desk_x: Tween::new(0.0),
            arrow: Tween::new(0.0),
            title: String::new(),
            exes: HashMap::new(),
            promoted: Vec::new(),
            promoted_read: None,
            tray_seen: Vec::new(),
            desks_read: None,
            flyout: Flyout { dbl: false, hwnd: fh, surf: Surface::new(fh), pres: Presence::new(), hits: Vec::new(), hover: None, anchor: Anchor::default(), icons: Vec::new(), panel: RECT::default(), drop_at: None },
            drag: None,
            tray_drop: None,
        }
    }

    pub fn flyout_hwnd(&self) -> HWND {
        self.flyout.hwnd
    }

    pub fn flyout_open(&self) -> bool {
        self.flyout.pres.open
    }

    /// A tray icon is being moved.
    pub fn dragging(&self) -> bool {
        self.drag.is_some_and(|d| d.active)
    }

    /// What is slid away is drawn again too, where it belongs now.
    pub fn draw_hidden(&mut self) {
        self.views.iter_mut().for_each(|v| v.away = false);
    }

    fn view(&mut self, hwnd: HWND) -> Option<&mut BarView> {
        self.views.iter_mut().find(|v| v.hwnd == hwnd)
    }

    /// The settings changed: lay the bar out again.
    pub fn layout_changed(&mut self) {
        self.promoted_read = None;
        gdi::invalidate(self.hwnd);
    }
}

/// One bar on each screen when the settings ask for it, only the main one otherwise (see `screens`).
pub fn sync_screens() {
    let c = config::get();
    let want: Vec<RECT> = if c.bar_all_monitors { gdi::monitors().into_iter().skip(1).collect() } else { Vec::new() };
    let same = super::taskbar::same;
    let (gone, keep) = with_app(|a| {
        let tb = &mut a.topbar;
        tb.views[0].monitor = gdi::screen();
        let extra: Vec<BarView> = tb.views.drain(1..).collect();
        let (keep, gone): (Vec<BarView>, Vec<BarView>) = extra.into_iter().partition(|v| want.iter().any(|m| same(m, &v.monitor)));
        tb.views.extend(keep);
        (gone.into_iter().map(|v| v.hwnd).collect::<Vec<_>>(), tb.views.iter().skip(1).map(|v| v.monitor).collect::<Vec<_>>())
    })
    .unwrap_or_default();
    for h in gone {
        sys::appbar::unregister(h);
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    let class = gdi::register_class("HullBarView", Some(view_proc));
    for m in want.iter().filter(|m| !keep.iter().any(|k| same(k, m))) {
        let h = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        with_app(|a| {
            let mut v = BarView::new(h, *m);
            v.reveal = Reveal::beside(&a.topbar.views[0].reveal);
            a.topbar.views.push(v);
        });
        super::drop::register_bar(h);
    }
    let shell = with_app(|a| a.mode == sys::mode::Mode::Shell).unwrap_or(false);
    let extra: Vec<HWND> = with_app(|a| a.topbar.views.iter().skip(1).map(|v| v.hwnd).collect()).unwrap_or_default();
    for h in extra {
        place(h, shell, true);
    }
}

/// Hides the bar on the screen a full-screen app covers (`None`: every bar shows).
pub fn set_fullscreen(on: Option<RECT>) {
    with_app(|a| {
        // Auto-hidden, it may have slid away while it was covered, which moved nothing: it is drawn again where it belongs.
        a.topbar.draw_hidden();
        for v in &mut a.topbar.views {
            v.cover(on.is_some_and(|m| super::taskbar::same(&m, &v.monitor)));
        }
    });
}

/// The screens changed while a full-screen app covers `m`: a bar made for that screen, or now on it, hides too. None comes
/// back here: the app may not have its new size yet, and `fullscreen_check` looks again.
pub fn stay_covered(m: &RECT) {
    with_app(|a| a.topbar.views.iter_mut().filter(|v| super::taskbar::same(m, &v.monitor)).for_each(|v| v.cover(true)));
}

pub fn start(hwnd: HWND) {
    let shell = with_app(|a| a.mode == sys::mode::Mode::Shell).unwrap_or(false);
    place(hwnd, shell, true);
    refresh();
}

/// Takes its strip (an appbar beside Explorer; in Shell mode the work area is set directly). Auto-hidden, floating or with
/// nothing on it, it reserves nothing.
pub fn place(hwnd: HWND, shell: bool, first: bool) {
    let cfg = config::get();
    let edge = cfg.bar_edge;
    let main = with_app(|a| a.topbar.hwnd == hwnd).unwrap_or(true);
    let s = if main { gdi::screen() } else { with_app(|a| a.topbar.view(hwnd).map(|v| v.monitor)).flatten().unwrap_or_else(gdi::screen) };
    // By its screen's scaling: a new one is not there yet.
    let t = gdi::px_on(&s, thickness() as i32);
    let s = super::beside_other(s, false);
    let strip = sys::appbar::strip(s, edge, t);
    let rc = if shell {
        strip
    } else if !cfg.bar_reserves() {
        sys::appbar::unregister(hwnd);
        strip
    } else if first {
        sys::appbar::register_on(hwnd, edge, t, super::WM_HULL_APPBAR, s)
    } else {
        sys::appbar::place_on(hwnd, edge, t, super::WM_HULL_APPBAR, s)
    };
    let covered = put(hwnd, rc, shell && main);
    gdi::invalidate(hwnd);
    // Under a full-screen app it stays hidden: `set_fullscreen` brings it back.
    if !covered {
        draw::show(hwnd, true, false);
    }
}

/// The main bar is there at once, drawn, before Explorer is asked for its strip: that can take Explorer seconds.
pub fn first_look(hwnd: HWND) {
    refresh();
    let strip = sys::appbar::strip(super::beside_other(gdi::screen(), false), config::get().bar_edge, gdi::px(hwnd, thickness() as i32));
    if !put(hwnd, strip, false) {
        with_app(render);
        draw::show(hwnd, true, false);
    }
}

/// Moves a bar to its strip. Whether a full-screen app covers it.
fn put(hwnd: HWND, rc: RECT, work_area: bool) -> bool {
    let edge = config::get().bar_edge;
    let t = if edge.vertical() { rc.right - rc.left } else { rc.bottom - rc.top };
    // Hidden, it stays past its edge, and is drawn again: nothing else would take it off the screen (a bar with nothing on it
    // has no edge to touch).
    let (to, covered) = with_app(|a| {
        let main = a.topbar.hwnd == hwnd;
        a.topbar.view(hwnd).map_or((rc, false), |v| {
            v.rest = rc;
            v.away = false;
            let s = if main { gdi::screen() } else { v.monitor };
            (super::screens::put_at(rc, v.reveal.spot(rc, edge, t + gdi::px(hwnd, 4)), s), v.hidden_for_fullscreen)
        })
    })
    .unwrap_or((rc, false));
    if work_area {
        super::shell_work_area();
    }
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOACTIVATE);
    }
    covered
}

/// The inner side of what a bar draws, in pixels: (edge, line, screen). See `screens::Anchor`.
pub fn inner_line(hwnd: HWND) -> (Edge, i32, RECT) {
    let edge = config::get().bar_edge;
    let (rest, scale, screen) = with_app(|a| a.topbar.view(hwnd).map(|v| (v.rest, v.surf.scale / v.surf.zoom, v.monitor))).flatten().unwrap_or((RECT::default(), 1.0, gdi::screen()));
    (edge, line_of(rest, edge, (visible_thickness() * scale) as i32), screen)
}

/// `t` pixels into a strip from its outer side. Pure.
pub fn line_of(rest: RECT, edge: Edge, t: i32) -> i32 {
    match edge {
        Edge::Top => rest.top + t,
        Edge::Bottom => rest.bottom - t,
        Edge::Left => rest.left + t,
        Edge::Right => rest.right - t,
    }
}

/// The inner side of the bar on `s`, or of the main screen's where that one has none (None before there is one).
pub fn line_on(s: &RECT) -> Option<(Edge, i32, RECT)> {
    let h = with_app(|a| a.topbar.views.iter().find(|v| super::taskbar::same(&v.monitor, s)).map_or(a.topbar.hwnd, |v| v.hwnd))?;
    Some(inner_line(h))
}

/// Where an item is on the bar of screen `s` (the main screen's when that one has none), while the bar shows: the bar's
/// window, and the item in pixels.
pub fn item_rect(item: &str, s: &RECT) -> Option<(HWND, RECT)> {
    let cfg = config::get();
    with_app(|a| {
        let views = &a.topbar.views;
        let v = views.iter().find(|v| super::taskbar::same(&v.monitor, s)).or(views.first())?;
        let (_, _, r) = v.slots.iter().find(|(z, k, _)| cfg.zone(*z).get(*k).is_some_and(|i| i == item))?;
        Some((v.hwnd, to_screen(v, *r)))
    })
    .flatten()
}

/// Re-reads the virtual desktops and the window in front.
pub fn refresh() {
    // Read from the registry when Windows said that they changed, and now and then all the same.
    let desks = with_app(|a| a.topbar.desks_read.filter(|t| super::following(super::Kept::Desktops) && t.elapsed().as_secs() < 30).map(|_| a.topbar.desks)).flatten();
    let desks = desks.unwrap_or_else(|| {
        with_app(|a| a.topbar.desks_read = Some(std::time::Instant::now()));
        sys::desktops::read()
    });
    // On the way to another one, that one: not each that is passed.
    let desks = (desks.0, sys::desktops::heading().unwrap_or(desks.1));
    let fg = sys::tasks::front();
    let title = if super::film::on() || sys::tasks::is_task(fg) && util::window_pid(fg) != std::process::id() { app_name(fg) } else { String::new() };
    with_app(|a| {
        let t = &mut a.topbar;
        if t.desks != desks || t.title != title {
            if t.desks.1 != desks.1 {
                t.desk_x.to(desks.1 as f32, 260, Curve::InOut);
                gdi::invalidate(a.taskbar.hwnd);
            }
            t.desks = desks;
            t.title = title;
            gdi::invalidate(t.hwnd);
        }
    });
}

/// The desktop that is lit, and whether its light is still on its way.
pub fn desk_lit(a: &App) -> (usize, bool) {
    (a.topbar.desks.1, !a.topbar.desk_x.done())
}

/// Windows' list of desktops changed.
pub fn desks_changed() {
    with_app(|a| a.topbar.desks_read = None);
    refresh();
}

/// Which tray icons Windows shows on its taskbar changed.
pub fn promoted_changed() {
    with_app(|a| {
        a.topbar.promoted_read = None;
        a.topbar.tray_seen.clear();
    });
    super::taskbar::tray_changed();
}

/// "Visual Studio Code" rather than "main.rs - hull - Visual Studio Code": the last part of a dashed title, else the title.
fn app_name(h: HWND) -> String {
    let t = util::window_text(h);
    for sep in [" - ", " — ", " – "] {
        if let Some(i) = t.rfind(sep) {
            let tail = t[i + sep.len()..].trim();
            if !tail.is_empty() && tail.len() <= 40 {
                return tail.to_string();
            }
        }
    }
    t
}

/// Which tray icons go on the bar (indexes into the tray model) and which into the flyout: the settings' per-program
/// choices first, then all of them or the ones Windows itself shows on its taskbar. Both in the order they were dragged
/// into, the ones never placed last.
fn split_tray(tb: &mut Topbar, cfg: &config::Config) -> (Vec<usize>, Vec<usize>) {
    let all = cfg.tray == "all";
    if !all && tb.promoted_read.is_none_or(|t| t.elapsed().as_secs() > if super::following(super::Kept::Tray) { 600 } else { 15 }) {
        tb.promoted = tray::promoted_programs();
        tb.promoted_read = Some(std::time::Instant::now());
    }
    let (mut bar, mut more) = (Vec::new(), Vec::new());
    let mut icons = tray_icons(tb);
    icons.sort_by_key(|(_, exe)| cfg.tray_place(exe));
    for (i, exe) in icons {
        let on_bar = if cfg.tray_show.contains(&exe) {
            true
        } else if cfg.tray_hide.contains(&exe) {
            false
        } else {
            all || tb.promoted.contains(&exe)
        };
        if on_bar { bar.push(i) } else { more.push(i) }
    }
    (bar, more)
}

/// The visible tray icons and their programs' file names (lower case).
fn tray_icons(tb: &mut Topbar) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    tray::MODEL.with(|m| {
        let m = m.borrow();
        // A window's number can be another program's once it is gone.
        tb.exes.retain(|owner, _| m.icons.iter().any(|i| i.owner == *owner));
        for (i, it) in m.icons.iter().enumerate() {
            // Windows' own battery, volume and network are in the control centre's button.
            if it.hidden || it.is_windows_own() {
                continue;
            }
            if !tb.exes.contains_key(&it.owner) {
                // One that cannot be read now is asked for again the next time.
                if let Some(p) = util::process_path(util::window_pid(it.owner_hwnd())) {
                    tb.exes.insert(it.owner, util::file_name(&p).to_lowercase());
                }
            }
            out.push((i, tb.exes.get(&it.owner).cloned().unwrap_or_default()));
        }
    });
    out
}

/// The programs that have tray icons now (for Settings), each once.
pub fn tray_programs() -> Vec<String> {
    let mut v: Vec<String> = with_app(|a| tray_icons(&mut a.topbar).into_iter().map(|(_, e)| e).filter(|e| !e.is_empty()).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

fn tray_icon(i: usize) -> Option<Picture> {
    tray::MODEL.with(|m| m.borrow().icons.get(i).and_then(|t| t.icon.clone()))
}

/// What the bar's items need, copied out of the app before drawing (the dock draws them too).
pub struct Ctx {
    hover: Option<Hit>,
    pressed: Option<Hit>,
    desks: (usize, usize),
    dx: f32,
    title: String,
    on_bar: Vec<usize>,
    more: bool,
    flyout_open: bool,
    /// The tray arrow's turn now: 0 down, 1 up.
    arrow: f32,
    quick_open: bool,
    /// The item whose page is open.
    page_of: Option<&'static str>,
    notif_open: bool,
    calendar_open: bool,
    focus: bool,
    awake: bool,
    count: usize,
    vol: Option<sys::audio::Volume>,
    status: Option<super::quick::Snapshot>,
    media: Option<sys::media::Now>,
    launcher_open: bool,
    clock: String,
    /// How far items give way because there is no room for them (0 to 2).
    pub squeeze: u8,
    island_w: f32,
    /// What the island shows beside the date and time.
    island: Vec<super::island::Part>,
    tray_drop: Option<usize>,
    airplane: bool,
    mic_off: bool,
    hotspot: bool,
    layout: String,
    /// The microphone, the camera: in use now.
    in_use: (bool, bool),
    /// Each AI plan, and how much of it is used.
    limits: Vec<(String, f32)>,
    /// Drawn on the dock: squared like its tiles, and the time over the date.
    pub on_dock: bool,
    pub edge: Edge,
    /// Half an item's size across the bar.
    half: f32,
    /// How big each item is, and what the ones that tell something say.
    cfg: std::rc::Rc<config::Config>,
    tells: Vec<(&'static str, Tell)>,
    bright: Option<u8>,
    /// The shelf, when it is an item here.
    shelf: Option<super::shelf::Tile>,
    /// The user's picture for the start button, when that is what it shows.
    start_image: Option<std::sync::Arc<sys::image::Image>>,
}

impl Ctx {
    /// An item's size. A side edge has no room for words: what an item says there stands under its picture.
    fn size(&self, item: &str) -> Size {
        let s = self.cfg.item_size(item);
        // Where not everything has room, all give way a little: first what is large, then what is medium.
        let most = match self.squeeze {
            0 if !self.vertical() => return s,
            0 | 1 => Size::Medium,
            _ => Size::Small,
        };
        let has = config::sizes_of(item);
        match (s, most) {
            (Size::Large, Size::Medium) | (Size::Medium, Size::Small) if has.contains(&most) => most,
            (Size::Large, Size::Small) => [Size::Small, Size::Medium].into_iter().find(|s| has.contains(s)).unwrap_or(s),
            // A side edge has no room for the large ones, whatever else they come in.
            (Size::Large, _) if self.vertical() => Size::Medium,
            _ => s,
        }
    }

    fn tell(&self, id: &str) -> Option<&Tell> {
        self.tells.iter().find(|t| t.0 == id).map(|t| &t.1)
    }

    fn vertical(&self) -> bool {
        self.edge.vertical()
    }

    /// An item's place: `l` long at `x` along the bar, centred on `cc` across it.
    fn slot(&self, x: f32, l: f32, cc: f32) -> R {
        if self.vertical() { R::new(cc - self.half, x, self.half * 2.0, l) } else { R::new(x, cc - self.half, l, self.half * 2.0) }
    }

    /// The clock has the date and the time side by side: its medium size, where there is room for a line.
    fn clock_on_a_line(&self) -> bool {
        !self.vertical() && self.size("clock") == Size::Medium
    }

    /// The length of an item that is one icon.
    fn one(&self) -> f32 {
        if self.on_dock { self.half * 2.0 } else { 30.0 }
    }

    /// Whether what can stand above each other here does. Two rows need 18 each: the bar has no room for them, nor has a dock
    /// with small tiles.
    fn two_rows(&self) -> bool {
        self.on_dock && self.cfg.dock_two_rows && self.half >= 18.0
    }

    /// How the tray's icons are laid out.
    fn grid(&self) -> Grid {
        Grid::of(self.on_bar.len(), self.two_rows().then_some(self.half))
    }

    /// How round what is lit on the dock is: as its tiles.
    fn dock_round(&self) -> f32 {
        draw::dock_round(self.half * 2.0)
    }
}

const GAP: f32 = 4.0;
const CELL: f32 = 24.0;
/// Between two pills (Islands style) or two groups.
const RUN_GAP: f32 = 8.0;

/// Items that sit together: one pill in the Islands style. The island is a run of its own.
struct Run<'a> {
    items: Vec<(&'a str, f32)>,
    island: bool,
    width: f32,
    pad: f32,
}

/// A part of the bar cut into runs at the island, `pad` from a run's end to its first item. Pure.
fn runs<'a>(sized: &[(&'a str, f32)], pad: f32) -> Vec<Run<'a>> {
    let mut out: Vec<Run> = Vec::new();
    let mut cur: Vec<(&str, f32)> = Vec::new();
    let close = |cur: &mut Vec<(&'a str, f32)>, out: &mut Vec<Run<'a>>| {
        if !cur.is_empty() {
            let w = cur.iter().map(|(_, w)| w).sum::<f32>() + GAP * (cur.len() - 1) as f32 + pad * 2.0;
            out.push(Run { items: std::mem::take(cur), island: false, width: w, pad });
        }
    };
    for &(item, w) in sized {
        if item == "island" {
            close(&mut cur, &mut out);
            out.push(Run { items: vec![(item, w)], island: true, width: w, pad: 0.0 });
        } else {
            cur.push((item, w));
        }
    }
    close(&mut cur, &mut out);
    out
}

fn bat(cx: &Ctx) -> Option<(u8, Battery)> {
    cx.status.as_ref().and_then(|s| s.battery).and_then(|b| b.percent.map(|p| (p, b)))
}

/// The length of the battery's own item: none without a battery. Pure.
fn battery_length(percent: Option<u8>, size: Size, vertical: bool, one: f32) -> f32 {
    match percent {
        None => 0.0,
        Some(_) if size == Size::Small => one,
        // Its number under it.
        Some(_) if vertical => one + 14.0,
        Some(p) => 34.0 + draw::measure(&format!("{p}%"), &bat_text()) + 8.0,
    }
}

fn bat_text() -> Text {
    Text::new(12.0, theme::text_2()).w(500).num()
}

/// Where a press on the item of what plays lands, the first that fits.
fn media_hits(slot: R, size: Size, vertical: bool) -> Vec<(R, Hit)> {
    // With no name showing there is one thing to do.
    if vertical || size == Size::Small {
        return vec![(slot, Hit::Media)];
    }
    let mut hits = Vec::new();
    if size == Size::Large {
        hits.extend([false, true].into_iter().enumerate().map(|(i, next)| (R::new(slot.right() - 56.0 + i as f32 * 26.0, slot.y, 26.0, slot.h), Hit::Skip(next))));
    }
    // The picture of play or pause, then the name, which ends where the arrows begin: each part lights on its own.
    let arrows = if size == Size::Large { 56.0 } else { 0.0 };
    hits.push((R::new(slot.x, slot.y, MEDIA_PLAY, slot.h), Hit::Media));
    hits.push((R::new(slot.x + MEDIA_PLAY, slot.y, slot.w - MEDIA_PLAY - arrows, slot.h), Hit::MediaGo));
    hits
}

const MEDIA_PLAY: f32 = 28.0;

fn media_text() -> Text {
    Text::new(12.0, theme::text_2()).w(500)
}

/// The time (and the date under it), a line each, for the dock and the side edges: text, size, strong.
fn clock_lines(cx: &Ctx) -> Vec<(String, f32, bool)> {
    let (date, _) = super::island::clock();
    if !cx.vertical() {
        return vec![(cx.clock.clone(), 12.5, true), (date, 10.5, false)];
    }
    // "9:25 PM" is too wide for a side edge: two lines. The weekday goes.
    let mut v: Vec<(String, f32, bool)> = cx.clock.split(' ').enumerate().map(|(i, p)| (p.to_string(), if i == 0 { 12.5 } else { 10.0 }, i == 0)).collect();
    v.push((date.split_once(' ').map(|d| d.1.to_string()).unwrap_or(date), 10.0, false));
    v
}

fn lines_width(cx: &Ctx) -> f32 {
    clock_lines(cx).iter().map(|l| draw::measure(&l.0, &line_text(l.1, l.2))).fold(0.0, f32::max)
}

/// Draws those lines in the middle of `r`.
fn draw_lines(c: &mut draw::Canvas, r: R, cx: &Ctx) {
    let lines = clock_lines(cx);
    let mut y = r.cy() - lines.iter().map(|l| l.1 + 4.0).sum::<f32>() / 2.0;
    for (t, size, strong) in &lines {
        c.text(t, r.x - 2.0, y, r.w + 4.0, size + 4.0, &line_text(*size, *strong).center());
        y += size + 4.0;
    }
}

/// What goes on, on a bar at a side: the room each takes along it.
const LIVE: f32 = 24.0;

fn line_text(size: f32, strong: bool) -> Text {
    if strong { Text::new(size, theme::text_2()).w(600).num() } else { Text::new(size, theme::muted()) }
}

/// A tray icon's cell along the bar.
const TRAY: f32 = 28.0;

/// The tray's icons on the bar or the dock: one row, or two of smaller ones (side by side at a side edge).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    /// How many icons there is room for.
    shown: usize,
    /// How many are in a row, and a cell's size along it.
    per: usize,
    cell: f32,
    two: bool,
}

impl Grid {
    /// For `n` icons, in rows `row` high where there are two. Pure.
    fn of(n: usize, row: Option<f32>) -> Grid {
        match row {
            Some(row) if n > 1 => {
                let shown = n.min(24);
                Grid { shown, per: shown.div_ceil(2), cell: row, two: true }
            }
            _ => Grid { shown: n.min(12), per: n.min(12), cell: TRAY, two: false },
        }
    }

    /// The row and the place in it that an icon has, or one that would come after the last. Pure.
    fn place(&self, i: usize) -> (usize, usize) {
        let row = if self.two { (i / self.per).min(1) } else { 0 };
        (row, i.min(self.shown) - row * self.per)
    }

    /// The `i`th icon's cell, from `x` along the bar, in the slot `half` to either side of `cc` across it. Pure.
    fn at(&self, i: usize, x: f32, cc: f32, half: f32, vertical: bool) -> R {
        let (row, k) = self.place(i);
        let across = if self.two { self.cell } else { half * 2.0 };
        let (u, v) = (x + k as f32 * self.cell, cc - half + row as f32 * across);
        if vertical { R::new(v, u, across, self.cell) } else { R::new(u, v, self.cell, across) }
    }

    /// How large an icon is.
    fn icon(&self) -> f32 {
        if self.two { (self.cell - 5.0).min(16.0) } else { 16.0 }
    }
}

/// The words beside an item's picture.
fn word_t() -> Text {
    Text::new(12.0, theme::text_2()).w(500).num()
}
fn more_t() -> Text {
    Text::new(12.0, theme::muted()).num()
}
/// A graph on the bar.
const GRAPH: f32 = 42.0;
/// A slider on the bar.
const SLIDER: f32 = 84.0;
/// The most a long word gets.
const LONG: f32 = 170.0;

/// What a control's item says beside its picture, in the medium size.
fn ctl_word(id: &str, cx: &Ctx) -> String {
    let s = cx.status.as_ref();
    let on = |v: bool, a: &str, b: &str| if v { a.to_string() } else { b.to_string() };
    match id {
        "wifi" => match s.and_then(|s| s.network.as_ref()).filter(|n| n.wifi) {
            Some(n) => n.name.clone(),
            None => on(s.is_some_and(|s| super::quick_view::radio_on(s.wifi)), "On", "Off"),
        },
        "bluetooth" => on(s.is_some_and(|s| super::quick_view::radio_on(s.bluetooth)), "On", "Off"),
        "volume" => cx.vol.map(|v| if v.muted { "Muted".into() } else { extras::percent(v.level) }).unwrap_or_else(|| "None".into()),
        "brightness" => cx.bright.map(|b| format!("{b}%")).unwrap_or_default(),
        "mic" => on(cx.mic_off, "Muted", "Mic"),
        "dark" => on(s.is_some_and(|s| s.dark), "Dark", "Light"),
        "keyboard" if !cx.layout.is_empty() => cx.layout.clone(),
        "dnd" => "Quiet".into(),
        "airplane" => "Airplane".into(),
        "hotspot" => "Hotspot".into(),
        "mixer" => "Sound".into(),
        "awake" => "Awake".into(),
        "color-picker" => "Colour".into(),
        "record" => "Record".into(),
        "lock" => "Lock".into(),
        _ => config::BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.1.to_string()).unwrap_or_default(),
    }
}

/// How much room numbers get, so that what is beside them stays where it is as they change.
fn steady(id: &str, t: &Tell) -> f32 {
    let w = draw::measure(&t.value, &word_t());
    let least = match id {
        "cpu" | "gpu" | "memory" | "limits" => "88%",
        "network" => "↓ 88.8M",
        "timer" => "88:88",
        _ => return w,
    };
    w.max(draw::measure(least, &word_t()))
}

/// The length of an item that tells something.
fn extra_width(id: &str, cx: &Ctx) -> f32 {
    let Some(t) = cx.tell(id).filter(|t| !t.nothing) else { return 0.0 };
    let size = cx.size(id);
    if id == "in-use" {
        let n = cx.in_use.0 as u8 + cx.in_use.1 as u8;
        let icons = n.max(1) as f32 * 20.0 + 10.0;
        return if cx.vertical() { cx.one().max(icons) } else if size == Size::Medium { icons + draw::measure(&t.value, &word_t()).min(LONG) + 6.0 } else { icons };
    }
    if size == Size::Small || t.value.is_empty() && t.full.is_empty() {
        return cx.one();
    }
    if cx.vertical() {
        return if t.value.is_empty() { cx.one() } else { cx.one() + 14.0 };
    }
    let head = 30.0 + if t.value.is_empty() { 0.0 } else { steady(id, t) + 10.0 };
    if size == Size::Medium {
        return head;
    }
    let full = draw::measure(&t.full, &more_t()).min(LONG);
    match id {
        "cpu" | "gpu" | "memory" => head + GRAPH + 2.0,
        "network" => head + draw::measure("↑ 88.8M", &more_t()) + 6.0 + GRAPH + 4.0,
        "limits" if cx.limits.len() > 1 => cx.limits.iter().map(|_| 24.0 + draw::measure("88%", &word_t()) + 6.0).sum::<f32>() + 8.0,
        _ if t.full.is_empty() => head,
        _ => head + full + 6.0,
    }
}

/// Draws an item that tells something.
fn draw_extra(c: &mut draw::Canvas, id: &str, slot: R, cx: &Ctx) {
    let Some(t) = cx.tell(id) else { return };
    let size = cx.size(id);
    let v = cx.vertical();
    let ink = if t.warn && id != "event" { theme::low() } else if t.warn { theme::accent() } else { theme::text_2() };
    if id == "in-use" {
        // Orange for the microphone, green for the camera, as phones have taught everybody.
        let on = [(cx.in_use.0, icon::MIC, theme::low()), (cx.in_use.1, icon::CAMERA, theme::good())];
        let on: Vec<_> = on.into_iter().filter(|o| o.0).collect();
        let n = on.len() as f32;
        let start = if size == Size::Medium && !v { slot.x + 5.0 } else { slot.cx() - n * 10.0 };
        for (i, (_, ic, col)) in on.iter().enumerate() {
            let at = i as f32 * 20.0 + 10.0;
            if v { c.icon(ic, slot.cx(), slot.cy() - n * 10.0 + at, 14.0, *col, 1.8) } else { c.icon(ic, start + at, slot.cy(), 14.0, *col, 1.8) }
        }
        if size == Size::Medium && !v {
            let x = start + n * 20.0 + 3.0;
            c.text(&t.value, x, slot.y, slot.right() - x - 4.0, slot.h, &word_t());
        }
        return;
    }
    let alone = size == Size::Small || t.value.is_empty() && t.full.is_empty();
    let small = |c: &mut draw::Canvas, x: f32, y: f32| match t.level {
        // How full it is, around its picture.
        Some(l) if alone => {
            c.gauge(x, y, 9.0, l, if t.warn { theme::low() } else { theme::accent() }, 2.0);
            c.icon(t.icon, x, y, 10.0, ink, 1.6);
        }
        _ => c.icon(t.icon, x, y, 15.0, ink, 1.7),
    };
    if v {
        let word = !alone && !t.value.is_empty();
        small(c, slot.cx(), if word { slot.y + 15.0 } else { slot.cy() });
        if word {
            let short = t.value.trim_start_matches("↓ ").replace(' ', "");
            c.text(&short, slot.x - 2.0, slot.bottom() - 18.0, slot.w + 4.0, 15.0, &Text::new(10.0, ink).w(500).num().center());
        }
        return;
    }
    if alone {
        small(c, slot.cx(), slot.cy());
        if id == "todo" && !t.value.is_empty() {
            c.circle(slot.cx() + 7.0, slot.cy() - 6.0, 2.8, theme::accent());
        }
        return;
    }
    if id == "limits" && size == Size::Large && cx.limits.len() > 1 {
        let mut x = slot.x + 6.0;
        for (_, used) in &cx.limits {
            let col = if *used > 0.9 { theme::low() } else { theme::accent() };
            c.gauge(x + 9.0, slot.cy(), 6.5, *used, col, 2.2);
            let w = draw::measure("88%", &word_t());
            c.text(&extras::percent(*used), x + 21.0, slot.y, w + 8.0, slot.h, &word_t());
            x += 24.0 + w + 6.0;
        }
        return;
    }
    small(c, slot.x + 15.0, slot.cy());
    let mut x = slot.x + 28.0;
    // An event is its name first, then when it is; anything else its number.
    let named = id == "event" && size == Size::Large;
    if named {
        let w = draw::measure(&t.full, &word_t()).min(LONG);
        c.text(&t.full, x, slot.y, w + 2.0, slot.h, &word_t());
        c.text(&t.value, x + w + 7.0, slot.y, slot.right() - x - w - 7.0, slot.h, &more_t().color(if t.warn { theme::accent() } else { theme::muted() }));
        return;
    }
    if !t.value.is_empty() {
        let w = steady(id, t);
        c.text(&t.value, x, slot.y, w + 2.0, slot.h, &word_t().color(ink));
        x += w + 8.0;
    }
    if size != Size::Large {
        return;
    }
    let graph = |c: &mut draw::Canvas, x: f32, g: &[f32]| c.bars(R::new(x, slot.cy() - 7.0, GRAPH, 14.0), g, theme::accent().alpha(0.85));
    match id {
        "cpu" | "gpu" | "memory" => graph(c, x - 2.0, &t.graph),
        "network" => {
            c.text(&t.full, x, slot.y, 80.0, slot.h, &more_t());
            graph(c, slot.right() - GRAPH - 6.0, &extras::scaled(&t.graph));
        }
        _ => {
            c.text(&t.full, x, slot.y, slot.right() - x - 6.0, slot.h, &more_t());
            if let (Some(l), "timer") = (t.level, id) {
                // What is left, along the bottom.
                c.rrect(slot.x + 10.0, slot.bottom() - 4.0, (slot.w - 20.0) * l, 2.0, 1.0, theme::accent());
            }
        }
    }
}

/// An item's length along the bar in DIPs (0: nothing to show now).
fn width_of(item: &str, cx: &Ctx) -> f32 {
    let v = cx.vertical();
    // One that is a picture and a word.
    let worded = |id: &str| if v || cx.size(id) == Size::Small { cx.one() } else { 30.0 + draw::measure(&ctl_word(id, cx), &word_t()).min(LONG) + 10.0 };
    match item {
        "desktops" => CELL * cx.desks.0.clamp(1, 9) as f32 + 4.0,
        // Long text has no room on a side edge.
        "app" if !cx.title.is_empty() && !v => draw::measure(&cx.title, &Text::new(12.5, theme::text_2()).w(500)).min(280.0) + 16.0,
        "island" if cx.island.is_empty() => 0.0,
        // At a side only the pictures of what goes on fit, one above the other.
        "island" if v => {
            let clock = cx.island.iter().any(|p| p.id == "clock");
            let live = cx.island.len() - clock as usize;
            live as f32 * LIVE + if clock { width_of("clock", cx) } else { 8.0 }
        }
        "island" if cx.on_dock => super::island::span(&cx.island, lines_width(cx)) + 20.0,
        "clock" if cx.clock_on_a_line() => super::island::clock_width() + 20.0,
        // In a pill of its own the round ends leave less room for the date.
        "clock" if v => clock_lines(cx).iter().map(|l| l.1 + 4.0).sum::<f32>() + if cx.on_dock || config::get().bar_form().whole() { 10.0 } else { 18.0 },
        "clock" if cx.on_dock => lines_width(cx) + 20.0,
        "island" => cx.island_w,
        "clock" => draw::measure(&cx.clock, &super::island::time_t()) + 20.0,
        "search" => worded("search"),
        "start" if cx.cfg.start_button != "none" => cx.one(),
        "media" => match &cx.media {
            Some(m) if !m.title.is_empty() && v => cx.one(),
            Some(m) if !m.title.is_empty() => match cx.size("media") {
                Size::Small => cx.one(),
                Size::Large => 36.0 + draw::measure(&media_word(m), &media_text()).min(260.0) + 16.0 + 52.0,
                _ => 36.0 + draw::measure(&m.title, &media_text()).min(180.0) + 12.0,
            },
            _ => 0.0,
        },
        "tray" => cx.grid().per as f32 * cx.grid().cell + if cx.more { TRAY } else { 0.0 },
        "awake" if cx.awake => worded("awake"),
        "status" if v => 6.0 + 26.0 + 26.0 + if bat(cx).is_some() { 32.0 } else { 0.0 } + 4.0,
        "status" => {
            let b = bat(cx).map(|(p, _)| 4.0 + 22.0 + 5.0 + draw::measure(&format!("{p}%"), &bat_text())).unwrap_or(0.0);
            8.0 + 26.0 + 26.0 + b + 8.0
        }
        "bell" | "shelf" => cx.one(),
        "battery" => battery_length(bat(cx).map(|b| b.0), cx.size("battery"), v, cx.one()),
        "volume" | "brightness" if !v && cx.size(item) == Size::Large => 30.0 + SLIDER + 8.0 + draw::measure("100%", &word_t()) + 8.0,
        name if ctl_id(name).is_some() => worded(name),
        name if extras::is_mine(name) => extra_width(name, cx),
        _ => 0.0,
    }
}

thread_local! {
    /// Items are drawn inside pills (the Islands style): their hover look sits inside the pill, clear of its edge.
    static IN_PILL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A button's hover and press look: a soft pill behind (squared on the dock, as its tiles are), a slight shrink while pressed.
fn button(c: &mut draw::Canvas, cx: &Ctx, r: R, hover: bool, pressed: bool, active: bool, f: impl FnOnce(&mut draw::Canvas)) {
    let s = if pressed { 0.95 } else { 1.0 };
    let b = if !IN_PILL.with(|p| p.get()) {
        r
    } else if cx.vertical() {
        R::new(r.x + 3.0, r.y + 1.0, r.w - 6.0, r.h - 2.0)
    } else {
        R::new(r.x + 1.0, r.y + 3.0, r.w - 2.0, r.h - 6.0)
    };
    let rad = if cx.on_dock { cx.dock_round() } else { (b.h.min(b.w) / 2.0).min(13.0) };
    c.with_transform(s, r.cx(), r.cy(), 0.0, 0.0, |c| {
        if pressed || active {
            c.rrect(b.x, b.y, b.w, b.h, rad, theme::fill_sel().alpha(1.5));
        } else if hover {
            c.rrect(b.x, b.y, b.w, b.h, rad, theme::fill_hover().alpha(1.4));
        }
        f(c);
    });
}

/// What is playing, in full.
fn media_word(m: &sys::media::Now) -> String {
    if m.artist.is_empty() { m.title.clone() } else { format!("{}  ·  {}", m.title, m.artist) }
}

/// How the tray's arrow is turned from pointing up, at `k` (0 closed, 1 open): it points where the tray will open, and
/// back at the bar while it is. Pure.
fn arrow_angle(edge: Edge, k: f32) -> f32 {
    match edge {
        Edge::Top => 180.0 * (1.0 - k),
        Edge::Bottom => 180.0 * k,
        Edge::Left => 90.0 - 180.0 * k,
        Edge::Right => -90.0 + 180.0 * k,
    }
}

/// Draws one item in its slot: `w` long at `x` along the bar, centred on `cc` across it.
fn draw_item(c: &mut draw::Canvas, item: &str, x: f32, w: f32, cc: f32, cx: &Ctx, hits: &mut Vec<(R, Hit)>) {
    let is = |h: Hit| (cx.hover == Some(h), cx.pressed == Some(h));
    let v = cx.vertical();
    let slot = cx.slot(x, w, cc);
    match item {
        "desktops" => {
            let n = cx.desks.0.clamp(1, 9);
            // As far from its pill's sides as from its end.
            let t = if IN_PILL.with(|p| p.get()) { cx.half * 2.0 - 4.0 } else { (cx.half * 2.0).min(24.0) };
            let dr = if v { R::new(cc - t / 2.0, x, t, w) } else { R::new(x, cc - t / 2.0, w, t) };
            c.rrect(dr.x, dr.y, dr.w, dr.h, t / 2.0, theme::fill());
            let cell = |i: f32| if v { R::new(dr.x, dr.y + 2.0 + i * CELL, dr.w, CELL) } else { R::new(dr.x + 2.0 + i * CELL, dr.y, CELL, dr.h) };
            let here = cell(cx.dx);
            let here = if v { R::new(here.x + 2.0, here.y, t - 4.0, CELL) } else { R::new(here.x, here.y + 2.0, CELL, t - 4.0) };
            c.rrect(here.x, here.y, here.w, here.h, t / 2.0 - 2.0, theme::fill_sel().alpha(1.4));
            for i in 0..n {
                let r = cell(i as f32);
                let on = i == cx.desks.1;
                let col = if on { theme::text() } else if cx.hover == Some(Hit::Desk(i)) { theme::text_2() } else { theme::muted() };
                c.text(&(i + 1).to_string(), r.x, r.y, r.w, r.h, &Text::new(12.0, col).w(if on { 600 } else { 500 }).num().center());
                hits.push((r, Hit::Desk(i)));
            }
        }
        "app" => {
            c.text(&cx.title, x + 8.0, slot.y, w - 8.0, slot.h, &Text::new(12.5, theme::text_2()).w(500));
            hits.push((slot, Hit::App));
        }
        "clock" if cx.clock_on_a_line() => {
            let (hv, pr) = is(Hit::Clock);
            button(c, cx, slot, hv, pr, cx.calendar_open, |c| super::island::draw_clock(c, slot.x + 10.0, slot.y, slot.h));
            hits.push((slot, Hit::Clock));
        }
        // On the dock and the side edges: the time over the date.
        "clock" if cx.on_dock || v => {
            let (hv, pr) = is(Hit::Clock);
            button(c, cx, slot, hv, pr, cx.calendar_open, |c| draw_lines(c, slot, cx));
            hits.push((slot, Hit::Clock));
        }
        // What goes on, and the date and time, on the dock or the bar itself.
        "island" => {
            // Without a clock of its own it is all what goes on.
            let whole = if cx.island.iter().any(|p| p.id == "clock") { Hit::Clock } else { cx.island.first().map_or(Hit::Clock, |p| Hit::Live(p.id)) };
            let (hv, pr) = is(whole);
            let mut at = Vec::new();
            button(c, cx, slot, hv, pr, cx.calendar_open && whole == Hit::Clock, |c| {
                if v {
                    let h = |p: &super::island::Part| if p.id == "clock" { width_of("clock", cx) } else { LIVE };
                    let mut y = slot.cy() - cx.island.iter().map(h).sum::<f32>() / 2.0;
                    for p in &cx.island {
                        let r = R::new(slot.x, y, slot.w, h(p));
                        if p.id == "clock" { draw_lines(c, r, cx) } else { super::island::draw_icon(c, p, r.cx(), r.cy()) }
                        at.push((r, p.id));
                        y += r.h;
                    }
                } else if cx.on_dock {
                    let w = lines_width(cx);
                    at = super::island::draw_parts(c, slot, &cx.island, w, |c, x| draw_lines(c, R::new(x, slot.y, w, slot.h), cx));
                } else {
                    at = super::island::draw_row(c, slot, &cx.island);
                }
            });
            hits.extend(at.into_iter().filter(|(_, id)| *id != "clock").map(|(r, id)| (r, Hit::Live(id))));
            hits.push((slot, whole));
        }
        "clock" => {
            let (hv, pr) = is(Hit::Clock);
            button(c, cx, slot, hv, pr, cx.calendar_open, |c| c.text(&cx.clock, slot.x, slot.y, slot.w, slot.h, &super::island::time_t().center()));
            hits.push((slot, Hit::Clock));
        }
        "search" => {
            let (hv, pr) = is(Hit::Search);
            button(c, cx, slot, hv, pr, cx.launcher_open, |c| with_word(c, cx, "search", slot, |c, x| c.icon(icon::SEARCH, x, slot.cy(), 15.0, theme::text_2(), 1.8)));
            hits.push((slot, Hit::Search));
        }
        "start" => {
            let (hv, pr) = is(Hit::Start);
            let f = |c: &mut draw::Canvas| super::taskbar::draw_start(c, slot, &cx.cfg.start_button, cx.start_image.as_ref(), cx.launcher_open, hv, cx.on_dock);
            if cx.on_dock {
                // A tile, as beside the apps.
                c.with_transform(if pr { 0.97 } else { 1.0 }, slot.cx(), slot.cy(), 0.0, 0.0, f);
            } else {
                button(c, cx, slot, hv, pr, cx.launcher_open, f);
            }
            hits.push((slot, Hit::Start));
        }
        "media" => {
            let Some(m) = &cx.media else { return };
            let size = if v { Size::Small } else { cx.size("media") };
            let parts = media_hits(slot, size, v);
            // With one thing to press the whole item lights, as the others do; with more, only the part under the pointer.
            let one = (parts.len() == 1).then(|| parts[0].1);
            button(c, cx, slot, one.is_some() && cx.hover == one, one.is_some() && cx.pressed == one, false, |c| {
                // Play or pause and the name are two buttons, and look it before the pointer comes; the arrows light under it.
                for (r, h) in parts.iter().filter(|_| one.is_none()) {
                    let g = R::new(r.x + 2.0, r.y + 4.0, r.w - 4.0, r.h - 8.0);
                    let rad = if cx.on_dock { cx.dock_round().min(g.h / 2.0) } else { (g.h.min(g.w) / 2.0).min(13.0) };
                    if cx.pressed == Some(*h) {
                        c.rrect(g.x, g.y, g.w, g.h, rad, theme::fill_sel().alpha(1.5));
                    } else if cx.hover == Some(*h) {
                        c.rrect(g.x, g.y, g.w, g.h, rad, theme::fill_hover().alpha(1.4));
                    } else if matches!(h, Hit::Media | Hit::MediaGo) {
                        c.rrect(g.x, g.y, g.w, g.h, rad, theme::fill());
                    }
                }
                let lit = |h: Hit| if one.is_none() && cx.hover == Some(h) { theme::text() } else { theme::text_2() };
                let ix = if size == Size::Small { slot.cx() } else { slot.x + 15.0 };
                c.icon(if m.playing { icon::PAUSE } else { icon::PLAY }, ix, slot.cy(), 13.0, lit(Hit::Media), 1.8);
                match size {
                    Size::Small => {}
                    Size::Large => {
                        c.text(&media_word(m), slot.x + 36.0, slot.y, slot.w - 48.0 - 52.0, slot.h, &media_text().color(lit(Hit::MediaGo)));
                        for (r, h) in &parts {
                            let Hit::Skip(next) = *h else { continue };
                            let hot = cx.hover == Some(*h);
                            c.icon(if next { icon::NEXT } else { icon::PREV }, r.cx(), r.cy(), 11.0, if hot { theme::text() } else { theme::muted() }, 1.8);
                        }
                    }
                    _ => c.text(&m.title, slot.x + 36.0, slot.y, slot.w - 44.0, slot.h, &media_text().color(lit(Hit::MediaGo))),
                }
            });
            hits.extend(parts);
        }
        "tray" => {
            if cx.tray_drop.is_some() {
                // An icon being dragged would land here.
                let rad = if cx.on_dock { cx.dock_round() } else { 12.0 };
                c.rrect(slot.x, slot.y, slot.w, slot.h, rad, theme::accent().alpha(0.14));
                c.rrect_line(slot.x, slot.y, slot.w, slot.h, rad, theme::accent(), 1.2);
            }
            let grid = cx.grid();
            for (i, &idx) in cx.on_bar.iter().take(grid.shown).enumerate() {
                let r = grid.at(i, x, cc, cx.half, v);
                let (hv, pr) = is(Hit::Tray(idx));
                let s = grid.icon();
                button(c, cx, r, hv, pr, false, |c| match tray_icon(idx) {
                    Some(p) => c.picture(&p, r.cx() - s / 2.0, r.cy() - s / 2.0, s, 1.0),
                    None => c.circle(r.cx(), r.cy(), 3.0, theme::faint()),
                });
                hits.push((r, Hit::Tray(idx)));
            }
            if let Some(at) = cx.tray_drop {
                // And between these two.
                let r = grid.at(at, x, cc, cx.half, v);
                let long = if grid.two { grid.cell - 4.0 } else { 18.0 };
                let m = if v { R::new(r.cx() - long / 2.0, r.y - 1.0, long, 2.0) } else { R::new(r.x - 1.0, r.cy() - long / 2.0, 2.0, long) };
                c.rrect(m.x, m.y, m.w, m.h, 1.0, theme::accent());
            }
            if cx.more {
                let r = cx.slot(x + grid.per as f32 * grid.cell, TRAY, cc);
                let (hv, pr) = is(Hit::More);
                let col = if cx.flyout_open || hv { theme::text() } else { theme::muted() };
                button(c, cx, r, hv, pr, cx.flyout_open, |c| c.with_rotation(arrow_angle(cx.edge, cx.arrow), r.cx(), r.cy(), |c| c.icon(icon::CHEVRON_UP, r.cx(), r.cy(), 13.0, col, 1.8)));
                hits.push((r, Hit::More));
            }
        }
        "awake" => {
            let (hv, pr) = is(Hit::Awake);
            button(c, cx, slot, hv, pr, false, |c| with_word(c, cx, "awake", slot, |c, x| c.icon(icon::CUP, x, slot.cy(), 15.0, theme::accent(), 1.7)));
            hits.push((slot, Hit::Awake));
        }
        "status" => {
            // Wi-Fi, sound and battery are one button: they open the control centre together and light up together.
            let parts = [Hit::Net, Hit::Sound, Hit::Battery];
            let hv = parts.iter().any(|h| cx.hover == Some(*h));
            let pr = parts.iter().any(|h| cx.pressed == Some(*h));
            let lit = |h: Hit| if cx.hover == Some(h) || cx.quick_open { theme::text() } else { theme::text_2() };
            button(c, cx, slot, hv, pr, cx.quick_open, |c| {
                let mut ix = x + if v { 6.0 } else { 8.0 };
                let (net_icon, off) = match cx.status.as_ref().and_then(|s| s.network.as_ref()) {
                    Some(n) if n.wifi => (icon::WIFI, false),
                    Some(_) => (icon::ETHERNET, false),
                    None => (icon::WIFI_OFF, true),
                };
                let r = cx.slot(ix, 26.0, cc);
                c.icon(net_icon, r.cx(), r.cy(), 15.0, if off { theme::faint() } else { lit(Hit::Net) }, 1.7);
                hits.push((r, Hit::Net));
                ix += 26.0;
                let r = cx.slot(ix, 26.0, cc);
                super::island::speaker(c, r.cx(), r.cy(), 15.0, cx.vol.map(|v| if v.muted { None } else { Some(v.level) }).unwrap_or(Some(0.5)), lit(Hit::Sound));
                hits.push((r, Hit::Sound));
                ix += 26.0;
                if let Some((p, b)) = bat(cx) {
                    if v {
                        battery(c, cc - 11.0, ix + 9.0, p, b);
                        c.text(&p.to_string(), slot.x, ix + 15.0, slot.w, 15.0, &Text::new(10.5, lit(Hit::Battery)).w(500).num().center());
                        hits.push((R::new(slot.x, ix, slot.w, slot.bottom() - ix), Hit::Battery));
                    } else {
                        battery(c, ix + 4.0, cc, p, b);
                        let t = bat_text().color(lit(Hit::Battery));
                        c.text(&format!("{p}%"), ix + 31.0, slot.y, slot.right() - ix - 31.0, slot.h, &t);
                        hits.push((R::new(ix, slot.y, slot.right() - ix, slot.h), Hit::Battery));
                    }
                }
            });
        }
        "battery" => {
            let Some((p, b)) = bat(cx) else { return };
            let h = Hit::Ctl("battery");
            let (hv, pr) = is(h);
            // Without the control centre's button it is what the open control centre belongs to.
            let open = cx.quick_open && cx.cfg.zone_of("status").is_none();
            let ink = if hv || open { theme::text() } else { theme::text_2() };
            button(c, cx, slot, hv, pr, open, |c| match cx.size("battery") {
                Size::Small => battery(c, slot.cx() - 11.0, slot.cy(), p, b),
                _ if v => {
                    battery(c, slot.cx() - 11.0, slot.cy() - 8.0, p, b);
                    c.text(&p.to_string(), slot.x, slot.cy() + 1.0, slot.w, 15.0, &Text::new(10.5, ink).w(500).num().center());
                }
                _ => {
                    battery(c, slot.x + 7.0, slot.cy(), p, b);
                    c.text(&format!("{p}%"), slot.x + 34.0, slot.y, slot.w - 34.0, slot.h, &bat_text().color(ink));
                }
            });
            hits.push((slot, h));
        }
        name if ctl_id(name).is_some() => {
            let id = ctl_id(name).unwrap_or("wifi");
            let h = Hit::Ctl(id);
            let (hv, pr) = is(h);
            let snap = cx.status.as_ref();
            let radio = |r: Option<crate::sys::status::RadioOn>| r == Some(crate::sys::status::RadioOn::On);
            let on = match id {
                "wifi" => snap.is_some_and(|s| radio(s.wifi)),
                "bluetooth" => snap.is_some_and(|s| radio(s.bluetooth)),
                "airplane" => cx.airplane,
                "dnd" => cx.focus,
                "dark" => snap.is_some_and(|s| s.dark),
                "hotspot" => cx.hotspot,
                _ => false,
            };
            let col = if on { theme::accent() } else { theme::text_2() };
            let slides = !v && cx.size(id) == Size::Large && matches!(id, "volume" | "brightness");
            let picture = |c: &mut draw::Canvas, x: f32| match id {
                "volume" => super::island::speaker(c, x, slot.cy(), 15.0, cx.vol.map(|v| if v.muted { None } else { Some(v.level) }).unwrap_or(Some(0.5)), theme::text_2()),
                "wifi" if !on => c.icon(icon::WIFI_OFF, x, slot.cy(), 15.0, theme::faint(), 1.7),
                "dnd" if on => c.icon(icon::DND_F, x, slot.cy(), 14.0, col, 1.8),
                "mic" if cx.mic_off => c.icon(icon::MIC_OFF, x, slot.cy(), 15.0, theme::DANGER, 1.7),
                // The layout's own letters, as Windows' taskbar shows them.
                "keyboard" if !cx.layout.is_empty() && (v || cx.size(id) == Size::Small) => c.text(&cx.layout, slot.x, slot.y, slot.w, slot.h, &Text::new(11.5, theme::text_2()).w(600).center()),
                _ => c.icon(icon_of(id), x, slot.cy(), 15.0, col, 1.7),
            };
            button(c, cx, slot, hv, pr, cx.page_of == Some(id), |c| {
                if !slides {
                    return with_word(c, cx, id, slot, picture);
                }
                picture(c, slot.x + 15.0);
                let level = if id == "volume" { cx.vol.map(|v| if v.muted { 0.0 } else { v.level }) } else { cx.bright.map(|b| b as f32 / 100.0) }.unwrap_or(0.0);
                let t = R::new(slot.x + 30.0, slot.cy() - 2.0, SLIDER, 4.0);
                c.rrect(t.x, t.y, t.w, t.h, 2.0, theme::fill_sel().alpha(1.8));
                c.rrect(t.x, t.y, t.w * level, t.h, 2.0, theme::accent());
                c.knob(t.x + t.w * level, slot.cy(), if cx.hover == Some(Hit::Slide(id)) { 6.0 } else { 5.0 }, theme::accent(), None);
                c.text(&ctl_word(id, cx), t.right() + 9.0, slot.y, slot.right() - t.right() - 10.0, slot.h, &word_t());
                hits.push((R::new(t.x - 6.0, slot.y, t.w + 12.0, slot.h), Hit::Slide(id)));
            });
            hits.push((slot, h));
        }
        "bell" => {
            let (hv, pr) = is(Hit::Bell);
            button(c, cx, slot, hv, pr, cx.notif_open, |c| {
                if cx.focus {
                    c.icon(icon::DND_F, slot.cx(), slot.cy(), 14.0, theme::accent(), 1.8);
                } else {
                    c.icon(icon::BELL, slot.cx(), slot.cy(), 15.0, theme::text_2(), 1.7);
                }
                if cx.count > 0 && !cx.focus {
                    c.circle(slot.cx() + 5.5, slot.cy() - 5.5, 3.0, theme::accent());
                }
            });
            hits.push((slot, Hit::Bell));
        }
        "shelf" => {
            let Some(t) = &cx.shelf else { return };
            let (hv, pr) = is(Hit::Shelf);
            let rad = if cx.on_dock { cx.dock_round() } else { (cx.half - if IN_PILL.with(|p| p.get()) { 3.0 } else { 0.0 }).min(13.0) };
            let at = if IN_PILL.with(|p| p.get()) { R::new(slot.x + if v { 3.0 } else { 1.0 }, slot.y + if v { 1.0 } else { 3.0 }, slot.w - if v { 6.0 } else { 2.0 }, slot.h - if v { 2.0 } else { 6.0 }) } else { slot };
            button(c, cx, slot, hv, pr, t.is_open(), |c| super::shelf::draw_item(c, at, t, rad, hv));
            hits.push((slot, Hit::Shelf));
        }
        name => {
            let Some(id) = extras::ITEMS.iter().find(|i| **i == name).copied() else { return };
            let h = Hit::Extra(id);
            let (hv, pr) = is(h);
            button(c, cx, slot, hv, pr, cx.page_of == Some(id), |c| draw_extra(c, id, slot, cx));
            hits.push((slot, h));
        }
    }
}

/// An item's picture, and its word beside it when it is in the medium size. `picture` is given where its middle goes.
fn with_word(c: &mut draw::Canvas, cx: &Ctx, id: &str, slot: R, picture: impl FnOnce(&mut draw::Canvas, f32)) {
    if cx.vertical() || cx.size(id) == Size::Small {
        return picture(c, slot.cx());
    }
    picture(c, slot.x + 15.0);
    c.text(&ctl_word(id, cx), slot.x + 28.0, slot.y, slot.w - 34.0, slot.h, &word_t());
}

/// What an empty bar or dock says in each of its three parts while something is dragged.
pub const DROP_WORDS: [&str; 3] = ["Drop it here for the left", "Drop it here for the centre", "Drop it here for the right"];

/// The three parts of an empty bar `len` long, as start and length: thirds that fill it, or islands `island` long at its
/// ends, `end` from them, and in the middle. Pure.
pub fn drop_parts(len: f32, island: Option<f32>, end: f32) -> [(f32, f32); 3] {
    match island {
        None => [0.0, 1.0, 2.0].map(|i| (len / 3.0 * i, len / 3.0)),
        Some(w) => [(end, w), ((len - w) / 2.0, w), (len - end - w, w)],
    }
}

/// Draws every screen's bar (a redraw of any of them draws them all).
fn render(a: &mut App) {
    let flyout = a.topbar.flyout.pres.open || !a.topbar.flyout.pres.gone();
    for i in 0..a.topbar.views.len() {
        // Slid away, nobody sees it change: it is drawn as it comes out.
        let v = &mut a.topbar.views[i];
        let away = v.reveal.away() && !flyout;
        if !(std::mem::replace(&mut v.away, away) && away) {
            render_view(a, i);
        }
    }
}

/// What the items need to draw, read from the app; `hover` and `pressed` are the pointer's on the bar (or dock) drawing
/// them. Also sorts the tray icons between the bar and its flyout.
pub fn item_ctx(a: &mut App, hover: Option<Hit>, pressed: Option<Hit>, on_dock: bool) -> Ctx {
    let cfg = config::get();
    let clock = {
        let t = super::film::local_time();
        if cfg.clock_24h { format!("{:02}:{:02}", t.wHour, t.wMinute) } else { format!("{}:{:02} {}", (t.wHour + 11) % 12 + 1, t.wMinute, if t.wHour < 12 { "AM" } else { "PM" }) }
    };
    let island = super::island::parts(a);
    let island_w = super::island::row_width(&island);
    let (on_bar, in_flyout) = split_tray(&mut a.topbar, &cfg);
    let more = !in_flyout.is_empty();
    a.topbar.flyout.icons = in_flyout;
    let tb = &a.topbar;
    Ctx {
        hover,
        pressed,
        desks: tb.desks,
        dx: tb.desk_x.value(),
        title: tb.title.clone(),
        on_bar,
        more,
        flyout_open: tb.flyout.pres.open,
        arrow: tb.arrow.value(),
        quick_open: a.quick.pres.open && a.quick.alone.is_none(),
        page_of: a.quick.alone.filter(|_| a.quick.pres.open),
        notif_open: a.notif.pres.open,
        calendar_open: a.calendar.open,
        focus: a.quick.focus,
        awake: a.keep_awake,
        count: a.notif.items.len(),
        vol: a.taskbar.volume,
        status: a.taskbar.status.clone(),
        media: a.quick.media.clone(),
        launcher_open: a.launcher.open,
        clock,
        squeeze: 0,
        island_w,
        island,
        tray_drop: tb.tray_drop,
        airplane: a.quick.airplane,
        mic_off: a.quick.mic_muted == Some(true),
        hotspot: a.quick.hotspot == Some(true),
        layout: a.quick.layout.clone(),
        on_dock,
        edge: if on_dock { cfg.dock_edge } else { cfg.bar_edge },
        half: if on_dock { cfg.tile() / 2.0 - 1.0 } else { Geo::now().half },
        in_use: (!a.extras.in_use.mic.is_empty(), !a.extras.in_use.camera.is_empty()),
        limits: a.extras.limits.iter().map(|l| (l.name.clone(), l.worst())).collect(),
        tells: extras::ITEMS.iter().filter(|i| cfg.zone_of(i).is_some_and(|z| (z > 2) == on_dock)).map(|i| (*i, a.extras.tell(i, cfg.clock_24h))).collect(),
        bright: a.taskbar.brightness,
        shelf: cfg.zone_of("shelf").filter(|z| (*z > 2) == on_dock).map(|_| super::shelf::item(a)),
        start_image: a.taskbar.start_image.as_ref().filter(|(p, _)| *p == cfg.start_image).map(|(_, i)| i.clone()),
        cfg,
    }
}

/// Whether these two stand above each other where there is room for two rows. Pure.
fn stacks(a: &str, b: &str) -> bool {
    const THESE: [&str; 3] = ["cpu", "gpu", "memory"];
    a != b && THESE.contains(&a) && THESE.contains(&b)
}

/// What shows of a row of items with these lengths (0: nothing to show now): each one's place in the row, or with `two` those
/// of two that stand above each other. Pure.
fn in_columns(items: &[String], ws: &[f32], two: bool) -> Vec<(usize, Option<usize>)> {
    let shown: Vec<usize> = (0..items.len()).filter(|k| ws[*k] > 0.0).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < shown.len() {
        let under = shown.get(i + 1).copied().filter(|n| two && stacks(&items[shown[i]], &items[*n]));
        out.push((shown[i], under));
        i += 1 + under.is_some() as usize;
    }
    out
}

/// The columns of a row of items on the dock, and how long each is. At a side edge there is no room for two short lines.
fn columns(items: &[String], cx: &Ctx) -> Vec<((usize, Option<usize>), f32)> {
    let ws: Vec<f32> = items.iter().map(|i| width_of(i, cx)).collect();
    let long = |(k, under): (usize, Option<usize>)| match under {
        Some(u) => line_width(&items[k], cx).max(line_width(&items[u], cx)),
        None => ws[k],
    };
    in_columns(items, &ws, cx.two_rows() && !cx.vertical()).into_iter().map(|c| (c, long(c))).collect()
}

/// An item that stands above another: a small picture and its number, whatever its size.
fn line_t() -> Text {
    Text::new(11.0, theme::text_2()).w(500).num()
}

fn line_width(item: &str, cx: &Ctx) -> f32 {
    let words = cx.tell(item).map_or(0.0, |t| draw::measure(&t.value, &line_t()));
    22.0 + words.max(draw::measure("88%", &line_t())) + 7.0
}

fn draw_line(c: &mut draw::Canvas, item: &str, r: R, cx: &Ctx, hits: &mut Vec<(R, Hit)>) {
    let Some(id) = extras::ITEMS.iter().find(|i| **i == item).copied() else { return };
    let Some(t) = cx.tell(id) else { return };
    let h = Hit::Extra(id);
    let ink = if t.warn { theme::low() } else { theme::text_2() };
    button(c, cx, r, cx.hover == Some(h), cx.pressed == Some(h), cx.page_of == Some(id), |c| {
        c.icon(t.icon, r.x + 13.0, r.cy(), 12.0, ink, 1.3);
        c.text(&t.value, r.x + 22.0, r.y, r.w - 24.0, r.h, &line_t().color(ink));
    });
    hits.push((r, h));
}

/// The length of a row of items on the dock (DIPs; 0 when none shows).
pub fn row_width(items: &[String], cx: &Ctx) -> f32 {
    let ws: Vec<f32> = columns(items, cx).into_iter().map(|c| c.1).collect();
    if ws.is_empty() { 0.0 } else { ws.iter().sum::<f32>() + GAP * (ws.len() - 1) as f32 }
}

/// Draws a row of items from `x` along the dock, centred on `cc` across it, returning where each went: (its place in
/// `items`, rectangle).
pub fn draw_row(c: &mut draw::Canvas, items: &[String], x: f32, cc: f32, cx: &Ctx, hits: &mut Vec<(R, Hit)>) -> Vec<(usize, R)> {
    let mut out = Vec::new();
    let mut ix = x;
    IN_PILL.with(|p| p.set(false));
    for ((k, under), w) in columns(items, cx) {
        if let Some(u) = under {
            for (k, y) in [(k, cc - cx.half), (u, cc)] {
                let r = R::new(ix, y, w, cx.half);
                draw_line(c, &items[k], r, cx, hits);
                out.push((k, r));
            }
        } else {
            draw_item(c, &items[k], ix, w, cc, cx, hits);
            out.push((k, cx.slot(ix, w, cc)));
        }
        ix += w + GAP;
    }
    out
}

/// Whether the three parts of a bar (their lengths) leave each other alone, `side` from the screen's sides, the middle one
/// in the middle. Pure.
fn fits(left: f32, middle: f32, right: f32, width: f32, side: f32) -> bool {
    let end = |w: f32| if w > 0.0 { w + side + RUN_GAP } else { 0.0 };
    if middle > 0.0 { end(left).max(end(right)) <= (width - middle) / 2.0 } else { end(left) + end(right) <= width }
}

fn render_view(a: &mut App, vi: usize) {
    let cfg = config::get();
    let reveal = a.topbar.views[vi].reveal.value();
    let reveal_moving = a.topbar.views[vi].reveal.moving();
    let hwnd = a.topbar.views[vi].hwnd;
    // The tray arrow follows the tray's state.
    {
        let want = if a.topbar.flyout.pres.open { 1.0 } else { 0.0 };
        if a.topbar.arrow.target() != want {
            a.topbar.arrow.to(want, 340, anim::Curve::Settle);
        }
    }
    let (hv, pr) = (a.topbar.views[vi].hover, a.topbar.views[vi].pressed);
    let mut ctx = item_ctx(a, hv, pr, false);
    let target = super::itemdrag::target();
    let dragging = super::itemdrag::moving().is_some() || a.topbar.dragging();
    let tb = &a.topbar;
    let moving = !tb.desk_x.done() || !tb.arrow.done() || reveal_moving;
    let edge = cfg.bar_edge;
    let vert = edge.vertical();
    let tb = &mut a.topbar;
    tb.views[vi].surf.set_zoom(cfg.bar_zoom());
    let scale = tb.views[vi].surf.scale;
    let rest = tb.views[vi].rest;
    let geo = Geo::now().sharp(scale);
    let (form, thick, over) = (geo.form, geo.strip, geo.over());
    let whole = form.whole();
    // One piece begins with its own margin; a part has one at both its ends.
    let pad = if whole { 0.0 } else { geo.pad };
    let side = geo.side();
    // Its length along the edge.
    let width = if vert { rest.bottom - rest.top } else { rest.right - rest.left } as f32 / scale;
    let zones = [cfg.left.clone(), cfg.center.clone(), cfg.right.clone()];
    for step in 0..3 {
        ctx.squeeze = step;
        let long = |items: &Vec<String>| {
            let sized: Vec<(&str, f32)> = items.iter().map(|i| (i.as_str(), width_of(i, &ctx))).filter(|(_, w)| *w > 0.0).collect();
            let runs = runs(&sized, pad);
            runs.iter().map(|r| r.width).sum::<f32>() + RUN_GAP * runs.len().saturating_sub(1) as f32
        };
        if fits(long(&zones[0]), long(&zones[1]), long(&zones[2]), width, side) {
            break;
        }
    }
    let mut hits = Vec::new();
    let mut slots: Vec<(usize, usize, R)> = Vec::new();
    let mut island_x = None;
    let tb = &mut a.topbar;
    let mut edges = (0.0, 0.0);
    // The island is the main screen's; another screen's bar shows the date and time itself, in a pill of its own when
    // each part is.
    let main = vi == 0;
    let v = &mut tb.views[vi];
    IN_PILL.with(|p| p.set(!whole));
    let empty = cfg.bar_is_empty();
    let total = thick + over;
    let (sw, sh) = if vert { (total, width) } else { (width, total) };
    // At the bottom and at the right the picture begins above, or left of, the strip.
    match edge {
        Edge::Bottom => edges.1 = over,
        Edge::Right => edges.0 = over,
        _ => {}
    }
    v.lead = edges;
    v.surf.draw(sw, sh, |c| {
        // From (along the bar, in from the screen's edge) to the picture.
        let at = |u: f32, n: f32| match edge {
            Edge::Top => (u, n),
            Edge::Bottom => (u, total - n),
            Edge::Left => (n, u),
            Edge::Right => (total - n, u),
        };
        let area = |u: f32, n: f32, w: f32, t: f32| {
            let (a, b) = (at(u, n), at(u + w, n + t));
            R::new(a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs())
        };
        let mid = at(0.0, geo.gap + geo.tall / 2.0);
        let cy = if vert { mid.0 } else { mid.1 };
        let on_px = |v: f32| (v * scale).round() / scale;
        // A part of the bar, and its background.
        let pill = |x: f32, w: f32| area(on_px(x), geo.gap, on_px(x + w) - on_px(x), geo.tall);
        let back = |c: &mut draw::Canvas, p: R| {
            if form == BarForm::Hanging {
                c.hanging(p, edge, 13.0);
            } else {
                c.ground(p.x, p.y, p.w, p.h, 13.0);
                c.rim(p.x, p.y, p.w, p.h, 13.0);
            }
        };
        if !(empty && form == BarForm::Clear) {
            match form {
                BarForm::Islands | BarForm::Hanging => {}
                BarForm::Floating => {
                    let p = pill(geo.end, width - geo.end * 2.0);
                    c.panel_bare(p.x, p.y, p.w, p.h, 15.0);
                }
                BarForm::Bar => {
                    let p = area(0.0, 0.0, width, thick);
                    c.ground(p.x, p.y, p.w, p.h, 0.0);
                    if over > 0.0 { c.screen_corners(width, thick, over, at) } else { edge_line(c, edge, p.w, p.h) }
                }
                BarForm::Clear => shade(c, edge, sw, sh),
            }
        }
        if empty && dragging {
            // Out only while something is dragged: where to drop it. The whole bar, or the three islands it can have.
            let over = match target {
                super::itemdrag::Target::Zone(z @ 0..=2, _) => Some(z),
                _ => None,
            };
            let one = form == BarForm::Bar;
            let parts = drop_parts(width, if one { None } else { Some(if vert { 140.0 } else { 220.0 }) }, side);
            if one {
                let p = area(1.0, 1.0, width - 2.0, thick - 2.0);
                c.rrect_line(p.x, p.y, p.w, p.h, 2.0, theme::accent().alpha(0.6), 1.0);
            }
            for (z, (x, w)) in parts.into_iter().enumerate() {
                let p = if one { area(x, 0.0, w, thick) } else { pill(x, w) };
                let (lit, r) = (over == Some(z), if one { 0.0 } else { 13.0 });
                if matches!(form, BarForm::Islands | BarForm::Hanging | BarForm::Clear) {
                    c.ground(p.x, p.y, p.w, p.h, r);
                }
                if lit {
                    c.rrect(p.x, p.y, p.w, p.h, r, theme::accent().alpha(0.18));
                }
                if !one {
                    c.rrect_line(p.x, p.y, p.w, p.h, r, theme::accent().alpha(if lit { 1.0 } else { 0.6 }), 1.0);
                }
                let col = if lit { theme::text() } else { theme::text_2() };
                if vert {
                    c.icon(icon::PLUS, p.cx(), p.cy(), 14.0, theme::accent(), 1.8);
                } else {
                    c.text(DROP_WORDS[z], p.x, p.y, p.w, p.h, &Text::new(12.0, col).w(500).center());
                }
            }
        }
        for (z, items) in zones.iter().enumerate() {
            let sized: Vec<(&str, f32)> = items.iter().map(|i| (i.as_str(), width_of(i, &ctx))).filter(|(_, w)| *w > 0.0).collect();
            let place = |item: &str| items.iter().position(|i| i == item).unwrap_or(0);
            let runs = runs(&sized, pad);
            let total: f32 = runs.iter().map(|r| r.width).sum::<f32>() + RUN_GAP * runs.len().saturating_sub(1) as f32;
            let mut x = match z {
                0 => side,
                1 => (width - total) / 2.0,
                _ => width - side - total,
            };
            for run in runs {
                if run.island {
                    slots.push((z, place("island"), pill(x, run.width)));
                }
                if run.island && main && edge == Edge::Top {
                    // The island draws itself, unless the bar is one piece: the date and time sit on it then.
                    island_x = Some(x + run.width / 2.0);
                    if whole {
                        draw_item(c, "island", x, run.width, cy, &ctx, &mut hits);
                    }
                } else if run.island {
                    if !whole {
                        back(c, pill(x, run.width));
                    }
                    draw_item(c, "island", x, run.width, cy, &ctx, &mut hits);
                } else {
                    if !whole {
                        // A piece of its own, the island's colour.
                        back(c, pill(x, run.width));
                    }
                    let mut ix = x + run.pad;
                    let mut draw_run = |c: &mut draw::Canvas| {
                        for (item, w) in &run.items {
                            draw_item(c, item, ix, *w, cy, &ctx, &mut hits);
                            slots.push((z, place(item), ctx.slot(ix, *w, cy)));
                            ix += w + GAP;
                        }
                    };
                    if whole {
                        draw_run(c);
                    } else if form == BarForm::Hanging {
                        c.push_clip(pill(x, run.width));
                        draw_run(c);
                        c.pop_clip();
                    } else {
                        // Nothing of an item (its hover look, a pressed shrink) goes past its pill's edge.
                        let p = pill(x, run.width).inset(1.0);
                        c.with_clip(p.x, p.y, p.w, p.h, 12.0, 1.0, draw_run);
                    }
                }
                x += run.width + RUN_GAP;
            }
        }
        // An item being dragged would land here: a short accent bar between its neighbours.
        if let super::itemdrag::Target::Zone(z, place) = target {
            if z < 3 {
                let x = marker_x(&slots, z, place, width, vert);
                let m = if vert { R::new(cy - 11.0, x - 1.5, 22.0, 3.0) } else { R::new(x - 1.5, cy - 11.0, 3.0, 22.0) };
                c.rrect(m.x, m.y, m.w, m.h, 1.5, theme::accent());
            }
        }
    });
    v.hits = hits;
    v.slots = slots;
    let off = ((1.0 - reveal) * (total + 4.0) * scale) as i32;
    if !v.hidden_for_fullscreen {
        let (x, y) = slid(rest, edge, off);
        v.surf.keep_on(super::screens::bounds(if main { gdi::screen() } else { v.monitor }, off));
        v.surf.present(x - v.surf.px(edges.0), y - v.surf.px(edges.1), 1.0);
    }
    if moving {
        anim::frame(hwnd);
    }
    if !main {
        return;
    }
    if tb.flyout.pres.open || !tb.flyout.pres.gone() {
        gdi::invalidate(tb.flyout.hwnd);
    }
    // The island sits where the layout put it (or shows its clock nowhere).
    let (dx, shown) = match island_x {
        Some(x) => (x - width / 2.0, !whole),
        None => (0.0, false),
    };
    if (a.island.dx - dx).abs() > 0.5 || a.island.idle_shown != shown {
        a.island.dx = dx;
        a.island.idle_shown = shown;
        gdi::invalidate(a.island.hwnd);
    }
}

/// What a battery's charge means: plugged in, plenty, getting low (20% and less), nearly empty (under 10%). Pure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Charge {
    Plugged,
    Plenty,
    Low,
    Empty,
}

pub fn charge(percent: u8, b: Battery) -> Charge {
    match percent {
        _ if b.charging || b.on_ac => Charge::Plugged,
        0..10 => Charge::Empty,
        10..=20 => Charge::Low,
        _ => Charge::Plenty,
    }
}

/// The colour of a battery's charge.
pub fn charge_colour(ch: Charge) -> draw::Color {
    match ch {
        Charge::Plugged => theme::good(),
        Charge::Plenty => theme::text(),
        Charge::Low => theme::low(),
        Charge::Empty => theme::empty(),
    }
}

/// A battery: outline, its tip, the charge in its colour, and a bolt while it charges.
pub fn battery(c: &mut draw::Canvas, x: f32, cy: f32, percent: u8, b: Battery) {
    let (w, h) = (20.0, 10.0);
    c.rrect_line(x, cy - h / 2.0, w, h, 3.0, theme::muted(), 1.2);
    c.rrect(x + w + 1.0, cy - 2.0, 1.6, 4.0, 0.8, theme::muted());
    let fill = ((w - 4.0) * percent.min(100) as f32 / 100.0).max(1.5);
    c.rrect(x + 2.0, cy - h / 2.0 + 2.0, fill, h - 4.0, 1.5, charge_colour(charge(percent, b)));
    if b.charging {
        // Set off from the charge by a rim of the background.
        let (bx, size) = (x + w / 2.0, 15.0);
        c.icon(icon::BOLT, bx, cy, size, theme::solid(), 3.2);
        c.icon(icon::BOLT_F, bx, cy, size, theme::text(), 1.0);
    }
}

/// A strip's corner, slid `off` pixels past its edge. Pure.
pub fn slid(r: RECT, edge: Edge, off: i32) -> (i32, i32) {
    match edge {
        Edge::Top => (r.left, r.top - off),
        Edge::Bottom => (r.left, r.top + off),
        Edge::Left => (r.left - off, r.top),
        Edge::Right => (r.left + off, r.top),
    }
}

/// Behind the items of a clear bar: the background's colour, fading out from the screen's edge, so that they can be read on
/// any wallpaper.
fn shade(c: &mut draw::Canvas, edge: Edge, w: f32, h: f32) {
    let s = theme::solid();
    // Even behind the text, white wallpaper or not, then out in a soft curve: its end does not show.
    let mut stops: Vec<(f32, draw::Color)> = (0..=8)
        .map(|i| i as f32 / 8.0)
        .map(|t| {
            let k = ((t - 0.45) / 0.55).clamp(0.0, 1.0);
            (t, s.alpha(0.72 * (1.0 - k * k * (3.0 - 2.0 * k))))
        })
        .collect();
    if matches!(edge, Edge::Bottom | Edge::Right) {
        stops = stops.into_iter().rev().map(|(t, k)| (1.0 - t, k)).collect();
    }
    if edge.vertical() { c.rrect_hgrad(0.0, 0.0, w, h, 0.0, &stops) } else { c.rrect_vgrad(0.0, 0.0, w, h, 0.0, &stops) }
}

/// The hairline along a bar's inner side.
pub fn edge_line(c: &mut draw::Canvas, edge: Edge, w: f32, h: f32) {
    match edge {
        Edge::Top => c.rect(0.0, h - 1.0, w, 1.0, theme::border()),
        Edge::Bottom => c.rect(0.0, 0.0, w, 1.0, theme::border()),
        Edge::Left => c.rect(w - 1.0, 0.0, 1.0, h, theme::border()),
        Edge::Right => c.rect(0.0, 0.0, 1.0, h, theme::border()),
    }
}

/// Where an item dropped at place `at` of zone `z` shows its marker, along the bar (DIPs). `v`: a side edge. Pure.
pub fn marker_x(slots: &[(usize, usize, R)], z: usize, at: usize, width: f32, v: bool) -> f32 {
    let start = |r: &R| if v { r.y } else { r.x };
    let end = |r: &R| if v { r.bottom() } else { r.right() };
    let mut in_zone: Vec<&(usize, usize, R)> = slots.iter().filter(|s| s.0 == z).collect();
    in_zone.sort_by_key(|s| s.1);
    match (in_zone.iter().find(|s| s.1 >= at), in_zone.last()) {
        (Some(s), _) => start(&s.2) - GAP / 2.0 - 1.0,
        (None, Some(last)) => end(&last.2) + GAP / 2.0 + 1.0,
        (None, None) => match z {
            0 => 8.0,
            1 => width / 2.0,
            _ => width - 8.0,
        },
    }
}

/// The place in a zone an item dropped at `x` along the bar (DIPs) takes: before the first drawn item whose middle is past
/// it. Pure.
pub fn place_at(slots: &[(usize, usize, R)], z: usize, x: f32, v: bool) -> usize {
    slots.iter().filter(|s| s.0 == z && if v { s.2.cy() } else { s.2.cx() } >= x).map(|s| s.1).min().unwrap_or(usize::MAX)
}

/// Whether `pt` is on a strip, or within `m` pixels of it.
pub fn over(r: &RECT, pt: (i32, i32), m: i32) -> bool {
    pt.0 >= r.left - m && pt.0 < r.right + m && pt.1 >= r.top - m && pt.1 < r.bottom + m
}

/// An item dragged to the screen point `pt`: the zone and place on a bar under it (the bar's thirds are its parts).
pub fn drop_slot(pt: (i32, i32)) -> Option<(usize, usize)> {
    let vert = config::get().bar_edge.vertical();
    with_app(|a| {
        a.topbar.views.iter().find_map(|v| {
            if !over(&v.rest, pt, v.surf.px(10.0)) {
                return None;
            }
            let s = v.surf.scale;
            let (x, len) = if vert { (pt.1 - v.rest.top, v.rest.bottom - v.rest.top) } else { (pt.0 - v.rest.left, v.rest.right - v.rest.left) };
            let (x, len) = (x as f32 / s, len as f32 / s);
            let z = ((x / len * 3.0).max(0.0) as usize).min(2);
            Some((z, place_at(&v.slots, z, x, vert)))
        })
    })
    .flatten()
}

/// The wheel on a bar: over the volume or brightness item it turns them (5 a notch).
fn on_wheel(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let mut pt = windows::Win32::Foundation::POINT { x: util::loword(lparam.0 as usize) as i16 as i32, y: util::hiword(lparam.0 as usize) as i16 as i32 };
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
    }
    let up = config::get().turn(util::hiword(wparam.0) as i16 as i32) > 0;
    match hit_at(hwnd, pt.x, pt.y).map(|(h, _)| h) {
        Some(Hit::Ctl("volume") | Hit::Slide("volume") | Hit::Sound) => super::quick::nudge("volume", up),
        Some(Hit::Ctl("brightness") | Hit::Slide("brightness")) => super::quick::nudge("brightness", up),
        _ => {}
    }
}

/// What the pointer's rest on an item says: its name, and the command it stands for. "" when its picture says it all.
pub fn say(a: &App, hit: Hit) -> (String, &'static str) {
    let label = |id: &str| config::BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.1.to_string()).unwrap_or_default();
    match hit {
        Hit::Desk(i) => (format!("Desktop {}", i + 1), ""),
        Hit::Tray(i) => (tray_tip(a, i), ""),
        Hit::More => ("Hidden icons".into(), ""),
        Hit::Awake => ("Keep awake".into(), "awake"),
        Hit::Net => (a.taskbar.status.as_ref().and_then(|s| s.network.as_ref()).map(|n| if n.internet { n.name.clone() } else { format!("{}\nNo internet", n.name) }).unwrap_or_else(|| "Not connected".into()), "control"),
        Hit::Sound => (volume_said(a.taskbar.volume, a.taskbar.output.as_deref()), "control"),
        Hit::Battery | Hit::Ctl("battery") => (a.taskbar.status.as_ref().and_then(|s| s.battery).map(|b| b.said()).unwrap_or_else(|| "Battery".into()), "control"),
        Hit::Bell => ("Notifications".into(), "notifications"),
        Hit::Search | Hit::Start => ("Search".into(), "search"),
        Hit::Shelf => ("Shelf".into(), "shelf"),
        Hit::Media => ("Play or pause".into(), "play"),
        Hit::MediaGo => ("Show where it plays".into(), ""),
        Hit::Clock => ("Calendar".into(), "calendar"),
        Hit::App => (String::new(), ""),
        Hit::Ctl("volume") | Hit::Slide("volume") => (volume_said(a.taskbar.volume, a.taskbar.output.as_deref()), "control"),
        Hit::Skip(next) => (if next { "Next track" } else { "Previous track" }.into(), if next { "next" } else { "previous" }),
        Hit::Slide(id) => (label(id), "control"),
        Hit::Live(id) => (super::island::part_said(a, id), ""),
        Hit::Extra(id) => {
            let t = a.extras.tell(id, config::get().clock_24h);
            (if t.sub.is_empty() || id == "in-use" { if t.sub.is_empty() { label(id) } else { t.sub } } else { format!("{}\n{}", label(id), t.sub) }, "")
        }
        Hit::Ctl(id) => (label(id), super::commands::find(id).map(|c| c.id).unwrap_or("")),
    }
}

/// "Volume 40%", and where it plays on a line of its own: "Headphones (Realtek(R) Audio)". Pure.
fn volume_said(v: Option<sys::audio::Volume>, output: Option<&str>) -> String {
    let Some(v) = v else { return "No sound output".into() };
    let level = if v.muted { "Volume: muted".into() } else { format!("Volume {:.0}%", v.level * 100.0) };
    output.map(|o| format!("{level}\n{o}")).unwrap_or(level)
}

/// A tray icon's own tip, else its program's name.
fn tray_tip(a: &App, i: usize) -> String {
    tray::MODEL
        .with(|m| m.borrow().icons.get(i).map(|t| if t.tip.trim().is_empty() { a.topbar.exes.get(&t.owner).map(|e| e.trim_end_matches(".exe").to_string()).unwrap_or_default() } else { t.tip.clone() }))
        .unwrap_or_default()
}

/// A click on an item, wherever it is drawn (the bar, or the dock's ends). `r`: the item in screen pixels.
pub fn item_click(from: HWND, hit: Hit, r: RECT, right: bool, double: bool, on_dock: bool) {
    // Wi-Fi, sound and battery are one button: what opens is centred on all of it, as when a shortcut opens it.
    let whole = matches!(hit, Hit::Net | Hit::Sound | Hit::Battery).then(|| {
        let s = gdi::monitor_at((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        if on_dock { super::taskbar::item_rect("status", &s) } else { item_rect("status", &s) }
    });
    let at = whole.flatten().filter(|w| w.0 == from).map(|w| w.1).unwrap_or(r);
    super::screens::anchor_at(from, at, on_dock);
    // Where a tray icon's program puts its menu: the item's inner side.
    let edge = if on_dock { config::get().dock_edge } else { config::get().bar_edge };
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (px, py) = match edge {
        Edge::Top => (cx, r.bottom),
        Edge::Bottom => (cx, r.top),
        Edge::Left => (r.right, cy),
        Edge::Right => (r.left, cy),
    };
    match hit {
        Hit::Desk(i) => {
            sys::desktops::go(i);
            refresh();
        }
        Hit::Tray(i) => {
            let what = if double { tray::Click::Double } else if right { tray::Click::Right } else { tray::Click::Left };
            let _ = (px, py);
            tray_click(i, what, false);
        }
        Hit::More if !right => {
            if with_app(|a| a.topbar.flyout.pres.open).unwrap_or(false) {
                close_flyout();
            } else {
                open_flyout(super::screens::panel_anchor(&["tray"]), true);
            }
        }
        Hit::Shelf if right => super::shelf::tile_menu(super::screens::panel_anchor(&[])),
        Hit::Shelf => super::shelf::toggle(),
        // The start button does what it does beside the apps: the search, and the power menu on a right click.
        Hit::Start if right => super::power_menu::toggle(None),
        Hit::Start => super::launcher::toggle(),
        _ if right => super::item_menu::for_item(item_of(hit).unwrap_or("tray"), super::screens::panel_anchor(&[])),
        Hit::Awake if !right => super::quick::run("awake"),
        Hit::Net | Hit::Sound | Hit::Battery if !right => super::quick::toggle(),
        // These have more to choose from: their own page of the control centre.
        Hit::Ctl(id @ ("mixer" | "project" | "keyboard")) if !right => super::quick::toggle_detail(id),
        Hit::Bell if !right => super::notif::toggle_panel(),
        Hit::Clock if !right => super::calendar::toggle(),
        Hit::Search if !right => super::launcher::toggle(),
        Hit::Ctl("volume" | "brightness" | "battery") if !right => super::quick::toggle(),
        Hit::Slide(_) => {}
        Hit::Live(id) => super::island::part_click(id),
        Hit::Extra("event") => super::calendar::toggle(),
        Hit::Extra(id) => super::quick::toggle_detail(id),
        Hit::Skip(next) => super::spawn("hull-media-skip", move || {
            sys::media::send(if next { sys::media::Cmd::Next } else { sys::media::Cmd::Prev });
            super::quick::refresh_media();
        }),
        Hit::Ctl(id) if !right => super::quick::run(id),
        Hit::Media if !right => {
            super::spawn("hull-media-toggle", || {
                sys::media::send(sys::media::Cmd::Toggle);
            });
        }
        Hit::MediaGo if !right => super::spawn("hull-media-go", sys::media_go::go),
        _ => {}
    }
}

fn hit_at(hwnd: HWND, x: i32, y: i32) -> Option<(Hit, R)> {
    with_app(|a| {
        let v = a.topbar.view(hwnd)?;
        let (dx, dy) = v.surf.spot(x, y);
        v.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(r, h)| (*h, *r))
    })
    .flatten()
}

/// Whether (`x`, `y`) in a bar's pixels is the shelf, which takes a drop.
pub fn drop_at(bar: HWND, x: i32, y: i32) -> Option<Hit> {
    hit_at(bar, x, y).map(|h| h.0).filter(|h| *h == Hit::Shelf)
}

/// Something is being dragged over it, or not any more: lit as if hovered.
pub fn drop_hover(bar: HWND, at: Option<Hit>) {
    with_app(|a| {
        if let Some(v) = a.topbar.view(bar).filter(|v| v.hover != at) {
            v.hover = at;
            gdi::invalidate(bar);
        }
    });
}

/// A rectangle of a bar in screen pixels, where it is while the bar shows.
fn to_screen(v: &BarView, r: R) -> RECT {
    let s = v.surf.scale;
    let (left, top) = (v.rest.left - v.surf.px(v.lead.0), v.rest.top - v.surf.px(v.lead.1));
    gdi::rect(left + (r.x * s) as i32, top + (r.y * s) as i32, left + (r.right() * s) as i32, top + (r.bottom() * s) as i32)
}

/// Screenshot mode: the main bar's item under a pretend pointer ("more", "bell", "clock"; "" for none).
pub fn shot_hover(item: &str) {
    let h = match item {
        "more" => Some(Hit::More),
        "bell" => Some(Hit::Bell),
        "clock" => Some(Hit::Clock),
        _ => None,
    };
    with_app(|a| {
        a.topbar.views[0].hover = h;
        gdi::invalidate(a.topbar.hwnd);
    });
}

fn screen_rect(hwnd: HWND, r: R) -> RECT {
    with_app(|a| a.topbar.view(hwnd).map(|v| to_screen(v, r))).flatten().unwrap_or_default()
}

fn on_click(hwnd: HWND, x: i32, y: i32, right: bool, double: bool) {
    let Some((hit, r)) = hit_at(hwnd, x, y) else { return };
    // A panel it opens goes to this bar's screen, at the item.
    item_click(hwnd, hit, screen_rect(hwnd, r), right, double, false);
}

// ------------------------------------------------------------------------------------------------------------ the flyout

const FCELL: f32 = 36.0;
const FCOLS: usize = 5;
const FM: f32 = 24.0;
const FPAD: f32 = 8.0;


/// The flyout's size in DIPs for `n` icons (an empty one is a drop target as wide as a full row).
fn flyout_size(n: usize) -> (f32, f32) {
    let cols = if n == 0 { FCOLS } else { n.min(FCOLS) };
    let rows = n.max(1).div_ceil(FCOLS);
    (FPAD * 2.0 + cols as f32 * FCELL, FPAD * 2.0 + rows as f32 * FCELL)
}

/// Opens the flyout at `anchor`; `activate`: give it the keyboard (not while it is only a drop target).
fn open_flyout(anchor: Anchor, activate: bool) {
    let Some(fh) = with_app(|a| a.topbar.flyout.hwnd) else { return };
    super::close_popups_except(fh);
    with_app(|a| {
        let f = &mut a.topbar.flyout;
        f.anchor = anchor;
        f.pres.show(true);
        f.hover = None;
        gdi::invalidate(f.hwnd);
        gdi::invalidate(a.topbar.hwnd);
        gdi::invalidate(a.taskbar.hwnd);
    });
    super::traysync::look(std::time::Duration::ZERO);
    draw::show(fh, true, activate);
    if activate {
        sys::tasks::activate(fh);
    }
}

// ------------------------------------------------------------------------------------------------------------ tray drags

const TIMER_HELD: usize = 1;

/// A click on a tray icon, for its program. The menu it opens goes where the pointer is, as on Windows' taskbar, and the
/// dock or bar (and the tray's panel) stay out until that closes.
fn tray_click(i: usize, what: tray::Click, flyout: bool) {
    let Some((owner, callback)) = tray::MODEL.with(|m| m.borrow().icons.get(i).map(|t| (t.owner_hwnd(), t.callback))) else { return };
    if callback == 0 {
        // Taken from what Windows keeps (see `traysync`), and how its program wants to hear of clicks is not known.
        return open_program(owner);
    }
    super::trayhold::begin(util::window_pid(owner), flyout);
    let (x, y) = cursor();
    tray::click(i, what, x, y);
}

/// Opens the program a window is of: its window when one is open, else as if started again, which makes most programs that
/// live in the tray show theirs.
fn open_program(owner: HWND) {
    let pid = util::window_pid(owner);
    if let Some(h) = with_app(|a| a.taskbar.tasks.iter().find(|t| t.pid == pid).map(|t| t.hwnd)).flatten() {
        return sys::tasks::activate(h);
    }
    let Some(path) = util::process_path(pid) else { return };
    super::spawn("hull-tray-open", move || {
        if let Err(e) = sys::apps::run_program(&path, "") {
            crate::log!("tray: {e}");
        }
    });
}

/// Where a tray icon is on the screen, for programs that ask (they open their panels there): on the bar or the dock, in the
/// tray's panel, or the arrow it is behind.
pub fn tray_rect(i: usize) -> Option<RECT> {
    let here = with_app(|a| {
        let f = &a.topbar.flyout;
        if f.pres.open {
            if let Some((r, _)) = f.hits.iter().find(|h| h.1 == i) {
                let (s, px) = (f.surf.scale, |v: f32| ((v - FM) * f.surf.scale) as i32);
                let _ = s;
                return Some(gdi::rect(f.panel.left + px(r.x), f.panel.top + px(r.y), f.panel.left + px(r.right()), f.panel.top + px(r.bottom())));
            }
        }
        a.topbar.views.iter().find_map(|v| v.hits.iter().find(|h| h.1 == Hit::Tray(i)).map(|h| to_screen(v, h.0)))
    })
    .flatten();
    let s = gdi::screen();
    here.or_else(|| super::taskbar::tray_rect(i)).or_else(|| item_rect("tray", &s).or_else(|| super::taskbar::item_rect("tray", &s)).map(|x| x.1))
}

/// The tray's icons for the command line: the program, and where it shows ("bar", "arrow", or "windows" for one of
/// Windows' own, which Hull shows in its own way).
pub fn tray_state() -> Vec<(String, &'static str)> {
    let cfg = config::get();
    with_app(|a| {
        let (bar, _) = split_tray(&mut a.topbar, &cfg);
        let n = tray::MODEL.with(|m| m.borrow().icons.len());
        (0..n)
            .map(|i| {
                let (own, owner) = tray::MODEL.with(|m| m.borrow().icons.get(i).map(|t| (t.is_windows_own(), t.owner_hwnd()))).unwrap_or_default();
                let exe = util::process_path(util::window_pid(owner)).map(|p| util::file_name(&p).to_string()).unwrap_or_default();
                (exe, if own { "windows" } else if bar.contains(&i) { "bar" } else { "arrow" })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The program a tray icon belongs to (file name, lower case).
fn exe_of_icon(tb: &Topbar, idx: usize) -> Option<String> {
    let owner = tray::MODEL.with(|m| m.borrow().icons.get(idx).map(|t| t.owner))?;
    tb.exes.get(&owner).cloned()
}

/// What names an icon for as long as it is there, and where in the tray it is now.
fn who_is(idx: usize) -> Option<(u32, u32)> {
    tray::MODEL.with(|m| m.borrow().icons.get(idx).map(|t| (t.owner, t.uid)))
}

fn where_now(who: (u32, u32)) -> Option<usize> {
    tray::MODEL.with(|m| m.borrow().icons.iter().position(|t| (t.owner, t.uid) == who))
}

/// The place among icons laid out in rows (or columns, `vert`) of `per` that a drop at `pt` is in front of: before the first
/// one whose middle is past the pointer, in the pointer's own row. Pure.
fn place_among(rects: &[RECT], pt: (i32, i32), vert: bool, per: usize) -> usize {
    for (row, rs) in rects.chunks(per.max(1)).enumerate() {
        let last = (row + 1) * per.max(1) >= rects.len();
        let end = rs.iter().map(|r| if vert { r.right } else { r.bottom }).max().unwrap_or(0);
        if !last && (if vert { pt.0 } else { pt.1 }) >= end {
            continue;
        }
        let before = rs.iter().position(|r| if vert { pt.1 < (r.top + r.bottom) / 2 } else { pt.0 < (r.left + r.right) / 2 });
        return row * per.max(1) + before.unwrap_or(rs.len());
    }
    0
}

/// How many of the icons, in their order, are in the first of their rows (or columns, `vert`). Pure.
fn first_row(rects: &[RECT], vert: bool) -> usize {
    let across = |r: &RECT| if vert { r.left } else { r.top };
    rects.iter().take_while(|r| across(r) == across(&rects[0])).count()
}

fn cursor() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// Where a dragged icon would go: the place in the flyout's panel it is over, or the place among the bar's (or the dock's).
fn drop_targets(a: &App, pt: (i32, i32)) -> (Option<usize>, Option<usize>) {
    let (over_flyout, over_bar) = over_targets(a, pt);
    if over_flyout {
        let f = &a.topbar.flyout;
        let px = |v: f32| ((v - FM) * f.surf.scale) as i32;
        let rects: Vec<RECT> = f.hits.iter().map(|(r, _)| gdi::rect(f.panel.left + px(r.x), f.panel.top + px(r.y), f.panel.left + px(r.right()), f.panel.top + px(r.bottom()))).collect();
        return (Some(place_among(&rects, pt, false, FCOLS)), None);
    }
    if !over_bar {
        return (None, None);
    }
    let cfg = config::get();
    let on_dock = cfg.zone_of("tray").is_some_and(|z| z > 2);
    let icons = if on_dock { super::taskbar::tray_icons_at(a, pt) } else { bar_icons_at(a, pt) };
    let rects: Vec<RECT> = icons.into_iter().map(|i| i.1).collect();
    let edge = if on_dock { cfg.dock_edge } else { cfg.bar_edge };
    (None, Some(place_among(&rects, pt, edge.vertical(), first_row(&rects, edge.vertical()))))
}

/// The tray icons on the bar under `pt`, in order: their places in the tray and on the screen, in pixels.
fn bar_icons_at(a: &App, pt: (i32, i32)) -> Vec<(usize, RECT)> {
    let Some(v) = a.topbar.views.iter().find(|v| over(&v.rest, pt, 6)) else { return Vec::new() };
    v.hits.iter().filter_map(|(r, h)| if let Hit::Tray(i) = h { Some((*i, to_screen(v, *r))) } else { None }).collect()
}

/// Whether a point is over the flyout's panel, and over the bar with the tray.
fn over_targets(a: &App, (x, y): (i32, i32)) -> (bool, bool) {
    let f = &a.topbar.flyout;
    let r = f.panel;
    let over_flyout = f.pres.open && x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    // Onto the bar or the dock, whichever holds the tray.
    let over_bar = match config::get().zone_of("tray") {
        Some(0..=2) => a.topbar.views.iter().any(|v| over(&v.rest, (x, y), 6)),
        Some(_) => super::taskbar::over_dock(a, (x, y)),
        None => false,
    };
    (over_flyout, over_bar)
}

/// The pointer moved with a tray icon pressed: past a few pixels it is a drag (the ghost follows; dragged from the bar,
/// the flyout opens to take it). Returns true while there is a press to follow.
pub fn drag_move() -> bool {
    let pt = cursor();
    let Some(d) = with_app(|a| a.topbar.drag).flatten() else { return false };
    if !d.active {
        let moved = (pt.0 - d.start.0).abs().max((pt.1 - d.start.1).abs());
        let need = with_app(|a| a.topbar.views[0].surf.px(6.0)).unwrap_or(6);
        if moved < need {
            return true;
        }
        let Some(hi) = where_now(d.who).and_then(tray_icon) else { return true };
        with_app(|a| {
            a.topbar.drag = Some(TrayDrag { active: true, ..d });
            for v in &mut a.topbar.views {
                v.pressed = None;
            }
        });
        super::ghost::show(super::ghost::Look::Icon(hi), pt.0, pt.1);
        super::autohide::wake();
        if d.from_bar && !with_app(|a| a.topbar.flyout.pres.open).unwrap_or(false) {
            // At the tray's own place.
            open_flyout(super::screens::panel_anchor(&["tray"]), false);
        }
    }
    let ok = with_app(|a| {
        let (fh, bh) = drop_targets(a, pt);
        if a.topbar.flyout.drop_at != fh {
            a.topbar.flyout.drop_at = fh;
            gdi::invalidate(a.topbar.flyout.hwnd);
        }
        if a.topbar.tray_drop != bh {
            a.topbar.tray_drop = bh;
            gdi::invalidate(a.topbar.hwnd);
            gdi::invalidate(a.taskbar.hwnd);
        }
        fh.is_some() || bh.is_some()
    })
    .unwrap_or(false);
    super::ghost::move_to(pt.0, pt.1, ok);
    true
}

/// A drag ends with nothing moved.
pub fn drag_cancel() {
    if with_app(|a| {
        (a.topbar.flyout.drop_at, a.topbar.tray_drop) = (None, None);
        gdi::invalidate(a.topbar.flyout.hwnd);
        a.topbar.drag.take().is_some_and(|d| d.active)
    }) == Some(true)
    {
        super::ghost::hide();
    }
}

/// The button came up: a drag drops (true), a press that never moved is left to be a click (false).
pub fn drag_end() -> bool {
    let pt = cursor();
    let Some(d) = with_app(|a| a.topbar.drag.take()).flatten() else { return false };
    if !d.active {
        return false;
    }
    super::ghost::hide();
    let cfg = config::get();
    let (to_flyout, to_bar, exe, there) = with_app(|a| {
        let (f, b) = drop_targets(a, pt);
        a.topbar.flyout.drop_at = None;
        a.topbar.tray_drop = None;
        gdi::invalidate(a.topbar.hwnd);
        gdi::invalidate(a.taskbar.hwnd);
        gdi::invalidate(a.topbar.flyout.hwnd);
        let (bar, more) = split_tray(&mut a.topbar, &cfg);
        let there: Vec<String> = if f.is_some() { more } else { bar }.into_iter().map(|i| exe_of_icon(&a.topbar, i).unwrap_or_default()).collect();
        (f, b, where_now(d.who).and_then(|i| exe_of_icon(&a.topbar, i)), there)
    })
    .unwrap_or_default();
    if let (Some(exe), Some(at)) = (exe, to_flyout.or(to_bar)) {
        let hide = to_flyout.is_some();
        // In front of the next one of another program; a program's own icons stay together.
        let before = there.iter().skip(at).find(|e| **e != exe && !e.is_empty()).cloned();
        let there: Vec<String> = there.into_iter().filter(|e| !e.is_empty()).collect();
        config::update(|c| {
            if hide == d.from_bar {
                c.tray_show.retain(|e| *e != exe);
                c.tray_hide.retain(|e| *e != exe);
                if hide { c.tray_hide.push(exe.clone()) } else { c.tray_show.push(exe.clone()) }
            }
            c.place_tray(&exe, &there, before.as_deref());
        });
        crate::log!("tray: an icon was dragged {}", if hide { "into the flyout" } else { "onto the bar" });
        with_app(|a| {
            a.topbar.layout_changed();
            gdi::invalidate(a.taskbar.hwnd);
        });
        super::settings::refresh();
    }
    if to_flyout.is_some() {
        // Stays open, as the tray it now is in.
        if let Some(fh) = with_app(|a| a.topbar.flyout.hwnd) {
            draw::show(fh, true, true);
            sys::tasks::activate(fh);
        }
    } else if d.from_bar || to_bar.is_some() {
        close_flyout();
    }
    true
}

/// A press on a bar (or the dock): a tray icon can be dragged into the flyout, or to another place among the others.
pub fn tray_press(h: Option<Hit>) {
    with_app(|a| {
        a.topbar.drag = match h {
            Some(Hit::Tray(i)) => who_is(i).map(|who| TrayDrag { who, from_bar: true, start: cursor(), active: false }),
            _ => None,
        };
    });
}

/// A tray icon pressed on a bar or the dock is being followed.
pub fn tray_pressed() -> bool {
    with_app(|a| a.topbar.drag.is_some_and(|d| d.from_bar)).unwrap_or(false)
}

pub fn close_flyout() {
    with_app(|a| {
        if a.topbar.flyout.pres.open {
            a.topbar.flyout.pres.hide(true);
            gdi::invalidate(a.topbar.flyout.hwnd);
            gdi::invalidate(a.topbar.hwnd);
            gdi::invalidate(a.taskbar.hwnd);
        }
    });
}

fn render_flyout(a: &mut App) {
    let f = &mut a.topbar.flyout;
    if f.pres.gone() {
        unsafe {
            let _ = ShowWindow(f.hwnd, SW_HIDE);
        }
        if f.surf.w > 0 {
            f.surf.rest();
        }
        return;
    }
    f.surf.go_to(&f.anchor.screen);
    let icons = f.icons.clone();
    let (w, h) = flyout_size(icons.len());
    let k = f.pres.t.value();
    let hover = f.hover;
    let drop_at = f.drop_at;
    let hot = drop_at.is_some();
    let mut hits = Vec::new();
    let (ox, oy) = f.anchor.origin(w, h, FM);
    let (tx, ty) = f.anchor.toward(anim::SLIDE * (1.0 - k));
    f.surf.draw(w + FM * 2.0, h + FM * 2.0, |c| {
        c.with_transform(anim::grow(k), ox, oy, tx, ty, |c| {
            c.panel(FM, FM, w, h, draw::round::SMALL);
            if hot {
                c.rrect(FM, FM, w, h, draw::round::SMALL, theme::accent().alpha(0.10));
                c.rrect_line(FM, FM, w, h, draw::round::SMALL, theme::accent(), 1.2);
            }
            if icons.is_empty() {
                c.text("Drop here to hide", FM, FM, w, h, &Text::new(12.0, if hot { theme::accent() } else { theme::muted() }).w(500).center());
            }
            for (j, &idx) in icons.iter().enumerate() {
                let r = R::new(FM + FPAD + (j % FCOLS) as f32 * FCELL, FM + FPAD + (j / FCOLS) as f32 * FCELL, FCELL, FCELL);
                if hover == Some(idx) {
                    c.rrect(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0, draw::round::CHIP, theme::fill_hover());
                }
                match tray_icon(idx) {
                    Some(p) => c.picture(&p, r.cx() - 8.0, r.cy() - 8.0, 16.0, 1.0),
                    None => c.circle(r.cx(), r.cy(), 3.0, theme::faint()),
                }
                hits.push((r, idx));
            }
            if let Some(at) = drop_at.filter(|_| !icons.is_empty()) {
                // At the end of a full row it is after that row's last one.
                let (col, row) = if at > 0 && at % FCOLS == 0 && at == icons.len() { (FCOLS, at / FCOLS - 1) } else { (at % FCOLS, at / FCOLS) };
                c.rrect(FM + FPAD + col as f32 * FCELL - 1.0, FM + FPAD + row as f32 * FCELL + 7.0, 2.0, FCELL - 14.0, 1.0, theme::accent());
            }
        });
    });
    f.hits = hits;
    let (x, y) = f.anchor.place(f.surf.px(w), f.surf.px(h), f.surf.px(super::screens::GAP));
    f.panel = gdi::rect(x, y, x + f.surf.px(w), y + f.surf.px(h));
    f.surf.present(x - f.surf.px(FM), y - f.surf.px(FM), k);
    if f.pres.moving() {
        anim::frame(f.hwnd);
    }
}

fn flyout_hit(x: i32, y: i32) -> Option<(usize, R)> {
    with_app(|a| {
        let f = &a.topbar.flyout;
        let (dx, dy) = f.surf.dip(x, y);
        f.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(r, i)| (*i, *r))
    })
    .flatten()
}

unsafe extern "system" fn flyout_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render_flyout);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, FM),
        WM_LBUTTONDOWN => {
            super::tips::close();
            let (x, y) = util::lparam_point(lparam);
            if let Some((i, _)) = flyout_hit(x, y) {
                with_app(|a| a.topbar.drag = who_is(i).map(|who| TrayDrag { who, from_bar: false, start: cursor(), active: false }));
                unsafe {
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE if with_app(|a| a.topbar.drag.is_some_and(|d| !d.from_bar)).unwrap_or(false) => {
            drag_move();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = flyout_hit(x, y).map(|(i, _)| i);
            let changed = with_app(|a| {
                let c = a.topbar.flyout.hover != h;
                a.topbar.flyout.hover = h;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                super::tips::track_leave(hwnd);
                let what = h.and_then(|i| Some((with_app(|a| tray_tip(a, i))?, tray_rect(i)?)));
                super::tips::hover(what.map(|(text, r)| super::tips::Tip { text, command: "", at: super::tips::above(r) }));
            }
            LRESULT(0)
        }
        // The pointer left.
        0x02A3 => {
            with_app(|a| a.topbar.flyout.hover = None);
            gdi::invalidate(hwnd);
            super::tips::hover(None);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
            let (x, y) = util::lparam_point(lparam);
            if msg == WM_LBUTTONUP {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if drag_end() {
                    return LRESULT(0);
                }
            }
            // The second press of a double click has told the program already; its release is not one more click.
            let dbl = with_app(|a| std::mem::replace(&mut a.topbar.flyout.dbl, msg == WM_LBUTTONDBLCLK)).unwrap_or(false);
            if dbl && msg == WM_LBUTTONUP {
                return LRESULT(0);
            }
            if let Some((i, _)) = flyout_hit(x, y) {
                let what = match msg {
                    WM_RBUTTONUP => tray::Click::Right,
                    WM_LBUTTONDBLCLK => tray::Click::Double,
                    _ => tray::Click::Left,
                };
                tray_click(i, what, true);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE {
                // An icon's menu has the keyboard now: the tray stays until that closes.
                if super::trayhold::showing_from_flyout() {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_HELD, 90, None);
                    }
                } else {
                    close_flyout();
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_HELD => {
            if !super::trayhold::showing_from_flyout() {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_HELD);
                }
                if unsafe { GetForegroundWindow() } != hwnd {
                    close_flyout();
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == 0x1B => {
            close_flyout();
            LRESULT(0)
        }
        WM_CLOSE => {
            super::request_quit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ------------------------------------------------------------------------------------------------------------ the bar

thread_local! {
    /// The slider of a bar or the dock that is held: which, and its line (DIPs in that window).
    static HELD: std::cell::Cell<Option<(&'static str, R)>> = const { std::cell::Cell::new(None) };
}

/// A press on a slider takes it, and it goes there at once.
pub fn slide_press(id: &'static str, r: R, x: f32) {
    HELD.with(|h| h.set(Some((id, r))));
    slide_move(x);
}

/// The pointer moved: the slider that is held follows. Returns whether there is one.
pub fn slide_move(x: f32) -> bool {
    let Some((id, r)) = HELD.with(|h| h.get()) else { return false };
    // Let go where nobody told of it (another window took the pointer).
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(1) } >= 0 {
        HELD.with(|h| h.set(None));
        return false;
    }
    // The line is a little shorter than what can be pressed.
    let v = ((x - r.x - 6.0) / (r.w - 12.0).max(1.0)).clamp(0.0, 1.0);
    super::quick::set_level(if id == "volume" { super::quick::Act::Volume } else { super::quick::Act::Bright }, v);
    true
}

pub fn slide_end() -> bool {
    HELD.with(|h| h.take()).is_some()
}

/// The pointer on any screen's bar.
fn mouse(hwnd: HWND, msg: u32, lparam: LPARAM) -> LRESULT {
    super::autohide::stirred();
    let (x, y) = util::lparam_point(lparam);
    match msg {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            super::tips::close();
            let at = hit_at(hwnd, x, y);
            let h = at.map(|(h, _)| h);
            let dx = with_app(|a| {
                let v = a.topbar.view(hwnd)?;
                v.pressed = h;
                Some(v.surf.dip(x, y).0)
            })
            .flatten();
            if let (Some((Hit::Slide(id), r)), Some(dx), WM_LBUTTONDOWN) = (at, dx, msg) {
                slide_press(id, r, dx);
                unsafe {
                    SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            tray_press(h.filter(|_| msg == WM_LBUTTONDOWN));
            // Any other item can be dragged along the bar, to the dock, into the control centre, or off the bar.
            if (h, msg) == (Some(Hit::Shelf), WM_LBUTTONDOWN) {
                super::shelf::press_tile();
            } else if let Some(item) = h.filter(|_| msg == WM_LBUTTONDOWN).and_then(item_of) {
                super::itemdrag::press(super::itemdrag::Source::Item(item.to_string()));
            }
            unsafe {
                SetCapture(hwnd);
            }
            gdi::invalidate(hwnd);
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            super::shelf::release();
            if msg == WM_LBUTTONUP && (slide_end() || drag_end() || super::itemdrag::release()) {
                with_app(|a| {
                    if let Some(v) = a.topbar.view(hwnd) {
                        v.pressed = None;
                    }
                });
                gdi::invalidate(hwnd);
                return LRESULT(0);
            }
            let pressed = with_app(|a| a.topbar.view(hwnd).and_then(|v| v.pressed.take())).flatten();
            gdi::invalidate(hwnd);
            if pressed.is_some() && pressed == hit_at(hwnd, x, y).map(|(h, _)| h) {
                on_click(hwnd, x, y, msg == WM_RBUTTONUP, false);
            }
        }
        WM_LBUTTONDBLCLK => {
            if let Some((Hit::Tray(_), _)) = hit_at(hwnd, x, y) {
                on_click(hwnd, x, y, false, true);
            } else {
                // Anything else: the second press of two quick clicks is a press like any other.
                return mouse(hwnd, WM_LBUTTONDOWN, lparam);
            }
        }
        WM_MOUSEMOVE if with_app(|a| a.topbar.view(hwnd).map(|v| v.surf.dip(x, y).0)).flatten().is_some_and(slide_move) => {}
        // All that is on the shelf, dragged out by its tile: it is over by the time this returns.
        WM_MOUSEMOVE if super::shelf::on_move(hwnd) => {
            with_app(|a| {
                if let Some(v) = a.topbar.view(hwnd) {
                    (v.pressed, v.hover) = (None, None);
                }
            });
            gdi::invalidate(hwnd);
        }
        WM_MOUSEMOVE if tray_pressed() => {
            drag_move();
        }
        WM_MOUSEMOVE if super::itemdrag::on_move() => {
            with_app(|a| {
                if let Some(v) = a.topbar.view(hwnd) {
                    v.pressed = None;
                }
            });
        }
        WM_MOUSEMOVE => {
            let at = hit_at(hwnd, x, y);
            let hit = at.map(|(h, _)| h);
            let changed = with_app(|a| {
                let v = a.topbar.view(hwnd)?;
                let c = v.hover != hit;
                v.hover = hit;
                Some(c)
            })
            .flatten();
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                super::tips::track_leave(hwnd);
                let what = with_app(|a| at.and_then(|(h, r)| Some((say(a, h), to_screen(a.topbar.view(hwnd)?, r))))).flatten();
                super::tips::hover(what.map(|((text, command), r)| super::tips::Tip { text, command, at: super::screens::anchor_of(hwnd, r, false) }));
            }
        }
        _ => {
            // WM_MOUSELEAVE
            super::tips::hover(None);
            with_app(|a| {
                if let Some(v) = a.topbar.view(hwnd) {
                    v.hover = None;
                    v.pressed = None;
                }
            });
            gdi::invalidate(hwnd);
        }
    }
    LRESULT(0)
}

/// Another screen's bar: drawn with the main one; it answers the pointer.
unsafe extern "system" fn view_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | 0x02A3 => mouse(hwnd, msg, lparam),
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam, lparam);
            LRESULT(0)
        }
        super::WM_HULL_APPBAR => {
            if wparam.0 == 1 {
                let shell = with_app(|a| a.mode == sys::mode::Mode::Shell).unwrap_or(false);
                place(hwnd, shell, false);
            }
            LRESULT(0)
        }
        // On its screen, or that screen's scaling is another one now.
        WM_DPICHANGED => {
            let fits = with_app(|a| {
                let v = a.topbar.view(hwnd)?;
                let t = if config::get().bar_edge.vertical() { v.rest.right - v.rest.left } else { v.rest.bottom - v.rest.top };
                Some(t == gdi::px_on(&v.monitor, thickness() as i32))
            });
            if fits == Some(Some(true)) { gdi::invalidate(hwnd) } else { super::ui_call(super::place_bars) }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | 0x02A3 => mouse(hwnd, msg, lparam),
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam, lparam);
            LRESULT(0)
        }
        super::WM_HULL_APPBAR => {
            if wparam.0 == 1 {
                place(hwnd, false, false);
            }
            LRESULT(0)
        }
        // See the dock's.
        WM_DPICHANGED if with_app(|_| ()).is_none() => {
            super::ui_call(super::place_bars);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let shell = with_app(|a| a.mode == sys::mode::Mode::Shell).unwrap_or(false);
            place(hwnd, shell, false);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_what_plays_pauses_on_its_picture_and_goes_there_on_its_name() {
        let slot = R::new(100.0, 0.0, 200.0, 30.0);
        let at = |size, vertical, x: f32| media_hits(slot, size, vertical).into_iter().find(|(r, _)| r.contains(x, 15.0)).map(|(_, h)| h);
        assert_eq!(at(Size::Medium, false, 110.0), Some(Hit::Media));
        assert_eq!(at(Size::Medium, false, 135.0), Some(Hit::MediaGo));
        assert_eq!(at(Size::Medium, false, 299.0), Some(Hit::MediaGo));
        // The large one keeps its two arrows at the end.
        assert_eq!(at(Size::Large, false, 250.0), Some(Hit::Skip(false)));
        assert_eq!(at(Size::Large, false, 280.0), Some(Hit::Skip(true)));
        assert_eq!(at(Size::Large, false, 200.0), Some(Hit::MediaGo));
        // With no name showing, the whole of it is still play and pause.
        assert_eq!(at(Size::Small, false, 290.0), Some(Hit::Media));
        assert_eq!(at(Size::Small, true, 110.0), Some(Hit::Media));
    }

    #[test]
    fn each_part_of_what_plays_lights_on_its_own() {
        let slot = R::new(100.0, 0.0, 200.0, 30.0);
        for size in [Size::Small, Size::Medium, Size::Large] {
            let parts = media_hits(slot, size, false);
            for (i, (a, x)) in parts.iter().enumerate() {
                for (b, y) in &parts[i + 1..] {
                    assert!(a.right() <= b.x || b.right() <= a.x, "{size:?}: {x:?} lies under {y:?}");
                }
            }
        }
    }

    #[test]
    fn every_shape_and_size_has_even_margins() {
        for (_, form) in config::BAR_FORMS {
            for zoom in [0.9, 1.0, 1.2] {
                for vertical in [false, true] {
                    let g = Geo::of(form, zoom, vertical);
                    let what = format!("{form:?} {zoom} {vertical}");
                    // Windows is told a whole number of DIPs, and what is drawn stays inside them.
                    let px = g.strip * zoom;
                    assert!((px - px.round()).abs() < 0.001 && g.gap + g.tall <= g.strip + 0.3, "{what}");
                    assert!(g.half * 2.0 <= g.tall, "{what}: items inside the bar");
                    // A lit item is as far from its pill's sides as from its end.
                    if !form.whole() {
                        assert_eq!(g.half * 2.0, g.tall, "{what}");
                    }
                    if form == BarForm::Floating {
                        assert_eq!(g.tall / 2.0 - g.half, g.pad, "{what}");
                    }
                    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5] {
                        let k = scale * zoom;
                        let s = g.sharp(k);
                        for line in [s.gap * k, (s.gap + s.tall) * k] {
                            assert!((line - line.round()).abs() < 0.01, "{what} at {scale}: on whole pixels");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn parts_of_a_bar_keep_off_each_other() {
        assert!(fits(300.0, 200.0, 300.0, 1000.0, 6.0));
        assert!(!fits(420.0, 200.0, 0.0, 1000.0, 6.0), "into the middle");
        assert!(!fits(0.0, 200.0, 420.0, 1000.0, 6.0));
        assert!(fits(500.0, 0.0, 400.0, 1000.0, 6.0) && !fits(600.0, 0.0, 420.0, 1000.0, 6.0), "nothing in the middle");
    }

    #[test]
    fn what_a_charge_means() {
        let _held = draw::tests::LOOK.lock();
        // Text is measured, and each test has a thread of its own.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let on_battery = |p| charge(p, Battery { percent: Some(p), charging: false, on_ac: false, left: None });
        assert_eq!([100, 21, 20, 10, 9, 0].map(on_battery), [Charge::Plenty, Charge::Plenty, Charge::Low, Charge::Low, Charge::Empty, Charge::Empty]);
        // An item of its own takes no room where there is none.
        for v in [false, true] {
            assert_eq!([Size::Small, Size::Medium].map(|s| battery_length(None, s, v, 30.0)), [0.0, 0.0]);
            assert!(battery_length(Some(62), Size::Small, v, 30.0) == 30.0 && battery_length(Some(62), Size::Medium, v, 30.0) > 40.0);
        }
        assert_eq!(item_of(Hit::Ctl("battery")), Some("battery"), "not the control centre's button");
        assert_eq!(charge(5, Battery { percent: Some(5), charging: true, on_ac: true, left: None }), Charge::Plugged);
        assert_eq!(charge(80, Battery { percent: Some(80), charging: false, on_ac: true, left: None }), Charge::Plugged, "held at a limit");
    }

    /// What items on a dock with tiles `tile` large are drawn with: `icons` in the tray, and the processor and memory told.
    fn on_dock(tile: &str, edge: Edge, two: bool, icons: usize) -> Ctx {
        let mut cfg = config::Config { dock_size: tile.into(), dock_two_rows: two, dock_edge: edge, ..Default::default() };
        cfg.dock_right = ["cpu", "memory", "tray"].map(String::from).to_vec();
        let tell = |value: &str| Tell { icon: icon::CPU, value: value.into(), full: String::new(), sub: String::new(), level: Some(0.4), warn: false, graph: Vec::new(), nothing: false };
        Ctx {
            hover: None,
            pressed: None,
            desks: (1, 0),
            dx: 0.0,
            title: String::new(),
            on_bar: (0..icons).collect(),
            more: true,
            flyout_open: false,
            arrow: 0.0,
            quick_open: false,
            page_of: None,
            notif_open: false,
            calendar_open: false,
            focus: false,
            awake: false,
            count: 0,
            vol: None,
            status: None,
            media: None,
            launcher_open: false,
            clock: String::new(),
            squeeze: 0,
            island_w: 0.0,
            island: Vec::new(),
            tray_drop: None,
            airplane: false,
            mic_off: false,
            hotspot: false,
            layout: String::new(),
            in_use: (false, false),
            limits: Vec::new(),
            on_dock: true,
            edge,
            half: cfg.tile() / 2.0 - 1.0,
            tells: vec![("cpu", tell("41%")), ("memory", tell("63%"))],
            bright: None,
            shelf: None,
            start_image: None,
            cfg: std::rc::Rc::new(cfg),
        }
    }

    /// Where everything on such a dock can be clicked, and the items' places.
    fn laid_out(cx: &Ctx) -> (Vec<(R, Hit)>, Vec<(usize, R)>) {
        let (mut hits, mut slots) = (Vec::new(), Vec::new());
        draw::tests::pixels(1.0, |c| slots = draw_row(c, &cx.cfg.dock_right, 10.0, 100.0, cx, &mut hits));
        (hits, slots)
    }

    #[test]
    fn two_rows_on_the_dock_where_there_is_room() {
        let _held = draw::tests::LOOK.lock();
        let row = |cx: &Ctx| row_width(&cx.cfg.dock_right, cx);
        for (tile, high) in [("medium", 38.0), ("large", 46.0)] {
            for edge in config::EDGES.map(|e| e.0) {
                let (one, two) = (on_dock(tile, edge, false, 5), on_dock(tile, edge, true, 5));
                assert!(row(&two) < row(&one) - 50.0, "{tile}, {edge:?}: {} then {}", row(&one), row(&two));
                let (hits, _) = laid_out(&two);
                // Everything has a place of its own, across the whole height of an item and no more.
                assert_eq!(hits.len(), 2 + 5 + 1);
                let apart = |a: &R, b: &R| a.right() <= b.x + 0.01 || b.right() <= a.x + 0.01 || a.bottom() <= b.y + 0.01 || b.bottom() <= a.y + 0.01;
                for (i, (r, h)) in hits.iter().enumerate() {
                    assert!(hits[..i].iter().all(|(o, _)| apart(o, r)), "{tile}, {edge:?}: {h:?} lies over another");
                    let (a, b, along) = if edge.vertical() { (r.x, r.right(), r.bottom()) } else { (r.y, r.bottom(), r.right()) };
                    assert!(a >= 100.0 - high / 2.0 - 0.01 && b <= 100.0 + high / 2.0 + 0.01 && along <= 10.0 + row(&two) + 0.01, "{tile}, {edge:?}: {h:?} at {r:?}");
                }
                // Three icons in the first row, two in the second, in their order.
                let cell = |i: usize| hits.iter().find(|h| h.1 == Hit::Tray(i)).unwrap().0;
                let v = |r: R| if edge.vertical() { r.x } else { r.y };
                let u = |r: R| if edge.vertical() { r.y } else { r.x };
                assert!(v(cell(0)) == v(cell(2)) && v(cell(3)) > v(cell(0)) && v(cell(3)) == v(cell(4)) && u(cell(3)) == u(cell(0)) && u(cell(1)) > u(cell(0)));
            }
        }
        // Small tiles have no room, and off is off.
        assert_eq!(row(&on_dock("small", Edge::Bottom, true, 5)), row(&on_dock("small", Edge::Bottom, false, 5)));
        // One icon alone is as large as ever.
        assert_eq!(on_dock("medium", Edge::Bottom, true, 1).grid(), on_dock("medium", Edge::Bottom, false, 1).grid());
    }

    #[test]
    fn the_processor_stands_over_the_memory() {
        let _held = draw::tests::LOOK.lock();
        let (hits, slots) = laid_out(&on_dock("medium", Edge::Bottom, true, 0));
        let of = |id| hits.iter().find(|h| h.1 == Hit::Extra(id)).unwrap().0;
        let (cpu, memory) = (of("cpu"), of("memory"));
        assert!(cpu.bottom() == memory.y && cpu.x == memory.x && cpu.w == memory.w && cpu.h == 19.0, "{cpu:?} {memory:?}");
        assert_eq!(slots[..2], [(0, cpu), (1, memory)], "a drop finds both");
        // At a side they are one after the other, as ever.
        let (hits, _) = laid_out(&on_dock("medium", Edge::Left, true, 0));
        assert!(hits[1].0.y >= hits[0].0.bottom());

        let items = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let all = [40.0; 4];
        assert_eq!(in_columns(&items(&["bell", "memory", "cpu", "clock"]), &all, true), [(0, None), (1, Some(2)), (3, None)], "in the order they have");
        assert_eq!(in_columns(&items(&["cpu", "bell", "memory", "cpu"]), &all, true), [(0, None), (1, None), (2, Some(3))]);
        assert_eq!(in_columns(&items(&["cpu", "awake", "memory", "tray"]), &[40.0, 0.0, 40.0, 0.0], true), [(0, Some(2))], "what does not show is not between them");
        assert_eq!(in_columns(&items(&["cpu", "gpu", "memory"]), &all, true), [(0, Some(1)), (2, None)], "the graphics card too, two at a time");
        assert_eq!(in_columns(&items(&["cpu", "memory"]), &all, false), [(0, None), (1, None)]);
    }

    #[test]
    fn a_dragged_icon_finds_its_place_in_both_rows() {
        let _held = draw::tests::LOOK.lock();
        for edge in [Edge::Bottom, Edge::Right] {
            let v = edge.vertical();
            let cx = on_dock("medium", edge, true, 5);
            let (hits, _) = laid_out(&cx);
            let rects: Vec<RECT> = hits.iter().filter(|h| matches!(h.1, Hit::Tray(_))).map(|(r, _)| gdi::rect(r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32)).collect();
            let per = first_row(&rects, v);
            assert_eq!(per, 3, "{edge:?}");
            // Just before the middle of an icon is in front of it, just after is behind it.
            let near = |i: usize, d: i32| {
                let m = ((rects[i].left + rects[i].right) / 2, (rects[i].top + rects[i].bottom) / 2);
                place_among(&rects, if v { (m.0, m.1 + d) } else { (m.0 + d, m.1) }, v, per)
            };
            assert_eq!([near(0, -4), near(0, 4), near(2, -4), near(2, 4)], [0, 1, 2, 3], "{edge:?}");
            assert_eq!([near(3, -4), near(3, 4), near(4, 4)], [3, 4, 5], "{edge:?}");
        }
        let (a, b) = (gdi::rect(0, 0, 28, 38), gdi::rect(28, 0, 56, 38));
        assert_eq!([first_row(&[a, b], false), first_row(&[], false)], [2, 0], "one row holds them all");
        // The mark for the place after the last is behind it, in its row.
        for (n, last) in [(5, (1, 2)), (6, (1, 3)), (2, (1, 1))] {
            assert_eq!(Grid::of(n, Some(19.0)).place(n), last, "{n} icons");
        }
    }

    #[test]
    fn the_volume_says_where_it_plays() {
        let v = |muted| Some(sys::audio::Volume { level: 0.4, muted });
        assert_eq!(volume_said(v(false), Some("Headphones (USB)")), "Volume 40%\nHeadphones (USB)");
        assert_eq!(volume_said(v(true), Some("Headphones (USB)")), "Volume: muted\nHeadphones (USB)");
        assert_eq!(volume_said(v(false), None), "Volume 40%", "its name is not known");
        assert_eq!(volume_said(None, None), "No sound output");
    }

    #[test]
    fn a_dragged_icon_goes_between_two() {
        // Two rows of three, 10 pixels each.
        let r: Vec<RECT> = (0..5).map(|i| gdi::rect(i % 3 * 10, i / 3 * 10, i % 3 * 10 + 10, i / 3 * 10 + 10)).collect();
        assert_eq!(place_among(&r, (2, 5), false, 3), 0);
        assert_eq!(place_among(&r, (8, 5), false, 3), 1);
        assert_eq!(place_among(&r, (99, 5), false, 3), 3, "the end of the first row");
        assert_eq!(place_among(&r, (12, 15), false, 3), 4);
        assert_eq!(place_among(&r, (99, 99), false, 3), 5);
        assert_eq!(place_among(&[], (5, 5), false, 3), 0);
        // Along one bar, however far from it the pointer is.
        let col: Vec<RECT> = (0..3).map(|i| gdi::rect(0, i * 10, 10, i * 10 + 10)).collect();
        assert_eq!(place_among(&col, (50, 12), true, usize::MAX / 2), 1);
        assert_eq!(place_among(&col, (50, 99), true, usize::MAX / 2), 3);
    }
}
