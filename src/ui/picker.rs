//! The colour picker: any colour on any screen, as hex, RGBA, OKLCH and HSL, each copied with a click.
//!
//! Picking works on a picture of the screens, taken when it begins: what moves, or would close at a click, holds still.
//! A window with that picture covers the screens and takes the click. The pointer is a dropper, and beside it a round glass
//! shows each pixel big on a grid, with the colour written the way the settings prefer (`[picker] format`).
//!
//! What a click does is a setting for each button: copy the preferred value, open a small panel with all of them where the
//! colour was, or both. With Shift, a click keeps the colour and goes on; the next without it is for all that were kept. Nothing of this is there, or takes memory, while no colour is being picked.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use super::anim::{self, Curve, Tween};
use super::draw::{self, Canvas, R, Surface, Text, icon, theme};
use super::settings::colour::{contrast, to_hsv};
use super::{App, gdi, menu, with_app};
use crate::util;

// The glass, how big it shows a pixel (the wheel goes through these), and the colour's name under it.
const GLASS: f32 = 143.0;
const ZOOMS: [f32; 6] = [5.0, 8.0, 11.0, 16.0, 22.0, 32.0];
const ZOOM: usize = 2;
const NAME_H: f32 = 32.0;
const NAME_GAP: f32 = 10.0;
/// From the pointer to the glass: sideways and below, and above, where the dropper is.
const AWAY: (f32, f32) = (22.0, 34.0);
/// The colours kept so far, under the name: the height of their row, and how many show.
const KEPT_H: f32 = 30.0;
const KEPT: usize = 10;
/// The most that are kept.
const MOST: usize = 48;
/// Room for the shadow around both.
const ROOM: f32 = 26.0;
/// The pointer's picture is this big, with the pixel it points at in the middle.
const POINTER: f32 = 64.0;

// The panel.
const W: f32 = 360.0;
const PAD: f32 = 12.0;
const SWATCH: f32 = 76.0;
const ROW: f32 = 38.0;
const BUTTON: f32 = 34.0;
const H: f32 = PAD + SWATCH + 8.0 + ROW * 4.0 + 8.0 + BUTTON + PAD;
const M: f32 = 26.0;

const TIMER_BEGIN: usize = 1;

// -------------------------------------------------------------------------------------------------------------- colours

/// A number with up to `places` decimals, without zeros at its end. Pure.
fn short(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.into() }
}

/// Hue 0..360, saturation and lightness 0..1. Pure.
fn to_hsl(c: u32) -> (f64, f64, f64) {
    let (h, s, v) = to_hsv(c);
    let (s, v) = (s as f64, v as f64);
    let l = v * (1.0 - s / 2.0);
    (h as f64, if l <= 0.0 || l >= 1.0 { 0.0 } else { (v - l) / l.min(1.0 - l) }, l)
}

/// Lightness 0..1, chroma and hue 0..360 (0 for a grey, which has none), by way of Björn Ottosson's OKLab. Pure.
fn to_oklch(c: u32) -> (f64, f64, f64) {
    let ch = |s: u32| {
        let v = ((c >> s) & 255) as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (ch(16), ch(8), ch(0));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let light = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
    let chroma = a.hypot(b);
    if chroma < 0.0001 { (light, 0.0, 0.0) } else { (light, chroma, b.atan2(a).to_degrees().rem_euclid(360.0)) }
}

fn from_oklch(l: f64, chroma: f64, hue: f64) -> u32 {
    let (a, b) = (chroma * hue.to_radians().cos(), chroma * hue.to_radians().sin());
    let x = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let y = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let z = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    let ch = |v: f64| {
        let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v.clamp(0.0, 1.0) * 255.0).round() as u32
    };
    let r = ch(4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z);
    let g = ch(-1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z);
    r << 16 | g << 8 | ch(-0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z)
}

/// `oklch(...)` with the usual decimals, and more of them for the few colours (a channel near black) that would come back
/// as their neighbour. Pure.
fn oklch(c: u32) -> String {
    let (l, chroma, h) = to_oklch(c);
    let round = |v: f64, places: i32| (v * 10f64.powi(places)).round() / 10f64.powi(places);
    let more = (0..3).find(|m| from_oklch(round(l * 100.0, 2 + m) / 100.0, round(chroma, 4 + m), round(h, 2 + m)) == c).unwrap_or(3) as usize;
    format!("oklch({}% {} {})", short(l * 100.0, 2 + more), short(chroma, 4 + more), turn(h, 2 + more))
}

/// A hue; rounded up to a whole turn, it is none. Pure.
fn turn(h: f64, places: usize) -> String {
    let s = short(h, places);
    if s == "360" { "0".into() } else { s }
}

/// The ways to write a colour, as the settings file has them, in the order of `values`.
pub const FORMATS: [&str; 4] = ["hex", "rgba", "oklch", "hsl"];

