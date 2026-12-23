//! One dock and one top bar on each screen, when the settings ask for it (`[dock] all_monitors`, `[topbar]
//! all_monitors`). The main screen's are the ones Hull always has; the others are drawn by the same code with their own
//! window, size and pointer state, and share what they show (the windows, the tray, the status).
//!
//! Also where every panel goes. A panel (the control centre, notifications, the calendar, the tray, a menu, a window
//! preview) belongs to a bar: it opens on the inner side of it, `GAP` away from what is drawn there, centred on the item it
//! came from and kept on the screen. Opened by a key, it goes to where its item is now, so a shortcut and a click put it
//! in the same place. While it is open, its bar stays.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, RECT};

use super::config::Edge;
use super::gdi;

/// Between a bar (what is drawn of it) and anything opened from it, and between a panel and the screen's edges (DIPs).
pub const GAP: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Bar,
    Dock,
}

/// Where a panel belongs: the item it opened from (screen pixels) and the bar that holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub item: RECT,
    pub edge: Edge,
    /// The bar's inner side: the y (or x, on a side edge) its picture ends at, in pixels.
    pub line: i32,
    pub screen: RECT,
    /// None: opened from no bar (there is none to show): the corner.
    pub host: Option<Host>,
}

thread_local! {
    /// The screen the last panel was asked for from (a bar or dock there was used), for a moment.
    static ASKED: Cell<Option<(RECT, std::time::Instant)>> = const { Cell::new(None) };
    /// The item a panel is being opened from now, for a moment.
    static ANCHOR: Cell<Option<(Anchor, std::time::Instant)>> = const { Cell::new(None) };
    /// The bar the panel that is open belongs to.
    static HOST: Cell<Option<Host>> = const { Cell::new(None) };
}

/// The anchor for an item (screen pixels) on a bar's or dock's window.
pub fn anchor_of(hwnd: HWND, item: RECT, on_dock: bool) -> Anchor {
    let (edge, line, screen) = if on_dock { super::taskbar::inner_line(hwnd) } else { super::topbar::inner_line(hwnd) };
    Anchor { item, edge, line, screen, host: Some(if on_dock { Host::Dock } else { Host::Bar }) }
}

/// An item of a bar (or the dock) was clicked to open a panel: the panel opens on its screen, at it.
pub fn anchor_at(hwnd: HWND, item: RECT, on_dock: bool) {
    point_at(hwnd);
    ANCHOR.with(|a| a.set(Some((anchor_of(hwnd, item, on_dock), std::time::Instant::now()))));
}

/// Forgets what was last clicked: what opens next was asked for another way (a shortcut, the trackpad, the command line). A
/// click that closed a panel would else still place the next one.
pub fn forget_anchor() {
    ANCHOR.with(|a| a.set(None));
}

/// Where a panel goes now: at what was just clicked; else at the first of `items` that is on a bar or the dock; else at the
/// end of whichever bar shows; else the top right corner. Its bar is kept shown while it is open (see `host`).
pub fn panel_anchor(items: &[&str]) -> Anchor {
    let a = ANCHOR.with(|a| a.take()).filter(|(_, t)| t.elapsed().as_millis() < 1500).map(|(a, _)| a).unwrap_or_else(|| default_anchor(items));
    HOST.with(|h| h.set(a.host));
    a
}

fn default_anchor(items: &[&str]) -> Anchor {
    let s = panel_screen();
    for item in items {
        if let Some((h, r)) = super::topbar::item_rect(item, &s) {
            return anchor_of(h, r, false);
        }
        if let Some((h, r)) = super::taskbar::item_rect(item, &s) {
            return anchor_of(h, r, true);
        }
    }
    let (dock_empty, bar_empty) = super::config::empty();
    let c = super::config::get();
    // The far end of the bar (or the dock), where such items usually sit.
    let end = |edge: Edge, line: i32, host: Host| {
        let item = if edge.vertical() { RECT { left: line, top: s.bottom - 1, right: line, bottom: s.bottom } } else { RECT { left: s.right - 1, top: line, right: s.right, bottom: line } };
        Anchor { item, edge, line, screen: s, host: Some(host) }
    };
    if !bar_empty {
        if let Some((_, line, _)) = super::topbar::main_line() {
            return end(c.bar_edge, line, Host::Bar);
        }
    }
    if !dock_empty {
        if let Some((_, line, _)) = super::taskbar::main_line() {
            return end(c.dock_edge, line, Host::Dock);
        }
    }
    Anchor { item: RECT { left: s.right - 1, top: s.top, right: s.right, bottom: s.top }, edge: Edge::Top, line: s.top, screen: s, host: None }
}

impl Anchor {
    /// Where a panel `w`×`h` pixels goes (its top-left, without the shadow margin), `gap` pixels from the bar: centred on
    /// the item and kept on the screen. Pure.
    pub fn place(&self, w: i32, h: i32, gap: i32) -> (i32, i32) {
        let s = self.screen;
        let fit = |v: i32, lo: i32, hi: i32| v.clamp(lo, hi.max(lo));
        let x = fit((self.item.left + self.item.right) / 2 - w / 2, s.left + gap, s.right - gap - w);
        let y = fit((self.item.top + self.item.bottom) / 2 - h / 2, s.top + gap, s.bottom - gap - h);
        match self.edge {
            Edge::Top => (x, self.line + gap),
            Edge::Bottom => (x, (self.line - gap - h).max(s.top + gap)),
            Edge::Left => (self.line + gap, y),
            Edge::Right => ((self.line - gap - w).max(s.left + gap), y),
        }
    }

