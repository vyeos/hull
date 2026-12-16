//! The dock's window preview: rest the pointer on an app's tile and a card rises above it with the live pictures (DWM
//! thumbnails) and titles of all the app's windows. A click on one brings it forward; its × closes it, and the others stay.
//!
//! It waits a moment before the first card (so sweeping along the dock opens nothing and costs nothing); once one is
//! open, moving to the next tile shows that one at once, as tooltips do. The card fades and lifts 6 DIPs in (180 ms,
//! strong ease-out) and goes faster (120 ms).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::{App, gdi, with_app};
use crate::sys::{self, tasks, thumbs::{self, Thumbs}};
use crate::util;

/// Waiting before the first card, and before one closes once the pointer has left the tile and the card.
const OPEN_MS: u32 = 400;
const CLOSE_MS: u32 = 220;
const TIMER_OPEN: usize = 1;
const TIMER_CLOSE: usize = 2;

/// Room around the card for its shadow.
const M: f32 = 24.0;
const HEAD: f32 = 34.0;
const PAD: f32 = 8.0;
/// The largest the picture gets.
const MAX_W: f32 = 260.0;
const MAX_H: f32 = 160.0;
/// The pictures of several windows: as large as there is room for, all the same.
const MANY: [(f32, f32); 3] = [(200.0, 124.0), (168.0, 104.0), (136.0, 84.0)];
/// Between them, and around them.
const GAP: f32 = 4.0;

type Target = (Vec<HWND>, super::screens::Anchor);

pub struct Peek {
    pub hwnd: HWND,
    surf: Surface,
    thumbs: Thumbs,
    /// The windows shown, and the tile they belong to (screen pixels).
    target: Option<Target>,
    /// Waiting to open on these.
    pending: Option<Target>,
    t: Tween,
    card: R,
    /// Each window's place on the card.
    cells: Vec<R>,
    /// The window the pointer is on, and whether it is on its ×.
    hover: Option<(usize, bool)>,
    hover_card: bool,
}

impl Peek {
    /// A preview is up (or opening): the auto-hidden dock stays while it is.
    pub fn showing(&self) -> bool {
        self.t.target() > 0.5
    }

    pub fn create() -> Peek {
        let class = gdi::register_class("HullPeek", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
        Peek { hwnd, surf: Surface::new(hwnd), thumbs: Thumbs::default(), target: None, pending: None, t: Tween::new(0.0), card: R::default(), cells: Vec::new(), hover: None, hover_card: false }
    }
}

fn open_now(a: &App) -> bool {
    a.peek.t.target() > 0.5
}

/// How several windows are laid out in the room there is: the columns, the size of each picture, and how many fit. Along
/// the dock first (`down`: it stands at a side), then further lines. Pure.
fn lay_out(n: usize, down: bool, room: (f32, f32)) -> (usize, (f32, f32), usize) {
    let mut best = (1, MANY[2], 1);
    for pic in MANY {
        let (w, h) = (pic.0 + PAD * 2.0 + GAP, pic.1 + HEAD + PAD + GAP);
        let (across, high) = (((room.0 - GAP) / w).floor().max(1.0) as usize, ((room.1 - GAP) / h).floor().max(1.0) as usize);
        let cols = if down { n.div_ceil(high).min(across) } else { n.min(across) };
        best = (cols, pic, n.min(cols * high));
        if best.2 == n && (down || n <= across) {
            break;
        }
    }
    best
}

/// A tile with several windows was clicked: they show at once, to choose from.
pub fn open(windows: Vec<HWND>, at: super::screens::Anchor) {
    with_app(|a| {
        let p = &mut a.peek;
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_OPEN);
            let _ = KillTimer(Some(p.hwnd), TIMER_CLOSE);
        }
        p.pending = None;
        p.target = Some((windows, at));
        p.t.to(1.0, 180, Curve::Out);
        gdi::invalidate(p.hwnd);
    });
}

/// Windows opened or closed: the card keeps those that are left.
pub fn windows_changed(a: &mut App) {
    let p = &mut a.peek;
    let Some((w, _)) = &mut p.target else { return };
    let n = w.len();
    w.retain(|h| unsafe { IsWindow(Some(*h)).as_bool() });
    if w.len() == n {
        return;
    }
    p.hover = None;
    if w.is_empty() {
        p.target = None;
        p.t.set(0.0);
        p.thumbs.clear();
        p.hover_card = false;
    }
    gdi::invalidate(p.hwnd);
}