/// A colour in each way it is written, as a style sheet takes them. Every one gives the same colour back. Pure.
pub fn values(c: u32) -> [(&'static str, String); 4] {
    let (h, s, l) = to_hsl(c);
    [
        ("HEX", format!("#{c:06x}")),
        ("RGBA", format!("rgba({}, {}, {}, 1)", (c >> 16) & 255, (c >> 8) & 255, c & 255)),
        ("OKLCH", oklch(c)),
        ("HSL", format!("hsl({}, {}%, {}%)", turn(h, 1), short(s * 100.0, 1), short(l * 100.0, 1))),
    ]
}

// ---------------------------------------------------------------------------------------------------------- the picture

/// A picture of all screens.
struct Shot {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *const u32,
    area: RECT,
}

impl Shot {
    fn new(area: RECT) -> Option<Shot> {
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            Some(Shot { dc, bmp, old, bits: bits as *const u32, area })
        }
    }

    /// What the screens show now.
    fn of_screens() -> Option<Shot> {
        let m = |i| unsafe { GetSystemMetrics(i) };
        let (x, y) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN));
        let s = Shot::new(gdi::rect(x, y, x + m(SM_CXVIRTUALSCREEN), y + m(SM_CYVIRTUALSCREEN)))?;
        let a = s.area;
        unsafe {
            let screen = GetDC(None);
            let done = BitBlt(s.dc, 0, 0, a.right - a.left, a.bottom - a.top, Some(screen), a.left, a.top, SRCCOPY);
            ReleaseDC(None, screen);
            let _ = GdiFlush();
            done.ok()?;
        }
        Some(s)
    }

    /// The colour at a place on the screens (None: outside them).
    fn at(&self, x: i32, y: i32) -> Option<u32> {
        let a = self.area;
        if x < a.left || x >= a.right || y < a.top || y >= a.bottom {
            return None;
        }
        let i = (y - a.top) as usize * (a.right - a.left) as usize + (x - a.left) as usize;
        Some(unsafe { *self.bits.add(i) } & 0xFF_FFFF)
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

// --------------------------------------------------------------------------------------------------------------- picker

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Value(usize),
    /// One of several colours.
    Colour(usize),
    /// Copies all of them.
    All,
    Again,
    Panel,
}

pub struct Picker {
    /// Covers the screens with their picture.
    stage: HWND,
    /// The glass: the pointer goes through it.
    lens: HWND,
    /// The panel with the values.
    pub hwnd: HWND,
    pub open: bool,
    /// While a colour is being picked.
    shot: Option<Shot>,
    dropper: HCURSOR,
    /// Looks left for Hull's own panels to be gone, before the picture is taken.
    waits: u32,
    glass: Surface,
    surf: Surface,
    t: Tween,
    /// Which of `ZOOMS` the glass has, as it was left.
    zoom: usize,
    /// The colours kept with Shift while picking.
    kept: Vec<u32>,
    /// What was picked, and which of them the panel shows.
    colours: Vec<u32>,
    chosen: usize,
    /// All of them were copied.
    copied_all: bool,
    /// The value that was copied last.
    copied: Option<usize>,
    hits: Vec<(R, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    origin: (i32, i32),
    /// Where the panel grows from.
    from: (f32, f32),
}

impl Picker {
    pub fn create() -> Picker {
        let stage = gdi::popup(gdi::register_class("HullPickerStage", Some(stage_proc)), WS_EX_TOPMOST);
        let lens = draw::layered_popup(gdi::register_class("HullPickerLens", Some(lens_proc)), WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
        let hwnd = draw::layered_popup(gdi::register_class("HullPicker", Some(proc_)), WS_EX_TOPMOST);
        unsafe {
            // A window stays over the one that owns it, also when that one comes to the front, as it does at once.
            SetWindowLongPtrW(lens, GWLP_HWNDPARENT, stage.0 as isize);
        }
        Picker {
            stage,
            lens,
            hwnd,
            open: false,
            shot: None,
            dropper: HCURSOR::default(),
            waits: 0,
            glass: Surface::new(lens),
            surf: Surface::new(hwnd),
            t: Tween::new(0.0),
            zoom: ZOOM,
            kept: Vec::new(),
            colours: Vec::new(),
            chosen: 0,
            copied_all: false,
            copied: None,
            hits: Vec::new(),
            hover: None,
            pressed: None,
            origin: (0, 0),
            from: (0.0, 0.0),
        }
    }

    /// The colour the panel shows.
    fn colour(&self) -> u32 {
        self.colours.get(self.chosen).copied().unwrap_or(0)
    }

    /// A colour is being picked, or about to be.
    pub fn picking(&self) -> bool {
        self.shot.is_some() || self.waits > 0
    }
}

fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

// ------------------------------------------------------------------------------------------------------------- picking

/// Begins to pick a colour; asked again meanwhile, stops.
pub fn toggle() {
    if with_app(|a| a.picker.picking()).unwrap_or(false) { close() } else { begin() }
}

fn begin() {
    super::close_popups_except(HWND::default());
    let Some(stage) = with_app(|a| {
        a.picker.waits = 25;
        a.picker.stage
    }) else {
        return;
    };
    if own_panels() {
        unsafe {
            let _ = SetTimer(Some(stage), TIMER_BEGIN, 15, None);
        }
    } else {
        take();
    }
}

/// Whether a panel of Hull's is still fading away: it is not to be in the picture.
fn own_panels() -> bool {
    with_app(|a| [a.launcher.hwnd, a.quick.hwnd, a.notif.panel, a.menu.hwnd, a.power.hwnd, a.calendar.hwnd, a.shelf.hwnd, a.clip.hwnd, a.snap.hwnd, a.overview.hwnd, a.picker.hwnd].into_iter().any(gdi::visible)).unwrap_or(false)
}

fn begin_tick(stage: HWND) {
    let left = with_app(|a| {
        a.picker.waits = a.picker.waits.saturating_sub(1);
        a.picker.waits
    })
    .unwrap_or(0);
    if left > 0 && own_panels() {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(stage), TIMER_BEGIN);
        // Until Windows has drawn the screen without them.
        let _ = DwmFlush();
    }
    take();
}

/// The picture is taken and shown in place of the screens.
fn take() {
    let shot = Shot::of_screens();
    let at = cursor();
    let scale = with_app(|a| gdi::dpi(a.picker.lens)).unwrap_or(96) as f32 / 96.0;
    let dropper = draw::pointer(POINTER, scale, (POINTER / 2.0, POINTER / 2.0), |c| draw_dropper(c, POINTER / 2.0, POINTER / 2.0)).unwrap_or_default();
    let Some((stage, lens, area)) = with_app(|a| {
        let p = &mut a.picker;
        p.waits = 0;
        p.shot = shot;
        p.kept.clear();
        p.dropper = dropper;
        p.shot.as_ref().map(|s| (p.stage, p.lens, s.area))
    })
    .flatten() else {
        super::island::hint(icon::WARN, "The screen could not be read. Try again");
        return;
    };
    unsafe {
        // Out of sight until the picture is on it: an empty window would flash.
        let cloak = |on: bool| _ = DwmSetWindowAttribute(stage, DWMWA_CLOAK, &BOOL::from(on) as *const _ as *const c_void, 4);
        cloak(true);
        let _ = SetWindowPos(stage, Some(HWND_TOPMOST), area.left, area.top, area.right - area.left, area.bottom - area.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(stage), None, false);
        let _ = UpdateWindow(stage);
        cloak(false);
        let _ = SetCursor(Some(dropper));
    }
    crate::sys::tasks::activate(stage);
    with_app(|a| render_lens(&mut a.picker, at));
    draw::show(lens, true, false);
}

/// The picture goes, and what it held.
fn end() {
    let Some((stage, lens, dropper, was)) = with_app(|a| {
        let p = &mut a.picker;
        let was = p.picking();
        p.waits = 0;
        p.shot = None;
        (p.stage, p.lens, std::mem::take(&mut p.dropper), was)
    }) else {
        return;
    };
    if !was {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(stage), TIMER_BEGIN);
    }
    gdi::hide(lens);
    gdi::hide(stage);
    unsafe {
        // Not while it is the pointer.
        let _ = SetCursor(LoadCursorW(None, IDC_ARROW).ok());
        if !dropper.is_invalid() {
            let _ = DestroyCursor(dropper);
        }
    }
    with_app(|a| a.picker.glass.rest());
}

