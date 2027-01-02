//! The dock: a floating glass strip on one edge of the screen (the bottom, unless the settings say otherwise).
//!
//!   ( far left )            ( items | [start] | [app] [app] [app] ... | items )            ( far right )
//!
//! Its parts float on their own (islands) or share one bar along the edge, as the top bar's do, and the apps sit at its
//! start, centre or end. Everything is laid out along the edge (`u`) and in from it (`v`), then mapped onto the screen, so
//! the four edges are one piece of code.
//!
//! Pinned apps first (each with its open windows in its place), then one tile per other open window, with its program's
//! icon; a dot marks the window in front, a badge counts an app's unread notifications. It is also the UI thread's main
//! window: it receives the shell hook (`SHELLHOOK`), the keyboard layer's posts, the tray host's change notices, worker mail,
//! and the timers. (Its class keeps the name `HullTaskbar`, which the self-tests and the probe look for.)

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::anim::{self, Curve, Tween};
use super::autohide::Reveal;
use super::draw::{self, Canvas, R, Surface, icon, theme};
use super::config::Edge;
use super::{App, Mail, gdi, with_app};
use crate::sys::{self, tasks::{Picture, Task}, tray};
use crate::util;

pub const TIMER_TICK: usize = 1;
pub const TIMER_QUIT: usize = 2;
pub const TIMER_TASKS: usize = 3;
/// Once, after the screens changed.
const TIMER_PLACE: usize = 4;

/// How thick the dock's strip is, in DIPs: the tiles plus the pill's padding and a margin (60 for medium tiles).
pub fn thickness() -> f32 {
    let c = super::config::get();
    c.tile() + if c.dock_is_bar() { 12.0 } else { 20.0 }
}

/// How far in from the screen's edge the dock's picture reaches.
pub fn visible_thickness() -> f32 {
    let c = super::config::get();
    c.tile() + 12.0 + outer_gap(&c)
}

/// One of the dock's islands. Without a shadow, as the top bar's are: the dock's window ends 3 past it, where the room for other
/// windows begins, and would cut it.
fn dock_panel(c: &mut draw::Canvas, r: R) {
    // What is lit on it lies 6 further in, and its corners go with these (`draw::dock_round`).
    c.panel_bare(r.x, r.y, r.w, r.h, draw::dock_island(r.w, r.h));
}

/// The start button in `sr`: Windows' four panes, a search glass, Hull's logo or the user's picture. On the dock (`tile`) it is
/// a tile like the apps'; on the top bar it is a picture among the items, lit by the bar as they are.
pub fn draw_start(c: &mut Canvas, sr: R, kind: &str, img: Option<&std::sync::Arc<sys::image::Image>>, open: bool, hover: bool, tile: bool) {
    let s_on = open || hover;
    let col = if s_on { theme::text() } else { theme::text_2() };
    if !tile {
        // As large as the tray's pictures, and the icons as the other items' are: open, the bar lights what is behind them.
        let sq = R::new(sr.cx() - 8.0, sr.cy() - 8.0, 16.0, 16.0);
        match (kind, img) {
            ("hull", _) => c.keel(sq, theme::icon()),
            ("image", Some(img)) => c.image(img, sq, if img.shaped() { 0.0 } else { sq.w * draw::LOGO_CORNER }, 1.0),
            ("search", _) => c.icon(icon::SEARCH, sr.cx(), sr.cy(), 15.0, col, 1.8),
            _ => c.icon(icon::WINDOWS, sr.cx(), sr.cy(), 15.0, col, 1.8),
        }
        return;
    }
    let g = (sr.w * 0.5).round();
    // Hull's logo and the user's picture fill the whole tile; open or hovered, a lighter wash.
    let full = |c: &mut Canvas| {
        if s_on {
            c.rrect(sr.x, sr.y, sr.w, sr.h, sr.w * draw::LOGO_CORNER, theme::text().alpha(if open { 0.18 } else { 0.09 }));
        }
    };
    match (kind, img) {
        ("hull", _) => {
            c.keel(sr, theme::icon());
            full(c);
        }
        ("image", Some(img)) => {
            c.image(img, sr, if img.shaped() { 0.0 } else { sr.w * draw::LOGO_CORNER }, 1.0);
            full(c);
        }
        (b, _) => {
            c.rrect(sr.x, sr.y, sr.w, sr.h, draw::dock_round(sr.w), if open { theme::fill_sel().alpha(OPEN) } else if s_on { theme::fill_hover() } else { theme::fill() });
            if b == "search" {
                c.icon(icon::SEARCH, sr.cx(), sr.cy(), g, col, 1.8);
            } else {
                c.icon(icon::WINDOWS, sr.cx(), sr.cy(), g * 1.1, if open { theme::accent() } else { col }, 1.8);
            }
        }
    }
}

/// How long a tile takes to dim or to brighten: as long as its light takes to go.
const DIM_MS: u32 = 200;

/// How much of a tile's picture shows, dimmed this far (0 to 1). Pure.
fn dimmed(by: f32) -> f32 {
    1.0 - 0.45 * by.clamp(0.0, 1.0)
}

/// Between the dock and the screen's edge.
fn outer_gap(c: &super::config::Config) -> f32 {
    if c.dock_is_bar() { 0.0 } else { 5.0 }
}

/// A rectangle `lu` long at `u` along the dock and `lv` thick, `v` in from the screen's edge, on a window `total` thick.
/// Pure.
fn map(edge: Edge, total: f32, u: f32, v: f32, lu: f32, lv: f32) -> R {
    match edge {
        Edge::Bottom => R::new(u, total - v - lv, lu, lv),
        Edge::Top => R::new(u, v, lu, lv),
        Edge::Left => R::new(v, u, lv, lu),
        Edge::Right => R::new(total - v - lv, u, lv, lu),
    }
}

/// What is meant at (`x`, `y`): what lies there, else what is in line with it towards the screen's edge, so that the pointer
/// can be pushed against that. Of several in line, the one nearest to the edge. Pure.
fn hit_in(hits: &[(R, Hit)], edge: Edge, x: f32, y: f32) -> Option<Hit> {
    if let Some((_, h)) = hits.iter().find(|(r, _)| r.contains(x, y)) {
        return Some(*h);
    }
    let past = |r: &R| match edge {
        Edge::Bottom => y - r.bottom(),
        Edge::Top => r.y - y,
        Edge::Left => r.x - x,
        Edge::Right => x - r.right(),
    };
    let in_line = |r: &R| if edge.vertical() { y >= r.y && y < r.bottom() } else { x >= r.x && x < r.right() };
    hits.iter().filter(|(r, _)| in_line(r) && past(r) >= 0.0).min_by(|a, b| past(&a.0).total_cmp(&past(&b.0))).map(|(_, h)| *h)
}

/// Lets the pointer press what is on an island (from `u`, `lu` long) at the very edge of the screen: Windows gives a click on
/// a pixel with nothing drawn on it to the window below, so there is a trace of black, too faint to see. Drawn before the
/// island, and up to the middle of it (its corners are round); a little past the screen, so that its last pixel is whole.
fn to_the_edge(c: &mut Canvas, edge: Edge, total: f32, u: f32, lu: f32, middle: f32) {
    let r = map(edge, total, u, -2.0, lu, middle + 2.0);
    c.rect(r.x, r.y, r.w, r.h, theme::BLACK.alpha(1.0 / 255.0));
}

/// Between two parts of the dock: enough more than between tiles that they read as two, with no line.
const PART_GAP: f32 = 16.0;

/// Lays parts of the given lengths in a row, [`PART_GAP`] between those that show: each one's start, and the whole length.
/// Pure.
fn parts<const N: usize>(ws: [f32; N]) -> ([f32; N], f32) {
    let mut at = [0.0; N];
    let mut u = 0.0;
    for (i, w) in ws.iter().enumerate() {
        if *w <= 0.0 {
            at[i] = u;
            continue;
        }
        if u > 0.0 {
            u += PART_GAP;
        }
        at[i] = u;
        u += w;
    }
    (at, u)
}
const GAP: f32 = 6.0;
/// How much brighter than what is only chosen a tile is whose menu or panel is open.
const OPEN: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Search,
    Task(HWND),
    /// A pinned app with no window open (index into `[dock] pinned`).
    Pin(usize),
    /// Where dragged files wait (see `shelf`).
    Shelf,
    /// One of the top bar's items, at the dock's ends.
    Item(super::topbar::Hit),
}

/// A tile's key in per-tile maps (lift, badges). Pure.
fn tile_key(h: Hit) -> isize {
    match h {
        Hit::Task(w) => w.0 as isize,
        Hit::Pin(i) => -(i as isize) - 2,
        Hit::Search => -1,
        Hit::Shelf => -998,
        Hit::Item(_) => -999,
    }
}

/// One tile on the dock: what it is, the first of its windows (none for a pinned app not running), all of them, and the pin
/// it belongs to. `hit` names the first.
#[derive(Clone)]
pub struct Tile {
    pub hit: Hit,
    pub task: Option<Task>,
    pub windows: Vec<Task>,
    pub pin: Option<usize>,
}

impl Tile {
    /// Whether this is the tile meant: a dock that shows one screen's windows may name it by another of them.
    fn is(&self, h: Hit) -> bool {
        self.hit == h || matches!(h, Hit::Task(w) if self.windows.iter().any(|t| t.hwnd == w))
    }
}

/// Whether the settings keep this window off the dock: it is minimized, and those are hidden.
fn hidden(t: &Task) -> bool {
    t.minimized && super::config::get().dock_hide_minimized
}

/// Whether the dock has any window to show.
pub fn any_window(tb: &Taskbar) -> bool {
    tb.tasks.iter().any(|t| !hidden(t))
}

/// The dock's tiles in order, for the windows `keep` allows, without the minimized ones when the settings hide them.
fn tiles(tb: &Taskbar, pins: &[String], keep: impl Fn(&Task) -> bool) -> Vec<Tile> {
    all_tiles(tb, pins, |t| !hidden(t) && keep(t))
}

/// As `tiles`, with the minimized windows whatever the settings say (pinned apps not running show on every dock).
fn all_tiles(tb: &Taskbar, pins: &[String], keep: impl Fn(&Task) -> bool) -> Vec<Tile> {
    let slots = |s| if super::config::get().dock_separate_windows { super::pins::apart(s) } else { s };
    laid(tb, pins, keep, slots)
}

/// One tile for each app, also where every window has its own: its first window's.
fn apps(tb: &Taskbar, pins: &[String], keep: impl Fn(&Task) -> bool) -> Vec<Tile> {
    laid(tb, pins, keep, |s| s)
}

fn laid(tb: &Taskbar, pins: &[String], keep: impl Fn(&Task) -> bool, slots: impl Fn(Vec<super::pins::Slot>) -> Vec<super::pins::Slot>) -> Vec<Tile> {
    let windows: Vec<&Task> = tb.tasks.iter().filter(|t| keep(t)).collect();
    let of: Vec<(Option<usize>, Option<String>)> = windows
        .iter()
        .map(|t| {
            let id = tb.app_ids.get(&(t.hwnd.0 as isize)).and_then(|i| i.as_deref());
            (super::pins::pin_of(pins, t, id), super::pins::app_of(t.exe.as_deref(), id))
        })
        .collect();
    slots(super::pins::arrange(pins.len(), &of))
        .into_iter()
        .map(|slot| match slot {
            super::pins::Slot::Pin(i) => Tile { hit: Hit::Pin(i), task: None, windows: Vec::new(), pin: Some(i) },
            super::pins::Slot::Windows(w) => {
                let first = windows[w[0]];
                Tile { hit: Hit::Task(first.hwnd), task: Some(first.clone()), windows: w.iter().map(|j| windows[*j].clone()).collect(), pin: of[w[0]].0 }
            }
        })
        .collect()
}

/// One screen's dock: its window, picture and what the pointer is doing there. The main screen's is `views[0]`.
pub struct DockView {
    pub hwnd: HWND,
    /// Its screen, in pixels.
    pub monitor: RECT,
    hits: Vec<(R, Hit)>,
    pub hover: Option<Hit>,
    pressed: Option<Hit>,
    lift: HashMap<isize, Tween>,
    /// How far each tile is dimmed, its app's windows all minimized (0 to 1): it goes there over a moment.
    dim: HashMap<isize, Tween>,
    pub surf: Surface,
    hidden_for_fullscreen: bool,
    /// Its strip on the screen while it shows, and its window's corner then (higher, with room for tiles to grow), in pixels.
    pub rest: RECT,
    corner: (i32, i32),
    /// The pointer over the dock (DIPs along it), for magnification; how much it is magnifying now; where it last was.
    mouse_x: Option<f32>,
    mag: Tween,
    last_x: f32,
    /// A tile being dragged to a new place: the tile, where the press began (pixels along), the pointer now (DIPs along),
    /// moved far enough to count.
    drag: Option<(Hit, i32, f32, bool)>,
    /// The tile the dragged one would land in front of (none: at the end), and the one it would land behind.
    drop_before: Option<Hit>,
    drop_after: Option<Hit>,
    /// Whether it is out, when it hides; and whether it was drawn since it slid away (false makes it be drawn again).
    pub reveal: Reveal,
    away: bool,
    /// The items on it: (zone 3 to 6, place in the zone, rectangle); and the apps' pill (DIPs; empty when there is none).
    slots: Vec<(usize, usize, R)>,
    pill: R,
    glide: Glide,
}

/// The dock's parts gliding to their places when those change: an app opens or closes, a tile is dragged past another.
#[derive(Default)]
struct Glide {
    /// What was laid out, in its order: only when that changes does anything glide (a tile the pointer makes grow pushes the
    /// others along at once).
    laid: Vec<isize>,
    /// How far each part still is from its place, and where it was drawn last (DIPs along the dock).
    off: HashMap<isize, Tween>,
    at: HashMap<isize, f32>,
    /// How much there is of a tile that has just come.
    come: HashMap<isize, Tween>,
}

/// The parts that are no tiles, by numbers no window has.
const PILL_START: isize = -1001;
const PILL_END: isize = -1002;
const START: isize = -1003;
const LEFT: isize = -1004;
const RIGHT: isize = -1005;

/// What each tile is to the glide. Of a pin's several tiles (one for every window) the first is the pin's.
fn glide_keys(shown: &[Tile], pins: &[String]) -> Vec<isize> {
    let first = |i: usize| i == 0 || shown[i].pin.is_none() || shown[i - 1].pin != shown[i].pin;
    shown.iter().enumerate().map(|(i, t)| if first(i) { glide_key(t, pins) } else { tile_key(t.hit) }).collect()
}

/// What a tile is to the glide: its pin, by name (starting its app, or another order of the pins, does not make it another
/// tile), or its window.
fn glide_key(t: &Tile, pins: &[String]) -> isize {
    use std::hash::{Hash, Hasher};
    match t.pin.and_then(|i| pins.get(i)) {
        Some(p) => {
            let mut h = std::hash::DefaultHasher::new();
            p.hash(&mut h);
            // Never one of the numbers above, or a window's.
            -((h.finish() >> 2) as isize) - 10_000
        }
        None => tile_key(t.hit),
    }
}

