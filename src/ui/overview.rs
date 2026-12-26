//! Task View (Win+Tab): every window as a live preview on a dimmed screen, the virtual desktops along the top.
//! Click a preview (or arrows and Enter) to switch to it, the cross or a middle click closes that window, Esc, Win+Tab or a
//! click on the empty screen closes the view. It opens at once: a key opens it.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw::{self, R, Surface, Text, icon, theme};
use super::{App, gdi, with_app};
use crate::sys::tasks::{self, Task};
use crate::sys::thumbs::{self, Thumbs};
use crate::util;

const HEAD: f32 = 34.0;
const GAP: f32 = 24.0;
const TIMER_REFRESH: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Card(usize),
    Close(usize),
    Desktop(usize),
}

pub struct Overview {
    pub hwnd: HWND,
    pub open: bool,
    items: Vec<Task>,
    sel: usize,
    hover: Option<Hit>,
    hits: Vec<(R, Hit)>,
    surf: Surface,
    thumbs: Thumbs,
    /// Each window's size in pixels (for its preview's shape), measured when the view opens.
    sizes: Vec<(f32, f32)>,
    desktops: (usize, usize),
}

impl Overview {
    pub fn create() -> Overview {
        let class = gdi::register_class("HullOverview", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Overview { hwnd, open: false, items: Vec::new(), sel: 0, hover: None, hits: Vec::new(), surf: Surface::new(hwnd), thumbs: Thumbs::default(), sizes: Vec::new(), desktops: (1, 0) }
    }
}

pub fn toggle() {
    if with_app(|a| a.overview.open).unwrap_or(false) {
        close();
    } else {
        open();
    }
}

pub fn open() {
    let Some(hwnd) = with_app(|a| a.overview.hwnd) else { return };
    super::close_popups_except(hwnd);
    super::switcher::cancel();
    let mru = with_app(|a| a.mru.clone()).unwrap_or_default();
    let items = super::switcher::order(tasks::list(), &mru);
    let fg = tasks::front();
    let desktops = crate::sys::desktops::read();
    with_app(|a| {
        let o = &mut a.overview;
        o.sizes = items
            .iter()
            .map(|t| {
                let mut r = RECT::default();
                unsafe {
                    let _ = GetWindowRect(t.hwnd, &mut r);
                }
                let s = o.thumbs.source_size(hwnd, t.hwnd).map(|(w, h)| (w as f32, h as f32));
                s.unwrap_or(((r.right - r.left).max(1) as f32, (r.bottom - r.top).max(1) as f32))
            })
            .collect();
        o.sel = items.iter().position(|t| t.hwnd == fg).unwrap_or(0);
        o.items = items;
        o.hover = None;
        o.open = true;
        o.desktops = desktops;
        render(a);
    });
    draw::show(hwnd, true, true);
    tasks::activate(hwnd);
}

pub fn close() {
    with_app(|a| {
        if a.overview.open {
            a.overview.open = false;
            a.overview.thumbs.clear();
            gdi::hide(a.overview.hwnd);
            // A screen-sized picture: not kept while closed.
            a.overview.surf.release();
            super::idle::trim_soon();
        }
    });
}

/// Where the previews go on a screen of this size: under the desktops, above the line of help. Pure.
fn room(sw: f32, sh: f32) -> R {
    let top = super::topbar::HEIGHT + 18.0 + 36.0 + 16.0;
    R::new(28.0, top, sw - 56.0, sh - top - 52.0)
}

/// The size of one preview's cell, its header included. A few windows do not fill the screen: it would look as if one of
/// them was open. Pure.
fn cell(cols: usize, rows: usize, area: R) -> (f32, f32) {
    let w = (area.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = (area.h - GAP * (rows - 1) as f32) / rows as f32;
    (w.min(area.w * 0.7), h.min(area.h * 0.8))
}

/// Columns and rows for `n` previews in a `w` x `h` area, near the shape of a screen. Pure.
pub fn grid(n: usize, w: f32, h: f32) -> (usize, usize) {
    if n == 0 {
        return (1, 1);
    }
    let mut best = (1, n, 0.0f32);
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let cw = (w - GAP * (cols - 1) as f32) / cols as f32;
        let ch = (h - GAP * (rows - 1) as f32) / rows as f32 - HEAD;
        // The size a 16:10 preview gets in such a cell.
        let k = (cw / 16.0).min(ch / 10.0);
        if k > best.2 {
            best = (cols, rows, k);
        }
    }
    (best.0, best.1)
}

fn render(a: &mut App) {
    let pics = a.taskbar.pics.clone();
    let o = &mut a.overview;
    if !o.open {
        return;
    }
    let s = gdi::screen();
    let scale = o.surf.scale;
    let (sw, sh) = ((s.right - s.left) as f32 / scale, (s.bottom - s.top) as f32 / scale);
    let items = o.items.clone();
    let sizes = o.sizes.clone();
    let (sel, hover, desktops) = (o.sel, o.hover, o.desktops);
    let mut hits = Vec::new();
    let mut thumbs: Vec<(usize, R)> = Vec::new();
    o.surf.draw(sw, sh, |c| {
        c.rect(0.0, 0.0, sw, sh, theme::BLACK.alpha(0.62));
        // The desktops, along the top.
        let top = super::topbar::HEIGHT + 18.0;
        let (n_d, cur_d) = desktops;
        let dw = 132.0;
        let dx0 = sw / 2.0 - (n_d as f32 * (dw + 10.0) - 10.0) / 2.0;
        for i in 0..n_d {
            let r = R::new(dx0 + i as f32 * (dw + 10.0), top, dw, 36.0);
            let on = i == cur_d;
            let hov = hover == Some(Hit::Desktop(i));
            c.rrect(r.x, r.y, r.w, r.h, 18.0, if on || hov { theme::solid_sel() } else { theme::solid() });
            if on {
                c.rrect_line(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 18.0, theme::accent().alpha(0.9), 1.5);
            }
            c.text(&format!("Desktop {}", i + 1), r.x, r.y + 9.0, r.w, 20.0, &Text::new(13.0, if on { theme::text() } else { theme::text_2() }).w(if on { 600 } else { 500 }).center());
            hits.push((r, Hit::Desktop(i)));
        }
        if items.is_empty() {
            c.text("No windows open", 0.0, sh / 2.0 - 12.0, sw, 24.0, &Text::new(16.0, theme::text_2()).center());
            return;
        }
        // The previews.
        let area = room(sw, sh);
        let (cols, rows) = grid(items.len(), area.w, area.h);
        let (cw, ch) = cell(cols, rows, area);
        let total_h = rows as f32 * ch + (rows - 1) as f32 * GAP;
        for (i, t) in items.iter().enumerate() {
            let (row, col) = (i / cols, i % cols);
            let in_row = if row == rows - 1 { items.len() - row * cols } else { cols };
            let row_w = in_row as f32 * cw + (in_row - 1) as f32 * GAP;
            let cell = R::new(area.cx() - row_w / 2.0 + col as f32 * (cw + GAP), area.cy() - total_h / 2.0 + row as f32 * (ch + GAP), cw, ch);
            let on = i == sel;
            let hov = matches!(hover, Some(Hit::Card(j)) | Some(Hit::Close(j)) if j == i);
            // The preview's own shape inside the cell, under a header row.
            let (w, h) = sizes.get(i).copied().unwrap_or((16.0, 10.0));
            let (px_, py_, pw, ph) = thumbs::fit(w, h, cell.x, cell.y + HEAD, cell.w, cell.h - HEAD);
            let card = R::new(px_ - 8.0, py_ - HEAD, pw + 16.0, ph + HEAD + 8.0);
            c.rrect(card.x, card.y, card.w, card.h, 14.0, if on || hov { theme::solid_sel() } else { theme::solid() });
            if on {
                c.rrect_line(card.x, card.y, card.w, card.h, 14.0, theme::accent().alpha(0.95), 2.0);
            }
            // Header: icon, title, and a close button on hover.
            let ir = R::new(card.x + 10.0, card.y + 8.0, 18.0, 18.0);
            match pics.get(&(t.hwnd.0 as isize)).cloned().flatten() {
                _ if util::class_name(t.hwnd) == "HullSettings" => c.keel(ir, theme::icon()),
                Some(p) => c.picture(&p, ir.x, ir.y, ir.w, 1.0),
                None => c.letter_tile(&t.title, ir, 5.0),
            }
            let exe = t.exe.as_deref().map(util::file_name).unwrap_or("");
            let label = if t.title.is_empty() { exe.to_string() } else { t.title.clone() };
            c.text(&label, ir.right() + 8.0, card.y + 8.0, card.w - 72.0, 20.0, &Text::new(12.5, theme::text()).w(500));
            if hov {
                let xr = R::new(card.right() - 32.0, card.y + 5.0, 24.0, 24.0);
                if hover == Some(Hit::Close(i)) {
                    c.rrect(xr.x, xr.y, xr.w, xr.h, 6.0, theme::DANGER.alpha(0.9));
                }
                c.icon(icon::CLOSE, xr.cx(), xr.cy(), 14.0, theme::text(), 1.8);
                hits.push((xr, Hit::Close(i)));
            }
            let pr = R::new(px_, py_, pw, ph);
            if t.minimized {
                // A minimized window has no picture to show: its icon, larger.
                c.rrect(pr.x, pr.y, pr.w, pr.h, 8.0, theme::fill());
                let isz = (pr.h * 0.4).min(64.0);
                match pics.get(&(t.hwnd.0 as isize)).cloned().flatten() {
                    Some(p) => c.picture(&p, pr.cx() - isz / 2.0, pr.cy() - isz / 2.0 - 8.0, isz, 0.8),
                    None => c.letter_tile(&t.title, R::new(pr.cx() - isz / 2.0, pr.cy() - isz / 2.0 - 8.0, isz, isz), 10.0),
                }
                c.text("Minimized", pr.x, pr.cy() + isz / 2.0, pr.w, 18.0, &Text::new(11.5, theme::muted()).center());
            } else {
                c.rrect(pr.x, pr.y, pr.w, pr.h, 6.0, theme::BLACK.alpha(0.35));
                thumbs.push((i, pr));
            }
            hits.push((card, Hit::Card(i)));
        }
        c.text("Click a window to switch   ·   Esc to close", 0.0, sh - 34.0, sw, 20.0, &Text::new(12.0, theme::muted()).center());
    });
    // Close buttons first: they sit on top of their card.
    hits.sort_by_key(|(_, h)| !matches!(h, Hit::Close(_)));
    o.hits = hits;
    o.surf.present(s.left, s.top, 1.0);
    let want: Vec<(HWND, RECT)> = thumbs
        .iter()
        .filter_map(|(i, r)| {
            let t = items.get(*i)?;
            Some((t.hwnd, RECT { left: o.surf.px(r.x), top: o.surf.px(r.y), right: o.surf.px(r.right()), bottom: o.surf.px(r.bottom()) }))
        })
        .collect();
    let hwnd = o.hwnd;
    o.thumbs.sync(hwnd, &want);
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.overview.surf.dip(x, y);
        a.overview.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| *h)
    })
    .flatten()
}

