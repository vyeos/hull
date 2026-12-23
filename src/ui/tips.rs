//! The one tooltip: the name of the icon the pointer rests on (a tray icon's own tip, a pinned app, a button without a
//! label) and its shortcut. It waits half a second, so sweeping along a bar shows nothing; while one is up, or has only
//! just gone, the next shows at once. It takes no clicks and no keyboard, and a press puts it away.

use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, Surface, Text, theme};
use super::screens::Anchor;
use super::{App, commands, config, gdi, with_app};

const WAIT_MS: u32 = 500;
/// How long after one went the next still shows at once.
const NEXT_MS: u128 = 400;
const TIMER_OPEN: usize = 1;
/// Room around it for its shadow.
const M: f32 = 16.0;
const GAP: f32 = 8.0;
const LINE: f32 = 17.0;
/// The widest it gets, and the most lines (a tray icon's tip can have several).
const MOST_W: f32 = 340.0;
const MOST_LINES: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Tip {
    pub text: String,
    /// The command it stands for, whose shortcut is shown ("" for none).
    pub command: &'static str,
    pub at: Anchor,
}

pub struct Tips {
    pub hwnd: HWND,
    surf: Surface,
    tip: Option<Tip>,
    pending: Option<Tip>,
    t: Tween,
    left: Option<Instant>,
}

impl Tips {
    pub fn create() -> Tips {
        let class = gdi::register_class("HullTip", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT);
        Tips { hwnd, surf: Surface::new(hwnd), tip: None, pending: None, t: Tween::new(0.0), left: None }
    }

    fn put_away(&mut self) {
        self.pending = None;
        if self.t.target() > 0.5 {
            self.left = Some(Instant::now());
            if anim::reduced() { self.t.set(0.0) } else { self.t.to(0.0, 90, Curve::Out) }
            gdi::invalidate(self.hwnd);
        }
    }
}

/// Above an icon of a panel (screen pixels).
pub fn above(item: RECT) -> Anchor {
    let screen = gdi::monitor_at((item.left + item.right) / 2, (item.top + item.bottom) / 2);
    Anchor { item, edge: config::Edge::Bottom, line: item.top, screen, host: None }
}

/// The lines of a tip as they are shown: no empty ones, and not too many. Pure.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(MOST_LINES).collect()
}

/// The shortcut shown for a command: its first, when it has one that works now.
fn keys_of(a: &App, command: &str) -> String {
    let c = config::get();
    if command.is_empty() || !a.opts.win_keys && !super::shots::active() {
        return String::new();
    }
    commands::bindings(&c).iter().find(|b| b.1 == command).map(|b| commands::chord_name(b.0)).unwrap_or_default()
}

/// A panel is open: what a bar's item is called would lie over it.
fn panel_open(a: &App) -> bool {
    a.quick.pres.open || a.notif.pres.open || a.calendar.open || a.launcher.open || a.power.open || a.menu.open || a.shelf.open || a.picker.open || a.overview.open || a.topbar.flyout_open()
}

/// The pointer rests on something with this name now, or on nothing that needs one.
pub fn hover(tip: Option<Tip>) {
    if super::film::on() || super::shots::active() {
        return;
    }
    // While something is dragged, the pointer is passing by.
    let tip = tip.filter(|_| unsafe { GetKeyState(0x01) >= 0 && GetKeyState(0x02) >= 0 });
    with_app(|a| {
        let tip = tip.filter(|t| !lines(&t.text).is_empty() && !(t.at.host.is_some() && panel_open(a)));
        let p = &mut a.tips;
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_OPEN);
        }
        let Some(tip) = tip else { return p.put_away() };
        if p.t.target() > 0.5 || p.left.is_some_and(|l| l.elapsed().as_millis() < NEXT_MS) {
            p.pending = None;
            p.tip = Some(tip);
            p.t.set(1.0);
            gdi::invalidate(p.hwnd);
        } else {
            p.pending = Some(tip);
            unsafe {
                let _ = SetTimer(Some(p.hwnd), TIMER_OPEN, WAIT_MS, None);
            }
        }
    });
}