/// A colour was clicked; `what` the click is for: "copy" the preferred value, show all "values", "both", or "cancel".
/// With Shift held it is kept, and picking goes on.
fn picked(x: i32, y: i32, what: &str) {
    if what == "cancel" {
        return close();
    }
    let more = shift();
    let done = with_app(|a| {
        let p = &mut a.picker;
        let c = p.shot.as_ref()?.at(x, y)?;
        keep(&mut p.kept, c);
        if more {
            gdi::invalidate(p.lens);
            return None;
        }
        p.chosen = p.kept.iter().position(|k| *k == c).unwrap_or(0);
        p.colours = std::mem::take(&mut p.kept);
        Some(())
    })
    .flatten();
    if done.is_none() {
        return;
    }
    if what != "copy" {
        show((x, y));
    }
    end();
    if what != "values" {
        if with_app(|a| a.picker.colours.len() > 1).unwrap_or(false) { copy_all() } else { copy(preferred()) }
    }
}

/// Shift is down now. Not as the window last heard of it: the shortcut that began this may have it.
fn shift() -> bool {
    unsafe { GetAsyncKeyState(0x10) < 0 }
}

/// A colour is kept once. Pure.
fn keep(kept: &mut Vec<u32>, c: u32) {
    if !kept.contains(&c) && kept.len() < MOST {
        kept.push(c);
    }
}

/// How many pixels across fill a glass `side` pixels wide with cells of `cell`: odd, so one is in the middle. Pure.
fn across(side: i32, cell: i32) -> i32 {
    let n = (side + cell - 1) / cell;
    if n % 2 == 0 { n + 1 } else { n }
}

/// Where the preferred way to write a colour is in `values`.
fn preferred() -> usize {
    FORMATS.iter().position(|f| *f == super::config::get().picker_format).unwrap_or(0)
}

/// Where something `w` by `h` goes beside the pointer at `p` on the screen `s`, all in pixels: right of it and below, or on
/// the other side of it where the screen ends. `away`: how far, sideways and below, and above. Pure.
fn beside(p: (i32, i32), s: RECT, w: i32, h: i32, away: (i32, i32)) -> (i32, i32) {
    let x = if p.0 + away.0 + w <= s.right { p.0 + away.0 } else { p.0 - away.0 - w };
    let y = if p.1 + away.0 + h <= s.bottom { p.1 + away.0 } else { p.1 - away.1 - h };
    (x.max(s.left), y.max(s.top))
}

/// The pointer: a plus with the pixel in its open middle, and a dropper over it. Light with a dark edge, to be seen on
/// anything.
fn draw_dropper(c: &mut Canvas, x: f32, y: f32) {
    for (wide, col) in [(3.6, theme::BLACK.alpha(0.75)), (1.5, draw::hex(0xffffff, 1.0))] {
        // The arms, the dark edge all around them.
        let e = (wide - 1.5) / 2.0;
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            let (a, b): (f32, f32) = (3.5 - e, 9.0 + e);
            let (x0, x1) = if dx == 0.0 { (x - wide / 2.0, x + wide / 2.0) } else { (x + (dx * a).min(dx * b), x + (dx * a).max(dx * b)) };
            let (y0, y1) = if dy == 0.0 { (y - wide / 2.0, y + wide / 2.0) } else { (y + (dy * a).min(dy * b), y + (dy * a).max(dy * b)) };
            c.rrect(x0, y0, x1 - x0, y1 - y0, 0.8, col);
        }
        // Its tip is at the lower left of the icon.
        c.icon(icon::DROPPER, x + 14.5, y - 14.5, 24.0, col, if wide > 2.0 { 4.2 } else { 1.8 });
    }
}

