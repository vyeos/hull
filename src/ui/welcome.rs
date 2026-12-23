//! The card a new user sees, once: the keys to know, how to leave Hull, and the apps pinned to Windows' taskbar, to have
//! them on the dock too. It stays until it is answered, so the keys can be tried meanwhile.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw::{self, R, Surface, Text, icon, theme};
use super::focus::{self, Go};
use super::{App, Options, commands, config, gdi, with_app};
use crate::util;

const W: f32 = 440.0;
const PAD: f32 = 24.0;
const M: f32 = 28.0;
const ROW: f32 = 44.0;
const KEYS: f32 = 92.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Pin,
    Settings,
    Done,
}

pub struct Welcome {
    pub hwnd: HWND,
    pub open: bool,
    surf: Surface,
    /// The taskbar's pins the dock does not have, and whether they were pinned from here.
    pins: Vec<String>,
    pinned: bool,
    hits: Vec<(R, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    key: Option<Hit>,
}

impl Welcome {
    pub fn create() -> Welcome {
        let class = gdi::register_class("HullWelcome", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Welcome { hwnd, open: false, surf: Surface::new(hwnd), pins: Vec::new(), pinned: false, hits: Vec::new(), hover: None, pressed: None, key: None }
    }
}

/// There once the card was answered.
fn seen_file() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Hull").join("welcomed")
}

/// Whether this is somebody's first time: Hull took the shell over (the keys it names work), nothing was ever set, and the
/// card was never answered. Pure.
fn is_new(takes_over: bool, has_settings: bool, seen: bool) -> bool {
    takes_over && !has_settings && !seen
}

/// Hull has started: shows the card to a new user.
pub fn start(opts: &Options) {
    let trying = !opts.use_config || opts.quit_after.is_some() || super::film::on() || std::env::args().any(|a| a == "--shots");
    if trying || !is_new(opts.win_keys && opts.hide_taskbar, config::path().exists(), seen_file().exists()) {
        return;
    }
    super::spawn("hull-welcome", || {
        let pins = crate::sys::taskpins::read(&crate::sys::apps::list_apps());
        super::ui_call(move || open(pins));
    });
}

/// `pins`: what Windows' taskbar has pinned.
pub fn open(pins: Vec<String>) {
    let have = config::get().dock_pinned.clone();
    let hwnd = with_app(|a| {
        let w = &mut a.welcome;
        w.pins = pins.into_iter().filter(|p| !have.iter().any(|h| h.eq_ignore_ascii_case(p))).collect();
        (w.open, w.pinned, w.key) = (true, false, None);
        render(a);
        a.welcome.hwnd
    });
    if let Some(h) = hwnd {
        draw::show(h, true, true);
        crate::sys::tasks::activate(h);
    }
}

fn close() {
    if super::shots::active() {
        return;
    }
    with_app(|a| {
        a.welcome.open = false;
        gdi::hide(a.welcome.hwnd);
        a.welcome.surf.release();
    });
    let f = seen_file();
    let written = f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&f, ""));
    if let Err(e) = written {
        crate::log!("welcome: could not note that it was seen: {e}");
    }
}

fn press(h: Hit) {
    match h {
        Hit::Pin => {
            let pins = with_app(|a| if a.welcome.pinned { Vec::new() } else { a.welcome.pins.clone() }).unwrap_or_default();
            if pins.is_empty() {
                return;
            }
            config::update(|c| {
                for p in pins {
                    if !c.dock_pinned.iter().any(|h| h.eq_ignore_ascii_case(&p)) {
                        c.dock_pinned.push(p);
                    }
                }
            });
            super::apply_layout_change();
            with_app(|a| {
                a.welcome.pinned = true;
                gdi::invalidate(a.welcome.hwnd);
            });
        }
        Hit::Settings => {
            close();
            super::settings::open();
        }
        Hit::Done => close(),
    }
}

/// What the card tells: a command's keys (or what else to do) and what they are for.
fn lines(c: &config::Config) -> Vec<(Vec<String>, &'static str)> {
    let of = |id: &str| commands::bindings(c).iter().find(|b| b.1 == id).map(|b| commands::chord_parts(b.0)).unwrap_or_default();
    [("search", "Search apps, files and commands"), ("control", "Wi-Fi, sound, brightness and more"), ("power-menu", "Hull settings, and Quit Hull, which brings\nWindows' taskbar back")]
        .into_iter()
        .map(|(id, text)| (of(id), text))
        .filter(|l| !l.0.is_empty())
        .collect()
}