impl DockView {
    /// Whether its apps were drawn before: what shows for the first time is in its place.
    fn pill_seen(&self) -> bool {
        self.pill.w > 0.0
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

impl Glide {
    /// The parts and their places now. After another order each starts from where it was seen.
    fn lay(&mut self, parts: &[(isize, f32)], order: Vec<isize>, still: bool) {
        let first = self.at.is_empty();
        if self.laid != order {
            for (k, u) in parts {
                match self.at.get(k) {
                    Some(was) if !still && (was - u).abs() > 0.5 => {
                        let t = self.off.entry(*k).or_insert_with(|| Tween::new(0.0));
                        t.shift(was - u);
                        t.to(0.0, 380, Curve::Settle);
                    }
                    Some(_) => _ = self.off.remove(k),
                    None if !first && !still && order.contains(k) => {
                        let mut t = Tween::new(0.0);
                        t.to(1.0, 360, Curve::Settle);
                        self.come.insert(*k, t);
                    }
                    None => {}
                }
            }
            self.laid = order;
        }
        self.off.retain(|k, t| !t.done() && parts.iter().any(|p| p.0 == *k));
        self.come.retain(|_, t| !t.done());
        self.at = parts.iter().map(|(k, u)| (*k, u + self.off(*k))).collect();
    }

    fn off(&self, k: isize) -> f32 {
        self.off.get(&k).map_or(0.0, Tween::value)
    }

    fn come(&self, k: isize) -> f32 {
        self.come.get(&k).map_or(1.0, Tween::value)
    }

    fn moving(&self) -> bool {
        !self.off.is_empty() || !self.come.is_empty()
    }
}

impl DockView {
    fn new(hwnd: HWND, monitor: RECT) -> DockView {
        DockView {
            hwnd,
            monitor,
            hits: Vec::new(),
            hover: None,
            pressed: None,
            lift: HashMap::new(),
            dim: HashMap::new(),
            surf: Surface::new(hwnd),
            hidden_for_fullscreen: false,
            rest: RECT::default(),
            corner: (0, 0),
            mouse_x: None,
            mag: Tween::new(0.0),
            last_x: 0.0,
            drag: None,
            drop_before: None,
            drop_after: None,
            reveal: Reveal::new(),
            away: false,
            slots: Vec::new(),
            pill: R::default(),
            glide: Glide::default(),
        }
    }
}

pub struct Taskbar {
    /// The main screen's dock window (also the UI thread's main window).
    pub hwnd: HWND,
    pub shell: bool,
    pub tasks: Vec<Task>,
    /// The screen each of them was on when they were last read, while each dock shows only its own screen's; else empty.
    places: Vec<RECT>,
    /// One per screen with a dock; the main one first.
    pub views: Vec<DockView>,
    /// Small icons (Alt+Tab fallback) and large pictures (the tiles), per window.
    pub icons: HashMap<isize, Option<Picture>>,
    pub pics: HashMap<isize, Option<Picture>>,
    pub shellhook_msg: u32,
    pub taskbar_created_msg: u32,
    pub volume: Option<sys::audio::Volume>,
    /// What Windows calls the output that is used.
    pub output: Option<String>,
    pub brightness: Option<u8>,
    pub status: Option<super::quick::Snapshot>,
    pub toast_count: usize,
    /// The custom start-button picture (path it came from, picture).
    pub start_image: Option<(String, std::sync::Arc<sys::image::Image>)>,
    /// Windows whose pictures are being fetched, and whether those without one are to be asked again.
    asking: std::collections::HashSet<isize>,
    ask_again: bool,
    /// Each window's app ID (pins of Store apps, and notifications, are matched by it).
    pub app_ids: HashMap<isize, Option<String>>,
    /// Pinned apps' logos, by pin.
    pub pin_pics: HashMap<String, Option<Picture>>,
    /// Pins whose logo is on its way.
    asking_pins: std::collections::HashSet<String>,
    /// Unread notifications per tile (by `tile_key`), shown as a badge.
    pub badges: HashMap<isize, usize>,
    /// Windows that ask to be looked at (they flash), until they come to the front.
    wants: std::collections::HashSet<isize>,
    /// The tile whose menu is open (its dock, the tile): drawn lit while it is.
    pub menu_for: Option<(HWND, Hit)>,
}

/// How much a tile grows at `d` DIPs from the pointer, for a dock of `tile`-sized tiles: 0 to 1. Pure.
pub fn magnify_at(d: f32, tile: f32) -> f32 {
    let s = tile * 1.5;
    (-(d / s) * (d / s)).exp()
}

/// Where a tile dragged to `x` lands among the other tiles' rest centres. Pure.
pub fn landing(centres: &[f32], x: f32) -> usize {
    centres.iter().filter(|c| **c < x).count()
}

impl Taskbar {
    pub fn create(shell: bool) -> Taskbar {
        let class = gdi::register_class("HullTaskbar", Some(proc_));
        // Never in front: refusing the focus press by press (`MA_NOACTIVATE`) is not enough. Windows still takes it from the
        // window in use while the button is down, so a click could not tell whose window that was.
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        unsafe {
            // A real title, recognisable in Spy++ and the probe, while staying out of Alt+Tab.
            let _ = SetWindowTextW(hwnd, w!("Hull taskbar"));
        }
        let shellhook_msg = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        Taskbar {
            hwnd,
            shell,
            tasks: Vec::new(),
            places: Vec::new(),
            views: vec![DockView::new(hwnd, gdi::screen())],
            icons: HashMap::new(),
            pics: HashMap::new(),
            shellhook_msg,
            taskbar_created_msg,
            volume: None,
            output: None,
            brightness: None,
            status: None,
            toast_count: 0,
            start_image: None,
            asking: Default::default(),
            ask_again: false,
            app_ids: HashMap::new(),
            pin_pics: HashMap::new(),
            asking_pins: Default::default(),
            badges: HashMap::new(),
            wants: Default::default(),
            menu_for: None,
        }
    }

    /// What is slid away is drawn again too, where it belongs now.
    pub fn draw_hidden(&mut self) {
        self.views.iter_mut().for_each(|v| v.away = false);
    }

    fn view(&mut self, hwnd: HWND) -> Option<&mut DockView> {
        self.views.iter_mut().find(|v| v.hwnd == hwnd)
    }
}

/// Makes the docks for the other screens (or takes them away) so there is one on each screen when the settings ask for
/// it, and only the main one otherwise. Called at start, when screens come and go, and when the setting changes.
pub fn sync_screens() {
    let c = super::config::get();
    let want: Vec<RECT> = if c.dock_all_monitors { gdi::monitors().into_iter().skip(1).collect() } else { Vec::new() };
    let (gone, keep) = with_app(|a| {
        let tb = &mut a.taskbar;
        tb.views[0].monitor = gdi::screen();
        let extra: Vec<DockView> = tb.views.drain(1..).collect();
        let (keep, gone): (Vec<DockView>, Vec<DockView>) = extra.into_iter().partition(|v| want.iter().any(|m| same(m, &v.monitor)));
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
    let class = gdi::register_class("HullDockView", Some(view_proc));
    for m in want.iter().filter(|m| !keep.iter().any(|k| same(k, m))) {
        let h = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        unsafe {
            let _ = SetWindowTextW(h, w!("Hull dock"));
        }
        with_app(|a| {
            let mut v = DockView::new(h, *m);
            v.reveal = Reveal::beside(&a.taskbar.views[0].reveal);
            a.taskbar.views.push(v);
        });
        super::drop::register(h);
    }
    let shell = with_app(|a| a.taskbar.shell).unwrap_or(false);
    let extra: Vec<HWND> = with_app(|a| a.taskbar.views.iter().skip(1).map(|v| v.hwnd).collect()).unwrap_or_default();
    for h in extra {
        place(h, shell, true);
    }
}

pub fn same(a: &RECT, b: &RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// Places the taskbar, hooks it to the shell and starts its timers.
pub fn start(hwnd: HWND) {
    let shell = with_app(|a| a.taskbar.shell).unwrap_or(false);
    place(hwnd, shell, true);
    unsafe {
        let _ = RegisterShellHookWindow(hwnd);
        let _ = SetTimer(Some(hwnd), TIMER_TICK, 1000, None);
    }
    refresh_tasks();
    super::quick::refresh_async();
    super::quick::follow_status();
}

pub fn place(hwnd: HWND, shell: bool, first: bool) {
    let edge = super::config::get().dock_edge;
    let main = with_app(|a| a.taskbar.hwnd == hwnd).unwrap_or(true);
    let s = if main { gdi::screen() } else { with_app(|a| a.taskbar.view(hwnd).map(|v| v.monitor)).flatten().unwrap_or_else(gdi::screen) };
    // By its screen's scaling: a new one is not there yet.
    let t = gdi::px_on(&s, thickness() as i32);
    let s = super::beside_other(s, true);
    let strip = sys::appbar::strip(s, edge, t);
    let rc = if shell {
        // Nobody answers appbar messages without Explorer: take the strip and set the work area ourselves (the main
        // screen's; another screen's dock floats).
        strip
    } else if !super::config::get().dock_reserves() {
        // Auto-hidden, floating over windows, or empty: the strip goes back to them.
        sys::appbar::unregister(hwnd);
        strip
    } else if first {
        sys::appbar::register_on(hwnd, edge, t, super::WM_HULL_APPBAR, s)
    } else {
        sys::appbar::place_on(hwnd, edge, t, super::WM_HULL_APPBAR, s)
    };
    let covered = put(hwnd, rc, shell && main);
    if !shell && main {
        super::beside_work_area();
    }
    gdi::invalidate(hwnd);
    // Under a full-screen app it stays hidden: `set_fullscreen` brings it back.
    if !covered {
        draw::show(hwnd, true, false);
    }
}

/// The main dock is there at once, drawn, before Explorer is asked for its strip: that can take Explorer seconds.
pub fn first_look(hwnd: HWND) {
    refresh_tasks();
    let strip = sys::appbar::strip(super::beside_other(gdi::screen(), true), super::config::get().dock_edge, gdi::px(hwnd, thickness() as i32));
    if !put(hwnd, strip, false) {
        with_app(render);
        draw::show(hwnd, true, false);
    }
}

/// Moves a dock to its strip. Whether a full-screen app covers it.
fn put(hwnd: HWND, rc: RECT, work_area: bool) -> bool {
    let edge = super::config::get().dock_edge;
    let t = if edge.vertical() { rc.right - rc.left } else { rc.bottom - rc.top };
    // Hidden, it stays past its edge, and is drawn again: nothing else would take it off the screen (a bar with nothing on it
    // has no edge to touch).
    let (to, covered) = with_app(|a| {
        let main = a.taskbar.hwnd == hwnd;
        a.taskbar.view(hwnd).map_or((rc, false), |v| {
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

/// The main screen's dock's strip while it shows, in pixels.
pub fn rest(a: &App) -> RECT {
    a.taskbar.views[0].rest
}

/// The inner side of what a dock draws, in pixels: (edge, line, screen). See `screens::Anchor`.
pub fn inner_line(hwnd: HWND) -> (Edge, i32, RECT) {
    let edge = super::config::get().dock_edge;
    let (rest, scale, screen) = with_app(|a| a.taskbar.view(hwnd).map(|v| (v.rest, v.surf.scale, v.monitor))).flatten().unwrap_or((RECT::default(), 1.0, gdi::screen()));
    (edge, super::topbar::line_of(rest, edge, (visible_thickness() * scale) as i32), screen)
}

/// The inner side of the dock on `s`, or of the main screen's where that one has none.
pub fn line_on(s: &RECT) -> Option<(Edge, i32, RECT)> {
    let h = with_app(|a| a.taskbar.views.iter().find(|v| same(&v.monitor, s)).map_or(a.taskbar.hwnd, |v| v.hwnd))?;
    Some(inner_line(h))
}

/// Where an item (or "start", or "shelf") is on the dock of screen `s` (the main screen's when that one has none), while the dock
/// shows: the dock's window, and the item in pixels.
pub fn item_rect(item: &str, s: &RECT) -> Option<(HWND, RECT)> {
    let cfg = super::config::get();
    with_app(|a| {
        let views = &a.taskbar.views;
        let v = views.iter().find(|v| same(&v.monitor, s)).or(views.first())?;
        let r = if matches!(item, "start" | "shelf") && cfg.zone_of(item).is_none() {
            let want = if item == "start" { Hit::Search } else { Hit::Shelf };
            v.hits.iter().find(|(_, h)| *h == want)?.0
        } else {
            v.slots.iter().find(|(z, k, _)| cfg.zone(*z).get(*k).is_some_and(|i| i == item))?.2
        };
        Some((v.hwnd, to_screen(v, r)))
    })
    .flatten()
}

/// Whether a screen point is on a dock.
pub fn over_dock(a: &App, pt: (i32, i32)) -> bool {
    a.taskbar.views.iter().any(|v| super::topbar::over(&v.rest, pt, 6))
}

/// A rectangle of a dock in screen pixels, where it is while the dock shows.
fn to_screen(v: &DockView, r: R) -> RECT {
    RECT { left: v.corner.0 + v.surf.px(r.x), top: v.corner.1 + v.surf.px(r.y), right: v.corner.0 + v.surf.px(r.right()), bottom: v.corner.1 + v.surf.px(r.bottom()) }
}

/// Loads the custom start-button picture on a worker when the settings name one.
pub fn load_start_image(c: &super::config::Config) {
    let path = c.start_image.clone();
    let have = with_app(|a| a.taskbar.start_image.as_ref().map(|(p, _)| p.clone())).flatten();
    if c.start_button != "image" || path.is_empty() || have.as_deref() == Some(path.as_str()) {
        return;
    }
    super::spawn("hull-start-image", move || {
        let img = sys::image::from_file(&path, 128);
        super::post_mail(Mail::StartImage(path, img));
    });
}

/// Reads the task windows again (debounced: the shell hook can fire many times in a burst).
pub fn refresh_tasks_soon() {
    if let Some(h) = with_app(|a| a.taskbar.hwnd) {
        unsafe {
            let _ = SetTimer(Some(h), TIMER_TASKS, 60, None);
        }
    }
}

/// The first task button's window, for the self-test (Win+1).
pub static FIRST_TASK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

thread_local! {
    static LAST_FG: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// The pictures of these windows Hull does not have yet are fetched (Alt+Tab lists some before the dock does).
pub fn want_pictures(list: &[Task]) {
    let ask: Vec<_> = with_app(|a| {
        let tb = &mut a.taskbar;
        list.iter().map(|t| (t.hwnd.0 as isize, t.exe.clone())).filter(|(k, _)| !tb.pics.contains_key(k) && tb.asking.insert(*k)).collect()
    })
    .unwrap_or_default();
    if !ask.is_empty() {
        fetch_pictures(ask);
    }
}

/// The pictures of windows (the small icon, the large one), fetched on a thread of its own: a window that has just opened is
/// busy, and answers late. Nothing must wait for it.
fn fetch_pictures(of: Vec<(isize, Option<String>)>) {
    let _ = std::thread::Builder::new().name("hull-pictures".into()).spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for (k, exe) in of {
            let h = HWND(k as *mut _);
            let got = (k, sys::tasks::small_icon(h, exe.as_deref()), sys::tasks::big_picture(h, exe.as_deref()));
            super::ui_call(move || {
                let (k, icon, pic) = got;
                with_app(|a| {
                    a.taskbar.asking.remove(&k);
                    let switching = gdi::visible(a.switcher.hwnd) && a.switcher.items.iter().any(|t| t.hwnd.0 as isize == k);
                    if switching || a.taskbar.tasks.iter().any(|t| t.hwnd.0 as isize == k) {
                        let some = pic.is_some();
                        a.taskbar.icons.insert(k, icon);
                        let was = a.taskbar.pics.insert(k, pic);
                        if some || was.is_none() {
                            gdi::invalidate(a.taskbar.hwnd);
                            if switching {
                                a.switcher.stale = true;
                                gdi::invalidate(a.switcher.hwnd);
                            }
                        }
                    }
                });
            });
        }
    });
}

/// Whether the dock looks the same with these windows as with those. Pure.
fn same_tiles(old: &[Task], new: &[Task]) -> bool {
    old.len() == new.len() && old.iter().zip(new).all(|(o, n)| o.hwnd == n.hwnd && o.minimized == n.minimized)
}

/// Whether each dock shows only the windows on its own screen.
fn each_its_own() -> bool {
    let c = super::config::get();
    c.dock_all_monitors && c.dock_windows == "here"
}

/// The same for the docks of several screens, with the screen each window is on (empty: every dock shows them all). Pure.
fn same_docks(old: (&[Task], &[RECT]), new: (&[Task], &[RECT])) -> bool {
    same_tiles(old.0, new.0) && old.1 == new.1
}

/// A window was let go of, or went to another screen: its tile goes to that screen's dock.
pub fn window_moved() {
    if each_its_own() {
        refresh_tasks_soon();
    }
}

pub fn refresh_tasks() {
    let mut list = sys::tasks::list();
    let mut ask: Vec<(isize, Option<String>)> = Vec::new();
    with_app(|a| {
        // Keep the order buttons already have; new windows go at the end (as Windows' taskbar does).
        let old: Vec<HWND> = a.taskbar.tasks.iter().map(|t| t.hwnd).collect();
        list.sort_by_key(|t| old.iter().position(|h| *h == t.hwnd).unwrap_or(usize::MAX));
        let pictures = |a: &App| a.taskbar.pics.values().flatten().count();
        let had = pictures(a);
        // Only pictures of Hull wait for them. (At sign-in the disk is busy, and windows are slow to answer.)
        let wait = super::film::on() || super::shots::active();
        let again = std::mem::take(&mut a.taskbar.ask_again);
        for t in &list {
            let k = t.hwnd.0 as isize;
            if wait {
                a.taskbar.icons.entry(k).or_insert_with(|| sys::tasks::small_icon(t.hwnd, t.exe.as_deref()));
                a.taskbar.pics.entry(k).or_insert_with(|| sys::tasks::big_picture(t.hwnd, t.exe.as_deref()));
            } else if a.taskbar.pics.get(&k).is_none_or(|p| again && p.is_none()) && a.taskbar.asking.insert(k) {
                ask.push((k, t.exe.clone()));
            }
            a.taskbar.app_ids.entry(t.hwnd.0 as isize).or_insert_with(|| sys::tasks::app_id(t.hwnd));
        }
        // One that came late (a window can set its icon after it opens).
        let pictured = pictures(a) != had;
        let alive: Vec<isize> = list.iter().map(|t| t.hwnd.0 as isize).collect();
        a.taskbar.icons.retain(|k, _| alive.contains(k));
        a.taskbar.pics.retain(|k, _| alive.contains(k));
        a.taskbar.app_ids.retain(|k, _| alive.contains(k));
        let fg = sys::tasks::front().0 as isize;
        a.taskbar.wants.retain(|k| *k != fg && alive.contains(k));
        for v in &mut a.taskbar.views {
            // Pinned tiles (negative keys) stay.
            v.lift.retain(|k, _| *k < 0 || alive.contains(k));
            v.dim.retain(|k, _| *k < 0 || alive.contains(k));
        }
        a.mru.retain(|h| alive.contains(&(h.0 as isize)));
        FIRST_TASK.store(list.first().map(|t| t.hwnd.0 as isize).unwrap_or(0), std::sync::atomic::Ordering::SeqCst);
        // Drawn again only when something the dock shows changed (this runs every few seconds as a fallback). Titles are not on
        // it, and some programs change theirs all the time; menus and previews read them from the list.
        let places: Vec<RECT> = if each_its_own() { list.iter().map(|t| gdi::monitor_of(t.hwnd)).collect() } else { Vec::new() };
        let same = same_docks((&a.taskbar.tasks, &a.taskbar.places), (&list, &places));
        a.taskbar.places = places;
        let fg = sys::tasks::front().0 as isize;
        let fg_changed = LAST_FG.with(|l| l.replace(fg) != fg);
        a.taskbar.tasks = list;
        if !same {
            refresh_badges(a);
        }
        if !same || fg_changed || pictured {
            gdi::invalidate(a.taskbar.hwnd);
        }
        super::peek::windows_changed(a);
        super::switcher::windows_changed(a);
    });
    if !ask.is_empty() {
        fetch_pictures(ask);
    }
    super::check_empty();
}

/// A pin's logo has come (None: it has none).
fn pin_picture(pin: String, pic: Option<Picture>) {
    let wanted = super::config::get().dock_pinned.contains(&pin);
    with_app(|a| {
        a.taskbar.asking_pins.remove(&pin);
        if wanted {
            a.taskbar.pin_pics.insert(pin, pic);
            for v in &a.taskbar.views {
                gdi::invalidate(v.hwnd);
            }
        }
    });
}

/// The pins changed (Settings, the tile menu, the settings file): their logos, and the dock drawn again.
pub fn pins_changed() {
    let pins = super::config::get().dock_pinned.clone();
    let missing: Vec<String> = with_app(|a| pins.iter().filter(|p| !a.taskbar.pin_pics.contains_key(*p)).filter(|p| a.taskbar.asking_pins.insert((*p).clone())).cloned().collect()).unwrap_or_default();
    if super::film::on() || super::shots::active() {
        missing.into_iter().for_each(|p| pin_picture(p.clone(), super::pins::picture(&p)));
    } else if !missing.is_empty() {
        let _ = std::thread::Builder::new().name("hull-pictures".into()).spawn(move || {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for p in missing {
                let pic = super::pins::picture(&p);
                super::ui_call(move || pin_picture(p, pic));
            }
        });
    }
    with_app(|a| {
        a.taskbar.pin_pics.retain(|k, _| pins.contains(k));
        for v in &mut a.taskbar.views {
            v.lift.retain(|k, _| *k >= 0);
            v.dim.retain(|k, _| *k >= 0);
        }
        refresh_badges(a);
        for v in &a.taskbar.views {
            gdi::invalidate(v.hwnd);
        }
    });
}

/// Counts unread notifications (those in the panel) per app, on the first tile of each app.
pub fn refresh_badges(a: &mut App) {
    let pins = super::config::get().dock_pinned.clone();
    let own = super::pins::own_exe();
    let all = tiles(&a.taskbar, &pins, |_| true);
    // Each tile's program, app ID and name, once.
    let who: Vec<(Option<String>, Option<String>, String)> = all
        .iter()
        .map(|t| {
            let exe = t.task.as_ref().and_then(|w| w.exe.clone());
            let id = t.task.as_ref().and_then(|w| a.taskbar.app_ids.get(&(w.hwnd.0 as isize)).cloned().flatten());
            let key = t.pin.and_then(|i| pins.get(i).cloned()).or_else(|| super::pins::key_of(exe.as_deref(), id.as_deref(), &own));
            let name = key.as_deref().map(|k| super::pins::name(k, &a.index)).unwrap_or_default();
            let id = id.or_else(|| key.filter(|k| super::pins::is_store(k)));
            (exe, id, name)
        })
        .collect();
    let mut b: HashMap<isize, usize> = HashMap::new();
    for n in &a.notif.items {
        if let Some(i) = who.iter().position(|(exe, id, name)| super::pins::note_is_from(&n.app_id, &n.app, exe.as_deref(), id.as_deref(), name)) {
            *b.entry(tile_key(all[i].hit)).or_insert(0) += 1;
        }
    }
    if b != a.taskbar.badges {
        a.taskbar.badges = b;
        for v in &a.taskbar.views {
            gdi::invalidate(v.hwnd);
        }
    }
}

/// The windows of a tile on this dock, in their order.
fn windows_of(a: &App, dock: HWND, hit: Hit) -> Vec<HWND> {
    windows_in(a, dock, hit, false)
}

/// The same, or (`app`) those of its whole app, also where each has a tile of its own.
fn windows_in(a: &App, dock: HWND, hit: Hit, app: bool) -> Vec<HWND> {
    let c = super::config::get();
    let here = a.taskbar.views.iter().find(|v| v.hwnd == dock).map(|v| v.monitor).filter(|_| c.dock_all_monitors && c.dock_windows == "here");
    let keep = |t: &Task| !hidden(t) && here.is_none_or(|m| same(&gdi::monitor_of(t.hwnd), &m));
    let all = if app { apps(&a.taskbar, &c.dock_pinned, keep) } else { all_tiles(&a.taskbar, &c.dock_pinned, keep) };
    all.into_iter().find(|t| t.is(hit)).map(|t| t.windows.iter().map(|w| w.hwnd).collect()).unwrap_or_default()
}

/// All the windows of a tile's app, on every screen, hidden ones too.
fn all_windows_of(a: &App, hit: Hit) -> Vec<HWND> {
    let all = apps(&a.taskbar, &super::config::get().dock_pinned, |_| true);
    all.into_iter().find(|t| t.is(hit)).map(|t| t.windows.iter().map(|w| w.hwnd).collect()).unwrap_or_default()
}

/// The one of these windows that was used last. `mru` has the latest first. Pure.
fn latest(windows: &[HWND], mru: &[HWND]) -> Option<HWND> {
    mru.iter().find(|h| windows.contains(h)).or(windows.first()).copied()
}

/// The window a tile stands for now: the one of its app that was used last (its own, where every window has a tile).
pub fn latest_of(h: HWND) -> HWND {
    with_app(|a| latest(&windows_of(a, a.taskbar.hwnd, Hit::Task(h)), &a.mru)).flatten().unwrap_or(h)
}

/// The window of this one's app that was used last.
pub fn latest_of_app(h: HWND) -> HWND {
    with_app(|a| latest(&windows_in(a, a.taskbar.hwnd, Hit::Task(h), true), &a.mru)).flatten().unwrap_or(h)
}

/// Win+1..9 and 0: the nth app after the start button (a pinned one not running starts). Again and again, it goes through the
/// app's windows, also where each has a tile of its own (as Windows' taskbar counts them).
pub fn activate_nth(n: usize) {
    let pins = super::config::get().dock_pinned.clone();
    let hit = with_app(|a| apps(&a.taskbar, &pins, |t| !hidden(t)).get(n).map(|t| t.hit)).flatten();
    match hit {
        Some(Hit::Task(h)) => {
            let w = with_app(|a| windows_in(a, a.taskbar.hwnd, Hit::Task(h), true)).unwrap_or_default();
            match w.iter().position(|w| sys::tasks::is_foreground(*w)) {
                _ if w.len() < 2 => click_task(h),
                Some(i) => sys::tasks::activate(w[(i + 1) % w.len()]),
                None => sys::tasks::activate(latest_of_app(h)),
            }
        }
        Some(Hit::Pin(i)) => open_pin(i),
        _ => {}
    }
}

/// A click on the `i`th pinned app, which shows no window: its minimized window comes back when the settings hide those
/// (the one used last), else it starts.
fn open_pin(i: usize) {
    let pins = super::config::get().dock_pinned.clone();
    let back = with_app(|a| {
        let windows: Vec<HWND> = all_tiles(&a.taskbar, &pins, hidden).into_iter().filter(|t| t.pin == Some(i)).flat_map(|t| t.windows).map(|w| w.hwnd).collect();
        latest(&windows, &a.mru)
    })
    .flatten();
    match back {
        Some(h) => sys::tasks::activate(h),
        None => launch_pin(i, &[]),
    }
}

/// Starts the `i`th pinned app (with files to open, when given).
pub fn launch_pin(i: usize, files: &[String]) {
    if let Some(p) = super::config::get().dock_pinned.get(i) {
        super::pins::launch(p, files);
    }
}

fn click_task(h: HWND) {
    if sys::tasks::in_front(h) && !unsafe { IsIconic(h).as_bool() } {
        sys::tasks::minimize(h);
    } else {
        sys::tasks::activate(h);
    }
}

/// Draws every screen's dock (a redraw of any of them draws them all).
fn render(a: &mut App) {
    for i in 0..a.taskbar.views.len() {
        // Slid away, nobody sees it change: it is drawn as it comes out.
        let v = &mut a.taskbar.views[i];
        let away = v.reveal.away();
        // What changed meanwhile has changed already when it comes out.
        let unseen = std::mem::replace(&mut v.away, away);
        if !(away && unseen) {
            render_view(a, i, unseen);
        }
    }
}

fn render_view(a: &mut App, vi: usize, unseen: bool) {
    let launcher_open = a.launcher.open;
    let cfg = super::config::get();
    let reveal = a.taskbar.views[vi].reveal.value();
    let reveal_moving = a.taskbar.views[vi].reveal.moving();
    // The bar's items at the dock's ends.
    let item = |h: Option<Hit>| match h {
        Some(Hit::Item(x)) => Some(x),
        _ => None,
    };
    let (dh, dp) = (item(a.taskbar.views[vi].hover), item(a.taskbar.views[vi].pressed));
    let mut ictx = super::topbar::item_ctx(a, dh, dp, true);
    let desk_moving = cfg.zone_of("desktops").is_some_and(|z| z >= 3) && super::topbar::desk_lit(a).1;
    let target = super::itemdrag::target();
    let shelf = super::shelf::tile(a);
    let tb = &mut a.taskbar;
    let start_img = tb.start_image.as_ref().filter(|(p, _)| *p == cfg.start_image).map(|(_, i)| i.clone());
    let pics = tb.pics.clone();
    let pin_pics = tb.pin_pics.clone();
    let badges = tb.badges.clone();
    let wants = tb.wants.clone();
    let here_only = cfg.dock_all_monitors && cfg.dock_windows == "here";
    let monitor = tb.views[vi].monitor;
    // Pinned apps, then every window, or (one dock per screen, as asked) only this screen's.
    let shown: Vec<Tile> = if !cfg.dock_apps { Vec::new() } else { tiles(tb, &cfg.dock_pinned, |t| !here_only || same(&gdi::monitor_of(t.hwnd), &monitor)) };
    let lit = tb.menu_for.filter(|(d, _)| *d == tb.views[vi].hwnd).map(|(_, h)| h);
    let edge = cfg.dock_edge;
    let vert = edge.vertical();
    let bar_style = cfg.dock_is_bar();
    let dragging_item = super::itemdrag::moving().is_some();
    let nothing = super::config::empty().0;
    let v = &mut tb.views[vi];
    let tile_max = cfg.tile();
    let outer = outer_gap(&cfg);
    let thick = tile_max + 12.0;
    // Magnification: room on the inner side for tiles to grow into.
    let amount = if cfg.dock_apps { cfg.dock_magnify as f32 / 100.0 } else { 0.0 };
    let extra = (tile_max * amount).ceil();
    let total = thickness() + extra;
    let hwnd = v.hwnd;
    let rest_px = v.rest;
    let len = if vert { rest_px.bottom - rest_px.top } else { rest_px.right - rest_px.left } as f32 / v.surf.scale;
    let mapr = |u: f32, w: f32, lu: f32, lv: f32| map(edge, total, u, w, lu, lv);
    // The middle of the tiles, across the dock, in the window.
    let cross = {
        let m = mapr(0.0, outer + 6.0, 1.0, tile_max);
        if vert { m.cx() } else { m.cy() }
    };
    let fg = sys::tasks::front();
    // Items give way before the apps get too small.
    for step in 0..3 {
        ictx.squeeze = step;
        let w: f32 = [&cfg.dock_left, &cfg.dock_right, &cfg.dock_far_left, &cfg.dock_far_right].into_iter().map(|z| super::topbar::row_width(z, &ictx)).filter(|w| *w > 0.0).map(|w| w + 20.0).sum();
        if w + tile_max + shown.len() as f32 * (tile_max * 0.75 + GAP) + 40.0 <= len {
            break;
        }
    }
    let lw = super::topbar::row_width(&cfg.dock_left, &ictx);
    let rw = super::topbar::row_width(&cfg.dock_right, &ictx);
    let flw = super::topbar::row_width(&cfg.dock_far_left, &ictx);
    let frw = super::topbar::row_width(&cfg.dock_far_right, &ictx);
    // The start button is beside the apps unless it is one of the items (`[dock] left`, `[topbar] left` and the rest).
    let start_w = if cfg.start_by_apps() { tile_max } else { 0.0 };
    // What the far ends leave for the apps' pill.
    let side = if bar_style { 0.0 } else { 8.0 };
    let room = |w: f32| if w > 0.0 { w + 12.0 + 8.0 } else { 0.0 };
    let (lo, hi) = (side + room(flw), len - side - room(frw));
    // The shelf's island sits past the apps, or before them where those end the dock.
    let shelf_w = tile_max + 12.0;
    let shelf_first = cfg.dock_align == "end";
    let (lo, hi) = match shelf {
        Some(_) if shelf_first => (lo + shelf_w + 8.0, hi),
        Some(_) => (lo, hi - shelf_w - 8.0),
        None => (lo, hi),
    };
    // Tiles shrink when there are many windows.
    let n = shown.len();
    let used = parts([lw, start_w, if n > 0 { 0.001 } else { 0.0 }, rw]).1;
    let avail = (hi - lo - 12.0 - used).min(len - 120.0);
    let tile = if n == 0 { tile_max } else { (avail / n as f32 - GAP).clamp(26.0, tile_max) };
    // Where the apps' pill starts, for a content `inner` long.
    let pill_u = |inner: f32| {
        let w = inner + 12.0;
        match cfg.dock_align.as_str() {
            "start" => lo,
            "end" => (hi - w).max(lo),
            _ => ((len - w) / 2.0).clamp(lo, (hi - w).max(lo)),
        }
    };
    let tiles_w = |sum: f32, n: usize| if n > 0 { sum + GAP * (n - 1) as f32 } else { 0.0 };
    let (at0, inner0) = parts([lw, start_w, tiles_w(n as f32 * tile, n), rw]);
    let u0 = pill_u(inner0) + 6.0;
    // Each tile's centre at rest (start button first), which magnification and dragging measure from.
    let mut rest: Vec<f32> = vec![u0 + at0[1] + tile_max / 2.0];
    for i in 0..n {
        rest.push(u0 + at0[2] + i as f32 * (tile + GAP) + tile / 2.0);
    }
    if v.mag.target() != if v.mouse_x.is_some() && amount > 0.0 { 1.0 } else { 0.0 } {
        let on = v.mouse_x.is_some() && amount > 0.0;
        v.mag.to(if on { 1.0 } else { 0.0 }, if on { 140 } else { 220 }, Curve::Out);
    }
    let mag = v.mag.value();
    let mut moving = reveal_moving || desk_moving || !v.mag.done();
    // The pointer stays where it last was while magnification eases out.
    if let Some(x) = v.mouse_x {
        v.last_x = x;
    }
    let mx = v.last_x;
    let grow = |i: usize, base: f32| if amount > 0.0 && mag > 0.0 { base * (1.0 + amount * mag * magnify_at((rest[i] - mx).abs(), tile_max)) } else { base };
    // Dragging: the dragged tile follows the pointer; the others close up around where it would land.
    let drag = v.drag.filter(|d| d.3);
    let order: Vec<usize> = match drag {
        Some((h, _, _, _)) => (0..n).filter(|i| shown[*i].hit != h).collect(),
        None => (0..n).collect(),
    };
    let drop_at = drag.map(|(_, _, x, _)| landing(&order.iter().map(|i| rest[i + 1]).collect::<Vec<_>>(), x)).unwrap_or(0);
    v.drop_before = order.get(drop_at).map(|i| shown[*i].hit);
    v.drop_after = drop_at.checked_sub(1).and_then(|k| order.get(k)).map(|i| shown[*i].hit);
    // Sizes (grown), then places, kept centred.
    let sizes: Vec<f32> = std::iter::once(grow(0, tile_max)).chain((0..n).map(|i| grow(i + 1, tile))).collect();
    let mut slots: Vec<(usize, f32)> = Vec::new(); // (task index, width), in drawing order along the dock
    for (k, i) in order.iter().enumerate() {
        if drag.is_some() && k == drop_at {
            slots.push((usize::MAX, tile));
        }
        slots.push((*i, sizes[i + 1]));
    }
    if drag.is_some() && drop_at >= order.len() {
        slots.push((usize::MAX, tile));
    }
    let (at, inner) = parts([lw, if start_w > 0.0 { sizes[0] } else { 0.0 }, tiles_w(slots.iter().map(|s| s.1).sum::<f32>(), slots.len()), rw]);
    let has_pill = inner > 0.0;
    let pu = pill_u(inner);
    // Where each part goes, and how far it still is from there.
    let iu = pu + 6.0;
    let mut tile_u = Vec::with_capacity(slots.len());
    let mut u = iu + at[2];
    for (i, w) in &slots {
        tile_u.push((*i, u, *w));
        u += w + GAP;
    }
    let keys: Vec<isize> = glide_keys(&shown, &cfg.dock_pinned);
    {
        let mut all = vec![(PILL_START, pu), (PILL_END, pu + inner + 12.0), (START, iu + at[1]), (LEFT, iu + at[0]), (RIGHT, iu + at[3])];
        let mut order = vec![start_w as isize, (lw > 0.0) as isize, (rw > 0.0) as isize];
        for (i, u, _) in &tile_u {
            let k = keys.get(*i).copied().unwrap_or_default();
            order.push(k);
            if k != 0 {
                all.push((k, *u));
            }
        }
        // The one in the hand is where the hand is; let go of, it glides from there.
        if let Some((h, _, x, _)) = drag && let Some(i) = shown.iter().position(|t| t.hit == h) {
            all.push((keys[i], x - tile / 2.0));
        }
        v.glide.lay(&all, order, !has_pill || !v.pill_seen() || anim::reduced());
        moving |= v.glide.moving();
    }
    let glide = &v.glide;
    let (p0, p1) = (pu + glide.off(PILL_START), pu + inner + 12.0 + glide.off(PILL_END));
    let pill = if has_pill { mapr(p0, outer, p1 - p0, thick) } else { R::default() };
    let hover = v.hover;
    let pressed = v.pressed;
    for t in &shown {
        let k = tile_key(t.hit);
        let target = if hover == Some(t.hit) || lit == Some(t.hit) { 1.0 } else { 0.0 };
        let tw = v.lift.entry(k).or_insert_with(|| Tween::new(0.0));
        if (tw.target() - target).abs() > f32::EPSILON {
            if target > 0.5 { tw.to(target, 260, Curve::Settle) } else { tw.to(target, 200, Curve::Out) }
        }
        moving |= !tw.done();
        // A tile dims when its app's windows are all minimized, and brightens when one is back: over a moment. A new tile
        // starts as it is.
        let dim = if !t.windows.is_empty() && t.windows.iter().all(|w| w.minimized) { 1.0 } else { 0.0 };
        let dw = v.dim.entry(k).or_insert_with(|| Tween::new(dim));
        if unseen { dw.set(dim) } else { dw.to(dim, DIM_MS, Curve::Out) }
        moving |= !dw.done();
    }
    let lifts: Vec<f32> = shown.iter().map(|t| v.lift.get(&tile_key(t.hit)).map_or(0.0, |t| t.value())).collect();
    let dims: Vec<f32> = shown.iter().map(|t| v.dim.get(&tile_key(t.hit)).map_or(0.0, |t| t.value())).collect();
    let tasks = shown.clone();
    let mut hits = Vec::new();
    let mut item_slots: Vec<(usize, usize, R)> = Vec::new();
    let (sw, sh) = if vert { (total, len) } else { (len, total) };
    // What a tile's lift moves it by, away from the screen's edge.
    let up = match edge {
        Edge::Bottom => (0.0, -1.0),
        Edge::Top => (0.0, 1.0),
        Edge::Left => (1.0, 0.0),
        Edge::Right => (-1.0, 0.0),
    };
    v.surf.draw(sw, sh, |c| {
        if bar_style {
            // One bar along the edge, and its hairline.
            let b = mapr(0.0, 0.0, len, thick);
            c.ground(b.x, b.y, b.w, b.h, 0.0);
            let l = mapr(0.0, thick - 1.0, len, 1.0);
            c.rect(l.x, l.y, l.w, l.h, theme::border());
        } else if has_pill {
            to_the_edge(c, edge, total, p0 + 6.0, p1 - p0 - 12.0, outer + thick / 2.0);
            dock_panel(c, pill);
        }
        let mut ihits = Vec::new();
        // The far ends, each an island of its own (or at the ends of the bar).
        for (z, items, w, u) in [(5, &cfg.dock_far_left, flw, side), (6, &cfg.dock_far_right, frw, len - side - frw - 12.0)] {
            if w <= 0.0 {
                continue;
            }
            if !bar_style {
                let p = mapr(u, outer, w + 12.0, thick);
                to_the_edge(c, edge, total, u + 6.0, w, outer + thick / 2.0);
                dock_panel(c, p);
            }
            for (k, r) in super::topbar::draw_row(c, items, u + 6.0, cross, &ictx, &mut ihits) {
                item_slots.push((z, k, r));
            }
        }
        // Items beside the apps.
        for (z, items, w, u) in [(3, &cfg.dock_left, lw, iu + at[0] + glide.off(LEFT)), (4, &cfg.dock_right, rw, iu + at[3] + glide.off(RIGHT))] {
            if w <= 0.0 {
                continue;
            }
            for (k, r) in super::topbar::draw_row(c, items, u, cross, &ictx, &mut ihits) {
                item_slots.push((z, k, r));
            }
        }
        hits.extend(ihits.into_iter().map(|(r, h)| (r, Hit::Item(h))));
        if nothing && dragging_item {
            // Out only while something is dragged: where to drop it.
            // The whole bar, or the three islands it can have.
            let over = match target {
                super::itemdrag::Target::Zone(z, _) if z >= 3 => Some(match z {
                    5 => 0,
                    6 => 2,
                    _ => 1,
                }),
                _ => None,
            };
            for (z, (u, w)) in super::topbar::drop_parts(len, if bar_style { None } else { Some(if vert { 160.0 } else { 240.0 }) }, 6.0).into_iter().enumerate() {
                let p = mapr(u, outer, w, thick);
                let (lit, r) = (over == Some(z), if bar_style { 0.0 } else { draw::dock_island(p.w, p.h) });
                if bar_style {
                    c.ground(p.x, p.y, p.w, p.h, 0.0);
                } else {
                    dock_panel(c, p);
                }
                if lit {
                    c.rrect(p.x, p.y, p.w, p.h, r, theme::accent().alpha(0.18));
                }
                if !bar_style {
                    c.rrect_line(p.x, p.y, p.w, p.h, r, theme::accent().alpha(if lit { 1.0 } else { 0.6 }), 1.0);
                }
                if vert {
                    c.icon(icon::PLUS, p.cx(), p.cy(), 16.0, theme::accent(), 1.8);
                } else {
                    let col = if lit { theme::text() } else { theme::text_2() };
                    c.text(super::topbar::DROP_WORDS[z], p.x, p.y, p.w, p.h, &draw::Text::new(12.5, col).w(500).center());
                }
            }
            if bar_style {
                let p = mapr(1.0, outer + 1.0, len - 2.0, thick - 2.0);
                c.rrect_line(p.x, p.y, p.w, p.h, 2.0, theme::accent().alpha(0.6), 1.0);
            }
        }
        // An item being dragged would land here; a far end with nothing on it shows the island it would make.
        if let super::itemdrag::Target::Zone(z, at) = target {
            if z >= 3 && !nothing {
                let u = if item_slots.iter().any(|s| s.0 == z) {
                    super::topbar::marker_x(&item_slots, z, at, len, vert)
                } else if z >= 5 {
                    let w = tile_max + 12.0;
                    let p = mapr(if z == 5 { side } else { len - side - w }, outer, w, thick);
                    c.rrect(p.x, p.y, p.w, p.h, draw::dock_island(p.w, p.h), theme::accent().alpha(0.14));
                    c.rrect_line(p.x, p.y, p.w, p.h, draw::dock_island(p.w, p.h), theme::accent(), 1.2);
                    if z == 5 { side + w / 2.0 } else { len - side - w / 2.0 }
                } else if z == 3 {
                    pu + 4.0
                } else {
                    pu + inner + 8.0
                };
                let m = mapr(u - 1.5, outer + 6.0 + (tile_max - 24.0) / 2.0, 3.0, 24.0);
                c.rrect(m.x, m.y, m.w, m.h, 1.5, theme::accent());
            }
        }
        if let Some(t) = &shelf {
            let u = if !has_pill { pill_u(tile_max) } else if shelf_first { pu - 8.0 - shelf_w } else { pu + inner + 12.0 + 8.0 };
            let p = mapr(u, outer, shelf_w, thick);
            if !bar_style {
                to_the_edge(c, edge, total, u, shelf_w, outer + thick / 2.0);
                dock_panel(c, p);
            }
            let on = |h: Option<Hit>| h == Some(Hit::Shelf);
            super::shelf::draw_tile(c, p, mapr(u + 6.0, outer + 6.0, tile_max, tile_max), t, on(hover), on(pressed));
            hits.push((p, Hit::Shelf));
        }
        if start_w > 0.0 {
            // The start button: Windows' four panes, a search glass, or the user's picture.
            let sr = mapr(iu + at[1] + glide.off(START), outer + 6.0, sizes[0], sizes[0]);
            let press = if pressed == Some(Hit::Search) { 0.97 } else { 1.0 };
            c.with_transform(press, sr.cx(), sr.cy(), 0.0, 0.0, |c| draw_start(c, sr, &cfg.start_button, start_img.as_ref(), launcher_open, hover == Some(Hit::Search), true));
            hits.push((sr, Hit::Search));
        }
        if tasks.is_empty() {
            return;
        }
        let mut dragged: Option<usize> = None;
        let mut places: Vec<(usize, R)> = Vec::new();
        for (i, x, w) in &tile_u {
            if *i != usize::MAX {
                // Held at its outer side, so a grown tile rises out of the dock.
                let r = mapr(x + glide.off(keys[*i]), outer + 6.0 + (tile_max - tile) / 2.0, *w, *w);
                places.push((*i, r));
            }
        }
        if let Some((h, _, px_, _)) = drag {
            if let Some(i) = tasks.iter().position(|t| t.hit == h) {
                dragged = Some(i);
                places.push((i, mapr(px_ - tile / 2.0, outer + 6.0 + (tile_max - tile) / 2.0 + 6.0, tile, tile)));
            }
        }
        for (i, r) in places {
            let tl = &tasks[i];
            let lift = if dragged == Some(i) { 1.0 } else { lifts[i] };
            let tile = r.w;
            let hit = tl.hit;
            let active = tl.windows.iter().any(|t| t.hwnd == fg);
            let several = tl.windows.len() > 1;
            let menu_on = lit == Some(hit);
            let asks = !active && tl.windows.iter().any(|t| wants.contains(&(t.hwnd.0 as isize)));
            // One that has just come grows the last bit into its place.
            let come = glide.come(keys[i]);
            let s = if pressed == Some(hit) { 0.97 } else { 0.6 + 0.4 * come };
            c.with_transform(s, r.cx(), r.cy(), up.0 * 2.0 * lift, up.1 * 2.0 * lift, |c| {
                let ground = if menu_on {
                    // Its menu is open.
                    Some(theme::fill_sel().alpha(OPEN))
                } else if asks {
                    // It wants to be looked at: lit in amber, still, until it is.
                    Some(theme::low().alpha(0.3 + 0.1 * lift))
                } else if active {
                    Some(theme::fill_hover().lerp(theme::fill_sel().alpha(1.3), lift))
                } else {
                    (lift > 0.01).then(|| theme::fill_hover().alpha(lift))
                };
                if let Some(col) = ground {
                    c.rrect(r.x, r.y, r.w, r.h, draw::dock_round(r.w), col);
                }
                let isz = (tile * 0.72).round();
                let op = dimmed(dims[i]) * come.min(1.0);
                let own = tl.task.as_ref().map(|t| pics.get(&(t.hwnd.0 as isize)).cloned());
                // On its way: nothing yet, rather than a letter that turns into a picture.
                let pinned = tl.pin.and_then(|p| cfg.dock_pinned.get(p)).map(|k| pin_pics.get(k).cloned());
                let coming = matches!(own, Some(None)) || own.is_none() && matches!(pinned, Some(None));
                let pic = own.flatten().flatten().or_else(|| pinned.flatten().flatten());
                // The same for a picture, a letter and Hull's logo.
                c.veiled(op, |c| match pic {
                    // Hull Settings: its logo, in the chosen colour.
                    _ if tl.task.as_ref().is_some_and(|t| util::class_name(t.hwnd) == "HullSettings") => c.keel(R::new(r.cx() - isz / 2.0, r.cy() - isz / 2.0, isz, isz), theme::icon()),
                    Some(p) => c.picture(&p, r.cx() - isz / 2.0, r.cy() - isz / 2.0, isz, 1.0),
                    None if coming => {}
                    None => {
                        let name = match (&tl.task, tl.pin.and_then(|p| cfg.dock_pinned.get(p))) {
                            (Some(t), _) => t.exe.as_deref().map(util::file_name).unwrap_or(&t.title).to_string(),
                            (None, Some(k)) => super::pins::fallback_name(k),
                            _ => String::new(),
                        };
                        c.letter_tile(&name, r.inset(5.0), 8.0);
                    }
                });
                // Unread notifications: a dot at the logo's corner, ringed in the dock's colour so it reads over the logo.
                if badges.get(&tile_key(hit)).is_some_and(|n| *n > 0) {
                    let d = (tile * 0.1).clamp(3.5, 4.5);
                    let (x, y) = (r.cx() + isz / 2.0 - d * 0.4, r.cy() - isz / 2.0 + d * 0.4);
                    c.circle(x, y, d + 1.8, theme::solid());
                    c.circle(x, y, d, theme::accent());
                }
            });
            // Running dot: a short bar for the app in front; a second dot when it has more than one window; none for a
            // pinned app that is not running.
            let u = if vert { r.cy() } else { r.cx() };
            let mark = |u: f32, w: f32| mapr(u - w / 2.0, outer + 3.5 - if bar_style { 1.5 } else { 0.0 }, w, 3.0);
            let dot = |c: &mut Canvas, u: f32| {
                let m = mark(u, 3.2);
                c.circle(m.cx(), m.cy(), 1.6, theme::muted().lerp(theme::dim(), dims[i]));
            };
            if asks {
                let m = mark(u, 12.0);
                c.rrect(m.x, m.y, m.w, m.h, 1.5, theme::low());
            } else if active {
                let m = mark(u - if several { 3.0 } else { 0.0 }, 12.0);
                c.rrect(m.x, m.y, m.w, m.h, 1.5, theme::accent());
                if several {
                    dot(c, u + 7.5);
                }
            } else if several {
                dot(c, u - 3.0);
                dot(c, u + 3.0);
            } else if tl.task.is_some() {
                dot(c, u);
            }
            if dragged != Some(i) {
                hits.push((r, hit));
            }
        }
    });
    v.hits = hits;
    v.slots = item_slots;
    v.pill = pill;
    // The room for tiles to grow into lies on the inner side of the strip.
    let e = v.surf.px(extra);
    let grown = match edge {
        Edge::Bottom => (0, e),
        Edge::Right => (e, 0),
        _ => (0, 0),
    };
    v.corner = (rest_px.left - grown.0, rest_px.top - grown.1);
    if !v.hidden_for_fullscreen {
        let off = ((1.0 - reveal) * (thickness() + 4.0) * v.surf.scale) as i32;
        let (x, y) = super::topbar::slid(rest_px, edge, off);
        v.surf.keep_on(super::screens::bounds(if vi == 0 { gdi::screen() } else { monitor }, off));
        v.surf.present(x - grown.0, y - grown.1, 1.0);
    }
    if moving {
        anim::frame(hwnd);
    }
}

/// Hides the dock on the screen a full-screen app covers (`None`: no full-screen app; every dock shows).
pub fn set_fullscreen(on: Option<RECT>) {
    with_app(|a| {
        // Auto-hidden, it may have slid away while it was covered, which moved nothing: it is drawn again where it belongs.
        a.taskbar.draw_hidden();
        for v in &mut a.taskbar.views {
            v.cover(on.is_some_and(|m| same(&m, &v.monitor)));
        }
    });
}

/// The screens changed while a full-screen app covers `m`: a dock made for that screen, or now on it, hides too. None comes
/// back here: the app may not have its new size yet, and `fullscreen_check` looks again.
pub fn stay_covered(m: &RECT) {
    with_app(|a| a.taskbar.views.iter_mut().filter(|v| same(m, &v.monitor)).for_each(|v| v.cover(true)));
}

/// An item dragged to the screen point `pt`: the dock's zone and place under it. On the apps' pill (or close by), the half
/// of it nearer; past it, the far end on that side.
pub fn drop_slot(pt: (i32, i32)) -> Option<(usize, usize)> {
    let vert = super::config::get().dock_edge.vertical();
    with_app(|a| {
        a.taskbar.views.iter().find_map(|v| {
            if !super::topbar::over(&v.rest, pt, v.surf.px(12.0)) {
                return None;
            }
            let (u, len) = if vert { (pt.1 - v.rest.top, v.rest.bottom - v.rest.top) } else { (pt.0 - v.rest.left, v.rest.right - v.rest.left) };
            let (u, len) = (u as f32 / v.surf.scale, len as f32 / v.surf.scale);
            let (a0, a1) = if vert { (v.pill.y, v.pill.bottom()) } else { (v.pill.x, v.pill.right()) };
            let z = drop_zone(u, len, (a1 > a0).then_some((a0, a1)));
            Some((z, super::topbar::place_at(&v.slots, z, u, vert)))
        })
    })
    .flatten()
}

/// The zone a drop at `u` along a dock `len` long lands in, with the apps' pill from `pill.0` to `pill.1` (None: no apps).
/// Pure.
fn drop_zone(u: f32, len: f32, pill: Option<(f32, f32)>) -> usize {
    match pill {
        Some((a, b)) if u < a - 24.0 => {
            let _ = b;
            5
        }
        Some((_, b)) if u > b + 24.0 => 6,
        Some((a, b)) => if u < (a + b) / 2.0 { 3 } else { 4 },
        None => match (u / len * 3.0).max(0.0) as usize {
            0 => 5,
            1 => 3,
            _ => 6,
        },
    }
}

/// The wheel on the dock: over its volume or brightness item it turns them.
fn on_wheel(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let mut pt = windows::Win32::Foundation::POINT { x: util::loword(lparam.0 as usize) as i16 as i32, y: util::hiword(lparam.0 as usize) as i16 as i32 };
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
    }
    let up = super::config::get().turn(util::hiword(wparam.0) as i16 as i32) > 0;
    use super::topbar::Hit as B;
    match hit_at(hwnd, pt.x, pt.y) {
        Some(Hit::Item(B::Ctl("volume") | B::Slide("volume") | B::Sound)) => super::quick::nudge("volume", up),
        Some(Hit::Item(B::Ctl("brightness") | B::Slide("brightness"))) => super::quick::nudge("brightness", up),
        _ => {}
    }
}

fn hit_at(hwnd: HWND, x: i32, y: i32) -> Option<Hit> {
    // While a button is held the pointer is followed past the dock too, where there is nothing on it.
    let r = gdi::window_rect(hwnd);
    if x < 0 || y < 0 || x >= r.right - r.left || y >= r.bottom - r.top {
        return None;
    }
    let edge = super::config::get().dock_edge;
    with_app(|a| {
        let v = a.taskbar.view(hwnd)?;
        let (dx, dy) = v.surf.spot(x, y);
        hit_in(&v.hits, edge, dx, dy)
    })
    .flatten()
}

/// Screenshot mode: the pointer over the `n`th tile (magnification), or away.
pub fn shot_pointer(n: Option<usize>) {
    with_app(|a| {
        let v = &mut a.taskbar.views[0];
        v.mouse_x = n.and_then(|i| v.hits.iter().filter(|(_, h)| matches!(h, Hit::Task(_) | Hit::Pin(_))).nth(i).map(|(r, _)| if super::config::get().dock_edge.vertical() { r.cy() } else { r.cx() }));
        v.mag.set(if v.mouse_x.is_some() { 1.0 } else { 0.0 });
        gdi::invalidate(v.hwnd);
    });
}

/// Screenshot mode: the first tile lit, as under the pointer.
pub fn shot_lit() {
    with_app(|a| {
        let v = &mut a.taskbar.views[0];
        v.hover = v.hits.iter().map(|h| h.1).find(|h| matches!(h, Hit::Task(_) | Hit::Pin(_)));
        v.pressed = None;
        gdi::invalidate(v.hwnd);
    });
}

/// Filming: the pointer over the dock at `x` (pixels of the screen), or gone.
pub fn film_pointer(x: Option<f32>) {
    with_app(|a| {
        let v = &mut a.taskbar.views[0];
        let r = gdi::window_rect(v.hwnd);
        let at = x.map(|x| (x - r.left as f32) / v.surf.scale);
        if at.is_some() != v.mouse_x.is_some() {
            v.mag.to(if at.is_some() { 1.0 } else { 0.0 }, 160, Curve::Out);
        }
        if at.is_some() {
            v.mouse_x = at;
        }
        gdi::invalidate(v.hwnd);
    });
}

/// Screenshot mode: a click on one of the dock's items ("clock", "bell", ...).
pub fn shot_click_item(name: &str) {
    let found = with_app(|a| {
        let v = &a.taskbar.views[0];
        v.hits.iter().find(|(_, h)| matches!(h, Hit::Item(b) if super::topbar::item_of(*b) == Some(name))).map(|(_, h)| (v.hwnd, *h))
    })
    .flatten();
    if let Some((dock, hit @ Hit::Item(h))) = found {
        if let Some(r) = tile_rect(dock, hit) {
            super::topbar::item_click(dock, h, r, false, false, true);
        }
    }
}

/// Screenshot mode: unread badges on tiles (index after the start button, count).
pub fn shot_badges(on: &[(usize, usize)]) {
    let pins = super::config::get().dock_pinned.clone();
    with_app(|a| {
        let all = tiles(&a.taskbar, &pins, |_| true);
        a.taskbar.badges = on.iter().filter_map(|(i, n)| all.get(*i).map(|t| (tile_key(t.hit), *n))).collect();
        gdi::invalidate(a.taskbar.hwnd);
    });
}

/// Screenshot mode: the windows of the app that has the most, and its tile.
pub fn shot_windows() -> Option<(Vec<HWND>, super::screens::Anchor)> {
    let pins = super::config::get().dock_pinned.clone();
    let (dock, t) = with_app(|a| tiles(&a.taskbar, &pins, |_| true).into_iter().rev().max_by_key(|t| t.windows.len()).map(|t| (a.taskbar.hwnd, t))).flatten()?;
    let r = tile_rect(dock, t.hit)?;
    Some((t.windows.iter().map(|w| w.hwnd).collect(), super::screens::anchor_of(dock, r, true)))
}

/// Screenshot mode: the menu of the app that has the most windows.
pub fn shot_windows_menu() {
    let pins = super::config::get().dock_pinned.clone();
    let hit = with_app(|a| tiles(&a.taskbar, &pins, |_| true).into_iter().rev().max_by_key(|t| t.windows.len()).map(|t| (a.taskbar.hwnd, t.hit))).flatten();
    if let Some((dock, hit)) = hit {
        tile_menu(dock, hit);
    }
}

/// Screenshot mode: the menu of the `n`th tile.
pub fn shot_menu(n: usize) {
    let pins = super::config::get().dock_pinned.clone();
    let Some((dock, hit)) = with_app(|a| tiles(&a.taskbar, &pins, |_| true).get(n).map(|t| (a.taskbar.hwnd, t.hit))).flatten() else { return };
    tile_menu(dock, hit);
}

/// Screenshot mode: the first tile dragged a little to the right.
pub fn shot_drag() {
    with_app(|a| {
        let v = &mut a.taskbar.views[0];
        let first = v.hits.iter().find_map(|(r, h)| if matches!(h, Hit::Task(_) | Hit::Pin(_)) { Some((*h, *r)) } else { None });
        if let Some((w, r)) = first {
            v.drag = Some((w, 0, if super::config::get().dock_edge.vertical() { r.cy() } else { r.cx() } + r.w * 1.6, true));
        }
        gdi::invalidate(v.hwnd);
    });
}

pub fn shot_drag_end() {
    with_app(|a| {
        a.taskbar.views[0].drag = None;
        gdi::invalidate(a.taskbar.hwnd);
    });
}

/// What is at (`x`, `y`) in a dock's pixels that takes a drop: an app's tile (a window's or a pinned app's), or the shelf.
pub fn drop_at(dock: HWND, x: i32, y: i32) -> Option<Hit> {
    hit_at(dock, x, y).filter(|h| matches!(h, Hit::Task(_) | Hit::Pin(_) | Hit::Shelf | Hit::Item(super::topbar::Hit::Shelf)))
}

/// Files are being dragged over this tile of a dock (lit as if hovered), or off the tiles.
pub fn drop_hover(dock: HWND, tile: Option<Hit>) {
    with_app(|a| {
        let h = tile;
        if let Some(v) = a.taskbar.view(dock) {
            if v.hover != h {
                v.hover = h;
                gdi::invalidate(dock);
            }
        }
    });
}

/// The tray icons on the dock under `pt`, in order: their places in the tray and on the screen, in pixels.
pub fn tray_icons_at(a: &App, pt: (i32, i32)) -> Vec<(usize, RECT)> {
    let Some(v) = a.taskbar.views.iter().find(|v| super::topbar::over(&v.rest, pt, 6)) else { return Vec::new() };
    v.hits.iter().filter_map(|(r, h)| if let Hit::Item(super::topbar::Hit::Tray(i)) = h { Some((*i, to_screen(v, *r))) } else { None }).collect()
}

/// A tile's place on the screen, in pixels, on one dock, while it shows.
fn tile_rect(dock: HWND, hit: Hit) -> Option<RECT> {
    with_app(|a| {
        let v = a.taskbar.view(dock)?;
        let (r, _) = v.hits.iter().find(|(_, h)| *h == hit)?;
        Some(to_screen(v, *r))
    })
    .flatten()
}

/// Where a tray icon shows on a dock, in screen pixels.
pub fn tray_rect(i: usize) -> Option<RECT> {
    with_app(|a| a.taskbar.views.iter().find_map(|v| v.hits.iter().find(|h| h.1 == Hit::Item(super::topbar::Hit::Tray(i))).map(|h| to_screen(v, h.0)))).flatten()
}

fn on_click(hwnd: HWND, x: i32, y: i32, right: bool) {
    let Some(hit) = hit_at(hwnd, x, y) else { return };
    if let Hit::Task(h) = hit {
        let w = with_app(|a| windows_of(a, hwnd, hit)).unwrap_or_default();
        if !right && w.len() > 1 {
            // Several windows: the one in front is minimized; with none there, the one used last comes forward. The others
            // are in the preview and the tile's menu.
            super::peek::close();
            return click_task(w.into_iter().find(|w| sys::tasks::in_front(*w)).unwrap_or_else(|| latest_of(h)));
        }
    }
    super::peek::close();
    match hit {
        Hit::Item(h) => {
            if let Some(r) = tile_rect(hwnd, hit) {
                super::topbar::item_click(hwnd, h, r, right, false, true);
            }
        }
        Hit::Search if right => {
            if let Some(r) = tile_rect(hwnd, Hit::Search) {
                super::screens::anchor_at(hwnd, r, true);
            }
            super::power_menu::toggle(None);
        }
        Hit::Search => {
            if let Some(r) = tile_rect(hwnd, Hit::Search) {
                super::screens::anchor_at(hwnd, r, true);
            }
            super::launcher::toggle()
        }
        Hit::Shelf => {
            if let Some(r) = tile_rect(hwnd, hit) {
                super::screens::anchor_at(hwnd, r, true);
            }
            if right { super::shelf::tile_menu(super::screens::panel_anchor(&[])) } else { super::shelf::toggle() }
        }
        Hit::Task(_) | Hit::Pin(_) if right => tile_menu(hwnd, hit),
        Hit::Task(h) => click_task(h),
        Hit::Pin(i) => open_pin(i),
    }
}

const MIN: u32 = 5;
const CLOSE: u32 = 6;
const CLOSE_ALL: u32 = 7;
const END_TASK: u32 = 8;

/// What a tile's menu does with the app's `n` open windows; `minimized` is about the only one.
fn window_entries(n: usize, minimized: bool, end_task: bool) -> Vec<super::menu::Entry> {
    use super::menu::Entry;
    let mut e = if n > 1 {
        vec![Entry::item(CLOSE_ALL, icon::CLOSE, format!("Close all {n} windows"))]
    } else {
        let (i, label) = if minimized { (icon::RESTORE, "Restore") } else { (icon::MINIMIZE, "Minimize") };
        vec![Entry::item(MIN, i, label), Entry::item(CLOSE, icon::CLOSE, "Close window")]
    };
    if end_task {
        e.push(Entry::item(END_TASK, icon::WARN, "End task"));
    }
    e
}

/// A tile's menu, in Hull's look, above the tile (lit while it is open): the app's name and logo, then what can be done
/// with it.
fn tile_menu(dock: HWND, hit: Hit) {
    use super::menu::Entry;
    const OPEN: u32 = 1;
    const PIN: u32 = 2;
    const UNPIN: u32 = 3;
    const FOLDER: u32 = 4;
    /// Its windows, from here.
    const WINDOW: u32 = 100;
    /// The most of them the menu lists.
    const LISTED: usize = 10;
    let Some(tile) = tile_rect(dock, hit) else { return };
    super::screens::anchor_at(dock, tile, true);
    let anchor = super::screens::panel_anchor(&[]);
    let pins = super::config::get().dock_pinned.clone();
    let own = super::pins::own_exe();
    let Some((key, pinned, window, windows, name, logo)) = with_app(|a| {
        let tb = &a.taskbar;
        // The app's hidden minimized windows too: they can be brought back from here (from its pin, where every window has
        // a tile of its own).
        let all = if matches!(hit, Hit::Pin(_)) { apps(tb, &pins, |_| true) } else { all_tiles(tb, &pins, |_| true) };
        let tile = all.iter().find(|t| t.is(hit) || matches!(hit, Hit::Pin(i) if t.pin == Some(i)))?.clone();
        let id_of = |t: &Task| tb.app_ids.get(&(t.hwnd.0 as isize)).cloned().flatten();
        let key = tile.pin.and_then(|i| pins.get(i).cloned()).or_else(|| tile.task.as_ref().and_then(|t| super::pins::key_of(t.exe.as_deref(), id_of(t).as_deref(), &own)));
        let name = match (&key, &tile.task) {
            (Some(k), _) => super::pins::name(k, &a.index),
            (None, Some(t)) => t.title.clone(),
            _ => String::new(),
        };
        let logo = match &tile.task {
            Some(t) => tb.pics.get(&(t.hwnd.0 as isize)).cloned().flatten(),
            None => key.as_ref().and_then(|k| tb.pin_pics.get(k).cloned().flatten()),
        };
        Some((key, tile.pin.is_some(), tile.task.clone(), tile.windows.clone(), name, logo))
    })
    .flatten() else {
        return;
    };
    let n = windows.len();
    // Pictures never show a window's title.
    let separate = super::config::get().dock_separate_windows && !super::shots::active();
    let line = match (pinned, n) {
        // Which of the app's windows it is.
        (_, 1) if separate && !windows[0].title.is_empty() && windows[0].title != name => windows[0].title.clone(),
        (true, 0) => "Pinned · not open".to_string(),
        (true, 1) => "Pinned · 1 window".to_string(),
        (true, n) => format!("Pinned · {n} windows"),
        (false, 1) => "1 window".to_string(),
        (false, n) => format!("{n} windows"),
    };
    let mut e = Vec::new();
    if n > 1 {
        for (i, w) in windows.iter().take(LISTED).enumerate() {
            // Pictures never show a window's title (which can be private).
            let title = if super::shots::active() { format!("Window {}", i + 1) } else { w.title.clone() };
            e.push(Entry::choice(WINDOW + i as u32, if w.minimized { icon::MINIMIZE } else { icon::WINDOW }, title, sys::tasks::is_foreground(w.hwnd)));
        }
        e.push(Entry::Sep);
    }
    if key.is_some() {
        e.push(Entry::item(OPEN, icon::PLUS, if window.is_some() { "New window" } else { "Open" }));
        if pinned {
            e.push(Entry::item(UNPIN, icon::UNPIN, "Unpin from dock"));
        } else {
            e.push(Entry::item(PIN, icon::PIN, "Pin to dock"));
        }
        if key.as_deref().is_some_and(super::pins::is_program) {
            e.push(Entry::item(FOLDER, icon::FOLDER, "Show in folder"));
        }
    }
    if let Some(w) = &window {
        if !e.is_empty() {
            e.push(Entry::Sep);
        }
        e.extend(window_entries(n, w.minimized, sys::tasks::end_task_on()));
    }
    if e.is_empty() {
        return;
    }
    super::peek::close();
    with_app(|a| {
        a.taskbar.menu_for = Some((dock, hit));
        gdi::invalidate(dock);
    });
    let pick = move |id: u32| match id {
        OPEN => {
            if let Some(k) = &key {
                super::pins::launch(k, &[]);
            }
        }
        PIN | UNPIN => {
            if let Some(k) = key.clone() {
                super::config::update(|c| {
                    if id == PIN {
                        if !c.dock_pinned.iter().any(|p| p.eq_ignore_ascii_case(&k)) {
                            c.dock_pinned.push(k);
                        }
                    } else {
                        c.dock_pinned.retain(|p| !p.eq_ignore_ascii_case(&k));
                    }
                });
                pins_changed();
                super::settings::refresh();
            }
        }
        FOLDER => {
            if let Some(k) = &key {
                super::pins::show_in_folder(k);
            }
        }
        MIN => {
            if let Some(w) = &window {
                if w.minimized { sys::tasks::activate(w.hwnd) } else { sys::tasks::minimize(w.hwnd) }
            }
        }
        CLOSE => {
            if let Some(w) = &window {
                sys::tasks::close(w.hwnd);
            }
        }
        CLOSE_ALL => {
            for w in &windows {
                sys::tasks::close(w.hwnd);
            }
        }
        END_TASK => {
            let hwnds: Vec<_> = windows.iter().map(|w| w.hwnd).collect();
            if let Err(why) = sys::tasks::end_all(&hwnds) {
                super::island::hint(icon::WARN, why);
            }
        }
        id if id >= WINDOW => {
            if let Some(w) = windows.get((id - WINDOW) as usize) {
                sys::tasks::activate(w.hwnd);
            }
        }
        _ => {}
    };
    let closed = move || {
        with_app(|a| {
            a.taskbar.menu_for = None;
            gdi::invalidate(dock);
        });
    };
    super::menu::open((name, line, logo.map(super::menu::Mark::Picture)), e, super::menu::At::Bar(anchor), pick, closed);
}

const HSHELL_GETMINRECT: usize = 5;

/// What `HSHELL_GETMINRECT` points to: the window, and where its button is (16-bit numbers, as Windows has them here).
#[repr(C)]
struct MinRect {
    hwnd: HWND,
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

/// The four numbers Windows takes for a place on the screen. Pure.
fn shorts(r: &RECT) -> [i16; 4] {
    [r.left, r.top, r.right, r.bottom].map(|v| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
}

/// Where the window `w` has its tile, in screen pixels: on the dock of its screen, or another's. One whose tile is not there
/// while it is minimized (`hide_minimized`) belongs to the middle of the apps. None: no dock shows apps.
fn tile_place(a: &App, w: HWND) -> Option<RECT> {
    let c = super::config::get();
    if !c.dock_apps {
        return None;
    }
    // Its app's windows have one tile.
    let tile = all_tiles(&a.taskbar, &c.dock_pinned, |_| true).into_iter().find(|t| t.windows.iter().any(|x| x.hwnd == w))?;
    let on = |v: &DockView| v.hits.iter().find(|(_, h)| matches!(h, Hit::Task(x) if tile.windows.iter().any(|t| t.hwnd == *x))).map(|(r, _)| to_screen(v, *r));
    let screen = gdi::monitor_of(w);
    let docks = &a.taskbar.views;
    let here = docks.iter().find(|v| same(&v.monitor, &screen));
    here.and_then(on).or_else(|| docks.iter().find_map(on)).or_else(|| here.or(docks.first()).filter(|v| v.pill_seen()).map(|v| to_screen(v, middle(v.pill))))
}

/// A square in the middle of the apps' pill, as large as a tile. Pure.
fn middle(pill: R) -> R {
    let side = (pill.w.min(pill.h) - 12.0).max(1.0);
    R::new(pill.cx() - side / 2.0, pill.cy() - side / 2.0, side, side)
}

/// Answers `HSHELL_GETMINRECT` with the window's tile. Explorer's own taskbar, hidden as it is, has answered with where its
/// button would be (the middle of the screen's bottom); Hull is asked after it, and what it writes is what Windows uses.
/// False: the window has no tile, and Explorer's answer stands.
fn min_rect(lparam: LPARAM) -> bool {
    // Windows sends this one and waits for the answer. What was posted (by any program: the message has a name) points to
    // nothing of Hull's, and reading there would end it.
    let info = lparam.0 as *mut MinRect;
    if info.is_null() || unsafe { InSendMessageEx(None) } == ISMEX_NOSEND {
        return false;
    }
    let w = unsafe { (*info).hwnd };
    let Some(r) = with_app(|a| tile_place(a, w)).flatten() else { return false };
    let [left, top, right, bottom] = shorts(&r);
    unsafe { *info = MinRect { hwnd: w, left, top, right, bottom } };
    true
}

fn on_shell_hook(code: usize, lparam: LPARAM) {
    const HSHELL_WINDOWCREATED: usize = 1;
    const HSHELL_WINDOWDESTROYED: usize = 2;
    const HSHELL_WINDOWACTIVATED: usize = 4;
    const HSHELL_REDRAW: usize = 6;
    const HSHELL_APPCOMMAND: usize = 12;
    /// A window is on another screen now, however it got there: dragged, by Win+Shift+arrows, or by its program.
    const HSHELL_MONITORCHANGED: usize = 16;
    const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
    const HSHELL_FLASH: usize = 0x8006;
    let h = HWND(lparam.0 as *mut _);
    match code {
        HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => {
            if !h.is_invalid() {
                with_app(|a| {
                    a.mru.retain(|x| *x != h);
                    a.mru.insert(0, h);
                });
            }
            with_app(|a| {
                a.taskbar.wants.remove(&(h.0 as isize));
                gdi::invalidate(a.taskbar.hwnd);
            });
            super::opening::look(None);
            super::topbar::refresh();
            super::fullscreen_check();
            super::autohide::front_changed();
            // The window in front may have been minimized, or come back: its tile goes or returns now, not at the next
            // fallback refresh.
            if super::config::get().dock_hide_minimized {
                refresh_tasks_soon();
            }
        }
        // A window is being minimized or restored.
        HSHELL_GETMINRECT if super::config::get().dock_hide_minimized => refresh_tasks_soon(),
        HSHELL_WINDOWCREATED => {
            refresh_tasks_soon();
            super::opening::look(None);
        }
        HSHELL_FLASH => {
            refresh_tasks_soon();
            super::opening::look(Some(h));
            // Some flash a window that is in front already.
            if super::config::get().dock_attention && sys::tasks::front() != h {
                with_app(|a| {
                    a.taskbar.wants.insert(h.0 as isize);
                    gdi::invalidate(a.taskbar.hwnd);
                });
            }
        }
        HSHELL_WINDOWDESTROYED | HSHELL_REDRAW => refresh_tasks_soon(),
        HSHELL_MONITORCHANGED => window_moved(),
        HSHELL_APPCOMMAND => {
            // Only reaches us when no other shell took the key (Shell mode): the media and volume keys.
            let cmd = (util::hiword(lparam.0 as usize) & 0x0FFF) as u32;
            match cmd {
                8 => {
                    sys::audio::toggle_mute();
                }
                9 => {
                    sys::audio::step(-0.02);
                }
                10 => {
                    sys::audio::step(0.02);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn on_tick() {
    super::idle::tick();
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if N.load(std::sync::atomic::Ordering::Relaxed) % 60 == 59 {
        super::update::tick();
    }
    // The file edited by hand (Settings applies its own changes at once). Windows says when; else every other second, as
    // asking the disk is the dearest thing done here while idle.
    if N.load(std::sync::atomic::Ordering::Relaxed) % if super::following(super::Kept::Settings) { 60 } else { 2 } == 1 {
        super::watch_config();
    }
    super::beside_work_area();
    super::autohide::tick();
    // The control centre asks by itself while open, for how far it has got.
    if !with_app(|a| a.quick.pres.open).unwrap_or(false) {
        super::quick::follow_media(N.load(std::sync::atomic::Ordering::Relaxed));
    }
    // Pictures that were not ready when a window appeared are asked for again.
    if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 5 == 4 {
        with_app(|a| a.taskbar.ask_again = true);
    }
    if sys::tray::tick() {
        super::traysync::look(std::time::Duration::from_millis(300));
    }
    sys::appbar::keep_hidden();
    super::topbar::refresh();
    super::extras::tick();
    super::island::tick();
    super::fullscreen_check();
    super::quick::tick();
    // A fallback task refresh, for a title that changes without a shell-hook message. Every third second: each one asks
    // every window on the screen, which wakes Hull ~20 times; the shell hook already reports new, gone and retitled ones.
    if N.load(std::sync::atomic::Ordering::Relaxed) % 3 == 0 {
        refresh_tasks();
    }
    super::autohide::look();
    // The slower status, where Windows does not tell of it.
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n % 30 == 29 {
        super::quick::status_tick(n / 30);
        super::follow_sound();
    }
    if n % 120 == 119 {
        super::traysync::look(std::time::Duration::ZERO);
    }
}

/// Plugged in, unplugged, or another percent: shown now, not when the status is read again.
fn battery_changed() {
    let b = sys::status::battery();
    with_app(|a| {
        for s in [&mut a.taskbar.status, &mut a.quick.snapshot].into_iter().flatten() {
            s.battery = b;
        }
        for h in [a.topbar.hwnd, a.taskbar.hwnd, a.quick.hwnd] {
            gdi::invalidate(h);
        }
    });
}

/// The tray's icons changed: whatever shows them (the bar, the dock, the arrow's panel) draws again.
pub fn tray_changed() {
    let on_dock = super::config::get().zone_of("tray").is_some_and(|z| z > 2);
    let seen = tray::MODEL.with(|m| m.borrow().seen());
    with_app(|a| {
        // Many programs send their tip every second.
        if a.topbar.tray_seen == seen {
            return;
        }
        a.topbar.tray_seen = seen;
        gdi::invalidate(a.topbar.hwnd);
        if on_dock {
            gdi::invalidate(a.taskbar.hwnd);
        }
        // After them: they sort the icons between themselves and the panel.
        if a.topbar.flyout_open() {
            gdi::invalidate(a.topbar.flyout_hwnd());
        }
    });
}

fn on_mail() {
    let mails: Vec<Mail> = super::MAILBOX.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    for m in mails {
        // A film shows samples, not this PC.
        if super::film::on() && !matches!(m, Mail::Log(_) | Mail::StartImage(..)) {
            continue;
        }
        match m {
            Mail::Index(news) => {
                let (first, files) = with_app(|a| {
                    let first = a.index.is_empty();
                    if let Some(x) = news.apps {
                        a.index = x;
                    }
                    if let Some(x) = news.files {
                        a.files = x;
                    }
                    (first, a.files.iter().map(|f| f.len()).sum::<usize>())
                })
                .unwrap_or_default();
                crate::log!("search index {}: {} apps, {files} files", if first { "ready" } else { "read again" }, with_app(|a| a.index.len()).unwrap_or(0));
                super::idle::trim_soon();
                super::launcher::index_changed(first);
                // The pictures search shows first are fetched now, not when it opens.
                with_app(|a| super::launcher::fetch_pictures(a));
                super::warm::settle();
            }
            Mail::Quick(mut snap) => {
                with_app(|a| {
                    snap.brightness = snap.brightness.or(a.taskbar.brightness);
                    // How long the battery lasts is another number each time, and nothing shows it but the open control centre.
                    let same = |s: &Option<super::quick::Snapshot>| s.as_ref().is_some_and(|s| if a.quick.pres.open { *s == snap } else { s.looks_as(&snap) });
                    let new = !same(&a.quick.snapshot) || !same(&a.taskbar.status);
                    a.taskbar.brightness = snap.brightness;
                    a.quick.snapshot = Some(snap.clone());
                    a.taskbar.status = Some(snap);
                    // Read twice a minute; hardly ever different.
                    if new {
                        super::quick::redraw(a);
                    }
                });
                super::quick::check_airplane();
            }
            Mail::Toasts(list) => super::notif::on_list(list),
            Mail::Access(x) => super::notif::on_access(x),
            Mail::MediaArt(title, img) => super::quick::on_art(title, img),
            Mail::Power(m) => super::quick::on_power(m),
            Mail::StartImage(path, img) => with_app(|a| {
                a.taskbar.start_image = img.map(|i| (path, i));
                gdi::invalidate(a.taskbar.hwnd);
                // The start button may be on the top bar. Every screen's is drawn with the main one.
                gdi::invalidate(a.topbar.hwnd);
            })
            .unwrap_or(()),
            Mail::Media(m) => super::quick::on_media(m),
            Mail::Log(s) => crate::log!("{s}"),
            Mail::Call(f) => f(),
        }
    }
}

/// Puts `w` in front of `before`, or behind `after`, where one of them is among `mine`; false when neither is: it leaves
/// them. Pure.
fn put_beside(tasks: &mut Vec<Task>, mine: &[HWND], w: HWND, before: Option<HWND>, after: Option<HWND>) -> bool {
    let near = |h: Option<HWND>| h.filter(|h| *h != w && mine.contains(h));
    let (next, last) = (near(before), near(after));
    let Some(from) = tasks.iter().position(|t| t.hwnd == w).filter(|_| next.is_some() || last.is_some()) else { return false };
    let t = tasks.remove(from);
    let at = |h: Option<HWND>| tasks.iter().position(|t| Some(t.hwnd) == h);
    let to = at(next).or(at(last).map(|i| i + 1)).unwrap_or(from);
    tasks.insert(to, t);
    true
}

/// A tile dropped between two others (before none: at the end). A pinned app's tile moves its pin among the pins; another
/// window moves among the windows. Where every window has a tile, one dropped beside another of its app changes places with
/// those only; anywhere else its app's tiles go together, as on Windows' taskbar.
fn move_tile(h: Hit, before: Option<Hit>, after: Option<Hit>) {
    if let (true, Hit::Task(w)) = (super::config::get().dock_separate_windows, h) {
        let window = |h: Option<Hit>| if let Some(Hit::Task(w)) = h { Some(w) } else { None };
        let stays = with_app(|a| {
            let mine = all_windows_of(a, h);
            let stays = put_beside(&mut a.taskbar.tasks, &mine, w, window(before), window(after));
            for v in a.taskbar.views.iter().filter(|_| stays) {
                gdi::invalidate(v.hwnd);
            }
            stays
        });
        if stays == Some(true) {
            return;
        }
    }
    let pins = super::config::get().dock_pinned.clone();
    let pin_of_hit = |a: &App, h: Hit| -> Option<usize> {
        match h {
            Hit::Pin(i) => Some(i),
            Hit::Task(w) => tiles(&a.taskbar, &pins, |_| true).into_iter().find(|t| t.is(Hit::Task(w))).and_then(|t| t.pin),
            Hit::Search | Hit::Shelf | Hit::Item(_) => None,
        }
    };
    let Some((moved_pin, before_pin)) = with_app(|a| (pin_of_hit(a, h), before.and_then(|b| pin_of_hit(a, b)))) else { return };
    match moved_pin {
        Some(from) => {
            let mut p = pins.clone();
            let item = p.remove(from);
            // In front of another pin's tile, or after the last pin.
            let to = before_pin.map(|b| if b > from { b - 1 } else { b }).unwrap_or(p.len());
            p.insert(to.min(p.len()), item);
            if p != pins {
                super::config::update(|c| c.dock_pinned = p);
            }
            pins_changed();
        }
        None => {
            let Hit::Task(w) = h else { return };
            with_app(|a| {
                // The app's windows go together.
                let mine = all_windows_of(a, Hit::Task(w));
                let next = match before {
                    Some(h @ Hit::Task(_)) => all_windows_of(a, h),
                    _ => Vec::new(),
                };
                let tb = &mut a.taskbar;
                let (moved, mut rest): (Vec<Task>, Vec<Task>) = std::mem::take(&mut tb.tasks).into_iter().partition(|t| mine.contains(&t.hwnd));
                let to = rest.iter().position(|t| next.contains(&t.hwnd)).unwrap_or(rest.len());
                rest.splice(to..to, moved);
                tb.tasks = rest;
                // Every screen's dock shows the new order.
                for v in &tb.views {
                    gdi::invalidate(v.hwnd);
                }
            });
        }
    }
}

/// A tile that is dragged goes back to its place.
pub fn drag_cancel() {
    with_app(|a| {
        for v in &mut a.taskbar.views {
            (v.drag, v.pressed) = (None, None);
        }
    });
}

/// The pointer's place along the dock, in its pixels.
fn along(x: i32, y: i32) -> i32 {
    if super::config::get().dock_edge.vertical() { y } else { x }
}

/// The pointer on any screen's dock.
fn mouse(hwnd: HWND, msg: u32, lparam: LPARAM) -> LRESULT {
    super::autohide::stirred();
    let (x, y) = util::lparam_point(lparam);
    match msg {
        WM_LBUTTONDOWN => {
            super::tips::close();
            let hit = hit_at(hwnd, x, y);
            let p = along(x, y);
            if let Some(Hit::Item(super::topbar::Hit::Slide(id))) = hit {
                let at = with_app(|a| {
                    let v = a.taskbar.view(hwnd)?;
                    Some((v.hits.iter().find(|h| Some(h.1) == hit)?.0, v.surf.dip(x, y).0))
                })
                .flatten();
                if let Some((r, dx)) = at {
                    super::topbar::slide_press(id, r, dx);
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                return LRESULT(0);
            }
            with_app(|a| {
                if let Some(v) = a.taskbar.view(hwnd) {
                    v.pressed = hit;
                    // A tile can be dragged to a new place.
                    v.drag = match hit {
                        Some(h @ (Hit::Task(_) | Hit::Pin(_))) => Some((h, p, v.surf.dip(p, 0).0, false)),
                        _ => None,
                    };
                }
            });
            let shelf = matches!(hit, Some(Hit::Shelf | Hit::Item(super::topbar::Hit::Shelf)));
            if shelf {
                super::shelf::press_tile();
            }
            // An item at the ends can be moved along the dock, to the bar, or away.
            super::topbar::tray_press(match hit {
                Some(Hit::Item(h)) => Some(h),
                _ => None,
            });
            if let Some(Hit::Item(h)) = hit.filter(|_| !shelf) {
                if let Some(name) = super::topbar::item_of(h) {
                    super::itemdrag::press(super::itemdrag::Source::Item(name.to_string()));
                }
            }
            unsafe {
                SetCapture(hwnd);
            }
            gdi::invalidate(hwnd);
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            super::tips::close();
            unsafe {
                let _ = ReleaseCapture();
            }
            super::shelf::release();
            let pressed = with_app(|a| a.taskbar.view(hwnd).and_then(|v| v.pressed.take())).flatten();
            gdi::invalidate(hwnd);
            if msg == WM_LBUTTONUP && (super::topbar::slide_end() || super::topbar::drag_end() || super::itemdrag::release()) {
                return LRESULT(0);
            }
            // A drag ends where it was let go: the tile takes that place, and it was no click.
            let dropped = with_app(|a| {
                let Some(v) = a.taskbar.views.iter_mut().find(|v| v.hwnd == hwnd) else { return None };
                match v.drag.take() {
                    Some((h, _, _, true)) => Some((h, v.drop_before, v.drop_after)),
                    _ => None,
                }
            })
            .flatten()
            .map(|(h, before, after)| move_tile(h, before, after))
            .is_some();
            if dropped {
                super::ghost::unwatch();
                return LRESULT(0);
            }
            // A left click counts where it started and ended on the same tile.
            if msg == WM_RBUTTONUP || pressed == hit_at(hwnd, x, y) {
                on_click(hwnd, x, y, msg == WM_RBUTTONUP);
            }
        }
        WM_LBUTTONDBLCLK => {
            // A tray icon's double click is its program's; anything else, the second press is a press like any other.
            match hit_at(hwnd, x, y) {
                Some(hit @ Hit::Item(h @ super::topbar::Hit::Tray(_))) => {
                    if let Some(r) = tile_rect(hwnd, hit) {
                        super::topbar::item_click(hwnd, h, r, false, true, true);
                    }
                }
                _ => return mouse(hwnd, WM_LBUTTONDOWN, lparam),
            }
        }
        // All that is on the shelf, dragged out by its tile: it is over by the time this returns.
        WM_MOUSEMOVE if super::shelf::on_move(hwnd) => {
            with_app(|a| {
                if let Some(v) = a.taskbar.view(hwnd) {
                    (v.pressed, v.hover) = (None, None);
                }
            });
            gdi::invalidate(hwnd);
        }
        WM_MOUSEMOVE if with_app(|a| a.taskbar.view(hwnd).map(|v| v.surf.dip(x, y).0)).flatten().is_some_and(super::topbar::slide_move) => {}
        WM_MOUSEMOVE if super::topbar::tray_pressed() => {
            super::topbar::drag_move();
        }
        WM_MOUSEMOVE if super::itemdrag::on_move() => {
            with_app(|a| {
                if let Some(v) = a.taskbar.view(hwnd) {
                    v.pressed = None;
                }
            });
        }
        WM_MOUSEMOVE => {
            let p = along(x, y);
            let mut began = false;
            let redraw = with_app(|a| {
                let Some(v) = a.taskbar.view(hwnd) else { return false };
                let dx = v.surf.dip(p, 0).0;
                let mut redraw = false;
                if let Some(d) = v.drag.as_mut() {
                    // Past a few pixels, a press on a tile becomes a drag.
                    if !d.3 && (p - d.1).abs() > v.surf.px(6.0) {
                        d.3 = true;
                        began = true;
                        v.pressed = None;
                    }
                    d.2 = dx;
                    redraw |= d.3;
                }
                // Magnification follows the pointer.
                if super::config::get().dock_magnify > 0 {
                    v.mouse_x = Some(dx);
                    redraw = true;
                }
                redraw
            })
            .unwrap_or(false);
            if began {
                super::peek::close();
                super::ghost::watch();
            }
            if redraw {
                gdi::invalidate(hwnd);
                // Told when the pointer leaves, even from the empty part of the dock.
                track_leave(hwnd);
            }
            let hit = hit_at(hwnd, x, y);
            let changed = with_app(|a| {
                let v = a.taskbar.view(hwnd)?;
                let c = v.hover != hit;
                v.hover = hit;
                Some(c)
            })
            .flatten();
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                super::peek::hover(match hit {
                    Some(h @ Hit::Task(_)) => tile_rect(hwnd, h).map(|r| (with_app(|a| windows_of(a, hwnd, h)).unwrap_or_default(), super::screens::anchor_of(hwnd, r, true))),
                    _ => None,
                });
                track_leave(hwnd);
                super::tips::hover(hit.and_then(|h| tip(hwnd, h)));
            }
        }
        _ => {
            // WM_MOUSELEAVE
            with_app(|a| {
                if let Some(v) = a.taskbar.view(hwnd) {
                    v.hover = None;
                    v.mouse_x = None;
                }
            });
            super::peek::hover(None);
            super::tips::hover(None);
            gdi::invalidate(hwnd);
        }
    }
    LRESULT(0)
}

/// What resting on this says: a pinned app that is not running, the start button, an item at the dock's ends. An open app has
/// its preview (its name alone where previews are off).
fn tip(dock: HWND, hit: Hit) -> Option<super::tips::Tip> {
    let r = tile_rect(dock, hit)?;
    let c = super::config::get();
    let (text, command) = with_app(|a| {
        // Win+1 to Win+0 go by the main dock's order.
        let nth = || {
            let n = apps(&a.taskbar, &c.dock_pinned, |t| !hidden(t)).iter().position(|t| t.is(hit) || t.hit == hit)?;
            super::commands::find(&format!("app-{}", n + 1)).map(|c| c.id)
        };
        Some(match hit {
            Hit::Search => ("Search".to_string(), "search"),
            Hit::Shelf => ("Shelf".to_string(), "shelf"),
            Hit::Item(x) => super::topbar::say(a, x),
            Hit::Pin(i) => (super::pins::name(c.dock_pinned.get(i)?, &a.index), nth().unwrap_or("")),
            Hit::Task(_) if c.dock_previews => return None,
            // Which of the app's windows it is.
            Hit::Task(h) if c.dock_separate_windows => (a.taskbar.tasks.iter().find(|t| t.hwnd == h)?.title.clone(), nth().unwrap_or("")),
            Hit::Task(h) => {
                let t = a.taskbar.tasks.iter().find(|t| t.hwnd == h)?;
                let id = a.taskbar.app_ids.get(&(h.0 as isize)).cloned().flatten();
                let key = super::pins::key_of(t.exe.as_deref(), id.as_deref(), &super::pins::own_exe());
                (key.map(|k| super::pins::name(&k, &a.index)).unwrap_or_else(|| t.title.clone()), nth().unwrap_or(""))
            }
        })
    })
    .flatten()?;
    Some(super::tips::Tip { text, command, at: super::screens::anchor_of(dock, r, true) })
}

fn track_leave(hwnd: HWND) {
    super::tips::track_leave(hwnd);
}

/// Another screen's dock: it draws with the main one and answers the pointer; everything else is the main one's.
unsafe extern "system" fn view_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEMOVE | 0x02A3 => mouse(hwnd, msg, lparam),
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam, lparam);
            LRESULT(0)
        }
        super::WM_HULL_APPBAR => {
            if wparam.0 == 1 {
                let shell = with_app(|a| a.taskbar.shell).unwrap_or(false);
                place(hwnd, shell, false);
            }
            LRESULT(0)
        }
        // On its screen, or that screen's scaling is another one now.
        WM_DPICHANGED => {
            let fits = with_app(|a| {
                let v = a.taskbar.view(hwnd)?;
                let t = if super::config::get().dock_edge.vertical() { v.rest.right - v.rest.left } else { v.rest.bottom - v.rest.top };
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
    let (shellhook, created) = with_app(|a| (a.taskbar.shellhook_msg, a.taskbar.taskbar_created_msg)).unwrap_or((0, 0));
    if msg != 0 && msg == shellhook {
        on_shell_hook(wparam.0, lparam);
        // Windows asks where a window that is minimized or brought back has its button: it flies there.
        return LRESULT((wparam.0 == HSHELL_GETMINRECT && min_rect(lparam)) as isize);
    }
    if msg != 0 && msg == created {
        // Explorer (re)made its taskbar, and a new one knows no strips: ask for every dock's and bar's again, and hide its
        // taskbar again if we were asked to.
        super::place_bars();
        sys::appbar::keep_hidden();
        return LRESULT(0);
    }
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEMOVE | 0x02A3 => mouse(hwnd, msg, lparam),
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam, lparam);
            LRESULT(0)
        }
        // WM_CLIPBOARDUPDATE: something was copied (clipboard history).
        0x031D => {
            super::clipboard::on_update();
            super::capture::on_update();
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_TICK => on_tick(),
                TIMER_TASKS => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TASKS);
                    }
                    refresh_tasks();
                    super::autohide::look();
                    super::opening::listed();
                    super::topbar::refresh();
                }
                TIMER_PLACE => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_PLACE);
                    }
                    super::place_bars();
                }
                TIMER_QUIT => unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                },
                super::opening::TIMER_OPENING => super::opening::look(None),
                super::autohide::TIMER_AUTOHIDE => super::autohide::poll(),
                super::autohide::TIMER_WINDOWS => super::autohide::on_timer(),
                super::warm::TIMER_WARM => super::warm::step(),
                super::shots::TIMER_SHOT if super::film::on() => super::film::step(),
                super::shots::TIMER_SHOT => super::shots::step(),
                _ => {}
            }
            LRESULT(0)
        }
        super::WM_HULL_FRAME => {
            anim::tick();
            LRESULT(0)
        }
        super::WM_HULL_TRAY => {
            tray_changed();
            // Balloons programs asked for become Hull banners.
            let balloons: Vec<tray::Balloon> = tray::MODEL.with(|m| std::mem::take(&mut m.borrow_mut().balloons));
            for b in balloons {
                super::notif::banner_from_balloon(b);
            }
            LRESULT(0)
        }
        super::WM_HULL_KEY => {
            super::on_key(wparam.0, lparam.0);
            LRESULT(0)
        }
        super::WM_HULL_MAILBOX => {
            on_mail();
            LRESULT(0)
        }
        super::WM_HULL_VOLUME => {
            let v = sys::audio::Volume { level: wparam.0 as f32 / 1000.0, muted: lparam.0 != 0 };
            let show = with_app(|a| {
                let changed = a.taskbar.volume != Some(v);
                a.taskbar.volume = Some(v);
                if changed {
                    super::quick::redraw(a);
                }
                changed && (a.opts.osd || a.mode == sys::mode::Mode::Shell)
            });
            if show == Some(true) {
                super::island::level(super::island::Level::Volume, if v.muted { None } else { Some(v.level) });
            }
            LRESULT(0)
        }
        super::WM_HULL_OUTPUT => {
            super::output_changed();
            LRESULT(0)
        }
        super::WM_HULL_BRIGHTNESS => {
            let b = wparam.0 as u8;
            let show = with_app(|a| {
                a.taskbar.brightness = Some(b);
                if let Some(s) = a.quick.snapshot.as_mut() {
                    s.brightness = Some(b);
                }
                gdi::invalidate(a.quick.hwnd);
                a.opts.osd || a.mode == sys::mode::Mode::Shell
            });
            if show == Some(true) {
                super::island::level(super::island::Level::Brightness, Some(b as f32 / 100.0));
            }
            LRESULT(0)
        }
        super::WM_HULL_APPBAR => {
            // ABN_POSCHANGED (1): another appbar moved; ask again. ABN_FULLSCREENAPP (2): a full-screen app opened or closed.
            if wparam.0 == 1 {
                place(hwnd, false, false);
            } else if wparam.0 == 2 {
                super::fullscreen_check();
            }
            LRESULT(0)
        }
        // Unlocked, or this session is on the screen again: keys were let go of unheard.
        WM_WTSSESSION_CHANGE => {
            if matches!(wparam.0 as u32, WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT) {
                sys::keys::check_held();
            }
            // Locked or unlocked with something in the hand.
            super::itemdrag::let_go();
            LRESULT(0)
        }
        // A device came or went (DBT_DEVNODES_CHANGED).
        WM_DEVICECHANGE => {
            if wparam.0 == 7 {
                super::quick::follow_status();
            }
            LRESULT(1)
        }
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMPOWERSTATUSCHANGE as usize {
                battery_changed();
                // Windows blurs nothing while it saves energy.
                super::see_through();
            }
            match super::idle::on_power(wparam.0, lparam) {
                // Off: the clock and the polling stop (nothing is drawn).
                Some(false) => {
                    super::itemdrag::let_go();
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TICK);
                        let _ = KillTimer(Some(hwnd), super::autohide::TIMER_AUTOHIDE);
                    }
                }
                // On: everything catches up at once.
                Some(true) => {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_TICK, 1000, None);
                    }
                    on_tick();
                    super::power_menu::awake_again();
                    // What came in the dark waits in the panel: a night's worth of banners is no way to be greeted.
                    with_app(|a| a.notif.first_poll = true);
                    super::notif::look_now();
                    with_app(super::autohide::configure);
                    super::redraw_all();
                }
                None => {}
            }
            LRESULT(1)
        }
        // In the middle of a drawing, by which it moved: what is asked of the app now is not answered, and the dock would be put
        // back where it shows, and stay there.
        WM_DPICHANGED if with_app(|_| ()).is_none() => {
            super::ui_call(super::place_bars);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let shell = with_app(|a| a.taskbar.shell).unwrap_or(false);
            place(hwnd, shell, false);
            // Screens may have come or gone: one dock and bar on each, as the settings ask.
            super::screens::sync();
            if msg == WM_DISPLAYCHANGE {
                // Explorer may hear of the new screens after Hull, and until then answers for the old ones: asked again
                // once it knows.
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_PLACE, 1500, None);
                }
                super::quick::screens_changed();
            }
            LRESULT(0)
        }
        WM_INPUT => {
            for h in PAD.with(|p| p.borrow_mut().input(lparam)) {
                super::on_trackpad(h);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

thread_local! {
    static PAD: std::cell::RefCell<sys::touchpad::Touchpad> = std::cell::RefCell::new(Default::default());
}

/// The middle of a program's tile on the screen, in pixels (`selftest dock`).
pub fn tile_of(exe: &str) -> Option<(i32, i32)> {
    let hit = with_app(|a| {
        let w = a.taskbar.tasks.iter().find(|t| t.exe.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(exe)))?.hwnd;
        tiles(&a.taskbar, &super::config::get().dock_pinned, |_| true).into_iter().find(|t| t.is(Hit::Task(w))).map(|t| (a.taskbar.hwnd, t.hit))
    })
    .flatten()?;
    let r = tile_rect(hit.0, hit.1)?;
    Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

/// The same for one window's (it may be one tile with others of its app).
pub fn tile_of_window(w: isize) -> Option<(i32, i32)> {
    let hit = Hit::Task(HWND(w as *mut _));
    let hit = with_app(|a| tiles(&a.taskbar, &super::config::get().dock_pinned, |_| true).into_iter().find(|t| t.is(hit)).map(|t| (a.taskbar.hwnd, t.hit))).flatten()?;
    let r = tile_rect(hit.0, hit.1)?;
    Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

/// Draws it now, for what needs to know where things are on it (and `selftest speed`).
pub fn draw_now() {
    with_app(|a| a.taskbar.draw_hidden());
    with_app(render);
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn end_task_is_offered_when_windows_has_it_on() {
        use super::super::menu::Entry;
        let labels = |n, end_task| {
            let e = window_entries(n, false, end_task).into_iter();
            e.map(|e| match e {
                Entry::Item { label, .. } => label,
                Entry::Sep => "-".into(),
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(labels(1, false), ["Minimize", "Close window"]);
        assert_eq!(labels(1, true), ["Minimize", "Close window", "End task"]);
        assert_eq!(labels(3, false), ["Close all 3 windows"]);
        assert_eq!(labels(3, true), ["Close all 3 windows", "End task"]);
    }

    #[test]
    fn magnification_peaks_under_the_pointer_and_fades() {
        assert!((magnify_at(0.0, 48.0) - 1.0).abs() < 1e-6);
        assert!(magnify_at(48.0, 48.0) > magnify_at(96.0, 48.0));
        assert!(magnify_at(200.0, 48.0) < 0.01, "a tile far away does not grow");
    }

    #[test]
    fn the_four_edges_are_one_layout() {
        // 10 along, 5 in from the edge, 40 by 30, in a window 60 thick.
        let r = |e| {
            let r = map(e, 60.0, 10.0, 5.0, 40.0, 30.0);
            (r.x, r.y, r.w, r.h)
        };
        assert_eq!(r(Edge::Bottom), (10.0, 25.0, 40.0, 30.0));
        assert_eq!(r(Edge::Top), (10.0, 5.0, 40.0, 30.0));
        assert_eq!(r(Edge::Left), (5.0, 10.0, 30.0, 40.0));
        assert_eq!(r(Edge::Right), (25.0, 10.0, 30.0, 40.0));
        // Parts that show nothing take no room and no line.
        assert_eq!(parts([0.0, 40.0, 0.0, 30.0]), ([0.0, 0.0, 40.0, 40.0 + PART_GAP], 70.0 + PART_GAP));
        assert_eq!(parts([0.0, 0.0]).1, 0.0);
    }

    #[test]
    fn what_is_on_the_dock_reaches_the_screens_edge() {
        let w = |n: usize| Hit::Task(HWND(n as *mut _));
        // Two tiles 11 in from the edge (islands), then 6 (the bar), on a dock 60 thick; a pixel at 125% is 0.8.
        for edge in super::super::config::EDGES.map(|e| e.0) {
            for v in [11.0, 6.0] {
                let hits = [(map(edge, 60.0, 100.0, v, 40.0, 40.0), w(1)), (map(edge, 60.0, 146.0, v, 40.0, 40.0), Hit::Search)];
                // The middle of the pixel `d` in from the edge, `u` along.
                let at = |u: f32, d: f32| {
                    let p = map(edge, 60.0, u, d, 0.0, 0.0);
                    hit_in(&hits, edge, p.x, p.y)
                };
                for d in [0.4, 4.0, 30.0] {
                    assert_eq!([at(120.0, d), at(143.0, d), at(150.0, d), at(300.0, d)], [Some(w(1)), None, Some(Hit::Search), None], "{edge:?}, {v} in, {d} from the edge");
                }
                assert_eq!(at(120.0, 55.0), None, "{edge:?}: not on the inner side");
            }
            // Two above each other: at the edge it is the outer one, and each has its own place.
            let two = [(map(edge, 60.0, 100.0, 30.0, 20.0, 18.0), w(1)), (map(edge, 60.0, 100.0, 12.0, 20.0, 18.0), w(2))];
            let at = |d: f32| {
                let p = map(edge, 60.0, 110.0, d, 0.0, 0.0);
                hit_in(&two, edge, p.x, p.y)
            };
            assert_eq!([at(0.4), at(20.0), at(40.0)], [Some(w(2)), Some(w(2)), Some(w(1))], "{edge:?}");
        }
    }

    #[test]
    fn an_island_can_be_pressed_at_the_edge_and_nothing_beside_it() {
        let _held = draw::tests::LOOK.lock();
        for (edge, total, len) in [(Edge::Bottom, 250.0, 360.0), (Edge::Top, 250.0, 360.0), (Edge::Left, 360.0, 250.0), (Edge::Right, 360.0, 250.0)] {
            for scale in [1.0, 1.25, 1.5, 1.75] {
                // One island, 5 in from the edge and 52 thick, from 20 to 120 of the dock.
                let px = draw::tests::pixels(scale, |c| {
                    to_the_edge(c, edge, total, 26.0, 88.0, 5.0 + 26.0);
                    dock_panel(c, map(edge, total, 20.0, 5.0, 100.0, 52.0));
                });
                let (w, h) = ((360.0 * scale) as i32, (250.0 * scale) as i32);
                // How much there is of the pixel `d` pixels in from the edge.
                let seen = |u: f32, d: i32| {
                    let u = (u * scale) as i32;
                    let (x, y) = match edge {
                        Edge::Bottom => (u, h - 1 - d),
                        Edge::Top => (u, d),
                        Edge::Left => (d, u),
                        Edge::Right => (w - 1 - d, u),
                    };
                    px[((y * w + x) * 4 + 3) as usize]
                };
                for d in 0..(20.0 * scale) as i32 {
                    let gap = [26.5, 40.0, 70.0, 113.0].map(|u| seen(u, d));
                    assert!(gap.iter().all(|a| *a > 0), "{edge:?} at {scale}, {d} px in: {gap:?}");
                    assert_eq!([150.0, len - 10.0].map(|u| seen(u, d)), [0, 0], "{edge:?} at {scale}: clicks go through beside it");
                }
                // Nobody sees it: the least a pixel can have.
                assert_eq!(seen(70.0, 0), 1, "{edge:?} at {scale}");
            }
        }
    }

    #[test]
    fn drops_find_their_end_of_the_dock() {
        let pill = Some((400.0, 600.0));
        assert_eq!(drop_zone(50.0, 1000.0, pill), 5);
        assert_eq!(drop_zone(390.0, 1000.0, pill), 3, "close beside the pill is the pill");
        assert_eq!(drop_zone(590.0, 1000.0, pill), 4);
        assert_eq!(drop_zone(900.0, 1000.0, pill), 6);
        assert_eq!(drop_zone(500.0, 1000.0, None), 3);
    }

    #[test]
    fn a_tile_stands_for_the_window_used_last() {
        let w = |n: usize| HWND(n as *mut _);
        assert_eq!(latest(&[w(1), w(2), w(3)], &[w(9), w(3), w(1)]), Some(w(3)));
        assert_eq!(latest(&[w(1), w(2)], &[]), Some(w(1)));
        assert_eq!(latest(&[], &[w(1)]), None);
    }

    #[test]
    fn a_window_changes_places_with_its_own_apps() {
        let w = |n: usize| HWND(n as *mut _);
        // 1, 2 and 4 are one app's, 3 and 5 others'.
        let mine = [w(1), w(2), w(4)];
        let put = |n: usize, before: Option<usize>, after: Option<usize>| {
            let mut tasks: Vec<Task> = (1..=5).map(|n| Task { hwnd: w(n), title: String::new(), pid: 1, exe: None, minimized: false }).collect();
            let stays = put_beside(&mut tasks, &mine, w(n), before.map(w), after.map(w));
            (stays, tasks.iter().map(|t| t.hwnd.0 as usize).collect::<Vec<_>>())
        };
        assert_eq!(put(4, Some(1), None), (true, vec![4, 1, 2, 3, 5]));
        assert_eq!(put(4, Some(2), Some(1)), (true, vec![1, 4, 2, 3, 5]));
        assert_eq!(put(1, Some(3), Some(4)), (true, vec![2, 3, 4, 1, 5]), "behind its app's last");
        assert_eq!(put(1, None, Some(5)), (false, vec![1, 2, 3, 4, 5]), "away from them: the app moves");
        assert_eq!(put(1, Some(3), Some(5)), (false, vec![1, 2, 3, 4, 5]));
    }

    #[test]
    fn several_tiles_of_a_pin_glide_apart() {
        let t = |n: usize, pin| Tile { hit: Hit::Task(HWND(n as *mut _)), task: None, windows: Vec::new(), pin };
        let pins = ["a.exe".to_string(), "b.exe".to_string()];
        let k = glide_keys(&[t(1, Some(0)), t(2, Some(0)), t(3, Some(1)), t(4, None), t(5, None)], &pins);
        assert!((0..5).all(|i| k[..i].iter().all(|o| *o != k[i])), "{k:?}");
        // The first keeps the pin's, which it had before the app was started.
        assert_eq!(k[0], glide_keys(&[Tile { hit: Hit::Pin(0), ..t(1, Some(0)) }], &pins)[0]);
    }

    #[test]
    fn a_new_title_does_not_redraw_the_dock() {
        let t = |n: usize, title: &str, minimized| Task { hwnd: HWND(n as *mut _), title: title.into(), pid: 1, exe: None, minimized };
        let was = [t(1, "Song one", false), t(2, "Mail", false)];
        assert!(same_tiles(&was, &[t(1, "Song two", false), t(2, "Mail (1)", false)]));
        assert!(!same_tiles(&was, &[t(1, "Song one", true), t(2, "Mail", false)]));
        assert!(!same_tiles(&was, &was[..1]) && !same_tiles(&was, &[t(2, "Mail", false), t(1, "Song one", false)]));
    }

    #[test]
    fn a_minimized_apps_tile_is_dimmed_to_a_little_over_half() {
        assert_eq!(dimmed(0.0), 1.0);
        assert!((dimmed(1.0) - 0.55).abs() < 1e-6);
        // On the way, between the two; never past them.
        assert!(dimmed(0.5) < 1.0 && dimmed(0.5) > 0.55);
        assert_eq!(dimmed(2.0), dimmed(1.0));
    }

    #[test]
    fn a_window_on_another_screen_changes_docks() {
        let t = |n: usize| Task { hwnd: HWND(n as *mut _), title: String::new(), pid: 1, exe: None, minimized: false };
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let main = r(0, 0, 1920, 1080);
        let list = [t(1), t(2)];
        // Beside, below, above, to the left; larger ones too.
        for other in [r(1920, 0, 4480, 1440), r(0, 1080, 1920, 2160), r(-300, -1440, 2260, 0), r(-1080, -400, 0, 1520)] {
            assert!(!same_docks((&list, &[main, main]), (&list, &[main, other])) && !same_docks((&list, &[main, other]), (&list, &[main, main])));
            assert!(same_docks((&list, &[main, other]), (&list, &[main, other])));
        }
        assert!(same_docks((&list, &[]), (&list, &[])), "every dock shows them all");
        assert!(!same_docks((&list, &[]), (&list, &[main, main])), "from now on each its own");
    }

    #[test]
    fn a_place_on_the_screen_is_told_in_sixteen_bits() {
        assert_eq!(shorts(&RECT { left: 425, top: 5, right: 462, bottom: 38 }), [425, 5, 462, 38]);
        // A screen above or to the left of the main one has places below zero.
        assert_eq!(shorts(&RECT { left: -1920, top: -2160, right: -1883, bottom: -2127 }), [-1920, -2160, -1883, -2127]);
        assert_eq!(shorts(&RECT { left: 40000, top: -40000, right: 0, bottom: 0 }), [i16::MAX, i16::MIN, 0, 0]);
        assert_eq!(std::mem::size_of::<MinRect>(), std::mem::size_of::<HWND>() + 8);
    }

    #[test]
    fn a_window_with_no_tile_belongs_to_the_middle_of_the_apps() {
        let m = middle(R::new(100.0, 4.0, 400.0, 56.0));
        assert_eq!((m.x, m.y, m.w, m.h), (278.0, 10.0, 44.0, 44.0));
        // Down a side.
        let m = middle(R::new(4.0, 100.0, 56.0, 400.0));
        assert_eq!((m.x, m.y, m.w, m.h), (10.0, 278.0, 44.0, 44.0));
    }

    #[test]
    fn a_dragged_tile_lands_between_the_centres_it_passed() {
        let c = [10.0, 60.0, 110.0];
        assert_eq!(landing(&c, 0.0), 0);
        assert_eq!(landing(&c, 70.0), 2);
        assert_eq!(landing(&c, 500.0), 3);
    }
}