fn render_lens(p: &mut Picker, at: (i32, i32)) {
    let Some(shot) = &p.shot else { return };
    let s = &mut p.glass;
    let here = shot.at(at.0, at.1).unwrap_or(0);
    let mon = gdi::monitor_at(at.0, at.1);
    s.scale = gdi::dpi(s.hwnd) as f32 / 96.0;
    let k = s.scale;
    // On whole pixels, so there are no seams between the cells.
    let cell = (ZOOMS[p.zoom] * k).round() as i32;
    let d = |px: i32| px as f32 / k;
    let side_px = s.px(GLASS);
    let side = d(side_px);
    let cells = across(side_px, cell);
    let way = preferred();
    let name = &values(here)[way].1;
    let look = Text::new(12.5, theme::text()).w(600).mono();
    // As wide as the longest usual one, so it does not jump about from pixel to pixel.
    let usual = draw::measure(["#dddddd", "rgba(255, 255, 255, 1)", "oklch(55.55% 0.1555 255.55)", "hsl(255.5, 55.5%, 55.5%)"][way], &look);
    let name_w = usual.max(draw::measure(name, &look)) + 48.0;
    // The newest kept ones, and how many more there are.
    let kept = &p.kept;
    let shown = &kept[kept.len().saturating_sub(KEPT)..];
    let count = format!("{} kept", kept.len());
    let small = Text::new(11.5, theme::text_2()).w(500).num();
    let kept_w = if kept.is_empty() { 0.0 } else { shown.len() as f32 * 18.0 + draw::measure(&count, &small) + 28.0 };
    let (w, h) = (side.max(name_w).max(kept_w), side + NAME_GAP + NAME_H + if kept.is_empty() { 0.0 } else { 6.0 + KEPT_H });
    let (x, y) = beside(at, mon, s.px(w), s.px(h), (s.px(AWAY.0), s.px(AWAY.1)));
    // The glass and the name begin on the pointer's side.
    let right = x > at.0;
    let edge = s.px(ROOM);
    let gx = edge + if right { 0 } else { s.px(w) - side_px };
    // The first cell begins as far outside the glass as the last one ends: the one in the middle is in the middle.
    let (fx, fy) = (gx + (side_px - cell * cells) / 2, edge + (side_px - cell * cells) / 2);
    s.draw(w + ROOM * 2.0, h + ROOM * 2.0, |c| {
        let r = R::new(d(gx), d(edge), side, side);
        let round = side / 2.0;
        c.shadow(r.x, r.y, r.w, r.h, round, 0.8);
        c.with_clip(r.x, r.y, r.w, r.h, round, 1.0, |c| {
            for j in 0..cells {
                for i in 0..cells {
                    let col = shot.at(at.0 + i - cells / 2, at.1 + j - cells / 2).unwrap_or(0);
                    c.rect(d(fx + i * cell), d(fy + j * cell), d(cell), d(cell), draw::hex(col, 1.0));
                }
            }
            // The grid: a grey that shows on light and on dark.
            for i in 1..cells {
                let line = draw::hex(0x808080, if ZOOMS[p.zoom] < 8.0 { 0.2 } else { 0.35 });
                c.rect(d(fx + i * cell), r.y, d(1), r.h, line);
                c.rect(r.x, d(fy + i * cell), r.w, d(1), line);
            }
            // The pixel that is taken: framed, with a plus around it.
            let (ox, oy, w) = (d(fx + cells / 2 * cell), d(fy + cells / 2 * cell), d(cell));
            let (mx, my) = (ox + w / 2.0, oy + w / 2.0);
            for (wide, col) in [(3.4, theme::BLACK.alpha(0.6)), (1.4, draw::hex(0xffffff, 1.0))] {
                let (a, long) = (w / 2.0 + 1.5, 14.0 + (wide - 1.4) / 2.0);
                c.rect(mx - a - long, my - wide / 2.0, long, wide, col);
                c.rect(mx + a, my - wide / 2.0, long, wide, col);
                c.rect(mx - wide / 2.0, my - a - long, wide, long, col);
                c.rect(mx - wide / 2.0, my + a, wide, long, col);
                c.rrect_line(ox - 0.7, oy - 0.7, w + 1.4, w + 1.4, 0.0, col, wide);
            }
        });
        c.rrect_line(r.x, r.y, r.w, r.h, round, theme::solid(), 4.0);
        c.rrect_line(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0, round + 2.0, theme::border(), 1.0);
        // The colour, the way it is preferred.
        let n = R::new(ROOM + if right { 0.0 } else { w - name_w }, r.bottom() + NAME_GAP, name_w, NAME_H);
        c.panel_close(n.x, n.y, n.w, n.h, 10.0);
        c.circle(n.x + 19.0, n.cy(), 7.0, draw::hex(here, 1.0));
        c.circle_line(n.x + 19.0, n.cy(), 7.0, theme::text().alpha(0.25), 1.0);
        c.text(name, n.x + 34.0, n.y, n.w - 36.0, n.h, &look);
        if !kept.is_empty() {
            let b = R::new(ROOM + if right { 0.0 } else { w - kept_w }, n.bottom() + 6.0, kept_w, KEPT_H);
            c.panel_close(b.x, b.y, b.w, b.h, 10.0);
            for (i, k) in shown.iter().enumerate() {
                let x = b.x + 17.0 + i as f32 * 18.0;
                c.circle(x, b.cy(), 6.5, draw::hex(*k, 1.0));
                c.circle_line(x, b.cy(), 6.5, theme::text().alpha(0.25), 1.0);
            }
            c.text(&count, b.x + 14.0 + shown.len() as f32 * 18.0, b.y, b.w, b.h, &small);
        }
    });
    s.present(x - edge, y - edge, 1.0);
}

/// The glass shows pixels bigger or smaller.
fn zoom(by: isize) {
    with_app(|a| {
        let p = &mut a.picker;
        p.zoom = p.zoom.saturating_add_signed(by).min(ZOOMS.len() - 1);
        gdi::invalidate(p.lens);
    });
}