/// Screenshot mode: a tip in the middle of the screen, at once.
pub fn shot(text: &str, command: &'static str) {
    let s = gdi::screen();
    let (x, y) = ((s.left + s.right) / 2, (s.top + s.bottom) / 2);
    with_app(|a| {
        a.tips.tip = Some(Tip { text: text.into(), command, at: above(gdi::rect(x - 16, y - 16, x + 16, y + 16)) });
        a.tips.t.set(1.0);
        gdi::invalidate(a.tips.hwnd);
    });
}

/// Something was pressed, or a panel opened: none until the pointer goes to something else and rests there.
pub fn close() {
    with_app(|a| {
        unsafe {
            let _ = KillTimer(Some(a.tips.hwnd), TIMER_OPEN);
        }
        a.tips.put_away();
        a.tips.left = None;
    });
}

/// Has `hwnd` told when the pointer leaves it (`WM_MOUSELEAVE`).
pub fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

fn render(a: &mut App) {
    let keys = a.tips.tip.as_ref().map(|t| keys_of(a, t.command)).unwrap_or_default();
    let p = &mut a.tips;
    let hwnd = p.hwnd;
    let t = p.t.value();
    if p.tip.is_none() || t <= 0.001 && p.t.done() {
        p.tip = None;
        gdi::hide(hwnd);
        p.surf.release();
        return;
    }
    let Some(tip) = p.tip.clone() else { return };
    let all = lines(&tip.text);
    let (name, more, key) = (Text::new(12.5, theme::text()).w(500), Text::new(12.0, theme::muted()), Text::new(11.0, theme::muted()).mono());
    let kw = if keys.is_empty() { 0.0 } else { draw::measure(&keys, &key) + 14.0 };
    let wide = all.iter().enumerate().map(|(i, l)| if i == 0 { draw::measure(l, &name) + kw } else { draw::measure(l, &more) }).fold(0.0, f32::max);
    let (w, h) = ((wide.ceil() + 1.0).min(MOST_W) + 20.0, all.len() as f32 * LINE + 11.0);
    p.surf.draw(w + M * 2.0, h + M * 2.0, |c| {
        c.shadow(M, M, w, h, 9.0, 0.6);
        c.ground(M, M, w, h, 9.0);
        c.rrect_line(M, M, w, h, 9.0, theme::border(), 1.0);
        for (i, l) in all.iter().enumerate() {
            let y = M + 5.5 + i as f32 * LINE;
            c.text(l, M + 10.0, y, w - 20.0 - if i == 0 { kw } else { 0.0 }, LINE, if i == 0 { &name } else { &more });
        }
        c.text(&keys, M + w - 10.0 - kw, M + 5.5, kw, LINE, &key.right());
    });
    let px = |v: f32| p.surf.px(v);
    let (x, y) = tip.at.place(px(w), px(h), px(GAP));
    let m = px(M);
    p.surf.present(x - m, y - m, t.clamp(0.0, 1.0));
    if !gdi::visible(hwnd) {
        draw::show(hwnd, true, false);
    }
    if !p.t.done() {
        anim::frame(hwnd);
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
            with_app(|a| {
                let p = &mut a.tips;
                unsafe {
                    let _ = KillTimer(Some(hwnd), wparam.0);
                }
                if let Some(t) = p.pending.take() {
                    p.tip = Some(t);
                    if anim::reduced() { p.t.set(1.0) } else { p.t.to(1.0, 120, Curve::Out) }
                    gdi::invalidate(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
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
    fn a_tip_is_a_few_lines() {
        assert_eq!(lines("Network\r\n\r\n  Internet access \n"), ["Network", "Internet access"]);
        assert!(lines(" \r\n").is_empty());
        assert_eq!(lines("1\n2\n3\n4\n5\n6\n7").len(), MOST_LINES);
    }
}
