//! The Alt+Tab switcher, driven by the keyboard layer: Alt+Tab opens it on the second window and moves on, Shift goes back,
//! arrows move, releasing Alt (or Enter) switches, Esc cancels. Order: most recently activated first (Hull keeps that list
//! from the shell hook), then the rest in z-order. A click on a card switches too. A grid of cards, each with a live preview of
//! its window (a DWM thumbnail; a minimized window shows its icon, or its last picture when the settings say so) under its
//! icon and title; it opens instantly (a key opens it).
//!
//! While it is open: letters narrow it to the windows with that in their title or program, 1 to 9 go to that card at once,
//! Delete closes the chosen window.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw::{self, R, Surface, Text, theme};
use super::{App, gdi, with_app};
use crate::sys::tasks::{self, Task};
use crate::sys::thumbs::{self, Thumbs};
use crate::util;

const CARD_W: f32 = 232.0;
const CARD_H: f32 = 178.0;
/// The header row of a card: icon and title.
const HEAD: f32 = 34.0;
const GAP: f32 = 10.0;
const PAD: f32 = 14.0;
const M: f32 = 28.0;
const COLS: usize = 6;
const MAX_ROWS: usize = 3;

pub struct Switcher {
    pub hwnd: HWND,
    /// The cards: all the windows, or those that fit what was typed.
    pub items: Vec<Task>,
    all: Vec<Task>,
    typed: String,
    pub sel: usize,
    cards: Vec<(R, usize)>,
    surf: Surface,
    thumbs: Thumbs,
}

impl Switcher {
    pub fn create() -> Switcher {
        let class = gdi::register_class("HullSwitcher", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        Switcher { hwnd, items: Vec::new(), all: Vec::new(), typed: String::new(), sel: 0, cards: Vec::new(), surf: Surface::new(hwnd), thumbs: Thumbs::default() }
    }
}

/// Whether two windows are the same app's: the same program, or for Store apps in Windows' shared frame the same app. Pure.
pub fn same_app(a: (Option<&str>, Option<&str>), b: (Option<&str>, Option<&str>)) -> bool {
    let (Some(x), Some(y)) = (a.0, b.0) else { return false };
    x.eq_ignore_ascii_case(y) && (!util::file_name(x).eq_ignore_ascii_case("ApplicationFrameHost.exe") || (a.1.is_some() && a.1 == b.1))
}

/// The windows in switch order: MRU first, then the others as `EnumWindows` gives them (front to back). Pure.
pub fn order(tasks: Vec<Task>, mru: &[HWND]) -> Vec<Task> {
    let mut out: Vec<Task> = mru.iter().filter_map(|h| tasks.iter().find(|t| t.hwnd == *h).cloned()).collect();
    for t in tasks {
        if !out.iter().any(|o| o.hwnd == t.hwnd) {
            out.push(t);
        }
    }
    out
}

/// Opens it, or moves on in it. `app`: only the windows of the app in front (Alt+`).
pub fn next(back: bool, app: bool) {
    let open = with_app(|a| gdi::visible(a.switcher.hwnd)).unwrap_or(false);
    if !open {
        let mru = with_app(|a| a.mru.clone()).unwrap_or_default();
        let mut items = order(tasks::list(), &mru);
        // The window in front is first even when the shell hook missed its activation.
        let fg = tasks::front();
        if let Some(i) = items.iter().position(|t| t.hwnd == fg) {
            let t = items.remove(i);
            items.insert(0, t);
        }
        if app {
            if let Some(first) = items.first().cloned() {
                let first_id = tasks::app_id(first.hwnd);
                items.retain(|t| same_app((first.exe.as_deref(), first_id.as_deref()), (t.exe.as_deref(), tasks::app_id(t.hwnd).as_deref())));
            }
        }
        if items.is_empty() {
            return;
        }
        // One that opened a moment ago is not on the dock yet, and has no picture.
        super::taskbar::want_pictures(&items);
        let n = items.len();
        let sel = if back { n - 1 } else { 1.min(n - 1) };
        let hwnd = with_app(|a| {
            a.switcher.all = items.clone();
            a.switcher.items = items;
            a.switcher.typed.clear();
            a.switcher.sel = sel;
            a.switcher.hwnd
        });
        if let Some(h) = hwnd {
            show(h, n);
        }
    } else {
        with_app(|a| {
            let n = a.switcher.items.len().max(1);
            a.switcher.sel = if back { (a.switcher.sel + n - 1) % n } else { (a.switcher.sel + 1) % n };
            render(a);
        });
    }
}

fn show(hwnd: HWND, _n: usize) {
    with_app(render);
    draw::show(hwnd, true, false);
}

/// Whether a window is meant by what was typed: each word is in its title or its program's name. Pure.
fn fits(title: &str, exe: Option<&str>, typed: &str) -> bool {
    let of = format!("{} {}", title, exe.map(util::file_name).unwrap_or("").trim_end_matches(".exe")).to_lowercase();
    typed.to_lowercase().split_whitespace().all(|w| of.contains(w))
}

/// What a key stands for on the keyboard of the window in front (None: a key that writes nothing).
fn letter(vk: u32) -> Option<char> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW};
    let c = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, Some(GetKeyboardLayout(thread)))
    };
    // The top bit marks an accent that waits for its letter.
    char::from_u32(c & 0xffff).filter(|c| !c.is_control()).and_then(|c| c.to_lowercase().next())
}