unsafe extern "system" fn lens_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(|a| render_lens(&mut a.picker, cursor()));
        }
        WM_CLOSE => {}
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

unsafe extern "system" fn stage_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let follow = || {
        if let Some(l) = with_app(|a| a.picker.lens) {
            gdi::invalidate(l);
        }
    };
    match msg {
        WM_TIMER if wparam.0 == TIMER_BEGIN => begin_tick(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let r = ps.rcPaint;
            with_app(|a| {
                if let Some(s) = &a.picker.shot {
                    let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(s.dc), r.left, r.top, SRCCOPY);
                }
            });
            let _ = EndPaint(hwnd, &ps);
        },
        WM_SETCURSOR => unsafe {
            let _ = SetCursor(with_app(|a| a.picker.dropper));
            return LRESULT(1);
        },
        WM_MOUSEMOVE => follow(),
        WM_MOUSEWHEEL => zoom((util::hiword(wparam.0) as i16).signum() as isize),
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let r = gdi::window_rect(hwnd);
            let c = super::config::get();
            picked(r.left + x, r.top + y, if msg == WM_LBUTTONUP { &c.picker_left } else { &c.picker_right });
        }
        WM_KEYDOWN => {
            let (x, y) = cursor();
            let by = if shift() { 10 } else { 1 };
            let to = match wparam.0 {
                0x1B => return { close(); LRESULT(0) },
                0x0D | 0x20 => return { picked(x, y, &super::config::get().picker_left); LRESULT(0) },
                0x25 => (x - by, y),
                0x26 => (x, y - by),
                0x27 => (x + by, y),
                0x28 => (x, y + by),
                // Plus and minus.
                0xBB | 0x6B => return { zoom(1); LRESULT(0) },
                0xBD | 0x6D => return { zoom(-1); LRESULT(0) },
                // Backspace: the last kept one goes again.
                0x08 => {
                    with_app(|a| a.picker.kept.pop());
                    return { follow(); LRESULT(0) };
                }
                _ => return LRESULT(0),
            };
            unsafe {
                let _ = SetCursorPos(to.0, to.1);
            }
            follow();
        }
        // Something else came to the front, or the screens changed: the picture is old.
        WM_ACTIVATE if util::loword(wparam.0) as u32 == WA_INACTIVE => end(),
        WM_DISPLAYCHANGE => end(),
        WM_CLOSE => {}
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

// ----------------------------------------------------------------------------------------------------------- the values

/// Opens the panel for what was picked, beside where that was.
fn show(at: (i32, i32)) {
    let Some(hwnd) = with_app(|a| {
        let p = &mut a.picker;
        let gap = p.surf.px(super::screens::GAP);
        let (w, h) = (p.surf.px(W), p.surf.px(H));
        let (x, y) = menu::at_point((at.0 + gap, at.1 + gap), gdi::areas_at(at.0, at.1).0, w, h, gap);
        p.origin = (x - p.surf.px(M), y - p.surf.px(M));
        p.from = (M + if x < at.0 { W } else { 0.0 }, M + if y < at.1 { H } else { 0.0 });
        (p.copied, p.copied_all, p.hover, p.pressed) = (None, false, None, None);
        p.open = true;
        p.t.set(0.0);
        p.t.to(1.0, if anim::reduced() { 120 } else { 180 }, Curve::Out);
        p.hwnd
    }) else {
        return;
    };
    super::close_popups_except(hwnd);
    with_app(render);
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
}

/// Closes the panel, and stops picking.
pub fn close() {
    end();
    with_app(|a| {
        let p = &mut a.picker;
        if p.open {
            p.open = false;
            p.t.to(0.0, 110, Curve::Out);
            gdi::invalidate(p.hwnd);
        }
    });
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.picker.open || !a.picker.t.done() {
        return;
    }
    a.picker.open = true;
    a.picker.t.set(1.0);
    render(a);
    a.picker.open = false;
    a.picker.t.set(0.0);
    render(a);
}

fn render(a: &mut App) {
    let p = &mut a.picker;
    let t = p.t.value();
    if !p.open && p.t.done() {
        gdi::hide(p.hwnd);
        if p.surf.w > 0 {
            p.surf.rest();
        }
        return;
    }
    let (from, colour, hover, pressed, copied) = (p.from, p.colour(), p.hover, p.pressed, p.copied);
    let (colours, chosen, copied_all) = (&p.colours, p.chosen, p.copied_all);
    let mut hits = vec![(R::new(M, M, W, H), Hit::Panel)];
    p.surf.draw(W + M * 2.0, H + M * 2.0, |c| {
        let k = if anim::reduced() { 1.0 } else { 0.96 + 0.04 * t };
        c.with_transform(k, from.0, from.1, 0.0, 0.0, |c| {
            c.panel(M, M, W, H, 16.0);
            let s = R::new(M + PAD, M + PAD, W - PAD * 2.0, SWATCH);
            let several = colours.len() > 1;
            if several {
                let w = s.w / colours.len() as f32;
                c.with_clip(s.x, s.y, s.w, s.h, 10.0, 1.0, |c| {
                    for (i, v) in colours.iter().enumerate() {
                        let r = R::new(s.x + i as f32 * w, s.y, w, s.h);
                        // A little wider, so nothing shows between two.
                        c.rect(r.x, r.y, r.w + 0.5, r.h, draw::hex(*v, 1.0));
                        let mark = if contrast(*v, 0) > contrast(*v, 0xffffff) { theme::BLACK } else { draw::hex(0xffffff, 1.0) };
                        let long = (w - 4.0).clamp(2.0, 22.0);
                        if i == chosen || hover == Some(Hit::Colour(i)) {
                            c.rrect(r.cx() - long / 2.0, r.bottom() - 9.0, long, 3.5, 1.75, mark.alpha(if i == chosen { 0.9 } else { 0.45 }));
                        }
                        hits.push((r, Hit::Colour(i)));
                    }
                });
            } else {
                c.rrect(s.x, s.y, s.w, s.h, 10.0, draw::hex(colour, 1.0));
            }
            c.rrect_line(s.x + 0.5, s.y + 0.5, s.w - 1.0, s.h - 1.0, 10.0, theme::text().alpha(0.14), 1.0);
            for (i, (name, v)) in values(colour).into_iter().enumerate() {
                let r = R::new(s.x, s.bottom() + 8.0 + i as f32 * ROW, s.w, ROW);
                row(c, r, name, &v, hover == Some(Hit::Value(i)), pressed == Some(Hit::Value(i)), copied == Some(i));
                hits.push((r, Hit::Value(i)));
            }
            let all = format!("Copy all {}", colours.len());
            let again = (Hit::Again, icon::DROPPER, if several { "Pick again" } else { "Pick another" });
            let ic = if copied_all { icon::CHECK } else { icon::CLIPBOARD };
            let buttons = [(Hit::All, ic, all.as_str()), again];
            let buttons = if several { &buttons[..] } else { &buttons[1..] };
            let w = (s.w - 8.0 * (buttons.len() - 1) as f32) / buttons.len() as f32;
            for (i, (hit, ic, label)) in buttons.iter().enumerate() {
                let r = R::new(s.x + i as f32 * (w + 8.0), M + H - PAD - BUTTON, w, BUTTON);
                button(c, r, ic, label, hover == Some(*hit), pressed == Some(*hit));
                hits.push((r, *hit));
            }
        });
    });
    p.hits = hits;
    p.surf.present(p.origin.0, p.origin.1, t);
    if !p.t.done() {
        anim::frame(p.hwnd);
    }
}