fn pick(i: usize) {
    let target = with_app(|a| a.overview.items.get(i).map(|t| t.hwnd)).flatten();
    close();
    if let Some(h) = target {
        tasks::activate(h);
    }
}

fn close_window(i: usize) {
    let Some((target, hwnd)) = with_app(|a| a.overview.items.get(i).map(|t| (t.hwnd, a.overview.hwnd))).flatten() else { return };
    tasks::close(target);
    // The list again once the window had time to go.
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_REFRESH, 350, None);
    }
}

fn move_sel(vk: usize) {
    with_app(|a| {
        let o = &mut a.overview;
        let n = o.items.len();
        if n == 0 {
            return;
        }
        let s = gdi::screen();
        let area = room((s.right - s.left) as f32 / o.surf.scale, (s.bottom - s.top) as f32 / o.surf.scale);
        let (cols, _) = grid(n, area.w, area.h);
        o.sel = match vk {
            0x25 => (o.sel + n - 1) % n,
            0x27 | 0x09 => (o.sel + 1) % n,
            0x26 => o.sel.saturating_sub(cols),
            0x28 => (o.sel + cols).min(n - 1),
            _ => o.sel,
        };
        render(a);
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_REFRESH => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
            }
            if with_app(|a| a.overview.open).unwrap_or(false) {
                let sel = with_app(|a| a.overview.sel).unwrap_or(0);
                with_app(|a| {
                    a.overview.open = false;
                    a.overview.thumbs.clear();
                });
                open();
                with_app(|a| {
                    a.overview.sel = sel.min(a.overview.items.len().saturating_sub(1));
                    render(a);
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            let changed = with_app(|a| {
                let c = a.overview.hover != h;
                a.overview.hover = h;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            match (hit_at(x, y), msg == WM_MBUTTONUP) {
                (Some(Hit::Close(i)), _) | (Some(Hit::Card(i)), true) => close_window(i),
                (Some(Hit::Card(i)), false) => pick(i),
                (Some(Hit::Desktop(i)), _) => {
                    let cur = with_app(|a| a.overview.desktops.1).unwrap_or(0);
                    close();
                    crate::sys::desktops::switch(i as i32 - cur as i32);
                }
                (None, false) => close(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close(),
                0x0D => {
                    let i = with_app(|a| a.overview.sel).unwrap_or(0);
                    pick(i);
                }
                k @ (0x25..=0x28 | 0x09) => move_sel(k),
                0x2E => {
                    let i = with_app(|a| a.overview.sel).unwrap_or(0);
                    close_window(i);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE {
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

#[cfg(test)]
mod tests {
    #[test]
    fn grid_is_near_square_on_a_wide_screen() {
        assert_eq!(super::grid(1, 1300.0, 700.0), (1, 1));
        assert_eq!(super::grid(4, 1300.0, 700.0), (2, 2));
        let (c, r) = super::grid(7, 1300.0, 700.0);
        assert!(c * r >= 7 && c >= r);
    }

    #[test]
    fn previews_use_the_room_there_is() {
        let area = super::room(1440.0, 900.0);
        for n in 1..=12 {
            let (cols, rows) = super::grid(n, area.w, area.h);
            let (w, h) = super::cell(cols, rows, area);
            assert!(cols as f32 * w + (cols - 1) as f32 * super::GAP <= area.w + 0.1 && rows as f32 * h + (rows - 1) as f32 * super::GAP <= area.h + 0.1, "{n} fit");
        }
        let (w, _) = super::cell(1, 1, area);
        assert!(w > 900.0 && w < area.w * 0.75, "one is large, and still a preview: {w}");
    }
}
