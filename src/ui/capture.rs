//! A screenshot that was just taken: it waits under the top bar for a few seconds, as a small card. Drag it into any
//! window, draw on it, save it, or let it go. It is on the clipboard either way: Windows put it there.
//!
//! Hull hears of one when Windows' Snipping Tool (or the Print Screen key) puts a picture on the clipboard. It is only in
//! memory until it is dragged somewhere or saved; the file a drag makes is Hull's own and goes at the next start.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Presence};
use super::draw::{self, Canvas, R, Surface, Text, icon, theme};
use super::{App, config, gdi, island, spawn, ui_call, with_app};
use crate::sys::clip::{self, Copied};
use crate::sys::image::{self, Image};
use crate::sys::pen::{self, Stroke, Tool};
use crate::util;

const M: f32 = 26.0;
const W: f32 = 330.0;
const H: f32 = 96.0;
const PIC: f32 = 120.0;
/// How long it waits, and how often that is looked at.
const STAYS: Duration = Duration::from_secs(7);
const TIMER_GO: usize = 1;

/// The colours to draw with.
const INKS: [u32; 6] = [0xff453a, 0xffd60a, 0x32d74b, 0x3b9dff, 0xffffff, 0x111114];
const TOOLS: [(Tool, &str); 4] = [(Tool::Pen, icon::PENCIL), (Tool::Marker, icon::MARKER), (Tool::Arrow, icon::ARROW), (Tool::Box, icon::SQUARE)];
const BAR: f32 = 52.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Picture,
    Draw,
    Save,
    Close,
    Tool(usize),
    Ink(usize),
    Undo,
    Copy,
}

/// The picture as a file (PNG), its size, and a small one for the card.
struct Shot {
    png: Arc<Vec<u8>>,
    size: (u32, u32),
    small: Arc<Image>,
}

/// The window to draw in.
struct Edit {
    /// The picture as it was taken: another screenshot may come meanwhile.
    png: Arc<Vec<u8>>,
    shown: Arc<Image>,
    /// Where the picture is, and how many of its pixels one DIP is.
    at: R,
    per: f32,
    strokes: Vec<Stroke>,
    tool: usize,
    ink: usize,
    drawing: bool,
}

pub struct Capture {
    pub hwnd: HWND,
    surf: Surface,
    pres: Presence,
    shot: Option<Shot>,
    until: Option<Instant>,
    hover: Option<Hit>,
    pressed: Option<(Hit, (i32, i32))>,
    hits: Vec<(R, Hit)>,
    edit_hwnd: HWND,
    edit_surf: Surface,
    edit: Option<Edit>,
    edit_hits: Vec<(R, Hit)>,
    edit_hover: Option<Hit>,
}