fn button(c: &mut Canvas, r: R, ic: &'static str, label: &str, hot: bool, down: bool) {
    c.with_transform(if down { 0.98 } else { 1.0 }, r.cx(), r.cy(), 0.0, 0.0, |c| {
        c.rrect(r.x, r.y, r.w, r.h, 10.0, if hot { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
        let look = Text::new(12.5, if hot { theme::text() } else { theme::text_2() }).w(500).num();
        // The icon and the words, in the middle together.
        let w = draw::measure(label, &look);
        let x = r.cx() - (w + 23.0) / 2.0;
        c.icon(ic, x + 7.5, r.cy(), 15.0, look.color, 1.7);
        c.text(label, x + 23.0, r.y, w + 4.0, r.h, &look);
    });
}

/// One way to write the colour; the whole row copies it.
fn row(c: &mut Canvas, r: R, name: &str, v: &str, hot: bool, down: bool, copied: bool) {
    if hot {
        c.rrect(r.x, r.y, r.w, r.h, 10.0, if down { theme::fill_hover().alpha(1.5) } else { theme::fill_hover() });
    }
    c.text(name, r.x + 10.0, r.y, 48.0, r.h, &Text::new(11.0, theme::muted()).w(500));
    c.text(v, r.x + 58.0, r.y, r.w - 90.0, r.h, &Text::new(12.5, theme::text()).mono());
    let (ic, col) = match (copied, hot) {
        (true, _) => (icon::CHECK, theme::accent()),
        (_, true) => (icon::CLIPBOARD, theme::text()),
        _ => (icon::CLIPBOARD, theme::faint()),
    };
    c.icon(ic, r.right() - 19.0, r.cy(), 14.0, col, 1.8);
}

fn copy(i: usize) {
    let Some((hwnd, c)) = with_app(|a| (a.picker.hwnd, a.picker.colour())) else { return };
    let v = &values(c)[i].1;
    if crate::sys::clip::write(hwnd, v) {
        with_app(|a| (a.picker.copied, a.picker.copied_all) = (Some(i), false));
        super::island::hint(icon::DROPPER, format!("{v} copied"));
    } else {
        super::island::hint(icon::WARN, "This could not be copied. Try again");
    }
    gdi::invalidate(hwnd);
}

/// Several colours in the preferred way, one on each line. Pure.
fn list(colours: &[u32], way: usize) -> String {
    colours.iter().map(|c| std::mem::take(&mut values(*c)[way].1)).collect::<Vec<_>>().join("\n")
}

fn copy_all() {
    let Some((hwnd, all)) = with_app(|a| (a.picker.hwnd, a.picker.colours.clone())) else { return };
    if crate::sys::clip::write(hwnd, &list(&all, preferred())) {
        with_app(|a| (a.picker.copied, a.picker.copied_all) = (None, true));
        super::island::hint(icon::DROPPER, format!("{} colours copied", all.len()));
    } else {
        super::island::hint(icon::WARN, "These could not be copied. Try again");
    }
    gdi::invalidate(hwnd);
}

/// Shows another of the picked colours.
fn choose_colour(i: usize) {
    with_app(|a| {
        let p = &mut a.picker;
        if i < p.colours.len() && i != p.chosen {
            (p.chosen, p.copied) = (i, None);
            gdi::invalidate(p.hwnd);
        }
    });
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let (dx, dy) = a.picker.surf.dip(x, y);
        a.picker.hits.iter().rev().find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| *h)
    })
    .flatten()
}

