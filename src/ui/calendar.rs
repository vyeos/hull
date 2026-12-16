//! The calendar: a month at a glance, opened from the clock (on the bar, the island or the dock). Today's date on top,
//! then the month with today marked; arrows (or the wheel, or ← →) go through the months, the month's name brings today
//! back. Weeks start on the day Windows' region settings say.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::{App, gdi, with_app};
use crate::util;

const CELL: f32 = 38.0;
const PAD: f32 = 16.0;
const W: f32 = CELL * 7.0 + PAD * 2.0;
const HEAD: f32 = 70.0;
const NAV: f32 = 40.0;
const DOW: f32 = 26.0;
const M: f32 = 26.0;

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Prev,
    Next,
    Today,
    Day(i32),
}

pub struct Calendar {
    pub hwnd: HWND,
    pub open: bool,
    surf: Surface,
    t: Tween,
    /// The month shown: (year, month 1..12).
    shown: (i32, u32),
    /// Sliding between months: -1 / 1 for the way it went, 0 when still.
    slide: Tween,
    hits: Vec<(R, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    origin: (i32, i32),
    anchor: super::screens::Anchor,
}

impl Calendar {
    pub fn create() -> Calendar {
        let class = gdi::register_class("HullCalendar", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Calendar { hwnd, open: false, surf: Surface::new(hwnd), t: Tween::new(0.0), shown: (2026, 1), slide: Tween::new(0.0), hits: Vec::new(), hover: None, pressed: None, origin: (0, 0), anchor: Default::default() }
    }
}

// ------------------------------------------------------------------------------------------------------------ dates (pure)

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day of the week, 0 Monday .. 6 Sunday.
pub fn weekday(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d as i32).rem_euclid(7); // 0 Sunday
    ((sun0 + 6) % 7) as u32
}

/// The month `delta` months from (y, m).
pub fn add_months(y: i32, m: u32, delta: i32) -> (i32, u32) {
    let i = y * 12 + (m as i32 - 1) + delta;
    (i.div_euclid(12), (i.rem_euclid(12) + 1) as u32)
}

/// The 42 days a month's grid shows (six weeks from the week of the 1st, weeks starting on `first` 0 Monday .. 6
/// Sunday): each as (day, offset: -1 last month, 0 this one, 1 next).
pub fn grid(y: i32, m: u32, first: u32) -> Vec<(u32, i32)> {
    let lead = (weekday(y, m, 1) + 7 - first) % 7;
    let (py, pm) = add_months(y, m, -1);
    let prev = days_in(py, pm);
    let n = days_in(y, m);
    (0..42)
        .map(|i| {
            let d = i as i32 - lead as i32 + 1;
            if d < 1 {
                ((prev as i32 + d) as u32, -1)
            } else if d as u32 > n {
                (d as u32 - n, 1)
            } else {
                (d as u32, 0)
            }
        })
        .collect()
}

fn today() -> (i32, u32, u32) {
    let t = super::film::local_time();
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

/// The first day of the week from the region settings (0 Monday .. 6 Sunday).
fn first_day() -> u32 {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
    let mut buf = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    if n > 0 { (buf[0].wrapping_sub(b'0' as u16) as u32).min(6) } else { 0 }
}

// ------------------------------------------------------------------------------------------------------------ the panel

fn height() -> f32 {
    HEAD + NAV + DOW + CELL * 6.0 + PAD
}

pub fn toggle() {
    if with_app(|a| a.calendar.open).unwrap_or(false) {
        close();
        return;
    }
    open();
}

pub fn open() {
    super::autohide::wake();
    let Some(hwnd) = with_app(|a| a.calendar.hwnd) else { return };
    super::close_popups_except(hwnd);
    let at = super::screens::panel_anchor(&["clock", "island"]);
    with_app(|a| {
        let c = &mut a.calendar;
        let (y, m, _) = today();
        c.shown = (y, m);
        c.slide.set(0.0);
        c.hover = None;
        c.pressed = None;
        c.anchor = at;
        let (x, y) = at.place(c.surf.px(W), c.surf.px(height()), c.surf.px(super::screens::GAP));
        c.origin = (x - c.surf.px(M), y - c.surf.px(M));
        c.open = true;
        c.t.set(0.0);
        c.t.to(1.0, if anim::reduced() { 120 } else { 180 }, Curve::Out);
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
    with_app(|a| gdi::invalidate(a.topbar.hwnd));
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.calendar.open || !a.calendar.t.done() {
        return;
    }
    a.calendar.open = true;
    a.calendar.t.set(1.0);
    render(a);
    a.calendar.open = false;
    a.calendar.t.set(0.0);
    render(a);
}

pub fn close() {
    with_app(|a| {
        let c = &mut a.calendar;
        if !c.open {
            return;
        }
        c.open = false;
        c.t.to(0.0, 110, Curve::Out);
        gdi::invalidate(c.hwnd);
        gdi::invalidate(a.topbar.hwnd);
    });
}

fn go(delta: i32) {
    with_app(|a| {
        let c = &mut a.calendar;
        c.shown = add_months(c.shown.0, c.shown.1, delta);
        if !anim::reduced() {
            c.slide.set(delta.signum() as f32);
            c.slide.to(0.0, 220, Curve::Out);
        }
        gdi::invalidate(c.hwnd);
    });
}

fn back_to_today() {
    let (y, m, _) = today();
    let cur = with_app(|a| a.calendar.shown).unwrap_or((y, m));
    let delta = (y * 12 + m as i32) - (cur.0 * 12 + cur.1 as i32);
    if delta != 0 {
        go(delta);
    }
}

fn render(a: &mut App) {
    let c = &mut a.calendar;
    let t = c.t.value();
    if !c.open && c.t.done() {
        gdi::hide(c.hwnd);
        if c.surf.w > 0 {
            c.surf.rest();
        }
        return;
    }
    let h = height();
    let (ty, tm, td) = today();
    let (sy, sm) = c.shown;
    let first = first_day();
    let days = grid(sy, sm, first);
    let slide = c.slide.value();
    let (hover, pressed) = (c.hover, c.pressed);
    let reduced = anim::reduced();
    let mut hits = Vec::new();
    c.surf.draw(W + M * 2.0, h + M * 2.0, |cv| {
        let s = if reduced { 1.0 } else { 0.96 + 0.04 * t };
        cv.with_transform(s, M + W / 2.0, M, 0.0, 0.0, |cv| {
            cv.panel(M, M, W, h, 16.0);
            let x0 = M + PAD;
            // Today, large.
            cv.text(DAYS[weekday(ty, tm, td) as usize], x0, M + 14.0, W - PAD * 2.0, 18.0, &Text::new(12.5, theme::accent()).w(600));
            cv.text(&format!("{} {} {}", td, MONTHS[(tm - 1) as usize], ty), x0, M + 32.0, W - PAD * 2.0, 28.0, &Text::new(20.0, theme::text()).w(600));
            // The month shown, and the arrows.
            let ny = M + HEAD;
            let title = format!("{} {}", MONTHS[(sm - 1) as usize], sy);
            let tt = Text::new(13.5, if hover == Some(Hit::Today) { theme::text() } else { theme::text_2() }).w(600);
            let tw = draw::measure(&title, &tt) + 16.0;
            let title_r = R::new(x0 - 8.0, ny + 6.0, tw, 28.0);
            if hover == Some(Hit::Today) && (sy, sm) != (ty, tm) {
                cv.rrect(title_r.x, title_r.y, title_r.w, title_r.h, 14.0, theme::fill_hover().alpha(1.4));
            }
            cv.text(&title, title_r.x + 8.0, title_r.y, tw, title_r.h, &tt);
            hits.push((title_r, Hit::Today));
            for (k, (hit, ic)) in [(Hit::Prev, icon::CHEVRON_LEFT), (Hit::Next, icon::CHEVRON_RIGHT)].into_iter().enumerate() {
                let r = R::new(M + W - PAD - 64.0 + k as f32 * 34.0, ny + 6.0, 30.0, 28.0);
                let ps = if pressed == Some(hit) { 0.92 } else { 1.0 };
                cv.with_transform(ps, r.cx(), r.cy(), 0.0, 0.0, |cv| {
                    if hover == Some(hit) {
                        cv.rrect(r.x, r.y, r.w, r.h, 14.0, theme::fill_hover().alpha(1.4));
                    }
                    cv.icon(ic, r.cx(), r.cy(), 13.0, if hover == Some(hit) { theme::text() } else { theme::muted() }, 1.9);
                });
                hits.push((r, hit));
            }
            // The days of the week.
            let gy = ny + NAV;
            for i in 0..7u32 {
                let name = &DAYS[((first + i) % 7) as usize][..2];
                cv.text(name, x0 + i as f32 * CELL, gy, CELL, DOW, &Text::new(11.0, theme::faint()).w(600).center());
            }
            // The grid, sliding in from the side it came from.
            let dy0 = gy + DOW;
            cv.with_clip(M, dy0 - 2.0, W, CELL * 6.0 + 4.0, 0.0, 1.0 - slide.abs() * 0.6, |cv| {
                let shift = slide * 28.0;
                for (i, (d, off)) in days.iter().enumerate() {
                    let r = R::new(x0 + (i % 7) as f32 * CELL + shift, dy0 + (i / 7) as f32 * CELL, CELL, CELL);
                    let is_today = *off == 0 && (sy, sm, *d) == (ty, tm, td);
                    let weekend = ((first + (i % 7) as u32) % 7) >= 5;
                    let key = Hit::Day(*off * 100 + *d as i32);
                    let (cx, cy) = (r.cx(), r.cy());
                    if is_today {
                        cv.circle(cx, cy, 15.0, theme::accent());
                    } else if hover == Some(key) {
                        cv.circle(cx, cy, 15.0, theme::fill_hover().alpha(1.5));
                    }
                    let col = if is_today {
                        theme::BLACK
                    } else if *off != 0 {
                        theme::faint().alpha(0.7)
                    } else if weekend {
                        theme::muted()
                    } else {
                        theme::text()
                    };
                    cv.text(&d.to_string(), r.x, r.y, r.w, r.h, &Text::new(12.5, col).w(if is_today { 700 } else { 500 }).num().center());
                    hits.push((r, key));
                }
            });
        });
    });
    c.hits = hits;
    let (dx, dy) = if reduced { (0, 0) } else { let d = c.anchor.toward(4.0 * (1.0 - t)); (c.surf.px(d.0), c.surf.px(d.1)) };
    c.surf.present(c.origin.0 + dx, c.origin.1 + dy, t);
    if !c.t.done() || !c.slide.done() {
        anim::frame(c.hwnd);
    }
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.calendar.surf.dip(x, y);
        a.calendar.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| *h)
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
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            if with_app(|a| std::mem::replace(&mut a.calendar.hover, h) != h).unwrap_or(false) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            with_app(|a| a.calendar.pressed = h);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let pressed = with_app(|a| a.calendar.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            match hit_at(x, y).filter(|h| Some(*h) == pressed) {
                Some(Hit::Prev) => go(-1),
                Some(Hit::Next) => go(1),
                Some(Hit::Today) => back_to_today(),
                // A day of the month before or after: that month.
                Some(Hit::Day(k)) if k < 0 => go(-1),
                Some(Hit::Day(k)) if k >= 100 => go(1),
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = util::hiword(wparam.0) as i16;
            go(if delta > 0 { -1 } else { 1 });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close(),
                0x25 | 0x21 => go(-1),
                0x27 | 0x22 => go(1),
                0x24 | 0x54 => back_to_today(),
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
    fn dates() {
        assert_eq!(weekday(2026, 12, 15), 1, "15 December 2026 is a Tuesday");
        assert_eq!(weekday(2000, 1, 1), 5, "a Saturday");
        assert_eq!(weekday(2024, 2, 29), 3, "a Thursday");
        assert_eq!(days_in(2024, 2), 29);
        assert_eq!(days_in(2100, 2), 28);
        assert_eq!(add_months(2026, 12, 1), (2027, 1));
        assert_eq!(add_months(2026, 1, -1), (2025, 12));
        assert_eq!(add_months(2026, 5, -17), (2024, 12));
    }

    #[test]
    fn the_grid_starts_on_the_first_day_of_the_week() {
        // December 2026 starts on a Tuesday.
        let g = grid(2026, 12, 0);
        assert_eq!(g[0], (30, -1), "Monday 30 November");
        assert_eq!(g[1], (1, 0));
        assert_eq!(g[31], (31, 0));
        assert_eq!(g[32], (1, 1));
        let g = grid(2026, 12, 6);
        assert_eq!(g[0], (29, -1), "weeks from Sunday: Sunday 29 November");
        assert_eq!(g[2], (1, 0));
        assert_eq!(g.len(), 42);
    }
}