/// The pointer rests on the tile of these windows (where it is), or left every tile (`None`).
pub fn hover(on: Option<Target>) {
    if !super::config::get().dock_previews {
        return;
    }
    with_app(|a| {
        unsafe {
            let _ = KillTimer(Some(a.peek.hwnd), TIMER_OPEN);
        }
        let is_open = open_now(a);
        let p = &mut a.peek;
        match on {
            Some(t) if is_open => {
                // One is open: the next tile's card shows at once.
                unsafe {
                    let _ = KillTimer(Some(p.hwnd), TIMER_CLOSE);
                }
                if p.target.as_ref().map(|x| &x.0) != Some(&t.0) {
                    p.hover = None;
                    p.target = Some(t);
                    gdi::invalidate(p.hwnd);
                }
            }
            Some(t) => {
                p.pending = Some(t);
                unsafe {
                    let _ = SetTimer(Some(p.hwnd), TIMER_OPEN, OPEN_MS, None);
                }
            }
            None => {
                p.pending = None;
                if is_open && !p.hover_card {
                    unsafe {
                        let _ = SetTimer(Some(p.hwnd), TIMER_CLOSE, CLOSE_MS, None);
                    }
                }
            }
        }
    });
}

/// Screenshot mode: the first tile's card, open.
pub fn shot_open() {
    let Some((wins, r)) = super::taskbar::shot_windows() else { return };
    with_app(|a| {
        a.peek.hover = Some((0, false)).filter(|_| wins.len() > 1);
        a.peek.target = Some((wins, r));
        a.peek.t.set(1.0);
        gdi::invalidate(a.peek.hwnd);
    });
}

/// Put away at once (a click on the dock, the launcher opening, the dock hiding).
pub fn close() {
    with_app(|a| {
        let p = &mut a.peek;
        p.pending = None;
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_OPEN);
            let _ = KillTimer(Some(p.hwnd), TIMER_CLOSE);
        }
        if p.t.target() > 0.0 {
            p.t.to(0.0, 120, Curve::Out);
            p.thumbs.clear();
            gdi::invalidate(p.hwnd);
        }
    });
}

fn on_timer(id: usize) {
    with_app(|a| {
        let p = &mut a.peek;
        unsafe {
            let _ = KillTimer(Some(p.hwnd), id);
        }
        if id == TIMER_OPEN {
            if let Some(t) = p.pending.take() {
                p.target = Some(t);
                p.t.to(1.0, 180, Curve::Out);
                gdi::invalidate(p.hwnd);
            }
        } else if !p.hover_card {
            p.t.to(0.0, 120, Curve::Out);
            p.thumbs.clear();
            gdi::invalidate(p.hwnd);
        }
    });
}

