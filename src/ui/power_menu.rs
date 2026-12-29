//! The quick-link menu (Win+X, or a right click on the dock's start button): the system tools Windows lists there, with
//! Windows' own letters, shown at the right: Win+X, then U, then R restarts. Below them, Hull's own settings and the way out
//! of it, which gives Windows' taskbar back. Signing out, sleeping and turning off are in a
//! panel of their own beside it (U, the right arrow, or the pointer on it). Arrows and Enter work; Esc goes back, then closes.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw::{self, R, Surface, Text, theme};
use super::{App, gdi, with_app};
use crate::sys::apps;
use crate::util;

const W: f32 = 232.0;
const ROW: f32 = 25.0;
const SEP: f32 = 7.0;
const PAD: f32 = 5.0;
const M: f32 = 28.0;
/// The second panel's width, and the space between the two.
const SW: f32 = 146.0;
const SGAP: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Item {
    Apps,
    Power,
    Events,
    System,
    Devices,
    Network,
    Disks,
    Computer,
    Terminal,
    TerminalAdmin,
    TaskManager,
    Settings,
    Mobility,
    /// Opens the second panel.
    Session,
    Hibernate,
    Files,
    Search,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    Desktop,
    HullSettings,
    QuitHull,
    Sep,
}

/// What it lists: the item, its name, and the letter Windows gives it. In few groups: it is long enough.
pub const ITEMS: [(Item, &str, char); 21] = [
    (Item::Apps, "Installed apps", 'P'),
    (Item::Mobility, "Mobility Center", 'B'),
    (Item::Power, "Power options", 'O'),
    (Item::Events, "Event Viewer", 'V'),
    (Item::System, "System", 'Y'),
    (Item::Devices, "Device Manager", 'M'),
    (Item::Network, "Network connections", 'W'),
    (Item::Disks, "Disk Management", 'K'),
    (Item::Computer, "Computer Management", 'G'),
    (Item::Sep, "", ' '),
    (Item::Terminal, "Terminal", 'I'),
    (Item::TerminalAdmin, "Terminal (Admin)", 'A'),
    (Item::TaskManager, "Task Manager", 'T'),
    (Item::Settings, "Settings", 'N'),
    (Item::Files, "File Explorer", 'E'),
    (Item::Search, "Search or run", 'S'),
    (Item::Desktop, "Desktop", 'D'),
    (Item::Sep, "", ' '),
    (Item::Session, "Shut down or sign out", 'U'),
    (Item::HullSettings, "Hull settings", 'H'),
    (Item::QuitHull, "Quit Hull", 'Q'),
];

/// The second panel.
pub const SESSION: [(Item, &str, char); 5] =
    [(Item::SignOut, "Sign out", 'I'), (Item::Sleep, "Sleep", 'S'), (Item::Hibernate, "Hibernate", 'H'), (Item::ShutDown, "Shut down", 'U'), (Item::Restart, "Restart", 'R')];

/// The second panel's rows (no Hibernate where it is off).
fn session() -> Vec<(Item, &'static str, char)> {
    let hibernate = unsafe { windows::Win32::System::Power::IsPwrHibernateAllowed() } != 0;
    SESSION.into_iter().filter(|i| i.0 != Item::Hibernate || hibernate).collect()
}

/// The row a letter stands for. Pure.
pub fn by_letter(rows: &[(Item, &str, char)], c: char) -> Option<usize> {
    rows.iter().position(|r| r.0 != Item::Sep && r.2 == c.to_ascii_uppercase())
}

/// A row: in the second panel or not, and which.
type Row = (bool, usize);

pub struct PowerMenu {
    pub hwnd: HWND,
    pub open: bool,
    sel: Option<Row>,
    /// The second panel shows.
    sub: bool,
    rows: Vec<(R, Row)>,
    surf: Surface,
    origin: (i32, i32),
    /// How high its rows are on this screen.
    row: f32,
}

