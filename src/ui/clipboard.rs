//! Clipboard history (Win+V): what was copied while Hull runs, newest first. Click an entry, or Enter, and it is pasted
//! into the window you were typing in; the pin keeps an entry through "Clear" and past the limit; the bin removes it.
//! Arrows choose, Delete removes, Esc closes. Opens under the text cursor when there is one, else where the search palette
//! opens. The entries live in memory only (`sys::clip`).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::{App, gdi, with_app};
use crate::sys::clip;
use crate::util;

const W: f32 = 380.0;
const HEAD: f32 = 46.0;
const ROW: f32 = 54.0;
const PAD: f32 = 6.0;
const SHOWN: usize = 7;
const M: f32 = 28.0;
const TIMER_PASTE: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Row(usize),
    Pin(usize),
    Delete(usize),
    Clear,
}

pub struct Clip {
    pub hwnd: HWND,
    pub open: bool,
    surf: Surface,
    t: Tween,
    /// Newest first: the text, pinned.
    pub items: Vec<(String, bool)>,
    sel: Option<usize>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    hits: Vec<(R, Hit)>,
    /// The first entry shown (scrolled).
    top: usize,
    origin: (i32, i32),
    /// The window to paste into: the one in front when Win+V was pressed.
    target: HWND,
}

impl Clip {
    pub fn create() -> Clip {
        let class = gdi::register_class("HullClipboard", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Clip {
            hwnd,
            open: false,
            surf: Surface::new(hwnd),
            t: Tween::new(0.0),
            items: Vec::new(),
            sel: None,
            hover: None,
            pressed: None,
            hits: Vec::new(),
            top: 0,
            origin: (0, 0),
            target: HWND::default(),
        }
    }
}

fn height(n: usize) -> f32 {
    HEAD + PAD * 2.0 + if n == 0 { 64.0 } else { n.min(SHOWN) as f32 * ROW }
}

/// The clipboard changed: its text is kept (when history is on).
pub fn on_update() {
    if !super::config::get().clipboard_history {
        return;
    }
    let Some(text) = clip::read_new() else { return };
    with_app(|a| {
        clip::remember(&mut a.clip.items, text);
        if a.clip.open {
            gdi::invalidate(a.clip.hwnd);
        }
    });
}

/// Screenshot mode: the panel with sample entries (never the real clipboard's).
pub fn shot_open() {
    with_app(|a| {
        a.clip.items = vec![
            ("Studio is here: a sample entry for the picture.".into(), false),
            ("https://example.com/hull/releases".into(), true),
            ("cargo build --release && ./target/release/hull.exe".into(), false),
            ("A longer sample that runs over two lines, to show how an entry wraps and where the pin and the bin sit beside it.".into(), false),
            ("#7c8cff".into(), false),
        ];
    });
    open();
}

/// History switched off: what was kept is forgotten.
pub fn forget() {
    with_app(|a| a.clip.items.clear());
}

/// Where the text cursor of the window in front is, on the screen (pixels), if it shows one.
fn caret_of(target: HWND) -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    unsafe {
        let tid = GetWindowThreadProcessId(target, None);
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(tid, &mut gi).ok()?;
        if gi.hwndCaret.is_invalid() || (gi.rcCaret.bottom - gi.rcCaret.top) <= 0 {
            return None;
        }
        let mut a = POINT { x: gi.rcCaret.left, y: gi.rcCaret.top };
        let mut b = POINT { x: gi.rcCaret.right, y: gi.rcCaret.bottom };
        let _ = ClientToScreen(gi.hwndCaret, &mut a);
        let _ = ClientToScreen(gi.hwndCaret, &mut b);
        Some(RECT { left: a.x, top: a.y, right: b.x, bottom: b.y })
    }
}

pub fn toggle() {
    if with_app(|a| a.clip.open).unwrap_or(false) {
        close();
    } else {
        open();
    }
}