fn render(a: &mut App) {
    let p = &mut a.peek;
    let hwnd = p.hwnd;
    let Some((wins, tile)) = p.target.clone() else {
        gdi::hide(hwnd);
        return;
    };
    let t = p.t.value();
    let moving = !p.t.done();
    if t <= 0.001 && !moving {
        p.thumbs.clear();
        gdi::hide(hwnd);
        p.surf.release();
        return;
    }
    let scale = p.surf.scale;
    let px = |v: f32| (v * scale).round() as i32;
    let one = wins.len() == 1;
    // Minimized windows without a picture here: all of them, unless the settings ask for the last one Windows kept.
    let last = super::config::get().dock_preview_minimized;
    let bare: Vec<bool> = wins.iter().map(|w| unsafe { IsIconic(*w).as_bool() } && !(last && p.thumbs.source_size(hwnd, *w).is_some())).collect();
    // One window: the picture's shape follows it. Several: all the same size, in the room beside the dock.
    let (cols, (pw, ph), wins) = if one {
        let (sw, sh) = if bare[0] { (MAX_W, MAX_H * 0.5) } else { p.thumbs.source_size(hwnd, wins[0]).map(|(w, h)| (w as f32, h as f32)).unwrap_or((MAX_W, MAX_H)) };
        let k = (MAX_W / sw).min(MAX_H / sh).min(1.0);
        (1, ((sw * k).max(120.0), (sh * k).max(60.0)), wins)
    } else {
        let s = tile.screen;
        let down = tile.edge.vertical();
        let (w, h) = ((s.right - s.left) as f32 / scale - 24.0, (s.bottom - s.top) as f32 / scale - 24.0);
        let room = if down { (w - 120.0, h) } else { (w, h - 120.0) };
        let (cols, pic, n) = lay_out(wins.len(), down, room);
        (cols, pic, wins[..n].to_vec())
    };
    let (cell_w, cell_h) = (pw + PAD * 2.0, ph + HEAD + PAD);
    let pad = if one { 0.0 } else { GAP };
    let rows = wins.len().div_ceil(cols);
    let (cw, ch) = (cols as f32 * (cell_w + pad) + pad, rows as f32 * (cell_h + pad) + pad);
    let card = R::new(M, M, cw, ch);
    let cells: Vec<R> = (0..wins.len()).map(|i| R::new(M + pad + (i % cols) as f32 * (cell_w + pad), M + pad + (i / cols) as f32 * (cell_h + pad), cell_w, cell_h)).collect();
    p.card = card;
    p.cells = cells.clone();
    // Screenshot mode names the app, never the window's title (which can be private).
    let titles: Vec<String> = wins
        .iter()
        .enumerate()
        .map(|(i, w)| match super::shots::active() {
            true if !one => format!("Window {}", i + 1),
            true => a.taskbar.tasks.iter().find(|t| t.hwnd == *w).and_then(|t| t.exe.as_deref().map(|e| util::file_name(e).trim_end_matches(".exe").to_string())).unwrap_or_else(|| "App".into()),
            false => util::window_text(*w),
        })
        .collect();
    // The app's logo says nothing more in front of each of its own windows.
    let k = wins[0].0 as isize;
    let small = a.taskbar.icons.get(&k).copied().flatten().map(tasks::Picture::Icon);
    let icon_ = small.or_else(|| a.taskbar.pics.get(&k).copied().flatten()).filter(|_| one);
    let front = unsafe { GetForegroundWindow() };
    let hover = p.hover;
    let (slide, lift) = tile.toward((1.0 - t) * 6.0);
    let pic = |cell: R| R::new(cell.x + PAD, cell.y + HEAD, pw, ph);
    p.surf.draw(cw + M * 2.0, ch + M * 2.0, |c| {
        c.with_transform(1.0, 0.0, 0.0, slide, lift, |c| {
            c.shadow(card.x, card.y, card.w, card.h, 14.0, 0.9);
            c.material(card.x, card.y, card.w, card.h, 14.0);
            c.rrect_line(card.x, card.y, card.w, card.h, 14.0, theme::border(), 1.0);
            for (i, cell) in cells.iter().enumerate() {
                let on = hover.is_some_and(|h| h.0 == i);
                let on_close = hover == Some((i, true));
                if on && !one {
                    c.rrect(cell.x, cell.y, cell.w, cell.h, 10.0, theme::fill_sel());
                }
                let mut tx = cell.x + if one { 12.0 } else { 10.0 };
                if let Some(ic) = icon_ {
                    c.picture(ic, tx, cell.y + 9.0, 16.0, 1.0);
                    tx += 24.0;
                }
                // The × only where the pointer is, so a row of windows reads as their names.
                let close = one || on;
                let col = if one || on || wins[i] == front { theme::text() } else { theme::text_2() };
                c.text(&titles[i], tx, cell.y + 4.0, cell.right() - if close { 36.0 } else { 10.0 } - tx, 26.0, &Text::new(12.5, col).w(if wins[i] == front { 600 } else { 500 }));
                if close {
                    let x = close_at(*cell);
                    if on_close {
                        c.rrect(x.x, x.y, x.w, x.h, 7.0, draw::hex(0xe81123, 1.0));
                    }
                    c.icon(icon::CLOSE, x.cx(), x.cy(), 12.0, if on_close { draw::hex(0xffffff, 1.0) } else { theme::muted() }, 1.8);
                }
                // Under the live picture: the panel's well (it shows while DWM fills in, and for a minimized window without one).
                let pic = pic(*cell);
                c.rrect(pic.x, pic.y, pic.w, pic.h, 8.0, theme::fill());
                if bare[i] {
                    c.text("Minimized", pic.x, pic.y, pic.w, pic.h, &Text::new(12.0, theme::muted()).center());
                }
            }
        });
    });
    // Centred on the tile, as far from the dock as everything that opens from it.
    let (x, y) = tile.place(px(cw), px(ch), px(super::screens::GAP));
    p.surf.present(x - px(M), y - px(M), t.clamp(0.0, 1.0));
    if !gdi::visible(hwnd) {
        draw::show(hwnd, true, false);
    }
    // The live pictures, at their places in our pixels (DWM draws them over ours).
    let mut live = Vec::new();
    if t >= 0.6 {
        for ((w, cell), _) in wins.iter().zip(&cells).zip(&bare).filter(|(_, bare)| !**bare) {
            let pic = pic(*cell);
            let (sw, sh) = p.thumbs.source_size(hwnd, *w).map(|(w, h)| (w as f32, h as f32)).unwrap_or((MAX_W, MAX_H));
            let (fx, fy, fw, fh) = thumbs::fit(sw, sh, pic.x + slide, pic.y + lift, pic.w, pic.h);
            live.push((*w, RECT { left: px(fx), top: px(fy), right: px(fx + fw), bottom: px(fy + fh) }));
        }
    }
    p.thumbs.sync(hwnd, &live);
    if moving {
        anim::frame(hwnd);
    }
}