impl Capture {
    pub fn create() -> Capture {
        let hwnd = draw::layered_popup(gdi::register_class("HullCapture", Some(proc_)), WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
        let edit_hwnd = draw::layered_popup(gdi::register_class("HullCaptureEdit", Some(edit_proc)), WS_EX_TOPMOST);
        Capture {
            hwnd,
            surf: Surface::new(hwnd),
            pres: Presence::new(),
            shot: None,
            until: None,
            hover: None,
            pressed: None,
            hits: Vec::new(),
            edit_hwnd,
            edit_surf: Surface::new(edit_hwnd),
            edit: None,
            edit_hits: Vec::new(),
            edit_hover: None,
        }
    }
}

/// Whether a card shows or has only just gone: Snipping Tool's own notification would say the same.
pub fn just_shown() -> bool {
    LAST.with(|l| l.borrow().is_some_and(|t: Instant| t.elapsed() < Duration::from_secs(12)))
}

thread_local! {
    static LAST: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

/// Whether what is on the clipboard was put there by whoever takes screenshots. Asked for its program only, not for what it is.
fn from_a_screenshot() -> bool {
    // Pressed since the clipboard last changed. Asked every time, so that a press of long ago is not taken for this one.
    let print_screen = unsafe { GetAsyncKeyState(0x2C) } != 0;
    match clip::owner() {
        Some(h) => {
            let exe = util::process_path(util::window_pid(h)).unwrap_or_default().to_lowercase();
            ["snippingtool.exe", "screenclippinghost.exe", "screensketch.exe"].contains(&util::file_name(&exe))
        }
        // Print Screen itself: nobody's, and the key was just pressed.
        None => print_screen,
    }
}

/// The clipboard changed.
pub fn on_update() {
    if !from_a_screenshot() || !config::get().island_shows("shots") {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = Some(Instant::now()));
    spawn("hull-screenshot", || {
        std::thread::sleep(Duration::from_millis(60));
        let Some(Copied::Picture(bytes)) = clip::read() else { return };
        let png = if bytes.starts_with(b"\x89PNG") { Some(bytes) } else { image::to_png(&bytes) };
        let Some(png) = png else { return };
        let (Some(size), Some(small)) = (image::size(&png), image::decode(&png, 480)) else { return };
        ui_call(move || show(Shot { png: Arc::new(png), size, small }));
    });
}

fn show(s: Shot) {
    let hwnd = with_app(|a| {
        let c = &mut a.capture;
        c.shot = Some(s);
        c.until = Some(Instant::now() + STAYS);
        (c.hover, c.pressed) = (None, None);
        c.pres.show(!anim::reduced());
        render(a);
        a.capture.hwnd
    });
    if let Some(h) = hwnd {
        draw::show(h, true, false);
        unsafe {
            let _ = SetTimer(Some(h), TIMER_GO, 400, None);
        }
    }
}

pub fn close() {
    with_app(|a| {
        let c = &mut a.capture;
        unsafe {
            let _ = KillTimer(Some(c.hwnd), TIMER_GO);
        }
        if c.pres.open {
            c.pres.hide(true);
            gdi::invalidate(c.hwnd);
        }
        c.shot = None;
    });
}

fn button(c: &mut Canvas, r: R, ic: &'static str, hot: bool, on: bool) {
    if hot || on {
        c.rrect(r.x, r.y, r.w, r.h, 9.0, if on { theme::fill_sel() } else { theme::fill_hover() });
    }
    c.icon(ic, r.cx(), r.cy(), 16.0, if on { theme::accent() } else { theme::text_2() }, 1.8);
}

fn render(a: &mut App) {
    let area = super::free_area();
    let c = &mut a.capture;
    let hwnd = c.hwnd;
    if c.pres.gone() || c.shot.is_none() && !c.pres.moving() {
        gdi::hide(hwnd);
        c.surf.rest();
        return;
    }
    let k = c.pres.t.value();
    let mut hits = Vec::new();
    let hover = c.hover;
    let shot = c.shot.as_ref().map(|s| (s.small.clone(), s.size));
    c.surf.draw(W + M * 2.0, H + M * 2.0, |cv| {
        cv.with_transform(1.0, 0.0, 0.0, 0.0, -8.0 * (1.0 - k), |cv| {
            cv.panel(M, M, W, H, 18.0);
            let Some((img, size)) = &shot else { return };
            let well = R::new(M + 10.0, M + 10.0, PIC, H - 20.0);
            let f = (well.w / img.w as f32).min(well.h / img.h as f32);
            let (w, h) = (img.w as f32 * f, img.h as f32 * f);
            let r = R::new(well.cx() - w / 2.0, well.cy() - h / 2.0, w, h);
            cv.rrect(well.x, well.y, well.w, well.h, 10.0, theme::fill());
            cv.image(img, r, 6.0, 1.0);
            let x = well.right() + 14.0;
            cv.text("Screenshot", x, M + 12.0, 120.0, 20.0, &Text::new(13.0, theme::text()).w(600));
            cv.text(&format!("{} × {}", size.0, size.1), x, M + 31.0, 120.0, 16.0, &Text::new(11.5, theme::muted()).num());
            for (i, (h, ic)) in [(Hit::Draw, icon::PENCIL), (Hit::Save, icon::SAVE)].into_iter().enumerate() {
                let b = R::new(x - 6.0 + i as f32 * 36.0, M + H - 42.0, 32.0, 32.0);
                button(cv, b, ic, hover == Some(h), false);
                hits.push((b, h));
            }
            cv.text("Drag it anywhere", x + 72.0, M + H - 42.0, W - (x + 72.0 - M) - 6.0, 32.0, &Text::new(11.0, theme::faint()));
            let b = R::new(M + W - 34.0, M + 8.0, 26.0, 26.0);
            if hover == Some(Hit::Close) {
                cv.rrect(b.x, b.y, b.w, b.h, 8.0, theme::fill_hover());
            }
            cv.icon(icon::CLOSE, b.cx(), b.cy(), 11.0, theme::muted(), 1.8);
            hits.push((b, Hit::Close));
            hits.push((R::new(M, M, W, H), Hit::Picture));
        });
    });
    c.hits = hits;
    let s = &c.surf;
    let (x, y) = ((area.left + area.right - s.px(W)) / 2 - s.px(M), area.top + s.px(super::screens::GAP) - s.px(M));
    c.surf.present(x, y, k);
    if c.pres.moving() {
        anim::frame(hwnd);
    }
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.capture.surf.dip(x, y);
        a.capture.hits.iter().find(|h| h.0.contains(dx, dy)).map(|h| h.1)
    })
    .flatten()
}