/// Esc closes, 1 to 4 copy a value, the arrows choose one and Enter or Ctrl+C copies it, or the preferred one (or, of
/// several colours, all); left and right go through those; Space picks another colour.
fn on_key(hwnd: HWND, vk: u32) {
    let on = || with_app(|a| if let Some(Hit::Value(i)) = a.picker.hover { Some(i) } else { None }).flatten();
    let choose = |i: usize| {
        with_app(|a| a.picker.hover = Some(Hit::Value(i)));
        gdi::invalidate(hwnd);
    };
    let copy_chosen = || match on() {
        Some(i) => copy(i),
        None if with_app(|a| a.picker.colours.len() > 1).unwrap_or(false) => copy_all(),
        None => copy(preferred()),
    };
    match vk {
        0x1B => close(),
        0x31..=0x34 => copy((vk - 0x31) as usize),
        0x61..=0x64 => copy((vk - 0x61) as usize),
        0x43 if unsafe { GetKeyState(0x11) } < 0 => copy_chosen(),
        0x0D => copy_chosen(),
        0x25 => choose_colour(with_app(|a| a.picker.chosen).unwrap_or(0).wrapping_sub(1)),
        0x27 => choose_colour(with_app(|a| a.picker.chosen).unwrap_or(0) + 1),
        0x20 => begin(),
        0x26 => choose(on().map_or(3, |i| (i + 3) % 4)),
        0x28 => choose(on().map_or(0, |i| (i + 1) % 4)),
        _ => {}
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let hit = || {
        let (x, y) = util::lparam_point(lparam);
        hit_at(x, y)
    };
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
        }
        WM_NCHITTEST => return draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let h = hit();
            if with_app(|a| std::mem::replace(&mut a.picker.hover, h) != h).unwrap_or(false) {
                gdi::invalidate(hwnd);
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
            }
        }
        // WM_MOUSELEAVE
        0x02A3 => {
            with_app(|a| a.picker.hover = None);
            gdi::invalidate(hwnd);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let h = hit();
            with_app(|a| a.picker.pressed = h);
            unsafe {
                SetCapture(hwnd);
            }
            gdi::invalidate(hwnd);
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let pressed = with_app(|a| a.picker.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            match hit().filter(|h| Some(*h) == pressed) {
                Some(Hit::Value(i)) => copy(i),
                Some(Hit::Colour(i)) => choose_colour(i),
                Some(Hit::All) => copy_all(),
                Some(Hit::Again) => begin(),
                _ => {}
            }
        }
        WM_KEYDOWN => on_key(hwnd, wparam.0 as u32),
        WM_ACTIVATE if util::loword(wparam.0) as u32 == WA_INACTIVE => {
            if with_app(|a| a.picker.open).unwrap_or(false) {
                close();
            }
        }
        WM_CLOSE => {}
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

// -------------------------------------------------------------------------------------------------- tests and pictures

/// Its windows: the picture of the screens, the glass, the panel.
pub fn windows() -> Option<(HWND, HWND, HWND)> {
    with_app(|a| (a.picker.stage, a.picker.lens, a.picker.hwnd))
}

/// The pointer while a colour is picked (`selftest picker`).
pub fn dropper() -> isize {
    with_app(|a| a.picker.dropper.0 as isize).unwrap_or(0)
}

/// How much of the glass, as it was drawn, is really on the screen: 0 to 1 (`selftest picker`). A window can be open and
/// still lie under another one.
pub fn glass_seen() -> f32 {
    let Some((lens, (px, w, _))) = with_app(|a| a.picker.lens).and_then(|l| Some((l, draw::last_picture(l)?))) else { return 0.0 };
    let (r, Some(now)) = (gdi::window_rect(lens), Shot::of_screens()) else { return 0.0 };
    let (mut solid, mut same) = (0u32, 0u32);
    for (i, p) in px.chunks_exact(4).enumerate().filter(|(_, p)| p[3] == 255) {
        let Some(c) = now.at(r.left + i as i32 % w, r.top + i as i32 / w) else { continue };
        solid += 1;
        same += (0..3).all(|k| (c >> (k * 8) & 255).abs_diff(p[k] as u32) <= 2) as u32;
    }
    if solid == 0 { 0.0 } else { same as f32 / solid as f32 }
}

/// The colour whose values are shown (`selftest picker`).
pub fn picked_last() -> u32 {
    with_app(|a| a.picker.colour()).unwrap_or(0)
}

/// Everything that was picked (`selftest picker`).
pub fn picked_all() -> Vec<u32> {
    with_app(|a| a.picker.colours.clone()).unwrap_or_default()
}

/// Which step the glass is at (`selftest picker`).
pub fn zoomed() -> usize {
    with_app(|a| a.picker.zoom).unwrap_or(0)
}

/// Where a value is in the panel's window, in pixels (`selftest picker`).
pub fn place_of(value: usize) -> Option<(i32, i32)> {
    with_app(|a| {
        let p = &a.picker;
        p.hits.iter().find(|h| h.1 == Hit::Value(value)).map(|h| (p.surf.px(h.0.cx()), p.surf.px(h.0.cy())))
    })
    .flatten()
}

/// Screenshot mode: the panel for some colours, the pointer on the second value and the first one copied.
pub fn shot_panel(colours: &[u32]) {
    let s = gdi::screen();
    with_app(|a| (a.picker.colours, a.picker.chosen) = (colours.to_vec(), colours.len() / 2));
    show(((s.left + s.right) / 2, (s.top + s.bottom) / 2));
    with_app(|a| (a.picker.copied, a.picker.hover) = (Some(0), Some(Hit::Value(1))));
}

/// Screenshot mode: the glass over a made-up picture, so none shows a real screen. `low`: at the bottom left corner;
/// `zoom`: one of `ZOOMS`; `kept`: colours kept so far.
pub fn shot_lens(low: bool, zoom: usize, kept: &[u32]) {
    let s = gdi::screen();
    let at = if low { (s.left + 4, s.bottom - 6) } else { ((s.left + s.right) / 2, (s.top + s.bottom) / 2) };
    with_app(|a| {
        let p = &mut a.picker;
        p.shot = Shot::new(s);
        let Some(shot) = &p.shot else { return };
        let w = (s.right - s.left) as usize;
        for y in (at.1 - 20).max(s.top)..(at.1 + 20).min(s.bottom) {
            for x in (at.0 - 20).max(s.left)..(at.0 + 20).min(s.right) {
                let (dx, dy) = (x - at.0, y - at.1);
                let c = if dx * dx + dy * dy / 2 < 18 { 0x2dd4bf } else if (dx + dy).rem_euclid(9) < 4 { 0x1c1c1e } else { 0xe8e4da };
                unsafe { *(shot.bits as *mut u32).add((y - s.top) as usize * w + (x - s.left) as usize) = c };
            }
        }
        (p.zoom, p.kept) = (zoom, kept.to_vec());
        render_lens(p, at);
        p.shot = None;
        (p.zoom, p.kept) = (ZOOM, Vec::new());
    });
}

/// Screenshot mode: the pointer, big, on dark and on light.
pub fn shot_dropper() {
    with_app(|a| {
        let s = &mut a.picker.glass;
        s.draw(160.0, 80.0, |c| {
            c.rect(0.0, 0.0, 80.0, 80.0, draw::hex(0x202024, 1.0));
            c.rect(80.0, 0.0, 80.0, 80.0, draw::hex(0xffffff, 1.0));
            draw_dropper(c, 36.0, 44.0);
            draw_dropper(c, 116.0, 44.0);
        });
        s.present(0, 0, 1.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOME: [u32; 14] = [0x000000, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, 0xb4340f, 0x7c8cff, 0x1c1c1e, 0x2dd4bf, 0xe879f9, 0x010203, 0xfffefd, 0xff0001];

    #[test]
    fn written_as_style_sheets_have_it() {
        let v = |c| values(c).map(|x| x.1);
        assert_eq!(v(0xff0000), ["#ff0000", "rgba(255, 0, 0, 1)", "oklch(62.8% 0.2577 29.23)", "hsl(0, 100%, 50%)"]);
        assert_eq!(v(0xffffff), ["#ffffff", "rgba(255, 255, 255, 1)", "oklch(100% 0 0)", "hsl(0, 0%, 100%)"]);
        assert_eq!(v(0x000000), ["#000000", "rgba(0, 0, 0, 1)", "oklch(0% 0 0)", "hsl(0, 0%, 0%)"]);
        // Almost a whole turn.
        assert!(values(0xff0000 + 1)[3].1.starts_with("hsl(359.8, "));
    }

    /// The numbers in a value.
    fn numbers(s: &str) -> Vec<f64> {
        s.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|n| n.parse().ok()).collect()
    }

    fn rgb(r: f64, g: f64, b: f64) -> u32 {
        let f = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        f(r) << 16 | f(g) << 8 | f(b)
    }

    fn many() -> impl Iterator<Item = u32> {
        // A spread over all 16.7 million.
        SOME.into_iter().chain((0..0x1000000).step_by(4099))
    }

    #[test]
    fn hsl_gives_the_same_colour_back() {
        for c in many() {
            let n = numbers(&values(c)[3].1);
            let (h, s, l) = (n[0], n[1] / 100.0, n[2] / 100.0);
            let f = |k: f64| {
                let k = (k + h / 30.0).rem_euclid(12.0);
                l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
            };
            assert_eq!(rgb(f(0.0), f(8.0), f(4.0)), c, "{c:06x} {}", values(c)[3].1);
        }
    }

    #[test]
    fn oklch_gives_the_same_colour_back() {
        for c in many() {
            let n = numbers(&values(c)[2].1);
            let back = from_oklch(n[0] / 100.0, n[1], n[2]);
            assert_eq!(back, c, "{c:06x} {}", values(c)[2].1);
        }
    }

    #[test]
    fn the_glass_stays_on_the_screen() {
        let s = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let at = |p| beside(p, s, 200, 180, (20, 30));
        assert_eq!(at((900, 500)), (920, 520));
        assert_eq!(at((1919, 500)), (1699, 520));
        assert_eq!(at((0, 1079)), (20, 869));
        assert_eq!(at((1919, 1079)), (1699, 869));
    }

    #[test]
    fn the_picked_pixel_is_in_the_middle() {
        for k in [1.0, 1.25, 1.5, 2.0] {
            for z in ZOOMS {
                let (side, cell) = ((GLASS * k).round() as i32, (z * k).round() as i32);
                let n = across(side, cell);
                assert!(n % 2 == 1 && n * cell >= side, "{k} {z}");
                let first = (side - cell * n) / 2;
                let middle = first + n / 2 * cell + cell / 2;
                assert!((middle - side / 2).abs() <= 1, "{k} {z}: {middle} of {side}");
            }
        }
    }

    #[test]
    fn colours_are_kept_once_and_copied_as_a_list() {
        let mut v = Vec::new();
        for c in [0xff0000, 0x00ff00, 0xff0000] {
            keep(&mut v, c);
        }
        assert_eq!(list(&v, 0), "#ff0000\n#00ff00");
        assert_eq!(list(&v, 3), "hsl(0, 100%, 50%)\nhsl(120, 100%, 50%)");
        (0..100).for_each(|c| keep(&mut v, c));
        assert_eq!(v.len(), MOST);
    }

    #[test]
    fn every_format_is_one_of_the_values() {
        assert_eq!(values(0).map(|v| v.0.to_lowercase()), FORMATS);
    }

    #[test]
    fn a_picture_knows_its_places() {
        // A screen left of the main one.
        let s = Shot::new(RECT { left: -4, top: -2, right: 4, bottom: 2 }).unwrap();
        unsafe { *(s.bits as *mut u32).add(8 + 3) = 0xff123456 };
        assert_eq!(s.at(-1, -1), Some(0x123456));
        assert_eq!((s.at(4, 0), s.at(0, 2), s.at(-5, 0)), (None, None, None));
    }
}