/// A key while it is open (see `keys::Out::SwitchType`).
pub fn typed(vk: u32) {
    if vk == 0x2E {
        return close_chosen();
    }
    let digit = match vk {
        0x31..=0x39 => Some((vk - 0x31) as usize),
        0x61..=0x69 => Some((vk - 0x61) as usize),
        _ => None,
    };
    let picked = with_app(|a| {
        let s = &mut a.switcher;
        if !gdi::visible(s.hwnd) {
            return false;
        }
        // A number goes to its card, unless it is part of a name being typed.
        if let Some(i) = digit.filter(|_| s.typed.is_empty()) {
            if i < s.items.len() {
                s.sel = i;
                return true;
            }
            return false;
        }
        if vk == 0x08 {
            s.typed.pop();
        } else if let Some(c) = letter(vk).filter(|c| *c != ' ' || !s.typed.is_empty()) {
            s.typed.push(c);
        }
        let chosen = s.items.get(s.sel).map(|t| t.hwnd);
        s.items = s.all.iter().filter(|t| fits(&t.title, t.exe.as_deref(), &s.typed)).cloned().collect();
        // The one chosen stays chosen while it fits; else the first that does.
        s.sel = s.items.iter().position(|t| Some(t.hwnd) == chosen).unwrap_or(0);
        render(a);
        false
    });
    if picked == Some(true) {
        commit();
    }
}

/// Asks the chosen window to close. Its card goes once it has.
fn close_chosen() {
    let h = with_app(|a| a.switcher.items.get(a.switcher.sel).map(|t| t.hwnd).filter(|_| gdi::visible(a.switcher.hwnd))).flatten();
    if let Some(h) = h {
        tasks::close(h);
    }
}

/// Windows came or went: those that are gone lose their cards.
pub fn windows_changed(a: &mut App) {
    if !gdi::visible(a.switcher.hwnd) {
        return;
    }
    let alive: Vec<HWND> = a.taskbar.tasks.iter().map(|t| t.hwnd).collect();
    let s = &mut a.switcher;
    let n = s.all.len();
    s.all.retain(|t| alive.contains(&t.hwnd));
    if s.all.len() == n {
        return;
    }
    s.items.retain(|t| alive.contains(&t.hwnd));
    s.sel = s.sel.min(s.items.len().saturating_sub(1));
    render(a);
}

/// How many cards fit across the screen (`width` DIPs). Pure.
fn max_cols(width: f32) -> usize {
    (((width * 0.92 - PAD * 2.0 - M * 2.0 + GAP) / (CARD_W + GAP)) as usize).clamp(2, COLS)
}

/// The grid's layout: columns, rows shown, first row shown (so the selection is always visible). Pure.
fn layout(n: usize, sel: usize, max: usize) -> (usize, usize, usize) {
    let cols = n.clamp(1, max);
    let rows = n.div_ceil(cols).max(1);
    let shown = rows.min(MAX_ROWS);
    let row = sel / cols;
    let first = row.saturating_sub(shown - 1).min(rows - shown);
    (cols, shown, first)
}