fn cursor() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// "Screenshot 2026-12-26 093201.png".
fn file_name() -> String {
    let t = super::film::local_time();
    format!("Screenshot {:04}-{:02}-{:02} {:02}{:02}{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// It is dragged: into whatever takes a file. Over by the time this returns.
fn drag(hwnd: HWND) {
    let Some(png) = with_app(|a| a.capture.shot.as_ref().map(|s| s.png.clone())).flatten() else { return };
    let Some(path) = crate::sys::files::hold(&file_name(), &png) else { return };
    let ended = crate::sys::files::drag(hwnd, &[path]);
    if ended == crate::sys::files::Ended::Dropped {
        close();
    }
}

/// Into the user's own folder for them.
fn save(png: Arc<Vec<u8>>) {
    let name = file_name();
    spawn("hull-screenshot-save", move || {
        let dir = crate::sys::apps::known_folder(&windows::Win32::UI::Shell::FOLDERID_Screenshots).or_else(|| crate::sys::apps::known_folder(&windows::Win32::UI::Shell::FOLDERID_Pictures));
        let done = dir.is_some_and(|d| {
            let _ = std::fs::create_dir_all(&d);
            std::fs::write(d.join(name), &*png).is_ok()
        });
        ui_call(move || if done { island::hint(icon::SAVE, "Saved to Screenshots") } else { island::hint(icon::WARN, "It could not be saved") });
    });
}

fn act(h: Hit) {
    match h {
        Hit::Draw | Hit::Picture => edit(),
        Hit::Save => {
            if let Some(png) = with_app(|a| a.capture.shot.as_ref().map(|s| s.png.clone())).flatten() {
                save(png);
            }
            close();
        }
        _ => close(),
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_TIMER if wparam.0 == TIMER_GO => {
            // While the pointer is on it, it waits.
            let over = with_app(|a| {
                let c = &mut a.capture;
                if c.hover.is_some() || c.pressed.is_some() {
                    c.until = Some(Instant::now() + Duration::from_secs(3));
                }
                c.until.is_none_or(|t| Instant::now() >= t)
            })
            .unwrap_or(true);
            if over {
                close();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            with_app(|a| a.capture.pressed = h.map(|h| (h, cursor())));
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let far = with_app(|a| a.capture.pressed.filter(|p| (cursor().0 - p.1.0).abs().max((cursor().1 - p.1.1).abs()) > a.capture.surf.px(6.0))).flatten();
            if far.is_some() {
                with_app(|a| a.capture.pressed = None);
                unsafe {
                    let _ = ReleaseCapture();
                }
                drag(hwnd);
                return LRESULT(0);
            }
            let h = hit_at(x, y);
            with_app(|a| {
                if a.capture.hover != h {
                    a.capture.hover = h;
                    gdi::invalidate(hwnd);
                }
            });
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            LRESULT(0)
        }
        // WM_MOUSELEAVE
        0x02A3 => {
            with_app(|a| a.capture.hover = None);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let (x, y) = util::lparam_point(lparam);
            let was = with_app(|a| a.capture.pressed.take()).flatten().map(|p| p.0);
            if let Some(h) = was.filter(|h| Some(*h) == hit_at(x, y)) {
                act(h);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            close();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ------------------------------------------------------------------------------------------------------------------ drawing

/// The size (DIPs) a picture of these pixels is shown at in this room: its own, or as large as fits. Pure.
fn fitted(size: (u32, u32), scale: f32, room: (f32, f32)) -> (f32, f32) {
    let (w, h) = (size.0 as f32 / scale, size.1 as f32 / scale);
    let k = (room.0 / w).min(room.1 / h).min(1.0);
    (w * k, h * k)
}

fn edit() {
    let Some((png, size, scale)) = with_app(|a| a.capture.shot.as_ref().map(|s| (s.png.clone(), s.size, a.capture.edit_surf.scale))).flatten() else { return };
    let s = gdi::screen();
    let room = ((s.right - s.left) as f32 / scale * 0.8, (s.bottom - s.top) as f32 / scale * 0.8 - BAR);
    let (w, h) = fitted(size, scale, room);
    spawn("hull-screenshot-open", move || {
        let most = (w.max(h) * scale).ceil() as u32;
        let Some(shown) = image::decode(&png, most) else { return };
        ui_call(move || {
            let hwnd = with_app(|a| {
                a.capture.edit = Some(Edit { png, shown, at: R::new(0.0, 0.0, w, h), per: size.0 as f32 / w, strokes: Vec::new(), tool: 0, ink: 0, drawing: false });
                a.capture.edit_hwnd
            });
            close();
            let Some(hwnd) = hwnd else { return };
            super::close_popups_except(hwnd);
            with_app(render_edit);
            draw::show(hwnd, true, true);
            crate::sys::tasks::activate(hwnd);
        });
    });
}

pub fn close_edit() {
    with_app(|a| {
        let c = &mut a.capture;
        if c.edit.take().is_some() {
            gdi::hide(c.edit_hwnd);
            c.edit_surf.rest();
        }
    });
}

fn render_edit(a: &mut App) {
    let s = gdi::screen();
    let c = &mut a.capture;
    let Some(e) = c.edit.as_mut() else { return };
    let (pw, ph) = (e.at.w, e.at.h);
    // As wide as the picture, but never too narrow for the tools.
    let w = (pw + 20.0).max(470.0);
    let h = ph + 20.0 + BAR;
    e.at = R::new(M + (w - pw) / 2.0, M + 10.0, pw, ph);
    let (at, per, tool, ink) = (e.at, e.per, e.tool, e.ink);
    let (shown, strokes) = (e.shown.clone(), e.strokes.clone());
    let hover = c.edit_hover;
    let mut hits = Vec::new();
    c.edit_surf.draw(w + M * 2.0, h + M * 2.0, |cv| {
        cv.panel(M, M, w, h, 18.0);
        cv.image(&shown, at, 8.0, 1.0);
        cv.push_clip(at);
        for st in &strokes {
            let col = draw::hex(st.colour, st.opacity());
            for line in st.lines() {
                let p: Vec<(f32, f32)> = line.iter().map(|p| (at.x + p.0 / per, at.y + p.1 / per)).collect();
                cv.polyline(&p, col, st.width / per);
            }
        }
        cv.pop_clip();
        let y = at.bottom() + 10.0;
        let mut x = M + 10.0;
        for (i, (_, ic)) in TOOLS.iter().enumerate() {
            let b = R::new(x, y, 34.0, 34.0);
            button(cv, b, ic, hover == Some(Hit::Tool(i)), tool == i);
            hits.push((b, Hit::Tool(i)));
            x += 36.0;
        }
        x += 10.0;
        for (i, col) in INKS.iter().enumerate() {
            let b = R::new(x, y + 4.0, 26.0, 26.0);
            cv.circle(b.cx(), b.cy(), 8.0, draw::hex(*col, 1.0));
            cv.circle_line(b.cx(), b.cy(), 8.0, theme::border(), 1.0);
            if ink == i {
                cv.circle_line(b.cx(), b.cy(), 11.5, theme::accent(), 2.0);
            }
            hits.push((b, Hit::Ink(i)));
            x += 28.0;
        }
        let mut x = M + w - 10.0;
        for (h, ic) in [(Hit::Close, icon::CLOSE), (Hit::Save, icon::SAVE), (Hit::Copy, icon::CLIPBOARD), (Hit::Undo, icon::UNDO)] {
            x -= 34.0;
            let b = R::new(x, y, 32.0, 34.0);
            button(cv, b, ic, hover == Some(h), false);
            hits.push((b, h));
        }
    });
    c.edit_hits = hits;
    let v = &c.edit_surf;
    let (x, y) = ((s.left + s.right - v.px(w + M * 2.0)) / 2, (s.top + s.bottom - v.px(h + M * 2.0)) / 2);
    c.edit_surf.present(x, y, 1.0);
}

/// Puts the strokes into the picture on a worker, then hands the file on.
fn finish(then: impl FnOnce(Arc<Vec<u8>>, Vec<u8>) + Send + 'static) {
    let Some((png, strokes)) = with_app(|a| a.capture.edit.as_ref().map(|e| (e.png.clone(), e.strokes.clone()))).flatten() else { return };
    close_edit();
    spawn("hull-screenshot-draw", move || {
        let Some(img) = image::decode(&png, 32_768) else { return };
        let img = if strokes.is_empty() { img } else { image::new(img.w, img.h, pen::draw(&img, &strokes)) };
        let dib = clip::dib_of(&img);
        let png = if strokes.is_empty() { png } else { Arc::new(clip::bmp_of(&dib).and_then(|b| image::to_png(&b)).unwrap_or_default()) };
        if png.is_empty() {
            return ui_call(|| island::hint(icon::WARN, "The picture could not be made"));
        }
        ui_call(move || then(png, dib));
    });
}

fn edit_act(h: Hit) {
    match h {
        Hit::Close => close_edit(),
        Hit::Copy => finish(|png, dib| {
            let h = with_app(|a| a.clip.hwnd).unwrap_or_default();
            if clip::write_picture(h, &png, &dib) {
                island::hint(icon::CLIPBOARD, "Copied with what you drew");
            }
        }),
        Hit::Save => finish(|png, _| save(png)),
        _ => {
            with_app(|a| {
                if let Some(e) = &mut a.capture.edit {
                    match h {
                        Hit::Tool(i) => e.tool = i,
                        Hit::Ink(i) => e.ink = i,
                        Hit::Undo => drop(e.strokes.pop()),
                        _ => {}
                    }
                }
                gdi::invalidate(a.capture.edit_hwnd);
            });
        }
    }
}

fn edit_hit(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.capture.edit_surf.dip(x, y);
        a.capture.edit_hits.iter().find(|h| h.0.contains(dx, dy)).map(|h| h.1)
    })
    .flatten()
}

/// The button is down on the picture, or moves there: a stroke begins, or goes on. Returns whether there is one.
fn stroke(x: i32, y: i32, begin: bool) -> bool {
    with_app(|a| {
        let c = &mut a.capture;
        let (dx, dy) = c.edit_surf.dip(x, y);
        let Some(e) = &mut c.edit else { return false };
        if begin && !e.at.contains(dx, dy) || !begin && !e.drawing {
            return false;
        }
        let p = ((dx - e.at.x) * e.per, (dy - e.at.y) * e.per);
        if begin {
            let tool = TOOLS[e.tool].0;
            let wide = if tool == Tool::Marker { 16.0 } else { 3.5 };
            e.strokes.push(Stroke { tool, colour: INKS[e.ink], width: wide * e.per, points: vec![p] });
            e.drawing = true;
        } else if let Some(s) = e.strokes.last_mut() {
            // A line by hand has every place; the others only where they begin and end.
            if matches!(s.tool, Tool::Arrow | Tool::Box) {
                s.points.truncate(1);
            }
            s.points.push(p);
        }
        gdi::invalidate(c.edit_hwnd);
        true
    })
    .unwrap_or(false)
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ctrl = || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render_edit);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = util::lparam_point(lparam);
            if stroke(x, y, true) {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            if !stroke(x, y, false) {
                let h = edit_hit(x, y);
                with_app(|a| {
                    if a.capture.edit_hover != h {
                        a.capture.edit_hover = h;
                        gdi::invalidate(hwnd);
                    }
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let drew = with_app(|a| a.capture.edit.as_mut().is_some_and(|e| std::mem::take(&mut e.drawing))).unwrap_or(false);
            let (x, y) = util::lparam_point(lparam);
            if let Some(h) = edit_hit(x, y).filter(|_| !drew) {
                edit_act(h);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 {
                0x1B => close_edit(),
                0x0D => edit_act(Hit::Copy),
                0x43 if ctrl() => edit_act(Hit::Copy),
                0x53 if ctrl() => edit_act(Hit::Save),
                0x5A if ctrl() => edit_act(Hit::Undo),
                n @ 0x31..=0x34 => edit_act(Hit::Tool(n - 0x31)),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close_edit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Screenshot mode: a made-up picture on the card, or with something drawn on it.
pub fn shot(editing: bool) {
    let (w, h) = (960u32, 540u32);
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let sun = (x as f32 - 700.0).hypot(y as f32 - 160.0) < 60.0;
            let hill = y as f32 > 380.0 - (x as f32 / 140.0).sin() * 50.0;
            if sun { [150, 220, 255, 255] } else if hill { [96, 120, 70, 255] } else { [(220 - y / 6) as u8, (150 - y / 8) as u8, (110 + y / 5) as u8, 255] }
        })
        .collect();
    let img = image::new(w, h, px);
    let s = Shot { png: Arc::new(Vec::new()), size: (w, h), small: img.clone() };
    if !editing {
        return show(s);
    }
    with_app(|a| {
        let line = |tool, colour, width, points: &[(f32, f32)]| Stroke { tool, colour, width, points: points.to_vec() };
        let strokes = vec![
            line(Tool::Marker, INKS[1], 26.0, &[(80.0, 470.0), (420.0, 470.0)]),
            line(Tool::Arrow, INKS[0], 6.0, &[(480.0, 330.0), (640.0, 210.0)]),
            line(Tool::Box, INKS[3], 6.0, &[(610.0, 80.0), (790.0, 250.0)]),
        ];
        a.capture.shot = Some(s);
        a.capture.edit = Some(Edit { png: Arc::new(Vec::new()), shown: img, at: R::new(0.0, 0.0, 720.0, 405.0), per: 960.0 / 720.0, strokes, tool: 2, ink: 0, drawing: false });
        render_edit(a);
    });
}

pub fn shot_window(editing: bool) -> HWND {
    with_app(|a| if editing { a.capture.edit_hwnd } else { a.capture.hwnd }).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_the_room_and_never_grows() {
        assert_eq!(fitted((400, 200), 1.0, (1500.0, 800.0)), (400.0, 200.0));
        assert_eq!(fitted((3000, 1000), 1.0, (1500.0, 800.0)), (1500.0, 500.0));
        assert_eq!(fitted((800, 1600), 2.0, (1500.0, 400.0)), (200.0, 400.0));
    }
}