pub fn open() {
    let target = unsafe { GetForegroundWindow() };
    let Some(hwnd) = with_app(|a| a.clip.hwnd) else { return };
    super::close_popups_except(hwnd);
    let caret = caret_of(target);
    with_app(|a| {
        let c = &mut a.clip;
        c.target = target;
        c.sel = if c.items.is_empty() { None } else { Some(0) };
        c.top = 0;
        c.hover = None;
        c.open = true;
        let (w, h) = (c.surf.px(W), c.surf.px(height(c.items.len())));
        let (m, gap) = (c.surf.px(M), c.surf.px(8.0));
        let (x, y) = match caret {
            // Under the text cursor (above it near the bottom), kept on its screen.
            Some(r) => {
                let s = gdi::monitor_at(r.left, r.top);
                let x = r.left.clamp(s.left + gap, s.right - w - gap);
                let y = if r.bottom + gap + h <= s.bottom { r.bottom + gap } else { (r.top - gap - h).max(s.top) };
                (x, y)
            }
            None => {
                let s = super::screens::panel_screen();
                ((s.left + s.right - w) / 2, s.top + ((s.bottom - s.top) as f32 * 0.18) as i32)
            }
        };
        c.origin = (x - m, y - m);
        c.t.set(0.0);
        c.t.to(1.0, if anim::reduced() { 120 } else { 170 }, Curve::Out);
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.clip.open || !a.clip.t.done() {
        return;
    }
    a.clip.open = true;
    a.clip.t.set(1.0);
    render(a);
    a.clip.open = false;
    a.clip.t.set(0.0);
    render(a);
}

pub fn close() {
    with_app(|a| {
        if a.clip.open {
            a.clip.open = false;
            a.clip.t.to(0.0, 110, Curve::Out);
            gdi::invalidate(a.clip.hwnd);
        }
    });
}

/// Pastes entry `i` into the window it was opened over: on the clipboard, that window in front again, then Ctrl+V.
fn paste(i: usize) {
    let Some((target, text)) = with_app(|a| a.clip.items.get(i).map(|(t, _)| (a.clip.target, t.clone()))).flatten() else { return };
    close();
    paste_into(target, &text);
}

/// What was copied, newest first (pinned ones where they are).
pub fn entries() -> Vec<String> {
    with_app(|a| a.clip.items.iter().map(|(t, _)| t.clone()).collect()).unwrap_or_default()
}

/// Puts text on the clipboard and pastes it into a window.
pub fn paste_into(target: HWND, text: &str) {
    let hwnd = with_app(|a| a.clip.hwnd).unwrap_or_default();
    if !clip::write(hwnd, text) {
        crate::log!("clipboard: could not put the entry on the clipboard");
        return;
    }
    if !target.is_invalid() {
        crate::sys::tasks::activate(target);
        // A moment for the window to take the keyboard back.
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_PASTE, 70, None);
        }
    }
}