fn render(a: &mut App) {
    let pics = a.taskbar.pics.clone();
    let sw = &mut a.switcher;
    let n = sw.items.len();
    if n == 0 && sw.typed.is_empty() {
        // The last window was closed from here.
        gdi::hide(sw.hwnd);
        sw.thumbs.clear();
        return;
    }
    let typed = sw.typed.clone();
    let top = if typed.is_empty() { 0.0 } else { 38.0 };
    let s = gdi::screen();
    let (cols, rows, first_row) = layout(n, sw.sel, max_cols((s.right - s.left) as f32 / sw.surf.scale));
    // As wide as the fullest it has been: it does not jump about while a name is typed.
    let wide = sw.all.len().clamp(1, max_cols((s.right - s.left) as f32 / sw.surf.scale)).min(if typed.is_empty() { COLS } else { 4 }).max(cols);
    let w = PAD * 2.0 + wide as f32 * CARD_W + (wide - 1) as f32 * GAP;
    let h = top + PAD * 2.0 + rows as f32 * CARD_H + (rows - 1) as f32 * GAP;
    let sel = sw.sel;
    let items = sw.items.clone();
    let mut cards = Vec::new();
    let mut previews: Vec<(HWND, R)> = Vec::new();
    let dest = sw.hwnd;
    // Each window's shape, for its preview. Windows keeps a minimized window's last picture, at its full size.
    let last = super::config::get().dock_preview_minimized;
    let shapes: Vec<Option<(i32, i32)>> = items
        .iter()
        .enumerate()
        .map(|(i, t)| if i >= first_row * cols && i < (first_row + rows) * cols && (last || !t.minimized) { sw.thumbs.source_size(dest, t.hwnd) } else { None })
        .collect();
    sw.surf.draw(w + M * 2.0, h + M * 2.0, |c| {
        c.panel(M, M, w, h, 18.0);
        if !typed.is_empty() {
            c.icon(draw::icon::SEARCH, M + PAD + 16.0, M + 28.0, 16.0, theme::accent(), 1.8);
            c.text(&typed, M + PAD + 34.0, M + 10.0, w - 80.0, 36.0, &Text::new(15.0, theme::text()).w(500));
            if n == 0 {
                c.text("No window has that in its name", M, M + top + PAD, w, CARD_H, &Text::new(13.0, theme::faint()).center());
            }
        }
        for (i, t) in items.iter().enumerate().skip(first_row * cols).take(rows * cols) {
            let rel = i - first_row * cols;
            let r = R::new(M + PAD + (rel % cols) as f32 * (CARD_W + GAP), M + top + PAD + (rel / cols) as f32 * (CARD_H + GAP), CARD_W, CARD_H);
            let on = i == sel;
            if on {
                c.rrect(r.x, r.y, r.w, r.h, 14.0, theme::fill_sel());
                c.rrect_line(r.x, r.y, r.w, r.h, 14.0, theme::accent().alpha(0.9), 1.5);
            }
            let known = pics.get(&(t.hwnd.0 as isize));
            // Header: the program's icon and the window's title.
            let ir = R::new(r.x + 12.0, r.y + 9.0, 18.0, 18.0);
            let draw_icon = |c: &mut draw::Canvas, ir: R, op: f32| match known {
                _ if crate::util::class_name(t.hwnd) == "HullSettings" => c.keel(ir, theme::icon()),
                Some(Some(p)) => c.picture(p, ir.x, ir.y, ir.w, op),
                // On its way: nothing yet, rather than a letter that turns into a picture.
                None => {}
                Some(None) => c.letter_tile(&t.title, ir, ir.w * 0.25),
            };
            draw_icon(c, ir, 1.0);
            let exe = t.exe.as_deref().map(util::file_name).unwrap_or("");
            let label = if t.title.is_empty() { exe.to_string() } else { t.title.clone() };
            c.text(&label, ir.right() + 8.0, r.y + 8.0, r.w - 46.0 - if i < 9 { 20.0 } else { 0.0 }, 20.0, &Text::new(12.0, if on { theme::text() } else { theme::text_2() }).w(if on { 500 } else { 400 }));
            // The key that goes there.
            if i < 9 && typed.is_empty() {
                c.text(&(i + 1).to_string(), r.right() - 30.0, r.y + 8.0, 18.0, 20.0, &Text::new(11.0, if on { theme::muted() } else { theme::dim() }).mono().right());
            }
            // The preview, in the window's own shape.
            let area = R::new(r.x + 10.0, r.y + HEAD, r.w - 20.0, r.h - HEAD - 10.0);
            match shapes.get(i).copied().flatten() {
                Some((w, h)) => {
                    let (x, y, pw, ph) = thumbs::fit(w as f32, h as f32, area.x, area.y, area.w, area.h);
                    c.rrect(x, y, pw, ph, 6.0, theme::BLACK.alpha(0.3));
                    previews.push((t.hwnd, R::new(x, y, pw, ph)));
                }
                None => {
                    c.rrect(area.x, area.y, area.w, area.h, 8.0, theme::fill());
                    let isz = 48.0;
                    draw_icon(c, R::new(area.cx() - isz / 2.0, area.cy() - isz / 2.0 - (if t.minimized { 8.0 } else { 0.0 }), isz, isz), if t.minimized { 0.7 } else { 1.0 });
                    if t.minimized {
                        c.text("Minimized", area.x, area.cy() + 20.0, area.w, 18.0, &Text::new(11.0, theme::muted()).center());
                    }
                }
            }
            cards.push((r, i));
        }
    });
    sw.cards = cards;
    let (pw, ph) = (sw.surf.px(w + M * 2.0), sw.surf.px(h + M * 2.0));
    sw.surf.present((s.right - pw) / 2, (s.bottom - ph) / 2, 1.0);
    let want: Vec<(HWND, RECT)> = previews
        .iter()
        .map(|(h, r)| (*h, RECT { left: sw.surf.px(r.x), top: sw.surf.px(r.y), right: sw.surf.px(r.right()), bottom: sw.surf.px(r.bottom()) }))
        .collect();
    sw.thumbs.sync(dest, &want);
}

