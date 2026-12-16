//! Hull's own small menu, opened from what was clicked: a tile or an item on the dock or the bar, or a control. A header
//! with a logo or an icon and a name, then rows with an icon each (a tick when it is what is on now). It grows out of the tile it belongs to and fades (only fades with reduced motion);
//! arrows, Enter and Esc work, and a click anywhere else closes it.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, theme};
use super::{App, gdi, with_app};
use crate::sys::tasks::Picture;
use crate::util;

const W: f32 = 236.0;
const ROW: f32 = 32.0;
const SEP: f32 = 11.0;
const PAD: f32 = 6.0;
const HEAD: f32 = 50.0;
/// Room around the panel for its shadow.
const M: f32 = 26.0;

#[derive(Clone, Debug)]
pub enum Entry {
    Item { id: u32, icon: &'static str, label: String, on: bool },
    Sep,
}

/// What a menu's header shows.
#[derive(Clone)]
pub enum Mark {
    Picture(Picture),
    Icon(&'static str),
}

/// Where a menu opens.
#[derive(Clone, Copy)]
pub enum At {
    /// From an item on a bar or the dock.
    Bar(super::screens::Anchor),
    /// At a screen point (pixels), down and to the right of it when there is room.
    Point(i32, i32),
}

impl Entry {
    pub fn item(id: u32, icon: &'static str, label: impl Into<String>) -> Entry {
        Entry::Item { id, icon, label: label.into(), on: false }
    }