fn send_ctrl_v() {
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } },
    };
    let inputs = [key(0x11, false), key(0x56, false), key(0x56, true), key(0x11, true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn remove(i: usize) {
    with_app(|a| {
        let c = &mut a.clip;
        if i < c.items.len() {
            c.items.remove(i);
        }
        c.sel = c.sel.map(|s| s.min(c.items.len().saturating_sub(1))).filter(|_| !c.items.is_empty());
        c.top = c.top.min(c.items.len().saturating_sub(SHOWN));
        resize(a);
    });
}

fn toggle_pin(i: usize) {
    with_app(|a| {
        if let Some(it) = a.clip.items.get_mut(i) {
            it.1 = !it.1;
        }
        gdi::invalidate(a.clip.hwnd);
    });
}

fn clear() {
    with_app(|a| {
        a.clip.items.retain(|(_, p)| *p);
        a.clip.sel = if a.clip.items.is_empty() { None } else { Some(0) };
        a.clip.top = 0;
        resize(a);
    });
}

/// The panel's height follows the entries; its top stays.
fn resize(a: &mut App) {
    gdi::invalidate(a.clip.hwnd);
}

/// One line of an entry's text: spaces and line breaks run together, cut to what can show.
fn preview(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.len() > 220 {
            break;
        }
    }
    out
}

fn render(a: &mut App) {
    let c = &mut a.clip;
    let t = c.t.value();
    if !c.open && c.t.done() {
        gdi::hide(c.hwnd);
        if c.surf.w > 0 {
            c.surf.rest();
        }
        return;
    }
    let n = c.items.len();
    let h = height(n);
    let (sel, hover, pressed, top) = (c.sel, c.hover, c.pressed, c.top);
    let items: Vec<(String, bool, usize)> = c.items.iter().enumerate().skip(top).take(SHOWN).map(|(_, (s, p))| (preview(s), *p, s.chars().count())).collect();
    let reduced = anim::reduced();
    let mut hits = Vec::new();
    c.surf.draw(W + M * 2.0, h + M * 2.0, |cv| {
        let s = if reduced { 1.0 } else { 0.97 + 0.03 * t };
        cv.with_transform(s, M + W / 2.0, M, 0.0, 0.0, |cv| {
            cv.panel(M, M, W, h, 16.0);
            cv.icon(icon::CLIPBOARD, M + 24.0, M + HEAD / 2.0, 17.0, theme::accent(), 1.7);
            cv.text("Clipboard", M + 42.0, M + 13.0, 160.0, 20.0, &Text::new(14.0, theme::text()).w(600));
            if n > 0 {
                let cr = R::new(M + W - 74.0, M + 10.0, 62.0, 26.0);
                let on = hover == Some(Hit::Clear);
                if on {
                    cv.rrect(cr.x, cr.y, cr.w, cr.h, 13.0, theme::fill_hover());
                }
                cv.text("Clear", cr.x, cr.y + 5.0, cr.w, 16.0, &Text::new(12.0, if on { theme::text() } else { theme::muted() }).center().w(500));
                hits.push((cr, Hit::Clear));
            }
            cv.rect(M + 12.0, M + HEAD - 0.5, W - 24.0, 1.0, theme::border());
            let mut y = M + HEAD + PAD;
            if n == 0 {
                cv.text("Nothing copied yet. Copy some text and it shows here.", M + 20.0, y + 14.0, W - 40.0, 36.0, &Text::new(12.5, theme::muted()).center().wrap());
            }
            for (k, (text, pinned, chars)) in items.iter().enumerate() {
                let i = top + k;
                let r = R::new(M + PAD, y, W - PAD * 2.0, ROW - 2.0);
                let on = sel == Some(i) || matches!(hover, Some(Hit::Row(j) | Hit::Pin(j) | Hit::Delete(j)) if j == i);
                let ps = if pressed == Some(Hit::Row(i)) { 0.985 } else { 1.0 };
                cv.with_transform(ps, r.cx(), r.cy(), 0.0, 0.0, |cv| {
                    if on {
                        cv.rrect(r.x, r.y, r.w, r.h, 10.0, theme::fill_sel());
                    }
                    let tw = r.w - if on || *pinned { 80.0 } else { 24.0 };
                    let style = Text::new(12.5, if on { theme::text() } else { theme::text_2() }).wrap();
                    // One line sits in the middle of its row; two start at the top.
                    let one = draw::measure(text, &style) <= tw - 4.0 && *chars <= 220;
                    cv.text(text, r.x + 12.0, if one { r.cy() - 9.0 } else { r.y + 7.0 }, tw, if one { 18.0 } else { 34.0 }, &style);
                    if *chars > 220 {
                        cv.text(&format!("{chars} characters"), r.x + 12.0, r.y + 38.0, tw, 13.0, &Text::new(10.0, theme::faint()));
                    }
                });
                // Pin and remove, shown on the row under the pointer (the pin stays shown when pinned).
                let pr = R::new(r.right() - 64.0, r.cy() - 14.0, 28.0, 28.0);
                let dr = R::new(r.right() - 34.0, r.cy() - 14.0, 28.0, 28.0);
                if on || *pinned {
                    let hv = hover == Some(Hit::Pin(i));
                    if hv {
                        cv.rrect(pr.x, pr.y, pr.w, pr.h, 8.0, theme::fill_hover());
                    }
                    cv.icon(if *pinned { icon::PIN } else { icon::PIN }, pr.cx(), pr.cy(), 15.0, if *pinned { theme::accent() } else if hv { theme::text() } else { theme::muted() }, 1.7);
                }
                if on {
                    let hv = hover == Some(Hit::Delete(i));
                    if hv {
                        cv.rrect(dr.x, dr.y, dr.w, dr.h, 8.0, theme::DANGER.alpha(0.18));
                    }
                    cv.icon(icon::TRASH, dr.cx(), dr.cy(), 15.0, if hv { theme::DANGER } else { theme::muted() }, 1.7);
                }
                hits.push((pr, Hit::Pin(i)));
                hits.push((dr, Hit::Delete(i)));
                hits.push((r, Hit::Row(i)));
                y += ROW;
            }
            // More below or above: a thin bar along the right edge.
            if n > SHOWN {
                let track = SHOWN as f32 * ROW - 8.0;
                let bh = (track * SHOWN as f32 / n as f32).max(18.0);
                let by = M + HEAD + PAD + 4.0 + (track - bh) * top as f32 / (n - SHOWN) as f32;
                cv.rrect(M + W - 5.0, by, 2.5, bh, 1.25, theme::faint());
            }
        });
    });
    c.hits = hits;
    let dy = if reduced { 0 } else { c.surf.px(-6.0 * (1.0 - t)) };
    c.surf.present(c.origin.0, c.origin.1 + dy, t);
    if !c.t.done() {
        anim::frame(c.hwnd);
    }
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.clip.surf.dip(x, y);
        a.clip.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| *h)
    })
    .flatten()
}