pub fn arrow(vk: u32) {
    match vk {
        0x25 | 0x26 => next(true, false),
        _ => next(false, false),
    }
}

pub fn commit() {
    let picked = with_app(|a| {
        if !gdi::visible(a.switcher.hwnd) {
            return None;
        }
        gdi::hide(a.switcher.hwnd);
        a.switcher.thumbs.clear();
        a.switcher.surf.rest();
        a.switcher.items.get(a.switcher.sel).map(|t| t.hwnd)
    })
    .flatten();
    if let Some(h) = picked {
        tasks::activate(h);
    }
}

pub fn cancel() {
    with_app(|a| {
        gdi::hide(a.switcher.hwnd);
        a.switcher.thumbs.clear();
        a.switcher.surf.rest();
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let hit = with_app(|a| {
                let (dx, dy) = a.switcher.surf.dip(x, y);
                a.switcher.cards.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, i)| *i)
            })
            .flatten();
            if let Some(i) = hit {
                with_app(|a| a.switcher.sel = i);
                commit();
            }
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

    fn t(n: usize) -> Task {
        Task { hwnd: HWND(n as *mut _), title: n.to_string(), pid: 0, exe: None, minimized: false }
    }

    #[test]
    fn mru_first_then_zorder() {
        let tasks = vec![t(1), t(2), t(3), t(4)];
        let mru = [HWND(3 as *mut _), HWND(9 as *mut _), HWND(1 as *mut _)];
        let o: Vec<usize> = order(tasks, &mru).iter().map(|t| t.hwnd.0 as usize).collect();
        assert_eq!(o, vec![3, 1, 2, 4]);
    }

    #[test]
    fn windows_of_one_app() {
        let (chrome, files, frame) = (Some("C:\\a\\Chrome.exe"), Some("C:\\a\\files.exe"), Some("C:\\Windows\\System32\\ApplicationFrameHost.exe"));
        assert!(same_app((chrome, None), (Some("c:\\a\\chrome.exe"), Some("profile 2"))));
        assert!(!same_app((chrome, None), (files, None)));
        assert!(!same_app((None, None), (None, None)));
        assert!(same_app((frame, Some("calc")), (frame, Some("calc"))));
        assert!(!same_app((frame, Some("calc")), (frame, Some("photos"))));
    }

    #[test]
    fn a_few_letters_find_a_window() {
        let exe = Some("C:\\a\\Code.exe");
        assert!(fits("main.rs - hull", exe, "hull"));
        assert!(fits("main.rs - hull", exe, "code MAIN"));
        assert!(fits("anything", None, ""));
        assert!(!fits("main.rs - hull", exe, "hull excel"));
    }

    #[test]
    fn grid_keeps_selection_visible() {
        assert_eq!(layout(3, 1, 6), (3, 1, 0));
        assert_eq!(layout(30, 0, 6), (6, 3, 0));
        assert_eq!(layout(30, 29, 6), (6, 3, 2));
        assert_eq!(max_cols(1440.0), 5);
    }
}