fn render(a: &mut App) {
    let w = &mut a.welcome;
    if !w.open {
        return;
    }
    let rows = lines(&config::get());
    let offer = !w.pins.is_empty();
    let head = PAD + 60.0;
    let h = head + rows.len() as f32 * ROW + 8.0 + if offer { 52.0 } else { 0.0 } + 16.0 + 34.0 + PAD;
    let (hover, pressed, key, pinned, n) = (w.hover, w.pressed, w.key, w.pinned, w.pins.len());
    let mut hits = Vec::new();
    w.surf.draw(W + M * 2.0, h + M * 2.0, |c| {
        c.panel(M, M, W, h, 18.0);
        let (x, r) = (M + PAD, M + W - PAD);
        c.keel(R::new(x, M + PAD, 40.0, 40.0), theme::icon());
        c.text("Welcome to Hull", x + 54.0, M + PAD, W - 120.0, 24.0, &Text::new(17.0, theme::text()).w(600));
        c.text("A few keys to know", x + 54.0, M + PAD + 22.0, W - 120.0, 18.0, &Text::new(12.5, theme::muted()));
        let mut y = M + head;
        for (keys, text) in &rows {
            let mut kx = x;
            let t = Text::new(11.0, theme::text()).mono();
            for k in keys {
                let kw = draw::measure(k, &t).ceil() + 14.0;
                c.rrect(kx, y + 10.0, kw, 24.0, 6.0, theme::fill_sel());
                c.text(k, kx, y + 10.0, kw, 24.0, &t.center());
                kx += kw + 4.0;
            }
            let two = text.lines().count() as f32;
            for (i, l) in text.lines().enumerate() {
                c.text(l, x + KEYS, y + ROW / 2.0 - two * 9.0 + i as f32 * 18.0, r - x - KEYS, 18.0, &Text::new(13.0, theme::text_2()));
            }
            y += ROW;
        }
        y += 8.0;
        let button = |c: &mut draw::Canvas, b: R, label: &str, hit: Hit, strong: bool| {
            let k = if pressed == Some(hit) { 0.97 } else { 1.0 };
            c.with_transform(k, b.cx(), b.cy(), 0.0, 0.0, |c| {
                let on = hover == Some(hit);
                let ground = if strong { if on { theme::accent().alpha(0.88) } else { theme::accent() } } else if on { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) };
                c.rrect(b.x, b.y, b.w, b.h, 10.0, ground);
                c.text(label, b.x, b.y, b.w, b.h, &Text::new(12.5, if strong { theme::on_accent() } else { theme::text() }).w(500).center());
            });
            if key == Some(hit) {
                super::quick_view::focus_ring(c, b);
            }
        };
        if offer {
            c.rect(x, y, r - x, 1.0, theme::border());
            let what = if n == 1 { "The app pinned to Windows' taskbar".to_string() } else { format!("The {n} apps pinned to Windows' taskbar") };
            c.text(&what, x, y + 10.0, r - x - 120.0, 34.0, &Text::new(13.0, theme::text_2()));
            let b = R::new(r - 110.0, y + 10.0, 110.0, 34.0);
            if pinned {
                c.icon(icon::CHECK, b.x + 22.0, b.cy(), 14.0, theme::accent(), 2.0);
                c.text("On the dock", b.x + 34.0, b.y, b.w - 34.0, b.h, &Text::new(12.5, theme::muted()));
            } else {
                button(c, b, "Add to dock", Hit::Pin, false);
                hits.push((b, Hit::Pin));
            }
            y += 52.0;
        }
        y += 16.0;
        let done = R::new(r - 90.0, y, 90.0, 34.0);
        let set = R::new(done.x - 8.0 - 118.0, y, 118.0, 34.0);
        button(c, set, "Hull settings", Hit::Settings, false);
        button(c, done, "Got it", Hit::Done, true);
        hits.extend([(set, Hit::Settings), (done, Hit::Done)]);
    });
    w.hits = hits;
    let s = gdi::work_area();
    let (pw, ph) = (w.surf.px(W + M * 2.0), w.surf.px(h + M * 2.0));
    w.surf.present((s.left + s.right - pw) / 2, (s.top + s.bottom - ph) / 2, 1.0);
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.welcome.surf.dip(x, y);
        a.welcome.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|h| h.1)
    })
    .flatten()
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let set = |f: &dyn Fn(&mut Welcome)| {
        with_app(|a| f(&mut a.welcome));
        gdi::invalidate(hwnd);
        LRESULT(0)
    };
    let (x, y) = util::lparam_point(lparam);
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let h = hit_at(x, y);
            super::tips::track_leave(hwnd);
            if with_app(|a| a.welcome.hover != h).unwrap_or(false) { set(&|w| w.hover = h) } else { LRESULT(0) }
        }
        // The pointer left.
        0x02A3 => set(&|w| (w.hover, w.pressed) = (None, None)),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let h = hit_at(x, y);
            set(&|w| (w.pressed, w.key) = (h, None))
        }
        WM_LBUTTONUP => {
            let was = with_app(|a| a.welcome.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            if let Some(h) = was.filter(|h| hit_at(x, y) == Some(*h)) {
                press(h);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = with_app(|a| a.welcome.key).flatten();
            match wparam.0 as u32 {
                0x1B => close(),
                0x0D | 0x20 => press(key.unwrap_or(Hit::Done)),
                k => {
                    if let Some(to) = Go::of(k, unsafe { GetKeyState(0x10) } < 0) {
                        return set(&|w| w.key = focus::step(&w.hits, w.key, to).or(w.key));
                    }
                }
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
    use super::*;

    #[test]
    fn only_a_new_user_is_welcomed() {
        assert!(is_new(true, false, false));
        assert!(!is_new(true, true, false), "somebody who has set something knows Hull");
        assert!(!is_new(true, false, true), "once");
        assert!(!is_new(false, false, false), "its keys would be Windows'");
    }

    #[test]
    fn it_names_the_keys_as_they_are_set() {
        let mut c = config::Config::default();
        assert_eq!(lines(&c).iter().map(|l| l.0.join("+")).collect::<Vec<_>>(), ["Win", "Win+A", "Win+X"]);
        c.keys = vec![("control".into(), vec!["Win+Q".into()]), ("power-menu".into(), vec![])];
        assert_eq!(lines(&c).iter().map(|l| l.0.join("+")).collect::<Vec<_>>(), ["Win", "Win+Q"]);
    }
}