    /// How high a panel can be without lying over the bar it is at or leaving the screen, `gap` pixels free at both ends. Pure.
    pub fn room(&self, gap: i32) -> i32 {
        let (top, bottom) = match self.edge {
            Edge::Top => (self.line, self.screen.bottom),
            Edge::Bottom => (self.screen.top, self.line),
            _ => (self.screen.top, self.screen.bottom),
        };
        bottom - top - gap * 2
    }

    /// Where in a panel `w`×`h` (DIPs, at `m` from its window's corner) it grows from: the side facing the bar. Pure.
    pub fn origin(&self, w: f32, h: f32, m: f32) -> (f32, f32) {
        match self.edge {
            Edge::Top => (m + w / 2.0, m),
            Edge::Bottom => (m + w / 2.0, m + h),
            Edge::Left => (m, m + h / 2.0),
            Edge::Right => (m + w, m + h / 2.0),
        }
    }

    /// A step of `d` away from the panel's resting place toward the bar, which it slides from. Pure.
    pub fn toward(&self, d: f32) -> (f32, f32) {
        match self.edge {
            Edge::Top => (0.0, -d),
            Edge::Bottom => (0.0, d),
            Edge::Left => (-d, 0.0),
            Edge::Right => (d, 0.0),
        }
    }
}

impl Default for Anchor {
    fn default() -> Self {
        Anchor { item: RECT::default(), edge: Edge::Top, line: 0, screen: RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, host: None }
    }
}

/// The bar the open panel belongs to (kept shown while it is open).
pub fn host() -> Option<Host> {
    HOST.with(|h| h.get())
}

/// How far in from a screen edge the main screen's bar (or dock) there reaches now, in DIPs (0: none, or hidden).
pub fn inset(a: &super::App, edge: Edge) -> f32 {
    let c = super::config::get();
    let (dock_empty, bar_empty) = super::config::empty();
    let mut d: f32 = 0.0;
    if c.bar_edge == edge && !bar_empty {
        d = d.max(super::topbar::visible_thickness() * a.bar_reveal.value());
    }
    if c.dock_edge == edge && !dock_empty {
        d = d.max(super::taskbar::visible_thickness() * a.dock_reveal.value());
    }
    d
}

/// The same with the bar or dock out, whether it is now or not: for what keeps its place while they come and go.
pub fn inset_at_rest(edge: Edge) -> f32 {
    let c = super::config::get();
    let (dock_empty, bar_empty) = super::config::empty();
    let bar = if c.bar_edge == edge && !bar_empty { super::topbar::visible_thickness() } else { 0.0 };
    let dock = if c.dock_edge == edge && !dock_empty { super::taskbar::visible_thickness() } else { 0.0 };
    bar.max(dock)
}

/// Screens came or went, or the settings changed: one dock and bar on each screen that should have them.
pub fn sync() {
    super::taskbar::sync_screens();
    super::topbar::sync_screens();
    super::autohide::screen_changed();
}

/// A bar or dock window was used: a panel it opens goes to its screen.
pub fn point_at(hwnd: HWND) {
    ASKED.with(|a| a.set(Some((gdi::monitor_of(hwnd), std::time::Instant::now()))));
}

/// Where a panel opens: the screen a bar or dock was just used on, else (one bar or dock per screen) the screen under the
/// pointer, else the main screen.
pub fn panel_screen() -> RECT {
    let c = super::config::get();
    let asked = ASKED.with(|a| a.take()).filter(|(_, t)| t.elapsed().as_millis() < 1500).map(|(r, _)| r);
    match asked {
        Some(r) => r,
        None if c.bar_all_monitors || c.dock_all_monitors => gdi::pointer_monitor(),
        None => gdi::screen(),
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    const S: RECT = RECT { left: 0, top: 0, right: 1800, bottom: 1000 };

    fn at(l: i32, t: i32, edge: Edge, line: i32) -> Anchor {
        Anchor { item: RECT { left: l, top: t, right: l + 30, bottom: t + 30 }, edge, line, screen: S, host: None }
    }

    #[test]
    fn panels_open_beside_their_bar() {
        // Under the top bar: centred on the item; at the corner, kept on the screen.
        assert_eq!(at(885, 2, Edge::Top, 30).place(400, 500, 10), (700, 40));
        assert_eq!(at(1750, 2, Edge::Top, 30).place(400, 500, 10), (1390, 40));
        assert_eq!(at(4, 2, Edge::Top, 30).place(400, 500, 10), (10, 40));
        // Above the dock, the same distance away.
        assert_eq!(at(885, 950, Edge::Bottom, 942).place(400, 500, 10), (700, 432));
        // Beside a side bar.
        assert_eq!(at(4, 480, Edge::Left, 52).place(400, 300, 10), (62, 345));
        assert_eq!(at(1760, 980, Edge::Right, 1748).place(400, 300, 10), (1338, 690));
        // Taller than the room above the dock: kept on the screen.
        assert_eq!(at(885, 950, Edge::Bottom, 942).place(400, 2000, 10).1, 10);
    }
}