/// A window's × on the card.
fn close_at(cell: R) -> R {
    R::new(cell.right() - 6.0 - 24.0, cell.y + 5.0, 24.0, 24.0)
}

/// The window at a place on the card, and whether it is its ×.
fn at(p: &Peek, x: i32, y: i32) -> Option<(usize, bool)> {
    let (dx, dy) = p.surf.dip(x, y);
    p.cells.iter().position(|c| c.contains(dx, dy)).map(|i| (i, close_at(p.cells[i]).contains(dx, dy)))
}

fn on_move(x: i32, y: i32) {
    with_app(|a| {
        let p = &mut a.peek;
        let (dx, dy) = p.surf.dip(x, y);
        if !p.hover_card {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: p.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
                let _ = KillTimer(Some(p.hwnd), TIMER_CLOSE);
            }
        }
        p.hover_card = p.card.contains(dx, dy);
        let on = at(p, x, y);
        if p.hover != on {
            p.hover = on;
            gdi::invalidate(p.hwnd);
        }
    });
}

fn on_leave() {
    with_app(|a| {
        a.peek.hover_card = false;
        a.peek.hover = None;
        gdi::invalidate(a.peek.hwnd);
    });
    hover(None);
}

fn on_click(x: i32, y: i32, middle: bool) {
    let what = with_app(|a| {
        let p = &a.peek;
        let (i, on_close) = at(p, x, y)?;
        let wins = &p.target.as_ref()?.0;
        Some((*wins.get(i)?, middle || on_close, wins.len()))
    })
    .flatten();
    let Some((win, close_it, n)) = what else { return };
    if close_it {
        // With others left the card stays, for the next one.
        if n == 1 {
            close();
        }
        unsafe {
            let _ = PostMessageW(Some(win), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    } else {
        close();
        sys::tasks::activate(win);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_TIMER => {
            on_timer(wparam.0);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            on_move(x, y);
            LRESULT(0)
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            on_leave();
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            on_click(x, y, msg == WM_MBUTTONUP);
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
    fn windows_of_an_app_fit_beside_the_dock() {
        let wide = (1500.0, 740.0);
        assert_eq!(lay_out(3, false, wide), (3, MANY[0], 3), "a row, as large as they get");
        assert_eq!(lay_out(8, false, wide), (8, MANY[2], 8), "smaller before a second row");
        let (cols, pic, n) = lay_out(14, false, wide);
        assert!(cols < 14 && pic == MANY[2] && n == 14, "then more rows");
        assert_eq!(lay_out(3, true, (1380.0, 840.0)).0, 1, "down a dock at the side");
        let (cols, _, n) = lay_out(200, false, wide);
        assert!(n < 200 && n % cols == 0, "no more than fit");
    }
}