fn step(d: i32) {
    with_app(|a| {
        let c = &mut a.clip;
        let n = c.items.len() as i32;
        if n == 0 {
            return;
        }
        let i = (c.sel.map(|s| s as i32).unwrap_or(-1) + d).clamp(0, n - 1) as usize;
        c.sel = Some(i);
        if i < c.top {
            c.top = i;
        } else if i >= c.top + SHOWN {
            c.top = i + 1 - SHOWN;
        }
        gdi::invalidate(c.hwnd);
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_PASTE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_PASTE);
            }
            send_ctrl_v();
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            let changed = with_app(|a| {
                let c = a.clip.hover != h;
                a.clip.hover = h;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                let mut tme = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>() as u32,
                    dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme);
                }
            }
            LRESULT(0)
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            with_app(|a| a.clip.hover = None);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            if h.is_none() {
                close();
                return LRESULT(0);
            }
            with_app(|a| a.clip.pressed = h);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let pressed = with_app(|a| a.clip.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            match hit_at(x, y).filter(|h| Some(*h) == pressed) {
                Some(Hit::Row(i)) => paste(i),
                Some(Hit::Pin(i)) => toggle_pin(i),
                Some(Hit::Delete(i)) => remove(i),
                Some(Hit::Clear) => clear(),
                None => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam.0 >> 16) as u16 as i16;
            with_app(|a| {
                let c = &mut a.clip;
                let max = c.items.len().saturating_sub(SHOWN);
                c.top = if delta < 0 { (c.top + 1).min(max) } else { c.top.saturating_sub(1) };
                gdi::invalidate(c.hwnd);
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close(),
                0x26 => step(-1),
                0x28 | 0x09 => step(1),
                0x0D => {
                    if let Some(i) = with_app(|a| a.clip.sel).flatten() {
                        paste(i);
                    }
                }
                0x2E => {
                    if let Some(i) = with_app(|a| a.clip.sel).flatten() {
                        remove(i);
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
    fn previews_are_one_line() {
        assert_eq!(preview("  a\r\n\tb   c \n"), "a b c");
    }
}