impl PowerMenu {
    pub fn create() -> PowerMenu {
        let class = gdi::register_class("HullPowerMenu", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        PowerMenu { hwnd, open: false, sel: None, sub: false, rows: Vec::new(), surf: Surface::new(hwnd), origin: (0, 0), row: ROW }
    }
}

/// The height of a row, less where the screen is too low for the whole list (`room`: DIPs there are). Pure.
fn row_height(room: f32) -> f32 {
    let seps = ITEMS.iter().filter(|i| i.0 == Item::Sep).count();
    ((room - PAD * 2.0 - seps as f32 * SEP) / (ITEMS.len() - seps) as f32).floor().clamp(20.0, ROW)
}

fn height(row: f32) -> f32 {
    PAD * 2.0 + ITEMS.iter().map(|i| if i.0 == Item::Sep { SEP } else { row }).sum::<f32>()
}

/// Win+X: at the dock's start button, first row selected for the keyboard.
pub fn toggle_at_start() {
    toggle(Some(0));
}

/// At what was just clicked, else at the dock's start button (the dock's or the bar's end when there is none).
pub fn toggle(sel: Option<usize>) {
    if with_app(|a| a.power.open).unwrap_or(false) {
        close();
        return;
    }
    super::autohide::wake();
    let Some(hwnd) = with_app(|a| a.power.hwnd) else { return };
    super::close_popups_except(hwnd);
    let at = super::screens::panel_anchor(&["start"]);
    with_app(|a| {
        let p = &mut a.power;
        p.row = row_height(at.room(p.surf.px(super::screens::GAP)) as f32 / p.surf.scale);
        let (x, y) = at.place(p.surf.px(W), p.surf.px(height(p.row)), p.surf.px(super::screens::GAP));
        p.origin = (x - p.surf.px(M), y - p.surf.px(M));
        p.sel = sel.map(|i| (false, i));
        p.sub = false;
        p.open = true;
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if !a.power.open {
        render(a);
        a.power.surf.rest();
    }
}

pub fn close() {
    with_app(|a| {
        if a.power.open {
            a.power.open = false;
            gdi::hide(a.power.hwnd);
            a.power.surf.rest();
        }
    });
}

fn render(a: &mut App) {
    let p = &mut a.power;
    let (sel, sub, rh) = (p.sel, p.sub, p.row);
    let session = session();
    let mut rows = Vec::new();
    let h = height(rh);
    let sh = PAD * 2.0 + session.len() as f32 * ROW;
    // The second panel: to the right, or the left where the screen ends.
    let screen = gdi::monitor_at(p.origin.0 + p.surf.px(M + W / 2.0), p.origin.1 + p.surf.px(M));
    let left = p.origin.0 + p.surf.px(M + W + SGAP + SW) > screen.right;
    let more = if sub { SW + SGAP } else { 0.0 };
    let x0 = if sub && left { M + more } else { M };
    p.surf.draw(W + more + M * 2.0, h + M * 2.0, |c| {
        let row = |c: &mut draw::Canvas, r: R, item: Item, label: &str, key: char, on: bool| {
            if on {
                c.rrect(r.x, r.y, r.w, r.h, 7.0, theme::fill_sel());
            }
            c.text(label, r.x + 10.0, r.cy() - 10.0, r.w - 36.0, 20.0, &Text::new(12.5, if on { theme::text() } else { theme::text_2() }).w(if on { 500 } else { 400 }));
            let mut x = r.right() - 10.0;
            if item == Item::Session {
                c.icon(draw::icon::CHEVRON, x - 4.0, r.cy(), 10.0, theme::faint(), 1.8);
                x -= 13.0;
            }
            c.text(&key.to_string(), x - 20.0, r.y + 1.5, 20.0, r.h, &Text::new(10.5, if on { theme::text_2() } else { theme::faint() }).mono().right());
        };
        c.panel(x0, M, W, h, 12.0);
        let mut y = M + PAD;
        let mut at = M;
        for (i, (item, label, key)) in ITEMS.iter().enumerate() {
            if *item == Item::Sep {
                c.rect(x0 + PAD + 10.0, y + SEP / 2.0 - 0.5, W - PAD * 2.0 - 20.0, 1.0, theme::border());
                y += SEP;
                continue;
            }
            let r = R::new(x0 + PAD, y, W - PAD * 2.0, rh);
            if *item == Item::Session {
                at = y;
            }
            row(c, r, *item, label, *key, sel == Some((false, i)) || (sub && *item == Item::Session));
            rows.push((r, (false, i)));
            y += rh;
        }
        if sub {
            let sx = if left { M } else { x0 + W + SGAP };
            let sy = (at - PAD).min(M + h - sh);
            c.panel(sx, sy, SW, sh, 12.0);
            for (i, (item, label, key)) in session.iter().enumerate() {
                let r = R::new(sx + PAD, sy + PAD + i as f32 * ROW, SW - PAD * 2.0, ROW);
                row(c, r, *item, label, *key, sel == Some((true, i)));
                rows.push((r, (true, i)));
            }
        }
    });
    p.rows = rows;
    let shift = if sub && left { p.surf.px(more) } else { 0 };
    p.surf.present(p.origin.0 - shift, p.origin.1, 1.0);
}

fn row_at(x: i32, y: i32) -> Option<Row> {
    with_app(|a| {
        let (dx, dy) = a.power.surf.dip(x, y);
        a.power.rows.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, i)| *i)
    })
    .flatten()
}

/// Shows the second panel (with a row of it selected) or puts it away.
fn show_session(on: bool, sel: Option<usize>) {
    with_app(|a| {
        a.power.sub = on;
        a.power.sel = match (on, sel) {
            (true, Some(i)) => Some((true, i)),
            _ => ITEMS.iter().position(|i| i.0 == Item::Session).map(|i| (false, i)),
        };
        render(a);
    });
}

fn run(row: Row) {
    let item = if row.0 { session().get(row.1).map(|i| i.0) } else { ITEMS.get(row.1).map(|i| i.0) };
    let Some(item) = item else { return };
    if item == Item::Session {
        show_session(true, Some(0));
        return;
    }
    close();
    // A program or page that opens; its other name when the first is not there.
    let page = |uri: &'static str| {
        super::opening::uri(uri);
        Ok(())
    };
    let tool = |file: &'static str, other: Option<&'static str>, verb: Option<&'static str>| {
        super::opening::start(ITEMS.iter().find(|i| i.0 == item).map_or(file, |i| i.1), Default::default(), move || apps::shell_execute(file, verb).or_else(|e| other.map_or(Err(e), |o| apps::shell_execute(o, verb))));
        Ok(())
    };
    let r: Result<(), String> = match item {
        Item::Apps => page("ms-settings:appsfeatures"),
        Item::Power => page("ms-settings:powersleep"),
        Item::Events => tool("eventvwr.msc", None, None),
        Item::System => page("ms-settings:about"),
        Item::Devices => tool("devmgmt.msc", None, None),
        Item::Network => page("ms-settings:network-status"),
        Item::Disks => tool("diskmgmt.msc", None, None),
        Item::Computer => tool("compmgmt.msc", None, None),
        Item::Terminal => tool("wt.exe", Some("powershell.exe"), None),
        Item::TerminalAdmin => tool("wt.exe", Some("powershell.exe"), Some("runas")),
        Item::TaskManager => tool("taskmgr.exe", None, None),
        Item::Settings => page("ms-settings:"),
        Item::Files => {
            super::commands::run("files");
            Ok(())
        }
        Item::Search => {
            super::launcher::toggle();
            Ok(())
        }
        Item::Mobility => tool("mblctr.exe", None, None),
        Item::Sleep | Item::Hibernate => {
            unsafe {
                let _ = windows::Win32::System::Power::SetSuspendState((item == Item::Hibernate).into(), 0, 0);
            }
            Ok(())
        }
        Item::SignOut => unsafe {
            use windows::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, SHTDN_REASON_MAJOR_OTHER};
            let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER);
            Ok(())
        },
        // shutdown.exe holds the shutdown privilege itself.
        Item::Restart => std::process::Command::new("shutdown.exe").args(["/r", "/t", "0"]).spawn().map(|_| ()).map_err(|e| e.to_string()),
        Item::ShutDown => std::process::Command::new("shutdown.exe").args(["/s", "/t", "0"]).spawn().map(|_| ()).map_err(|e| e.to_string()),
        Item::Desktop => {
            super::show_desktop();
            Ok(())
        }
        Item::HullSettings => {
            super::settings::open();
            Ok(())
        }
        Item::QuitHull => {
            super::commands::run("quit");
            Ok(())
        }
        Item::Session | Item::Sep => Ok(()),
    };
    if let Err(e) = r {
        crate::log!("quick-link menu: {e}");
    }
}