    /// A choice, ticked when it is the one now.
    pub fn choice(id: u32, icon: &'static str, label: impl Into<String>, on: bool) -> Entry {
        Entry::Item { id, icon, label: label.into(), on }
    }
}

type Pick = Box<dyn FnOnce(u32)>;
type Closed = Box<dyn FnOnce()>;

pub struct Menu {
    pub hwnd: HWND,
    pub open: bool,
    surf: Surface,
    t: Tween,
    header: (String, String, Option<Mark>),
    entries: Vec<Entry>,
    sel: Option<usize>,
    pressed: Option<usize>,
    rows: Vec<(R, usize)>,
    origin: (i32, i32),
    /// Where it grows from, in its own DIPs (the middle of the tile's edge).
    from: (f32, f32),
    /// Which way that is from its resting place (pixels it slides).
    slide: (f32, f32),
    pick: Option<Pick>,
    closed: Option<Closed>,
}

impl Menu {
    pub fn create() -> Menu {
        let class = gdi::register_class("HullMenu", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Menu {
            hwnd,
            open: false,
            surf: Surface::new(hwnd),
            t: Tween::new(0.0),
            header: Default::default(),
            entries: Vec::new(),
            sel: None,
            pressed: None,
            rows: Vec::new(),
            origin: (0, 0),
            from: (0.0, 0.0),
            slide: (0.0, 0.0),
            pick: None,
            closed: None,
        }
    }
}

fn height(entries: &[Entry]) -> f32 {
    HEAD + PAD + entries.iter().map(|e| if matches!(e, Entry::Sep) { SEP } else { ROW }).sum::<f32>() + PAD
}

/// Where a menu `w`×`h` goes when opened at a point: its corner there, kept on the screen `s`. Pure.
pub fn at_point((x, y): (i32, i32), s: RECT, w: i32, h: i32, gap: i32) -> (i32, i32) {
    let x = if x + w + gap <= s.right { x } else { x - w };
    let y = if y + h + gap <= s.bottom { y } else { y - h };
    (x.clamp(s.left + gap, (s.right - w - gap).max(s.left + gap)), y.clamp(s.top + gap, (s.bottom - h - gap).max(s.top + gap)))
}

/// Opens the menu. `header`: a name, a line under it and a logo or icon. `pick` gets the chosen row's id; `closed` runs
/// however it closes (after `pick`). Opened from a control (`At::Point`), the control centre stays open under it.
pub fn open(header: (String, String, Option<Mark>), entries: Vec<Entry>, at: At, pick: impl FnOnce(u32) + 'static, closed: impl FnOnce() + 'static) {
    close();
    let Some(hwnd) = with_app(|a| a.menu.hwnd) else { return };
    match at {
        At::Bar(_) => super::close_popups_except(hwnd),
        At::Point(..) => {}
    }
    with_app(|a| {
        let m = &mut a.menu;
        let h = height(&entries);
        let (pw, ph) = (m.surf.px(W), m.surf.px(h));
        let gap = m.surf.px(super::screens::GAP);
        let (x, y) = match at {
            At::Bar(a) => {
                m.from = a.origin(W, h, M);
                m.slide = a.toward(4.0);
                a.place(pw, ph, gap)
            }
            At::Point(px, py) => {
                let p = at_point((px, py), gdi::monitor_at(px, py), pw, ph, gap);
                m.from = (M + if p.0 < px - 4 { W } else { 0.0 }, M + if p.1 < py - 4 { h } else { 0.0 });
                m.slide = (0.0, 0.0);
                p
            }
        };
        m.origin = (x - m.surf.px(M), y - m.surf.px(M));
        m.header = header;
        m.entries = entries;
        m.sel = None;
        m.pressed = None;
        m.pick = Some(Box::new(pick));
        m.closed = Some(Box::new(closed));
        m.open = true;
        m.t.set(0.0);
        m.t.to(1.0, if anim::reduced() { 120 } else { 170 }, Curve::Out);
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.menu.open || !a.menu.t.done() {
        return;
    }
    a.menu.open = true;
    a.menu.t.set(1.0);
    render(a);
    a.menu.open = false;
    a.menu.t.set(0.0);
    render(a);
}

/// Closes it (the close animation runs; `closed` runs now).
pub fn close() {
    let closed = with_app(|a| {
        let m = &mut a.menu;
        if !m.open {
            return None;
        }
        m.open = false;
        m.pick = None;
        m.t.to(0.0, 110, Curve::Out);
        gdi::invalidate(m.hwnd);
        m.closed.take()
    })
    .flatten();
    if let Some(f) = closed {
        f();
    }
}

fn render(a: &mut App) {
    let m = &mut a.menu;
    let t = m.t.value();
    if !m.open && m.t.done() {
        gdi::hide(m.hwnd);
        if m.surf.w > 0 {
            m.surf.rest();
        }
        return;
    }
    let h = height(&m.entries);
    let (sel, pressed) = (m.sel, m.pressed);
    let (name, line, logo) = m.header.clone();
    let entries = m.entries.clone();
    let reduced = anim::reduced();
    let (fx, fy) = m.from;
    let slide = m.slide;
    let mut rows = Vec::new();
    m.surf.draw(W + M * 2.0, h + M * 2.0, |c| {
        // Grows out of the tile: from 96 % at the edge nearest it.
        let s = if reduced { 1.0 } else { 0.96 + 0.04 * t };
        c.with_transform(s, fx, fy, 0.0, 0.0, |c| {
            c.panel(M, M, W, h, 14.0);
            // Header: the app's logo and name, and a quieter line under it.
            let hx = M + 14.0;
            let icon_sz = 26.0;
            let iy = M + (HEAD - icon_sz) / 2.0;
            match logo {
                Some(Mark::Picture(p)) => c.picture(p, hx, iy, icon_sz, 1.0),
                Some(Mark::Icon(i)) => {
                    c.rrect(hx, iy, icon_sz, icon_sz, 8.0, theme::fill_sel());
                    c.icon(i, hx + icon_sz / 2.0, iy + icon_sz / 2.0, 15.0, theme::text(), 1.8);
                }
                None => c.letter_tile(&name, R::new(hx, iy, icon_sz, icon_sz), 7.0),
            }
            let tx = hx + icon_sz + 11.0;
            let tw = W - (tx - M) - 14.0;
            c.text(&name, tx, M + 8.0, tw, 19.0, &Text::new(13.5, theme::text()).w(600));
            c.text(&line, tx, M + 26.0, tw, 16.0, &Text::new(11.5, theme::muted()));
            c.rect(M + 12.0, M + HEAD - 0.5, W - 24.0, 1.0, theme::border());
            let mut y = M + HEAD + PAD;
            for (i, e) in entries.iter().enumerate() {
                match e {
                    Entry::Sep => {
                        c.rect(M + 12.0, y + SEP / 2.0, W - 24.0, 1.0, theme::border());
                        y += SEP;
                    }
                    Entry::Item { icon, label, on: ticked, .. } => {
                        let r = R::new(M + PAD, y, W - PAD * 2.0, ROW);
                        let on = sel == Some(i);
                        let ps = if pressed == Some(i) { 0.98 } else { 1.0 };
                        c.with_transform(ps, r.cx(), r.cy(), 0.0, 0.0, |c| {
                            if on {
                                c.rrect(r.x, r.y, r.w, r.h, 8.0, theme::fill_sel());
                            }
                            let col = if on { theme::text() } else { theme::text_2() };
                            c.icon(icon, r.x + 18.0, r.cy(), 15.0, if on { theme::accent() } else { theme::muted() }, 1.7);
                            c.text(label, r.x + 36.0, r.y + 7.0, r.w - 46.0 - if *ticked { 18.0 } else { 0.0 }, 19.0, &Text::new(13.0, col).w(if on { 500 } else { 400 }));
                            if *ticked {
                                c.icon(draw::icon::CHECK, r.right() - 14.0, r.cy(), 13.0, theme::accent(), 2.0);
                            }
                        });
                        rows.push((r, i));
                        y += ROW;
                    }
                }
            }
        });
    });
    m.rows = rows;
    let (dx, dy) = if reduced { (0, 0) } else { (m.surf.px(slide.0 * (1.0 - t)), m.surf.px(slide.1 * (1.0 - t))) };
    m.surf.present(m.origin.0 + dx, m.origin.1 + dy, t);
    if !m.t.done() {
        anim::frame(m.hwnd);
    }
}

fn row_at(x: i32, y: i32) -> Option<usize> {
    with_app(|a| {
        let (dx, dy) = a.menu.surf.dip(x, y);
        a.menu.rows.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, i)| *i)
    })
    .flatten()
}

fn run(i: usize) {
    let picked = with_app(|a| {
        let id = match a.menu.entries.get(i) {
            Some(Entry::Item { id, .. }) => *id,
            _ => return None,
        };
        a.menu.pick.take().map(|f| (f, id))
    })
    .flatten();
    close();
    if let Some((f, id)) = picked {
        f(id);
    }
}

fn step(delta: i32) {
    with_app(|a| {
        let n = a.menu.entries.len() as i32;
        if n == 0 {
            return;
        }
        let mut i = a.menu.sel.map(|s| s as i32).unwrap_or(if delta > 0 { -1 } else { n });
        for _ in 0..n {
            i = (i + delta).rem_euclid(n);
            if !matches!(a.menu.entries[i as usize], Entry::Sep) {
                break;
            }
        }
        a.menu.sel = Some(i as usize);
        gdi::invalidate(a.menu.hwnd);
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let r = row_at(x, y);
            let changed = with_app(|a| {
                let c = a.menu.sel != r;
                a.menu.sel = r;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            let r = row_at(x, y);
            if r.is_none() {
                // Outside the panel (its shadow margin): as a click elsewhere.
                close();
                return LRESULT(0);
            }
            with_app(|a| a.menu.pressed = r);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let pressed = with_app(|a| a.menu.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            if let Some(i) = row_at(x, y).filter(|i| Some(*i) == pressed) {
                run(i);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close(),
                0x26 => step(-1),
                0x28 | 0x09 => step(1),
                0x0D | 0x20 => {
                    if let Some(i) = with_app(|a| a.menu.sel).flatten() {
                        run(i);
                    }
                }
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
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_at_the_pointer_and_stays_on_screen() {
        let s = RECT { left: 0, top: 0, right: 1000, bottom: 800 };
        assert_eq!(at_point((100, 100), s, 200, 300, 8), (100, 100));
        assert_eq!(at_point((950, 700), s, 200, 300, 8), (750, 400), "no room: the other way");
        assert_eq!(at_point((2, 2), s, 200, 300, 8), (8, 8));
    }
}