fn step(delta: i32) {
    with_app(|a| {
        let sub = a.power.sub;
        let n = if sub { session().len() } else { ITEMS.len() } as i32;
        let mut i = a.power.sel.filter(|s| s.0 == sub).map(|s| s.1 as i32).unwrap_or(if delta > 0 { -1 } else { n });
        loop {
            i = (i + delta).rem_euclid(n);
            if sub || ITEMS[i as usize].0 != Item::Sep {
                break;
            }
        }
        a.power.sel = Some((sub, i as usize));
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
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let r = row_at(x, y);
            let changed = with_app(|a| {
                let c = r.is_some() && a.power.sel != r;
                if let Some(row) = r.filter(|_| c) {
                    a.power.sel = r;
                    // The pointer on "Shut down or sign out" opens its panel; on another row of the first, that goes.
                    a.power.sub = row.0 || ITEMS[row.1].0 == Item::Session;
                }
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            if let Some(i) = row_at(x, y) {
                run(i);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let (sub, sel) = with_app(|a| (a.power.sub, a.power.sel)).unwrap_or((false, None));
            match wparam.0 {
                0x1B | 0x25 | 0x08 if sub => show_session(false, None),
                0x1B => close(),
                0x26 => step(-1),
                0x28 | 0x09 => step(1),
                0x27 if !sub && sel.is_some_and(|s| ITEMS[s.1].0 == Item::Session) => show_session(true, Some(0)),
                0x0D | 0x20 => {
                    if let Some(row) = sel {
                        run(row);
                    }
                }
                // Windows' own letters.
                k @ 0x41..=0x5A => {
                    // Run is the search box here: Windows' letter for it, too.
                    let c = if k == 0x52 && !sub { 'S' } else { k as u8 as char };
                    let i = if sub { by_letter(&session(), c) } else { by_letter(&ITEMS, c) };
                    if let Some(i) = i {
                        run((sub, i));
                    }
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

/// Screenshot mode: with the second panel out.
pub fn shot_session() {
    show_session(true, Some(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_letter_is_used_once() {
        for rows in [&ITEMS[..], &SESSION[..]] {
            for (i, r) in rows.iter().enumerate().filter(|r| r.1.0 != Item::Sep) {
                assert_eq!(by_letter(rows, r.2), Some(i), "{}", r.1);
                assert_eq!(by_letter(rows, r.2.to_ascii_lowercase()), Some(i));
            }
            assert_eq!(by_letter(rows, ' '), None);
            assert_eq!(by_letter(rows, 'Z'), None);
        }
    }

    #[test]
    fn it_fits_a_low_screen() {
        assert_eq!(row_height(1060.0), ROW);
        // 1080 lines at 150% with a dock: the way out of Hull is the last row, and has to be on the screen, beside the dock.
        let screen = super::gdi::rect(0, 0, 1920, 1080);
        let gap = 15;
        for (edge, line) in [(crate::ui::config::Edge::Bottom, 972), (crate::ui::config::Edge::Top, 108), (crate::ui::config::Edge::Left, 108)] {
            let at = crate::ui::screens::Anchor { item: super::gdi::rect(900, line - 40, 940, line), edge, line, screen, host: None };
            let r = row_height(at.room(gap) as f32 / 1.5);
            let h = (height(r) * 1.5) as i32;
            let y = at.place(402, h, gap).1;
            assert!(r == ROW && y >= gap && y + h <= 1080 - gap, "{edge:?}: rows of {r}, {y} to {}", y + h);
            if edge == crate::ui::config::Edge::Bottom {
                assert!(y + h <= line - gap, "over the dock");
            }
        }
    }
}
