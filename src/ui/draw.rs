//! Studio drawing: Direct2D and DirectWrite into per-pixel-alpha windows.
//!
//! Every Hull pop-up is a layered window (`WS_EX_LAYERED`) whose picture Hull paints itself and hands to Windows with
//! `UpdateLayeredWindow`. That buys what GDI cannot do: anti-aliased rounded corners, soft shadows, see-through edges
//! (clicks pass through fully transparent pixels), and whole-window fades for the open and close motion.
//!
//! Units: drawing is in device-independent pixels (the render target's DPI is the window's); hit tests divide mouse pixels
//! by `Surface::scale`.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface};
use windows_numerics::{Matrix3x2, Vector2};

use super::glass::Ground;
use crate::sys::picture::{Handle, Picture, Trace};

// ---------------------------------------------------------------------------------------------------------------- colour

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

pub const fn hex(rgb: u32, a: f32) -> Color {
    Color(((rgb >> 16) & 255) as f32 / 255.0, ((rgb >> 8) & 255) as f32 / 255.0, (rgb & 255) as f32 / 255.0, a)
}

impl Color {
    pub fn alpha(self, a: f32) -> Color {
        Color(self.0, self.1, self.2, self.3 * a)
    }
    pub fn lerp(self, o: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        Color(self.0 + (o.0 - self.0) * t, self.1 + (o.1 - self.1) * t, self.2 + (o.2 - self.2) * t, self.3 + (o.3 - self.3) * t)
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

/// The Studio palette, worked out at run time from three colours in the settings: background, foreground and accent.
/// Every grey, border and fill is a mix of the two, so a light background gives a light theme that still reads.
pub mod theme {
    use super::{Color, hex};
    use std::sync::atomic::{AtomicU32, Ordering};

    static BG: AtomicU32 = AtomicU32::new(0x141417);
    static FG: AtomicU32 = AtomicU32::new(0xfafafa);

    pub fn set(bg: u32, fg: u32) {
        BG.store(bg, Ordering::Relaxed);
        FG.store(fg, Ordering::Relaxed);
    }
    fn bg() -> Color {
        hex(BG.load(Ordering::Relaxed), 1.0)
    }
    fn fg() -> Color {
        hex(FG.load(Ordering::Relaxed), 1.0)
    }
    fn luminance(c: Color) -> f32 {
        0.2126 * c.0 + 0.7152 * c.1 + 0.0722 * c.2
    }
    /// Whether the background is light (shadows and the island adapt).
    pub fn light() -> bool {
        luminance(bg()) > 0.5
    }
    /// Bars: a step darker than the panels.
    pub fn stage() -> Color {
        bg().lerp(hex(0, 1.0), if light() { 0.06 } else { 0.45 })
    }
    pub fn solid() -> Color {
        bg()
    }
    /// The same, selected or under the pointer: another colour, and as solid (for what has no panel behind it).
    pub fn solid_sel() -> Color {
        solid().lerp(Color(fg().0, fg().1, fg().2, solid().3), if light() { 0.14 } else { 0.18 })
    }
    pub fn border() -> Color {
        fg().alpha(if light() { 0.12 } else { 0.08 })
    }
    pub fn hilite() -> Color {
        hex(0xffffff, if light() { 0.4 } else { 0.05 })
    }
    pub fn text() -> Color {
        fg()
    }
    pub fn text_2() -> Color {
        fg().lerp(bg(), 0.1)
    }
    pub fn muted() -> Color {
        fg().lerp(bg(), 0.38)
    }
    pub fn faint() -> Color {
        fg().lerp(bg(), 0.55)
    }
    pub fn dim() -> Color {
        fg().lerp(bg(), 0.68)
    }
    pub fn fill() -> Color {
        fg().alpha(0.06)
    }
    pub fn fill_hover() -> Color {
        fg().alpha(0.09)
    }
    pub fn fill_sel() -> Color {
        fg().alpha(0.10)
    }
    /// Slider fills: the foreground, nearly solid.
    pub fn white_fill() -> Color {
        fg().alpha(0.92)
    }
    /// The accent, from the settings (default #7c8cff).
    pub fn accent() -> Color {
        hex(crate::ui::config::accent(), 1.0)
    }
    /// Hull's logo colour: the settings' icon colour, else the accent.
    pub fn icon() -> Color {
        match crate::ui::config::icon_color() {
            Some(c) => hex(c, 1.0),
            None => accent(),
        }
    }
    /// Text and icons on the accent: dark on a light accent, white on a dark one.
    pub fn on_accent() -> Color {
        if luminance(accent()) > 0.55 { hex(0x09090b, 1.0) } else { hex(0xffffff, 1.0) }
    }
    pub const DANGER: Color = hex(0xf87171, 1.0);
    /// A battery that is plugged in, and one that is getting low; darker on a light background, to be seen there.
    pub fn good() -> Color {
        hex(if light() { 0x16a34a } else { 0x34d15c }, 1.0)
    }
    pub fn low() -> Color {
        hex(if light() { 0xd39e00 } else { 0xfacc15 }, 1.0)
    }
    pub fn empty() -> Color {
        hex(if light() { 0xdc2626 } else { 0xff453a }, 1.0)
    }
    pub const BLACK: Color = hex(0x000000, 1.0);
    pub const CLEAR: Color = hex(0x000000, 0.0);
}

/// Applies the look from the settings: colours, fonts and text size (fonts are picked again on the next draw).
pub fn set_look(c: &crate::ui::config::Config) {
    let (bg, fg, _) = crate::ui::config::colours(c);
    theme::set(bg, fg);
    GLASS.store(c.glass.min(100), std::sync::atomic::Ordering::Relaxed);
    CORNERS.store(Shape::of(&c.corners) as u8, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut f) = FONTS.lock() {
        *f = (c.font.clone(), c.mono_font.clone());
    }
    TEXT_SCALE.store(c.text_size.clamp(80, 130), std::sync::atomic::Ordering::Relaxed);
    FONT_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

static FONTS: std::sync::Mutex<(String, String)> = std::sync::Mutex::new((String::new(), String::new()));
static TEXT_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
/// How see-through the ground of panels and bars is, 0 to 100 (`[look] glass`).
static GLASS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How solid the ground is: never so little that text on it is hard to read, whatever window is behind it. What is blurred
/// disturbs less. Pure.
fn solidity(glass: u32, blurred: bool) -> f32 {
    1.0 - glass.min(100) as f32 / 100.0 * if blurred { 0.65 } else { 0.42 }
}

/// The three shapes everything is drawn in (`[look] corners`). Not one shape scaled: each has its own answer for panels,
/// for what is as round as it can be (switches, buttons, pop-ups), and for round buttons.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    /// Nearly square: 4 at most, and round buttons are squares.
    Sharp,
    /// Rounded rectangles: no pill is quite round, and round buttons are rounded squares.
    Soft,
    /// Pills and circles, and wide curves on panels.
    Round,
    /// Just as it is given, for what has worked its corners out already (never a setting).
    Exact,
}

impl Shape {
    pub fn of(name: &str) -> Shape {
        match name {
            "sharp" => Shape::Sharp,
            "round" => Shape::Round,
            _ => Shape::Soft,
        }
    }

    /// The radius of a corner drawn with `r` on something `w` by `h`. Pure.
    fn corner(self, w: f32, h: f32, r: f32) -> f32 {
        let half = (w.min(h) / 2.0).max(0.0);
        let square = (w - h).abs() < 0.6;
        if r <= 0.0 || half <= 0.0 {
            return 0.0;
        }
        if self == Shape::Exact {
            return r.min(half);
        }
        // Lines and dots, and a big circle (the colour picker's glass).
        if half <= LINE_HALF {
            return r.min(if self == Shape::Sharp { 1.0 } else { half });
        }
        if square && half > 32.0 && r >= half - 0.6 {
            return half;
        }
        match self {
            Shape::Exact => r.min(half),
            Shape::Sharp => (r * 0.22).min(4.0),
            Shape::Soft => r.min(half * SOFT),
            // A row, a button or a field becomes a pill, a checkbox a circle. A picture's square stays a square.
            Shape::Round if r >= half * 0.4 && half <= if square { 10.0 } else { 28.0 } => half,
            Shape::Round if square && r < half - 0.6 => (r * 1.6).min(half * 0.75).max(r),
            Shape::Round => (r * 1.6).min(half),
        }
    }

    /// The radius of a round button's corner, for one `r` from its middle to its side. Pure.
    fn knob(self, r: f32) -> f32 {
        match self {
            Shape::Sharp => (r * 0.22).min(4.0),
            Shape::Soft if r > LINE_HALF => r * SOFT,
            _ => r,
        }
    }
}

/// Up to this far from its middle to its side, a thing is a line or a dot, and stays one.
const LINE_HALF: f32 = 4.5;
/// How round the soft shape is at the most, of a full pill.
const SOFT: f32 = 0.62;

/// The shape from the settings.
static CORNERS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(Shape::Soft as u8);

thread_local! {
    /// Another shape than the settings', for a picture of it (see `Canvas::with_shape`).
    static OTHER: std::cell::Cell<Option<Shape>> = const { std::cell::Cell::new(None) };
}

fn shape() -> Shape {
    let set = || match CORNERS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => Shape::Sharp,
        2 => Shape::Round,
        _ => Shape::Soft,
    };
    OTHER.try_with(|o| o.get()).ok().flatten().unwrap_or_else(set)
}

fn corner(w: f32, h: f32, r: f32) -> f32 {
    shape().corner(w, h, r)
}

/// How round the corners are that an edge-to-edge bar gives the screen.
pub fn screen_corner() -> f32 {
    match shape() {
        Shape::Sharp => 0.0,
        Shape::Round => 16.0,
        _ => 10.0,
    }
}

/// The first `part` of the way around a square of `r` from its middle to its sides, with corners of `k`, from the middle of
/// its top on and with the clock. Pure.
fn square_part(r: f32, k: f32, part: f32) -> Vec<(f32, f32)> {
    use std::f32::consts::FRAC_PI_2;
    // The whole way, side by side: a straight half, a corner in small steps, and the next side's first half.
    let mut all = vec![(0.0, -r)];
    for side in 0..4 {
        let (sin, cos) = (side as f32 * FRAC_PI_2).sin_cos();
        let mut to = |x: f32, y: f32| all.push((x * cos - y * sin, x * sin + y * cos));
        const STEPS: usize = 8;
        for i in 0..=STEPS {
            let a = FRAC_PI_2 * i as f32 / STEPS as f32;
            to(r - k + k * a.sin(), -(r - k) - k * a.cos());
        }
        to(r, 0.0);
    }
    let long = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
    let mut left = all.windows(2).map(|p| long(p[0], p[1])).sum::<f32>() * part;
    let mut out = vec![all[0]];
    for p in all.windows(2) {
        let l = long(p[0], p[1]);
        if l >= left {
            let t = if l > 0.0 { left / l } else { 0.0 };
            out.push((p[0].0 + (p[1].0 - p[0].0) * t, p[0].1 + (p[1].1 - p[0].1) * t));
            break;
        }
        out.push(p[1]);
        left -= l;
    }
    out
}

static FONT_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Font families there are to choose from (for Settings), sorted: those on this PC, and Hull's own.
pub fn installed_fonts() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut coll = None;
        if res().dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return out;
        }
        let Some(coll) = coll else { return out };
        for i in 0..coll.GetFontFamilyCount() {
            let Ok(fam) = coll.GetFontFamily(i) else { continue };
            let Ok(names) = fam.GetFamilyNames() else { continue };
            let Ok(len) = names.GetStringLength(0) else { continue };
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(0, &mut buf).is_ok() {
                out.push(String::from_utf16_lossy(&buf[..len as usize]));
            }
        }
    }
    out.push(OWN_MONO.to_string());
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

// ------------------------------------------------------------------------------------------------------------- resources

struct Res {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    wic: IWICImagingFactory,
    ui: RefCell<HSTRING>,
    mono: RefCell<HSTRING>,
    own: Option<IDWriteFontCollection>,
    font_gen: std::cell::Cell<u32>,
    formats: RefCell<HashMap<(u8, u32, u16, u8, bool), IDWriteTextFormat>>,
    tabular: IDWriteTypography,
    icons: RefCell<HashMap<usize, Vec<(ID2D1PathGeometry, bool)>>>,
    round: ID2D1StrokeStyle,
}

thread_local! {
    static RES: RefCell<Option<&'static Res>> = const { RefCell::new(None) };
}

fn res() -> &'static Res {
    RES.with(|r| {
        if let Some(x) = *r.borrow() {
            return x;
        }
        let made: &'static Res = Box::leak(Box::new(make_res().expect("Direct2D/DirectWrite unavailable")));
        *r.borrow_mut() = Some(made);
        made
    })
}

fn make_res() -> windows::core::Result<Res> {
    unsafe {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let own = own_fonts(&dw).inspect_err(|e| crate::log!("draw: Hull's own font: {e}")).ok();
        let (ui, mono) = families(&dw, &own);
        let tabular = dw.CreateTypography()?;
        tabular.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
        let round = d2d.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )?;
        crate::log!("draw: fonts {} / {}", ui.display(), mono.display());
        Ok(Res { d2d, dw, wic, ui: RefCell::new(ui), mono: RefCell::new(mono), own, font_gen: std::cell::Cell::new(FONT_GEN.load(std::sync::atomic::Ordering::Relaxed)), formats: RefCell::new(HashMap::new()), tabular, icons: RefCell::new(HashMap::new()), round })
    }
}

/// Hull's own font for numbers and keys: in the program itself, so that it need not be installed (SIL Open Font
/// License, see `assets/fonts`). The one for text comes with Windows 11.
const OWN_MONO: &str = "JetBrains Mono";
const OWN_FILES: [&[u8]; 3] = [
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
];

/// The font used until another is chosen, for Settings.
pub fn own_font(mono: bool) -> &'static str {
    if mono { OWN_MONO } else { "Segoe UI Variable" }
}

/// The font Hull carries, as DirectWrite wants it.
fn own_fonts(dw: &IDWriteFactory) -> windows::core::Result<IDWriteFontCollection> {
    let dw: IDWriteFactory5 = dw.cast()?;
    unsafe {
        let loader = dw.CreateInMemoryFontFileLoader()?;
        dw.RegisterFontFileLoader(&loader)?;
        let set: IDWriteFontSetBuilder1 = dw.CreateFontSetBuilder()?.cast()?;
        for f in OWN_FILES {
            set.AddFontFile(&loader.CreateInMemoryFontFileReference(&dw, f.as_ptr() as *const _, f.len() as u32, None)?)?;
        }
        dw.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?.cast()
    }
}

/// Where to look for the font `family`: in Hull itself, or (None) among the PC's.
fn home(own: &Option<IDWriteFontCollection>, family: &str) -> Option<IDWriteFontCollection> {
    own.clone().filter(|_| OWN_MONO.eq_ignore_ascii_case(family))
}

/// The font families to use: the settings' choice when it is installed, else Segoe UI Variable and Hull's own.
fn families(dw: &IDWriteFactory, own: &Option<IDWriteFontCollection>) -> (HSTRING, HSTRING) {
    let mut coll = None;
    unsafe {
        let _ = dw.GetSystemFontCollection(&mut coll, false);
    }
    let has = |name: &str| {
        !name.is_empty()
            && home(own, name).or_else(|| coll.clone()).is_some_and(|c| {
                let (mut i, mut e) = (0u32, windows::core::BOOL(0));
                unsafe { c.FindFamilyName(&HSTRING::from(name), &mut i, &mut e).is_ok() && e.as_bool() }
            })
    };
    let (ui_want, mono_want) = FONTS.lock().map(|f| f.clone()).unwrap_or_default();
    let pick = |names: &[&str]| HSTRING::from(*names.iter().find(|n| has(n)).unwrap_or(&"Segoe UI"));
    (pick(&[ui_want.as_str(), "Segoe UI Variable Text", "Segoe UI"]), pick(&[mono_want.as_str(), OWN_MONO, "Consolas"]))
}

// ------------------------------------------------------------------------------------------------------------------ text

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Ui,
    Mono,
}

#[derive(Clone, Copy)]
pub struct Text {
    pub size: f32,
    pub weight: u16,
    pub color: Color,
    /// 0 leading, 1 centre, 2 trailing.
    pub align: u8,
    pub face: Face,
    /// Tabular figures: numbers that do not shift as they change.
    pub tabular: bool,
    pub wrap: bool,
}

impl Text {
    pub const fn new(size: f32, color: Color) -> Text {
        Text { size, weight: 400, color, align: 0, face: Face::Ui, tabular: false, wrap: false }
    }
    pub const fn w(mut self, weight: u16) -> Text {
        self.weight = weight;
        self
    }
    pub const fn center(mut self) -> Text {
        self.align = 1;
        self
    }
    pub const fn right(mut self) -> Text {
        self.align = 2;
        self
    }
    pub const fn mono(mut self) -> Text {
        self.face = Face::Mono;
        self
    }
    pub const fn num(mut self) -> Text {
        self.tabular = true;
        self
    }
    pub const fn wrap(mut self) -> Text {
        self.wrap = true;
        self
    }
    pub const fn color(mut self, c: Color) -> Text {
        self.color = c;
        self
    }
}

fn format(t: &Text) -> Option<IDWriteTextFormat> {
    let r = res();
    let fgen = FONT_GEN.load(std::sync::atomic::Ordering::Relaxed);
    if r.font_gen.get() != fgen {
        let (ui, mono) = families(&r.dw, &r.own);
        *r.ui.borrow_mut() = ui;
        *r.mono.borrow_mut() = mono;
        r.formats.borrow_mut().clear();
        r.font_gen.set(fgen);
    }
    let size = t.size * TEXT_SCALE.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
    let face = match t.face {
        Face::Ui => 0u8,
        Face::Mono => 2,
    };
    let key = (face, (size * 100.0) as u32, t.weight, t.align, t.wrap);
    if let Some(f) = r.formats.borrow().get(&key) {
        return Some(f.clone());
    }
    unsafe {
        let family = match t.face {
            Face::Ui => r.ui.borrow().clone(),
            Face::Mono => r.mono.borrow().clone(),
        };
        let f = r
            .dw
            .CreateTextFormat(&family, home(&r.own, &family.to_string_lossy()).as_ref(), DWRITE_FONT_WEIGHT(t.weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from("en-us"))
            .ok()?;
        let _ = f.SetTextAlignment(match t.align {
            1 => DWRITE_TEXT_ALIGNMENT_CENTER,
            2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
            _ => DWRITE_TEXT_ALIGNMENT_LEADING,
        });
        let _ = f.SetParagraphAlignment(if t.wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
        let _ = f.SetWordWrapping(if t.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if let Ok(sign) = r.dw.CreateEllipsisTrimmingSign(&f) {
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = f.SetTrimming(&trim, &sign);
        }
        r.formats.borrow_mut().insert(key, f.clone());
        Some(f)
    }
}

fn layout(s: &str, t: &Text, w: f32, h: f32) -> Option<IDWriteTextLayout> {
    let f = format(t)?;
    let wide: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let l = res().dw.CreateTextLayout(&wide, &f, w.max(1.0), h.max(1.0)).ok()?;
        if t.tabular {
            let _ = l.SetTypography(&res().tabular, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 });
        }
        Some(l)
    }
}

/// How a text looks, as far as its width goes: fonts, text size, size, weight, face, figures.
type Style = (u32, u32, u32, u16, Face, bool);

thread_local! {
    /// What was measured, by style and text. A bar asks for the width of the same few words each time it is drawn, some of
    /// them three times over.
    static WIDTHS: std::cell::RefCell<std::collections::HashMap<Style, std::collections::HashMap<Box<str>, f32>>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Words kept of one style, and styles: all go when there are more (numbers that change each second).
const WORDS: usize = 512;
const STYLES: usize = 64;

/// The width `s` takes on one line.
pub fn measure(s: &str, t: &Text) -> f32 {
    use std::sync::atomic::Ordering::Relaxed;
    let style = (FONT_GEN.load(Relaxed) as u32, TEXT_SCALE.load(Relaxed) as u32, t.size.to_bits(), t.weight, t.face, t.tabular);
    if let Some(w) = WIDTHS.with(|m| m.borrow().get(&style).and_then(|m| m.get(s)).copied()) {
        return w;
    }
    let Some(l) = layout(s, t, 10_000.0, 100.0) else { return 0.0 };
    let mut m = DWRITE_TEXT_METRICS::default();
    if unsafe { l.GetMetrics(&mut m) }.is_err() {
        return 0.0;
    }
    let w = m.widthIncludingTrailingWhitespace;
    // A long text is somebody's page or message: measured when it is shown, and not kept.
    if s.len() <= 120 {
        WIDTHS.with(|m| {
            let mut m = m.borrow_mut();
            if m.len() >= STYLES && !m.contains_key(&style) {
                m.clear();
            }
            let m = m.entry(style).or_default();
            if m.len() >= WORDS {
                m.clear();
            }
            m.insert(s.into(), w);
        });
    }
    w
}

/// Text laid out to be drawn many times (a long one, scrolled), with parts of it marked.
pub struct Block {
    layout: IDWriteTextLayout,
    /// Its longest line, and all its lines.
    pub w: f32,
    pub h: f32,
    /// What is marked, from the block's corner.
    marks: Vec<R>,
}

impl Block {
    /// How far down the first marked part is.
    pub fn first_mark(&self) -> Option<f32> {
        self.marks.first().map(|r| r.y)
    }
}

/// Where parts of a layout are (start and length in UTF-16 units), from its corner.
fn places(l: &IDWriteTextLayout, parts: &[(u32, u32)]) -> Vec<R> {
    let mut out = Vec::new();
    for (at, n) in parts {
        // One that goes over the end of a line is in more than one place.
        let mut m = [DWRITE_HIT_TEST_METRICS::default(); 8];
        let mut got = 0u32;
        unsafe {
            let _ = l.HitTestTextRange(*at, *n, 0.0, 0.0, Some(&mut m), &mut got);
        }
        // What the end of a line was cut off from has no place in it.
        out.extend(m.iter().take(got as usize).filter(|m| !m.isTrimmed.as_bool()).map(|m| R::new(m.left, m.top, m.width, m.height)));
    }
    out
}

/// Lays `s` out in lines `w` wide, with `marks` (start and length in UTF-16 units) marked.
pub fn block(s: &str, t: &Text, w: f32, marks: &[(u32, u32)]) -> Option<Block> {
    let layout = layout(s, &t.wrap(), w, 1e6)?;
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { layout.GetMetrics(&mut m) }.ok()?;
    let marks = places(&layout, marks);
    Some(Block { layout, w: m.width, h: m.height, marks })
}

// ----------------------------------------------------------------------------------------------------------------- icons

/// Hairline icons on a 24-unit grid, as SVG path data (stroke 1.8, round caps). `F:` at the start means filled.
///
/// What Leaf, Still and Reel have an icon for too looks the same there: their set is `src/family/icons` in each of them.
pub mod icon {
    pub const WIFI: &str = "M2.5 9a14 14 0 0 1 19 0 M5.5 12.5a9.5 9.5 0 0 1 13 0 M8.7 15.9a5 5 0 0 1 6.6 0 M12 19.2v.01";
    pub const WIFI_OFF: &str = "M2.5 9a14 14 0 0 1 19 0 M5.5 12.5a9.5 9.5 0 0 1 13 0 M3 3l18 18";
    pub const BLUETOOTH: &str = "M7 7l10 10-5 4V3l5 4L7 17";
    pub const USB: &str = "M12 18V4 M9.8 6.4L12 3.5l2.2 2.9 M12 16l-5-3v-2.500 M12 13.500l5-3V8.500 F:M10.2 19.3a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0-3.6 0z M5.500 9.500a1.500 1.500 0 1 0 3 0a1.500 1.500 0 1 0-3 0z M15.600 5.800h2.800v2.800h-2.800z";
    pub const FACE: &str = "M4 8V6a2 2 0 0 1 2-2h2 M16 4h2a2 2 0 0 1 2 2v2 M20 16v2a2 2 0 0 1-2 2h-2 M8 20H6a2 2 0 0 1-2-2v-2 M9 9.500v1 M15 9.500v1 M9 14.500a4.200 4.200 0 0 0 6 0";
    pub const PLANE: &str = "F:M10.6 3.4c0-.8.6-1.4 1.4-1.4s1.4.6 1.4 1.4V9l7.1 4.1v1.9l-7.1-2v4.6l2 1.5V21L12 20.2 8.6 21v-1.9l2-1.5V13l-7.1 2v-1.9L10.6 9z";
    /// Do not disturb: the no-entry sign, outlined while off and solid while on (the bar is a hole in it).
    pub const DND: &str = "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0-17 0 M8 12h8";
    pub const DND_F: &str = "F:M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0z M8 10.6h8a1.4 1.4 0 0 1 0 2.8H8a1.4 1.4 0 0 1 0-2.8z";
    /// The control centre: two switches, one on and one off.
    pub const CONTROLS: &str = "M7.2 4.2h9.6a3.4 3.4 0 0 1 0 6.8H7.2a3.4 3.4 0 0 1 0-6.8z M7.2 13.4h9.6a3.4 3.4 0 0 1 0 6.8H7.2a3.4 3.4 0 0 1 0-6.8z F:M15.2 7.6a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0-3.2 0z M5.6 16.8a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0-3.2 0z";
    pub const SUN: &str = "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0 M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4";
    pub const SPEAKER: &str = "M4.5 9.5h3L12 6v12l-4.5-3.5h-3z";
    pub const WAVE1: &str = "M15.5 9.5a3.5 3.5 0 0 1 0 5";
    pub const WAVE2: &str = "M18 7a7 7 0 0 1 0 10";
    pub const MUTE_X: &str = "M16 9.5l5 5M21 9.5l-5 5";
    pub const SUNSET: &str = "M3 18h18M7 18a5 5 0 0 1 10 0M12 7v3M5.6 11.6 7 13M18.4 11.6 17 13";
    pub const CONTRAST: &str = "M4 12a8 8 0 1 0 16 0a8 8 0 1 0-16 0 M12 4v16 F:M12 4a8 8 0 0 1 0 16z";
    pub const LOCK: &str = "M7.5 10.5h9a2.5 2.5 0 0 1 2.5 2.5v5a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 18v-5a2.5 2.5 0 0 1 2.5-2.5z M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5";
    pub const POWER: &str = "M12 3v9 M6.3 7a8 8 0 1 0 11.4 0";
    pub const MARKER: &str = "M14.5 4.5l5 5L11 18H6v-5z M6 18l-2 2.5 M4 21h16";
    pub const ARROW: &str = "M5 19L19 5 M10 5h9v9";
    pub const SQUARE: &str = "M5.5 5.5h13v13h-13z";
    pub const SAVE: &str = "M12 4v11 M7.5 11l4.5 4.500 4.500-4.500 M5 19.500h14";
    pub const SIZE_S: &str = "M9.5 8.5h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z";
    pub const SIZE_M: &str = "M6 8h12a1.5 1.5 0 0 1 1.5 1.5v5a1.5 1.5 0 0 1-1.5 1.5H6a1.5 1.5 0 0 1-1.5-1.5v-5A1.5 1.5 0 0 1 6 8z";
    pub const SIZE_L: &str = "M4 5.5h16A1.5 1.5 0 0 1 21.5 7v10a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 17V7A1.5 1.5 0 0 1 4 5.5z";
    pub const MUSIC: &str = "M9 18V5.5l10-2V16 M4 18a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0 M14 16a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0";
    pub const SLIDERS: &str = "M4 7h9M17 7h3M4 17h3M11 17h9 M13 7a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M7 17a2 2 0 1 0 4 0a2 2 0 1 0-4 0";
    pub const SEARCH: &str = "M4.5 11a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0-13 0 M20 20l-4.2-4.2";
    pub const PLAY: &str = "F:M8 5.2c0-.9 1-1.5 1.8-1l10 6.8c.7.5.7 1.5 0 2l-10 6.8c-.8.5-1.8-.1-1.8-1z";
    pub const PAUSE: &str = "F:M7.5 4.5h1.4a1.3 1.3 0 0 1 1.3 1.3v12.4a1.3 1.3 0 0 1-1.3 1.3h-1.4a1.3 1.3 0 0 1-1.3-1.3v-12.4a1.3 1.3 0 0 1 1.3-1.3zM15.1 4.5h1.4a1.3 1.3 0 0 1 1.3 1.3v12.4a1.3 1.3 0 0 1-1.3 1.3h-1.4a1.3 1.3 0 0 1-1.3-1.3v-12.4a1.3 1.3 0 0 1 1.3-1.3z";
    pub const NEXT: &str = "F:M5 5v14l10-7z M16 5h3v14h-3z";
    pub const PREV: &str = "F:M19 5v14L9 12z M5 5h3v14H5z";
    pub const BELL: &str = "M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15z M10 20.5a2 2 0 0 0 4 0";
    pub const CHEVRON: &str = "M9.5 6l6 6-6 6";
    pub const DESKTOP: &str = "M4 5h16v11H4z M9 20h6M12 16v4";
    pub const SETTINGS: &str = "M4 7h9M17 7h3M4 17h3M11 17h9 M13 7a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M7 17a2 2 0 1 0 4 0a2 2 0 1 0-4 0";
    pub const SLEEP: &str = "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z";
    pub const CLOSE: &str = "M6.5 6.5l11 11M17.5 6.5l-11 11";
    pub const CUP: &str = "M5 8.5h11v4.5a5 5 0 0 1-5 5h-1a5 5 0 0 1-5-5z M16 10h1.5a2.5 2.5 0 0 1 0 5H16 M8.5 3.5v2.5M12 3.5v2.5";
    pub const CHEVRON_UP: &str = "M6 14.5l6-6 6 6";
    pub const CHEVRON_LEFT: &str = "M14.5 6l-6 6 6 6";
    pub const GRID: &str = "M5.5 4.5h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z M14.5 4.5h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z M5.5 13.5h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z M14.5 13.5h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z";
    pub const WINDOW: &str = "M6 4.5h12a2.5 2.5 0 0 1 2.5 2.5v10a2.5 2.5 0 0 1-2.5 2.5H6A2.5 2.5 0 0 1 3.5 17V7A2.5 2.5 0 0 1 6 4.5z M3.5 9h17";
    pub const CLOCK: &str = "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0-17 0 M12 7.5V12l3 2";
    pub const VOLUME: &str = "M4.5 9.5h3L12 6v12l-4.5-3.5h-3z M15.5 9.5a3.5 3.5 0 0 1 0 5 M18 7a7 7 0 0 1 0 10";
    pub const PENCIL: &str = "M15.5 5.5l3 3L9 18l-4 1 1-4z M13.5 7.5l3 3";
    pub const MINUS: &str = "M7 12h10";
    pub const CHEVRON_RIGHT: &str = "M9.5 6l6 6-6 6";
    pub const WINDOWS: &str = "F:M3.5 3.5h8v8h-8z M12.5 3.5h8v8h-8z M3.5 12.5h8v8h-8z M12.5 12.5h8v8h-8z";
    pub const LEAF: &str = "M5 19c0-8.5 5-13.5 14-14-.5 9-5.5 14-14 14z M5 19l7.5-7.5";
    pub const BOLT: &str = "M13.5 3 5.5 13.5h6l-1 7.5 8-10.5h-6z";
    pub const BOLT_F: &str = "F:M13.5 3 5.5 13.5h6l-1 7.5 8-10.5h-6z";
    pub const BALANCE: &str = "M12 4v16 M5 8h14 M5 8l-2.5 6a3 3 0 0 0 5 0z M19 8l-2.5 6a3 3 0 0 0 5 0z M8 20h8";
    pub const ETHERNET: &str = "M5 6.5h14v9h-3.5v2.5h-7v-2.5H5z M9 10v2M12 10v2M15 10v2";
    pub const MIC: &str = "M12 3.5a2.5 2.5 0 0 1 2.5 2.5v5a2.5 2.5 0 0 1-5 0V6A2.5 2.5 0 0 1 12 3.5z M6.5 11a5.5 5.5 0 0 0 11 0 M12 16.5v4 M9 20.5h6";
    pub const MIC_OFF: &str = "M9.5 9.5V6a2.5 2.5 0 0 1 5 0v5 M12 13.5a2.5 2.5 0 0 1-2.4-2 M6.5 11a5.5 5.5 0 0 0 8.8 4.4 M17.5 11a5.5 5.5 0 0 1-.4 2 M12 16.5v4 M9 20.5h6 M4 4l16 16";
    pub const MIXER: &str = "M6 4.5v5M6 14.5v5M12 4.5v9M12 18.5v1M18 4.5v2M18 11.5v8 M3.8 12h4.4M9.8 16h4.4M15.8 9h4.4";
    pub const PROJECT: &str = "M3.5 6h11v8h-11z M6.5 17.5h5M9 14v3.5 M17 9h3.5v8.5H15";
    pub const CAST: &str = "M4 9V6.5h16v11h-6.5 M4 12.5a5 5 0 0 1 5 5 M4 16a1.5 1.5 0 0 1 1.5 1.5";
    pub const KEYBOARD: &str = "M5 6.5h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-14a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM6.8 10.2v.01M10.2 10.2v.01M13.7 10.2v.01M17.2 10.2v.01M8.5 14h7";
    pub const HOTSPOT: &str = "M12 13v.01 M9 16a4.5 4.5 0 1 1 6 0 M6.3 18.5a8.5 8.5 0 1 1 11.4 0";
    pub const CROP: &str = "M7 3.5V15a2 2 0 0 0 2 2h11.5M3.5 7H15a2 2 0 0 1 2 2v11.5";
    pub const RECORD: &str = "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0-17 0 F:M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0";
    pub const BATTERY: &str = "M5 8h12a1.5 1.5 0 0 1 1.5 1.5v5A1.5 1.5 0 0 1 17 16H5a1.5 1.5 0 0 1-1.5-1.5v-5A1.5 1.5 0 0 1 5 8z M21 11v2 F:M5.5 10h7v4h-7z";
    pub const PERSON: &str = "M10.3 5a1.7 1.7 0 1 0 3.4 0a1.7 1.7 0 1 0-3.4 0 M4.5 9l5 1.2v4L7.5 20.5M19.5 9l-5 1.2v4l2 6.3M9.5 10.2h5";
    pub const REFRESH: &str = "M19 12a7 7 0 1 1-2.1-5 M19 4.5V8h-3.5";
    pub const CHECK: &str = "M5.5 12.5l4.5 4.5 8.5-9.5";
    pub const WARN: &str = "M13.4 5.3l7 11.9a1.6 1.6 0 0 1-1.4 2.4H5a1.6 1.6 0 0 1-1.4-2.4l7-11.9a1.6 1.6 0 0 1 2.8 0zM12 10v4M12 16.7v.01";
    pub const HEADPHONES: &str = "M4.5 15v-3a7.5 7.5 0 0 1 15 0v3 M4.5 14.5h3v5h-1.5a1.5 1.5 0 0 1-1.5-1.5z M19.5 14.5h-3v5H18a1.5 1.5 0 0 0 1.5-1.5z";
    pub const PHONE: &str = "M8 3.5h8a1.5 1.5 0 0 1 1.5 1.5v14a1.5 1.5 0 0 1-1.5 1.5H8A1.5 1.5 0 0 1 6.5 19V5A1.5 1.5 0 0 1 8 3.5z M11 17.7h2";
    pub const MOUSE: &str = "M12 3.5a5 5 0 0 1 5 5v7a5 5 0 0 1-10 0v-7a5 5 0 0 1 5-5z M12 7v3";
    pub const GAMEPAD: &str = "M8 7.5h8a5 5 0 0 1 5 5c0 2.5-.6 4.5-2.2 4.5-1.5 0-2-2-3.3-2h-7c-1.3 0-1.8 2-3.3 2C3.600 17 3 15 3 12.500a5 5 0 0 1 5-5z M8 10v3M6.500 11.500h3M15.500 10.500v.01M17 12.500v.01";
    pub const EYE_OFF: &str = "M3 12c2.500-4 5.500-6 9-6s6.500 2 9 6c-2.500 4-5.500 6-9 6s-6.500-2-9-6z M4.500 4.500l15 15";
    pub const EYE: &str = "M3 12c2.500-4 5.500-6 9-6s6.500 2 9 6c-2.500 4-5.500 6-9 6s-6.500-2-9-6z M9.500 12a2.500 2.500 0 1 0 5 0a2.500 2.500 0 1 0-5 0";
    pub const PAGE: &str = "M6.500 4.500h11v15h-11z M12 9v6M9 12h6";
    pub const PLUS: &str = "M12 5.5v13M5.5 12h13";
    pub const PIN: &str = "M9 3.5h6 M10 3.5v5.5l-3 3v1.5h10V12l-3-3V3.5 M12 14v6.5";
    pub const UNPIN: &str = "M9 3.5h6 M10 3.5v5.5l-3 3v1.5h10V12l-3-3V3.5 M12 14v6.5 M4 4l16 16";
    pub const FOLDER: &str = "M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z";
    pub const MINIMIZE: &str = "M6.5 12h11";
    pub const RESTORE: &str = "M8 9.5h4.5a2.5 2.5 0 0 1 2.5 2.5v4.5a2.5 2.5 0 0 1-2.5 2.5H8a2.5 2.5 0 0 1-2.5-2.5V12a2.5 2.5 0 0 1 2.5-2.5zM9.5 5.5H16a3 3 0 0 1 3 3V15";
    pub const CLIPBOARD: &str = "M9 4.5h6v2.5H9z M9 5.5H7a1.5 1.5 0 0 0-1.5 1.5v12A1.5 1.5 0 0 0 7 20.5h10a1.5 1.5 0 0 0 1.5-1.5V7A1.5 1.5 0 0 0 17 5.5h-2 M9 12h6M9 15.5h4";
    /// Copied text, a link, code.
    pub const TEXT: &str = "M5 7h14M5 12h14M5 17h8";
    pub const LINK: &str = "M10 14a4 4 0 0 0 5.700 0l3.100-3.100a4 4 0 0 0-5.700-5.700L12 6.300 M14 10a4 4 0 0 0-5.700 0l-3.100 3.100a4 4 0 0 0 5.700 5.700L12 17.700";
    pub const CODE: &str = "M8.500 7.500L4 12l4.500 4.500M15.500 7.500L20 12l-4.500 4.500";
    pub const UNDO: &str = "M9 14L4 9L9 4 M4 9H14.5A5.5 5.5 0 0 1 14.5 20H11";
    pub const RESET: &str = "M5 12a7 7 0 1 0 2.1-5 M5 4.5V8h3.5";
    pub const TRASH: &str = "M5 7h14 M10 4.5h4 M7 7l.8 12a1.5 1.5 0 0 0 1.5 1.5h5.4a1.5 1.5 0 0 0 1.5-1.5L17 7 M10.5 11v5.5M13.5 11v5.5";
    /// A tray, and something coming down into it.
    /// The colour picker.
    pub const DROPPER: &str = "M12.9 7.7l3.4-3.4a2.4 2.4 0 0 1 3.4 3.4l-3.4 3.4 M11.3 6.1l6.6 6.6 M13.2 8L5.8 15.4a2.6 2.6 0 0 0-.8 1.9V19h1.700a2.6 2.6 0 0 0 1.9-.8L16 10.800 M5 19l-1.400 1.400";
    pub const SHELF: &str = "M4 13.5h4l1.5 2.500h5L16 13.500h4V17a2.500 2.500 0 0 1-2.500 2.500h-11A2.500 2.500 0 0 1 4 17z M12 3.500v7.500 M8.800 8l3.200 3.200L15.200 8";
    pub const CPU: &str = "M8 6.500h8a1.500 1.500 0 0 1 1.500 1.500v8a1.500 1.500 0 0 1-1.500 1.500H8A1.500 1.500 0 0 1 6.500 16V8A1.500 1.500 0 0 1 8 6.500z M10 10h4v4h-4z M9.500 3.500v3M14.500 3.500v3M9.500 17.500v3M14.500 17.500v3M3.500 9.500h3M3.500 14.500h3M17.500 9.500h3M17.500 14.500h3";
    pub const MEMORY: &str = "M4 7.500h16v7.500H4z M7.500 10v2.500M10.500 10v2.500M13.500 10v2.500M16.500 10v2.500 M6 15v2.500M10 15v2.500M14 15v2.500M18 15v2.500";
    pub const DISK: &str = "M6.800 5.500h10.400L20 13v4a1.500 1.500 0 0 1-1.500 1.500h-13A1.500 1.500 0 0 1 4 17v-4z M4 13h16 M16.500 15.800v.01 M7.500 15.800h4";
    pub const TRAFFIC: &str = "M8.500 5v14M8.500 19l-3.500-3.500M8.500 19l3.500-3.500 M15.500 19V5M15.500 5L12 8.500M15.500 5L19 8.500";
    pub const TIMER: &str = "M5 13.500a7 7 0 1 0 14 0a7 7 0 1 0-14 0 M12 10v3.500l2 1.500 M9.800 3.500h4.400M12 3.500v3";
    pub const TODO: &str = "M4 6.500l1.500 1.500L8 5 M4 16.500l1.500 1.500L8 15 M11.500 7H20M11.500 17H20";
    pub const CALENDAR: &str = "M6 5.500h12A1.500 1.500 0 0 1 19.500 7v11.500A1.500 1.500 0 0 1 18 20H6a1.500 1.500 0 0 1-1.500-1.500V7A1.500 1.500 0 0 1 6 5.500z M4.500 10h15 M8.500 3.500v3.500M15.500 3.500v3.500";
    pub const CAMERA: &str = "M4.500 7h9A1.500 1.500 0 0 1 15 8.500v7a1.500 1.500 0 0 1-1.500 1.500h-9A1.500 1.500 0 0 1 3 15.500v-7A1.500 1.500 0 0 1 4.500 7z M15 11l5.500-3v8L15 13";
    /// The logos of Claude and OpenAI, from Simple Icons (CC0): whose limits these are.
    pub const CLAUDE: &str = "F:m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z";
    pub const GEMINI: &str = "F:M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81";
    pub const OPENCODE: &str = "F:M22 24H2V0h20zM17 4.8H7v14.4h10z";
    pub const OPENAI: &str = "F:M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z";
    pub const GAUGE: &str = "M4.700 17.500a8.500 8.500 0 1 1 14.600 0 M12 13.500l3.500-4.500 F:M10.700 13.700a1.300 1.300 0 1 0 2.600 0a1.300 1.300 0 1 0-2.600 0z";
    pub const KEY: &str = "M4 15.500a4 4 0 1 0 8 0a4 4 0 1 0-8 0 M10.800 12.700L19.500 4 M16 7.500l2.500 2.500 M13.500 10l1.800 1.800";
    pub const AGENT: &str = "M7 8.500h10A2.500 2.500 0 0 1 19.500 11v6a2.500 2.500 0 0 1-2.500 2.500H7A2.500 2.500 0 0 1 4.500 17v-6A2.500 2.500 0 0 1 7 8.500z M12 8.500V5 M9 13v1.500M15 13v1.500 F:M10.800 4a1.200 1.200 0 1 0 2.400 0a1.200 1.200 0 1 0-2.400 0z";
    pub const ISLAND: &str = "M7.500 7.500h9a4.500 4.500 0 0 1 0 9h-9a4.500 4.500 0 0 1 0-9z M8 12h.01 M12 12h4.500";
    pub const INFO: &str = "M3.500 12a8.500 8.500 0 1 0 17 0a8.500 8.500 0 1 0-17 0 M12 11v5 M12 7.800v.01";
    pub const GLOBE: &str = "M3.500 12a8.500 8.500 0 1 0 17 0a8.500 8.500 0 1 0-17 0 M3.500 12h17 M12 3.500c2.500 2.500 3.500 5.300 3.500 8.500s-1 6-3.500 8.500c-2.500-2.500-3.500-5.300-3.500-8.500s1-6 3.500-8.500z";
    pub const SHIELD: &str = "M12 3.500l7 2.500v5.500c0 4.300-2.800 7.300-7 9-4.200-1.700-7-4.700-7-9V6z";
    pub const MOON: &str = "M19.500 14A7.800 7.800 0 0 1 10 4.500 7.800 7.800 0 1 0 19.500 14z";
    pub const CLOUD: &str = "M7.500 18.500h9.700a3.800 3.800 0 0 0 .6-7.550 5.800 5.800 0 0 0-11.300 1.050A3.300 3.300 0 0 0 7.500 18.500z";
    pub const CLOUD_SUN: &str = "M9.500 19h7.700a3.300 3.300 0 0 0 .5-6.560 5 5 0 0 0-9.700.9A2.850 2.850 0 0 0 9.500 19z M5.700 12.300a4 4 0 0 1 5.700-5.200 M8.700 2.500v1.500M3.300 4.600l1.100 1.100M1.500 10h1.500";
    pub const FOG: &str = "M7.500 13.500h9.700a3.800 3.800 0 0 0 .2-7.100 5.800 5.800 0 0 0-10.900.600A3.300 3.300 0 0 0 7.500 13.500z M5 17h14M8 20.500h8";
    pub const RAIN: &str = "M7.500 14.500h9.700a3.800 3.800 0 0 0 .2-7.100 5.800 5.800 0 0 0-10.900.600A3.300 3.300 0 0 0 7.500 14.500z M8.500 17.500l-1 3M12.500 17.500l-1 3M16.500 17.500l-1 3";
    pub const SNOW: &str = "M7.500 14.500h9.700a3.800 3.800 0 0 0 .2-7.100 5.800 5.800 0 0 0-10.900.600A3.300 3.300 0 0 0 7.500 14.500z M8 18v.01M12 18v.01M16 18v.01M10 21v.01M14 21v.01";
    pub const STORM: &str = "M7.500 14.500h9.700a3.800 3.800 0 0 0 .2-7.100 5.800 5.800 0 0 0-10.900.600A3.300 3.300 0 0 0 7.500 14.500z M13 13.500l-3 4h3.500l-2.500 4";
    pub const DOCK: &str = "M3.5 15.5h17a1 1 0 0 1 1 1v2a1 1 0 0 1-1 1h-17a1 1 0 0 1-1-1v-2a1 1 0 0 1 1-1z M6 9.5h3.5V13H6z M10.25 9.5h3.5V13h-3.5z M14.5 9.5H18V13h-3.5z";
    pub const BAR: &str = "M3.5 4.5h17a1 1 0 0 1 1 1V7a1 1 0 0 1-1 1h-17a1 1 0 0 1-1-1V5.5a1 1 0 0 1 1-1z M5 11h14v9H5z";
}

/// Parses SVG path data into Direct2D figures. Commands: M L H V C S Q A Z, absolute and relative.
fn build_path(d: &str, filled: bool) -> Option<ID2D1PathGeometry> {
    unsafe {
        let geo = res().d2d.CreatePathGeometry().ok()?;
        let sink = geo.Open().ok()?;
        {
            let mut toks = tokenize(d);
            let (mut cx, mut cy) = (0f32, 0f32);
            let (mut sx, mut sy) = (0f32, 0f32);
            let mut last_ctrl: Option<(f32, f32)> = None;
            let mut open = false;
            let mut cmd = 'M';
            let begin = if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
            let v = |x: f32, y: f32| Vector2 { x, y };
            loop {
                let Some(t) = toks.peek().cloned() else { break };
                if let Tok::Cmd(c) = t {
                    cmd = c;
                    toks.next();
                    if c == 'Z' || c == 'z' {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                        cx = sx;
                        cy = sy;
                        continue;
                    }
                }
                let rel = cmd.is_ascii_lowercase();
                let (bx, by) = if rel { (cx, cy) } else { (0.0, 0.0) };
                let mut n = || match toks.next() {
                    Some(Tok::Num(x)) => Some(x),
                    _ => None,
                };
                match cmd.to_ascii_uppercase() {
                    'M' => {
                        let (x, y) = (n()? + bx, n()? + by);
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(v(x, y), begin);
                        open = true;
                        cx = x;
                        cy = y;
                        sx = x;
                        sy = y;
                        cmd = if rel { 'l' } else { 'L' };
                        last_ctrl = None;
                    }
                    'L' => {
                        let (x, y) = (n()? + bx, n()? + by);
                        sink.AddLine(v(x, y));
                        cx = x;
                        cy = y;
                        last_ctrl = None;
                    }
                    'H' => {
                        let x = n()? + bx;
                        sink.AddLine(v(x, cy));
                        cx = x;
                        last_ctrl = None;
                    }
                    'V' => {
                        let y = n()? + by;
                        sink.AddLine(v(cx, y));
                        cy = y;
                        last_ctrl = None;
                    }
                    'C' => {
                        let (x1, y1, x2, y2, x, y) = (n()? + bx, n()? + by, n()? + bx, n()? + by, n()? + bx, n()? + by);
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(x1, y1), point2: v(x2, y2), point3: v(x, y) });
                        last_ctrl = Some((x2, y2));
                        cx = x;
                        cy = y;
                    }
                    'S' => {
                        let (x1, y1) = match last_ctrl {
                            Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                            None => (cx, cy),
                        };
                        let (x2, y2, x, y) = (n()? + bx, n()? + by, n()? + bx, n()? + by);
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(x1, y1), point2: v(x2, y2), point3: v(x, y) });
                        last_ctrl = Some((x2, y2));
                        cx = x;
                        cy = y;
                    }
                    'Q' => {
                        let (x1, y1, x, y) = (n()? + bx, n()? + by, n()? + bx, n()? + by);
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v(x1, y1), point2: v(x, y) });
                        last_ctrl = None;
                        cx = x;
                        cy = y;
                    }
                    'A' => {
                        let (rx, ry, rot, large, sweep) = (n()?, n()?, n()?, n()?, n()?);
                        let (x, y) = (n()? + bx, n()? + by);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: v(x, y),
                            size: D2D_SIZE_F { width: rx, height: ry },
                            rotationAngle: rot,
                            sweepDirection: if sweep != 0.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                            arcSize: if large != 0.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                        });
                        last_ctrl = None;
                        cx = x;
                        cy = y;
                    }
                    _ => {
                        toks.next();
                    }
                }
            }
            if open {
                sink.EndFigure(if filled { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            }
        }
        sink.Close().ok()?;
        Some(geo)
    }
}

/// "F:" marks the part after it as filled; a path may hold stroked parts, then filled ones.
fn split_fill(src: &str) -> Vec<(bool, &str)> {
    match src.find("F:") {
        Some(0) => vec![(true, &src[2..])],
        Some(i) => vec![(false, &src[..i]), (true, &src[i + 2..])],
        None => vec![(false, src)],
    }
}

#[derive(Clone, Copy, Debug)]
enum Tok {
    Cmd(char),
    Num(f32),
}

fn tokenize(d: &str) -> std::iter::Peekable<std::vec::IntoIter<Tok>> {
    let mut out = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() {
            out.push(Tok::Cmd(c));
            i += 1;
        } else if c == '-' || c == '.' || c.is_ascii_digit() {
            let start = i;
            let mut seen_dot = c == '.';
            i += 1;
            while i < b.len() {
                let ch = b[i] as char;
                if ch.is_ascii_digit() {
                    i += 1;
                } else if ch == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else if (ch == 'e' || ch == 'E') && i + 1 < b.len() {
                    i += 1;
                    if b[i] == b'-' || b[i] == b'+' {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            if let Ok(v) = d[start..i].parse::<f32>() {
                out.push(Tok::Num(v));
            }
        } else {
            i += 1;
        }
    }
    out.into_iter().peekable()
}

/// An icon's figures, built once per icon (keyed by the constant's address) and cached.
fn icon_geometry(id: &'static str) -> Vec<(ID2D1PathGeometry, bool)> {
    let r = res();
    let key = id.as_ptr() as usize;
    if let Some(g) = r.icons.borrow().get(&key) {
        return g.clone();
    }
    let parts: Vec<(ID2D1PathGeometry, bool)> = split_fill(id).into_iter().filter_map(|(filled, d)| build_path(d, filled).map(|g| (g, filled))).collect();
    r.icons.borrow_mut().insert(key, parts.clone());
    parts
}

// --------------------------------------------------------------------------------------------------------------- surface

/// Hull draws on the processor, not the graphics card. Its windows are pictures in memory that are handed to Windows, so a
/// card would only have to send each one back; and its driver stays in the process: NVIDIA's took 25 MB at once and some
/// 100 MB more as panels opened, against nothing here, and each picture took about twice as long to be ready.
const ON_THE_CPU: D2D1_RENDER_TARGET_TYPE = D2D1_RENDER_TARGET_TYPE_SOFTWARE;

/// What a drawing copy is of. By the pictures' own numbers, never their handles, which Windows gives out again.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    Picture(u64),
    Image(u64),
}

/// How many drawings a copy may be left out of before it goes.
const UNUSED: u32 = 200;

struct Copied<T> {
    of: Option<Trace>,
    /// The window that showed it last, and the drawing of that window it was part of.
    by: isize,
    used: u32,
    copy: T,
}

/// The drawing copies of the pictures that show, one for all of Hull's windows. One goes when nobody has its picture any more
/// (its window closed, the tray icon changed), or when the window that had it last has not shown it for a while.
struct Copies<T> {
    /// The window being drawn, and how many times it was.
    by: isize,
    now: u32,
    all: HashMap<Of, Copied<T>>,
}

type Bitmaps = Copies<ID2D1Bitmap>;

impl<T> Default for Copies<T> {
    fn default() -> Self {
        Copies { by: 0, now: 0, all: HashMap::new() }
    }
}

impl<T: Clone> Copies<T> {
    fn get(&mut self, of: Of, trace: impl FnOnce() -> Option<Trace>, make: impl FnOnce() -> Option<T>) -> Option<T> {
        if let Some(c) = self.all.get_mut(&of) {
            (c.by, c.used) = (self.by, self.now);
            return Some(c.copy.clone());
        }
        let copy = make()?;
        self.all.insert(of, Copied { of: trace(), by: self.by, used: self.now, copy: copy.clone() });
        Some(copy)
    }

    /// A drawing is done: what is not needed any more goes.
    fn drawn(&mut self) {
        let (by, now) = (self.by, self.now);
        self.all.retain(|_, c| c.of.as_ref().is_none_or(Trace::alive) && (c.by != by || now.wrapping_sub(c.used) < UNUSED));
        self.now = now.wrapping_add(1);
    }

    fn forget(&mut self, of: Of) {
        self.all.remove(&of);
    }

    /// A window has closed: what it alone showed goes.
    fn closed(&mut self, by: isize) {
        self.all.retain(|_, c| c.by != by);
    }
}

/// What Hull draws with: one for all windows of a thread, bound to the picture of the one being drawn. Each window had one of
/// its own once, and Direct2D keeps a buffer as large as the window in each.
struct Brushes {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    layer: Option<ID2D1Layer>,
    bitmaps: Bitmaps,
    /// The largest picture drawn with it, in pixels.
    most: i64,
}

/// Beyond this, a target goes with the window it was used for (Task View): its buffer stays as large as it once was.
const LARGE: i64 = 1_200_000;

thread_local! {
    static BRUSHES: RefCell<Option<Brushes>> = const { RefCell::new(None) };
}

impl Brushes {
    fn make() -> Option<Brushes> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: ON_THE_CPU,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        unsafe {
            let rt = res().d2d.CreateDCRenderTarget(&props).ok()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Some(Brushes { brush: rt.CreateSolidColorBrush(&theme::text().d2d(), None).ok()?, layer: rt.CreateLayer(None).ok(), rt, bitmaps: Bitmaps::default(), most: 0 })
        }
    }

    fn with(f: impl FnOnce(&mut Bitmaps)) {
        BRUSHES.with(|b| {
            if let Some(b) = b.borrow_mut().as_mut() {
                f(&mut b.bitmaps);
            }
        });
    }
}

/// A layered window's off-screen picture, which Hull draws and hands to Windows.
pub struct Surface {
    pub hwnd: HWND,
    /// Picture size in pixels.
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    /// Everything larger or smaller than the screen asks for (the top bar's size); in `scale` already.
    pub zoom: f32,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    /// How many times it was drawn, and when last.
    drawings: u32,
    drew: std::time::Instant,
    /// What of it is see-through.
    grounds: Vec<Ground>,
}

impl Surface {
    pub fn new(hwnd: HWND) -> Surface {
        Surface {
            hwnd,
            w: 0,
            h: 0,
            scale: super::gdi::dpi(hwnd) as f32 / 96.0,
            zoom: 1.0,
            dc: HDC::default(),
            bmp: HBITMAP::default(),
            old: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            drawings: 0,
            drew: std::time::Instant::now(),
            grounds: Vec::new(),
        }
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom;
        self.scale = super::gdi::dpi(self.hwnd) as f32 / 96.0 * zoom;
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        self.scale = super::gdi::dpi(self.hwnd) as f32 / 96.0 * self.zoom;
        if w == self.w && h == self.h && !self.bmp.is_invalid() {
            return true;
        }
        LAST.with(|l| l.borrow_mut().remove(&(self.hwnd.0 as isize)));
        unsafe {
            if !self.bmp.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bmp.into());
                self.bmp = HBITMAP::default();
            }
            if self.dc.is_invalid() {
                self.dc = CreateCompatibleDC(None);
            }
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w.max(1),
                    biHeight: -h.max(1),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(self.dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return false };
            self.bmp = bmp;
            self.bits = bits as *mut u8;
            self.old = SelectObject(self.dc, bmp.into());
        }
        self.w = w;
        self.h = h;
        true
    }

    /// Lets go of the picture and the copies only it showed (a window that has closed); the next draw makes them again. After a
    /// large one the drawing target goes too.
    pub fn rest(&mut self) {
        Brushes::with(|b| b.closed(self.hwnd.0 as isize));
        let large = self.w as i64 * self.h as i64 > LARGE;
        self.let_go();
        if large {
            BRUSHES.with(|b| drop(b.borrow_mut().take_if(|b| b.most > LARGE)));
        }
    }

    /// Lets go of the picture alone. What Windows was handed stays on the screen.
    fn let_go(&mut self) {
        unsafe {
            if !self.bmp.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bmp.into());
                self.bmp = HBITMAP::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
        LAST.with(|l| l.borrow_mut().remove(&(self.hwnd.0 as isize)));
    }

    /// For what is always on the screen and seldom changes (the bar, the dock, the island): once it has been still for a
    /// while its picture goes, which Windows has a copy of. Making one again takes a small part of a drawing.
    pub fn rest_when_still(&mut self) {
        if !self.bmp.is_invalid() && self.drew.elapsed().as_secs() >= 5 {
            self.let_go();
        }
    }

    /// Lets go of the drawing copy of one picture (a big one that shows no more).
    pub fn forget_image(&mut self, img: &crate::sys::image::Image) {
        Brushes::with(|b| b.forget(Of::Image(img.id)));
    }

    /// Paints a `w` x `h` DIP picture.
    pub fn draw(&mut self, w: f32, h: f32, f: impl FnOnce(&mut Canvas)) {
        // A whole number of pixels said in DIPs comes back a hair off.
        let whole = |v: f32| (v * self.scale - 0.01).ceil() as i32;
        let (pw, ph) = (whole(w), whole(h));
        if !self.ensure(pw, ph) {
            return;
        }
        // Taken while it is in use: a drawing within a drawing makes one of its own.
        let Some(mut b) = BRUSHES.with(|b| b.borrow_mut().take()).or_else(Brushes::make) else { return };
        let ok = unsafe {
            let rc = RECT { left: 0, top: 0, right: pw, bottom: ph };
            b.rt.BindDC(self.dc, &rc).is_ok() && {
                let dpi = 96.0 * self.scale;
                b.rt.SetDpi(dpi, dpi);
                b.rt.BeginDraw();
                b.rt.Clear(Some(&theme::CLEAR.d2d()));
                b.rt.SetTransform(&Matrix3x2::identity());
                (b.bitmaps.by, b.bitmaps.now) = (self.hwnd.0 as isize, self.drawings);
                let mut c = Canvas { rt: &b.rt, brush: &b.brush, bitmaps: &mut b.bitmaps, layer: b.layer.clone(), px: self.scale, grounds: Vec::new() };
                f(&mut c);
                self.grounds = c.grounds;
                b.rt.EndDraw(None, None).is_ok()
            }
        };
        b.bitmaps.drawn();
        self.drawings = self.drawings.wrapping_add(1);
        self.drew = std::time::Instant::now();
        // One that failed is not used again: the next drawing makes another.
        if ok {
            b.most = b.most.max(pw as i64 * ph as i64);
            BRUSHES.with(|x| *x.borrow_mut() = Some(b));
        }
    }

    /// Hands the picture to Windows at screen pixel `(x, y)`, whole-window opacity `alpha`.
    pub fn present(&mut self, x: i32, y: i32, alpha: f32) {
        if self.bmp.is_invalid() {
            return;
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
        super::glass::follow(self.hwnd, &self.grounds, alpha.clamp(0.0, 1.0));
        if super::film::on() {
            super::film::drew(self.hwnd, x, y, alpha);
        }
        LAST.with(|l| {
            l.borrow_mut().insert(self.hwnd.0 as isize, (self.bits as usize, self.w, self.h));
        });
    }

    /// Mouse pixels to DIPs.
    pub fn dip(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    pub fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }
}

/// The logo's corner as a part of its width: on the dock, the dock's own corner less the space between them (12 of 40).
/// The theme's roundness applies to it, as to everything.
pub const LOGO_CORNER: f32 = 0.3;

/// The colour the logo picture was rendered in (icon.html's `--c`).
const KEEL_SOURCE: u32 = 0x7c8cff;

thread_local! {
    /// The logo picture by (colour, size in pixels).
    static KEEL: RefCell<HashMap<(u32, u32), Option<std::sync::Arc<crate::sys::image::Image>>>> = RefCell::new(HashMap::new());
}

/// Hull's logo picture, `px` pixels square (scaled from assets/hull-tile.png with a good filter), in `col`.
fn keel_picture(col: Color, px: u32) -> Option<std::sync::Arc<crate::sys::image::Image>> {
    let rgb = ((col.0 * 255.0).round() as u32) << 16 | ((col.1 * 255.0).round() as u32) << 8 | (col.2 * 255.0).round() as u32;
    KEEL.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() > 48 {
            k.clear();
        }
        k.entry((rgb, px))
            .or_insert_with(|| {
                let base = crate::sys::image::decode(include_bytes!("../../assets/hull-tile.png"), px)?;
                if rgb == KEEL_SOURCE {
                    return Some(base);
                }
                Some(crate::sys::image::new(base.w, base.h, recolour(&base.px, KEEL_SOURCE, rgb)))
            })
            .clone()
    })
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max <= 0.0 { 0.0 } else { d / max }, max)
}

fn rgb_of(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (r + m, g + m, b + m)
}

/// Moves every coloured pixel from the hue of `from` to that of `to`, scaling its saturation and brightness the same
/// way; greys (the deck, the tile) stay as they are. Premultiplied BGRA in and out.
fn recolour(px: &[u8], from: u32, to: u32) -> Vec<u8> {
    let f = |c: u32| hsv(((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    let (hs, ss, vs) = f(from);
    let (ht, st, vt) = f(to);
    let mut out = px.to_vec();
    for p in out.chunks_mut(4) {
        let a = p[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let (b, g, r) = (p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a);
        let (h, s, v) = hsv(r.min(1.0), g.min(1.0), b.min(1.0));
        // How much of the logo colour this pixel carries.
        let w = (s / ss).min(1.0);
        if w <= 0.01 {
            continue;
        }
        let s2 = (s * (1.0 + w * (st / ss - 1.0))).clamp(0.0, 1.0);
        let v2 = (v * (1.0 + w * (vt / vs - 1.0))).clamp(0.0, 1.0);
        let dh = (ht - hs + 540.0).rem_euclid(360.0) - 180.0;
        // The whole turn of hue (a part turn passes through other colours); saturation and brightness by weight.
        let (r2, g2, b2) = rgb_of(h + dh, s2, v2);
        p[0] = (b2 * a * 255.0).round() as u8;
        p[1] = (g2 * a * 255.0).round() as u8;
        p[2] = (r2 * a * 255.0).round() as u8;
    }
    out
}

/// Hull's logo as a window icon, `px` pixels square, in the settings' icon colour (for the title, dock and Alt+Tab).
pub fn keel_icon(px: i32) -> Option<HICON> {
    draw_icon(px, 1.0, None, |c| {
        let pad = (px as f32 * 0.04).max(0.5);
        c.keel(R::new(pad, pad, px as f32 - pad * 2.0, px as f32 - pad * 2.0), theme::icon());
    })
}

/// A pointer drawn by `f` at `scale`, `size` DIPs square; `hot` is the place in it that points. Whoever has it destroys it.
pub fn pointer(size: f32, scale: f32, hot: (f32, f32), f: impl FnOnce(&mut Canvas)) -> Option<HCURSOR> {
    let d = |v: f32| (v * scale) as u32;
    draw_icon((size * scale).ceil() as i32, scale, Some((d(hot.0), d(hot.1))), f).map(|i| HCURSOR(i.0))
}

/// An icon, or with a `hot` place in pixels a pointer, `px` pixels square.
fn draw_icon(px: i32, scale: f32, hot: Option<(u32, u32)>, f: impl FnOnce(&mut Canvas)) -> Option<HICON> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let old = SelectObject(dc, bmp.into());
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: ON_THE_CPU,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let ok = (|| {
            let rt = res().d2d.CreateDCRenderTarget(&props).ok()?;
            rt.BindDC(dc, &RECT { left: 0, top: 0, right: px, bottom: px }).ok()?;
            let brush = rt.CreateSolidColorBrush(&theme::text().d2d(), None).ok()?;
            let layer = rt.CreateLayer(None).ok();
            let mut bitmaps = Bitmaps::default();
            rt.BeginDraw();
            rt.Clear(Some(&theme::CLEAR.d2d()));
            let mut c = Canvas { rt: &rt, brush: &brush, bitmaps: &mut bitmaps, layer, px: scale, grounds: Vec::new() };
            f(&mut c);
            rt.EndDraw(None, None).ok()
        })();
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        ok?;
        // Icons take straight alpha.
        let n = (px * px * 4) as usize;
        let p = std::slice::from_raw_parts_mut(bits as *mut u8, n);
        for q in p.chunks_mut(4) {
            let a = q[3] as u32;
            if a > 0 && a < 255 {
                for i in 0..3 {
                    q[i] = ((q[i] as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        let mask = CreateBitmap(px, px, 1, 1, None);
        let (x, y) = hot.unwrap_or_default();
        let info = ICONINFO { fIcon: hot.is_none().into(), xHotspot: x, yHotspot: y, hbmMask: mask, hbmColor: bmp };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(bmp.into());
        icon
    }
}

thread_local! {
    /// The last picture each window showed (bits pointer, width, height), for `--shots`.
    static LAST: RefCell<HashMap<isize, (usize, i32, i32)>> = RefCell::new(HashMap::new());
}

/// The last picture `hwnd` presented, as top-down premultiplied BGRA rows.
pub fn last_picture(hwnd: HWND) -> Option<(Vec<u8>, i32, i32)> {
    LAST.with(|l| {
        let (p, w, h) = *l.borrow().get(&(hwnd.0 as isize))?;
        if p == 0 {
            return None;
        }
        let n = (w * h * 4) as usize;
        Some((unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec(), w, h))
    })
}

// ------------------------------------------------------------------------------------------------------------------ rect

/// A rectangle in DIPs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn inset(&self, d: f32) -> R {
        R::new(self.x + d, self.y + d, self.w - d * 2.0, self.h - d * 2.0)
    }
}

// ---------------------------------------------------------------------------------------------------------------- canvas

pub struct Canvas<'a> {
    rt: &'a ID2D1DCRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    bitmaps: &'a mut Bitmaps,
    layer: Option<ID2D1Layer>,
    /// Pixels per DIP.
    px: f32,
    /// The see-through parts drawn so far.
    grounds: Vec<Ground>,
}

fn rf(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

impl Canvas<'_> {
    fn paint(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe {
            self.brush.SetColor(&c.d2d());
        }
        self.brush
    }

    /// Pixels per DIP.
    pub fn scale(&self) -> f32 {
        self.px
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        unsafe { self.rt.FillRectangle(&rf(x, y, w, h), self.paint(c)) }
    }

    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        let r = corner(w, h, r);
        if c.3 <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r.min(w / 2.0).min(h / 2.0), radiusY: r.min(w / 2.0).min(h / 2.0) };
        unsafe { self.rt.FillRoundedRectangle(&rr, self.paint(c)) }
    }

    pub fn rrect_line(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, width: f32) {
        let r = corner(w, h, r);
        if c.3 <= 0.0 {
            return;
        }
        let i = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: rf(x + i, y + i, w - width, h - width), radiusX: (r - i).max(0.0), radiusY: (r - i).max(0.0) };
        unsafe { self.rt.DrawRoundedRectangle(&rr, self.paint(c), width, None::<&ID2D1StrokeStyle>) }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: r, radiusY: r };
        unsafe { self.rt.FillEllipse(&e, self.paint(c)) }
    }

    pub fn circle_line(&mut self, cx: f32, cy: f32, r: f32, c: Color, width: f32) {
        let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: r, radiusY: r };
        unsafe { self.rt.DrawEllipse(&e, self.paint(c), width, None::<&ID2D1StrokeStyle>) }
    }

    /// Draws `f` in another shape than the settings' (a picture of a theme).
    pub fn with_shape(&mut self, s: Shape, f: impl FnOnce(&mut Canvas)) {
        let before = OTHER.replace(Some(s));
        f(self);
        OTHER.set(before);
    }

    /// The part of a switch that moves, or a round button: a circle, a rounded square or a square, as the settings ask
    /// (`circle` is always one). `line`: only its edge, this wide.
    pub fn knob(&mut self, cx: f32, cy: f32, r: f32, c: Color, line: Option<f32>) {
        self.knob_box(cx, cy, r, r, c, line);
    }

    /// Draws `f` inside a knob only.
    pub fn in_knob(&mut self, cx: f32, cy: f32, r: f32, f: impl FnOnce(&mut Canvas)) {
        let around = shape().knob(r);
        let geo = unsafe { res().d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(cx - r, cy - r, r * 2.0, r * 2.0), radiusX: around, radiusY: around }) };
        match geo.ok().and_then(|g| g.cast::<ID2D1Geometry>().ok()) {
            Some(g) => self.with_mask(g, Some(R::new(cx - r * 3.0, cy - r * 3.0, r * 6.0, r * 6.0)), 1.0, f),
            None => f(self),
        }
    }

    /// A slider's handle: a circle, or an upright bar, with round ends or square ones.
    pub fn handle(&mut self, cx: f32, cy: f32, r: f32, c: Color, line: Option<f32>) {
        let w = if shape() == Shape::Round { r } else { r * 0.6 };
        self.knob_box(cx, cy, w, r, c, line);
    }

    /// Part of a knob's edge, from the top on and with the clock, as far inside it as `r` is short of `out`: how full
    /// something is, around its button.
    pub fn knob_arc(&mut self, cx: f32, cy: f32, out: f32, r: f32, part: f32, c: Color, width: f32) {
        let k = (shape().knob(out) - (out - r)).max(0.0);
        if k >= r - 0.1 {
            return self.arc(cx, cy, r, part, c, width);
        }
        let points = square_part(r, k, part.clamp(0.0, 1.0));
        if part > 0.005 {
            self.polyline(&points.iter().map(|p| (cx + p.0, cy + p.1)).collect::<Vec<_>>(), c, width);
        }
    }

    fn knob_box(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Color, line: Option<f32>) {
        let k = shape().knob(ry).min(rx);
        let i = line.unwrap_or(0.0) / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: rf(cx - rx + i, cy - ry + i, (rx - i) * 2.0, (ry - i) * 2.0), radiusX: (k - i).max(0.0), radiusY: (k - i).max(0.0) };
        unsafe {
            match line {
                Some(w) => self.rt.DrawRoundedRectangle(&rr, self.paint(c), w, None::<&ID2D1StrokeStyle>),
                None => self.rt.FillRoundedRectangle(&rr, self.paint(c)),
            }
        }
    }

    /// A soft shadow under a rounded rectangle: stacked, growing, fading copies (no blur effect needed).
    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, strength: f32) {
        let copies = |c: &mut Canvas| {
            let steps = 10;
            for i in 0..steps {
                let t = i as f32 / steps as f32;
                let grow = 1.0 + t * 18.0;
                let a = strength * 0.055 * (1.0 - t) * (1.0 - t);
                c.rrect(x - grow, y - grow + 8.0 + t * 6.0, w + grow * 2.0, h + grow * 2.0, r + grow, theme::BLACK.alpha(a));
            }
        };
        // What the panel covers is left out: most of a big panel's drawing time went into ten fills nobody sees. The four
        // sides, as deep as its corners, on whole pixels.
        let whole = |v: f32| (v * self.px).ceil() / self.px;
        let d = whole(corner(w, h, r) + 1.0);
        let (l, t, rt, b) = (whole(x) + d, whole(y) + d, whole(x + w) - d, whole(y + h) - d);
        if rt <= l || b <= t {
            return copies(self);
        }
        const FAR: f32 = 40.0;
        let (x0, y0, x1, y1) = (whole(x - FAR), whole(y - FAR), whole(x + w + FAR), whole(y + h + FAR));
        for side in [R::new(x0, y0, x1 - x0, t - y0), R::new(x0, b, x1 - x0, y1 - b), R::new(x0, t, l - x0, b - t), R::new(rt, t, x1 - rt, b - t)] {
            // Not softened: a pixel belongs to one side or the next, also while the panel grows.
            self.push_clip(side);
            copies(self);
            self.pop_clip();
        }
    }

    /// The Studio panel: shadow, the background, hairline border and a faint top highlight.
    pub fn panel(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        self.shadow(x, y, w, h, r, 1.0);
        self.panel_bare(x, y, w, h, r);
    }

    /// Work going on: eight dots in a ring, the bright one going round. Drawn again every 100 ms by whoever shows it.
    pub fn spinner(&mut self, cx: f32, cy: f32, r: f32, col: Color) {
        let at = (crate::util::uptime() * 10.0) as usize % 8;
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            let behind = (at + 8 - k) % 8;
            self.circle(cx + r * a.sin(), cy - r * a.cos(), r * 0.2, col.alpha(1.0 - behind as f32 * 0.115));
        }
    }

    /// The same where only a few DIPs around it are the window's own: a shadow that ends within them, the same on every side
    /// (the dock along the top or a side).
    pub fn panel_close(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        for i in 1..=3 {
            let g = i as f32;
            self.rrect(x - g, y - g, w + g * 2.0, h + g * 2.0, r + g, theme::BLACK.alpha(0.07));
        }
        self.panel_bare(x, y, w, h, r);
    }

    /// What a panel is drawn on: the background, in a rounded rectangle. As glass it takes the place of what was drawn there (the
    /// panel's own shadow), so only the windows behind it are seen through it.
    pub fn ground(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let k = solidity(GLASS.load(std::sync::atomic::Ordering::Relaxed), super::glass::on());
        let over = if k < 1.0 { self.rt.cast::<ID2D1DeviceContext>().ok() } else { None };
        unsafe {
            if let Some(d) = &over {
                d.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            }
            self.rrect(x, y, w, h, r, theme::solid().alpha(if over.is_some() { k } else { 1.0 }));
            if let Some(d) = &over {
                d.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            }
            if over.is_some() && super::glass::on() {
                let mut m = Matrix3x2::default();
                self.rt.GetTransform(&mut m);
                let k = self.px;
                self.grounds.push(Ground { x: (x * m.m11 + m.m31) * k, y: (y * m.m22 + m.m32) * k, w: w * m.m11 * k, h: h * m.m22 * k, r: corner(w, h, r) * m.m11 * k });
            }
        }
    }

    /// A panel that grows out of a screen's edge, or out of a bar there: the background and a hairline, flat at `edge` and
    /// with `r`'s corners on the other side.
    pub fn hanging(&mut self, p: R, edge: super::config::Edge, r: f32) {
        use super::config::Edge;
        const PAST: f32 = 40.0;
        let k = corner(p.w, p.h, r);
        let b = match edge {
            Edge::Top => R::new(p.x, p.y - PAST, p.w, p.h + PAST),
            Edge::Bottom => R::new(p.x, p.y, p.w, p.h + PAST),
            Edge::Left => R::new(p.x - PAST, p.y, p.w + PAST, p.h),
            Edge::Right => R::new(p.x, p.y, p.w + PAST, p.h),
        };
        self.push_clip(p);
        self.with_shape(Shape::Exact, |c| {
            c.ground(b.x, b.y, b.w, b.h, k);
            c.rrect_line(b.x, b.y, b.w, b.h, k, theme::border(), 1.0);
        });
        self.pop_clip();
    }

    /// The corners a bar gives the screen below it, `r` each, and the hairline along the bar's inner side and around them.
    /// `len`: the bar's length; `at`: from (along the bar, in from the screen's edge) to a point; `thick`: how far in the
    /// bar reaches.
    pub fn screen_corners(&mut self, len: f32, thick: f32, r: f32, at: impl Fn(f32, f32) -> (f32, f32)) {
        const STEPS: usize = 16;
        // From the bar's side to its inner line, around the middle of the corner's circle.
        let arc = |k: f32, far: bool| -> Vec<(f32, f32)> {
            (0..=STEPS)
                .map(|i| {
                    let a = std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
                    let (u, v) = (r - k * a.cos(), thick + r - k * a.sin());
                    at(if far { len - u } else { u }, v)
                })
                .collect()
        };
        let col = theme::solid().alpha(solidity(GLASS.load(std::sync::atomic::Ordering::Relaxed), super::glass::on()));
        for far in [false, true] {
            let mut p = arc(r, far);
            p.push(at(if far { len } else { 0.0 }, thick));
            self.polygon(&p, col);
        }
        let mut line = arc(r + 0.5, false);
        line.extend(arc(r + 0.5, true).into_iter().rev());
        self.polyline(&line, theme::border(), 1.0);
    }

    fn polygon(&mut self, p: &[(f32, f32)], c: Color) {
        let Some(&(x, y)) = p.first() else { return };
        let _ = || -> windows::core::Result<()> {
            unsafe {
                let g = res().d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                s.BeginFigure(Vector2 { x, y }, D2D1_FIGURE_BEGIN_FILLED);
                s.AddLines(&p[1..].iter().map(|p| Vector2 { x: p.0, y: p.1 }).collect::<Vec<_>>());
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.Close()?;
                self.brush.SetColor(&c.d2d());
                self.rt.FillGeometry(&g, self.brush, None);
            }
            Ok(())
        }();
    }

    fn panel_bare(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        self.ground(x, y, w, h, r);
        self.with_clip(x, y, w, h, r, 1.0, |c| c.rect(x, y, w, 1.0, theme::hilite()));
        self.rrect_line(x, y, w, h, r, theme::border(), 1.0);
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, t: &Text) {
        if s.is_empty() || w <= 0.0 {
            return;
        }
        let Some(l) = layout(s, t, w, h) else { return };
        unsafe {
            self.rt.DrawTextLayout(Vector2 { x, y }, &l, self.paint(t.color), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    /// The colour behind text that a search found.
    fn mark(&mut self, r: R) {
        self.rrect(r.x - 1.0, r.y, r.w + 2.0, r.h, 3.0, theme::accent().alpha(0.32));
    }

    /// One line of text with parts of it marked (start and length in UTF-16 units).
    pub fn text_marked(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, t: &Text, marks: &[(u32, u32)]) {
        if !marks.is_empty() && w > 0.0 {
            if let Some(l) = layout(s, t, w, h) {
                self.push_clip(R::new(x, y, w, h));
                for r in places(&l, marks) {
                    self.mark(R::new(x + r.x, y + r.y, r.w, r.h));
                }
                self.pop_clip();
            }
        }
        self.text(s, x, y, w, h, t);
    }

    /// A laid out text with its corner at `(x, y)`.
    pub fn block(&mut self, b: &Block, x: f32, y: f32, c: Color) {
        for r in &b.marks {
            self.mark(R::new(x + r.x, y + r.y, r.w, r.h));
        }
        unsafe { self.rt.DrawTextLayout(Vector2 { x, y }, &b.layout, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_NONE) };
    }

    /// An icon from [`icon`], `size` DIPs square, centred on `(cx, cy)`.
    pub fn icon(&mut self, id: &'static str, cx: f32, cy: f32, size: f32, c: Color, stroke: f32) {
        let s = size / 24.0;
        unsafe {
            let mut before = Matrix3x2::default();
            self.rt.GetTransform(&mut before);
            let m = Matrix3x2 { m11: s, m12: 0.0, m21: 0.0, m22: s, m31: cx - size / 2.0, m32: cy - size / 2.0 } * before;
            self.rt.SetTransform(&m);
            for (g, filled) in icon_geometry(id) {
                if filled {
                    self.rt.FillGeometry(&g, self.paint(c), None::<&ID2D1Brush>);
                } else {
                    self.rt.DrawGeometry(&g, self.paint(c), stroke / s, &res().round);
                }
            }
            self.rt.SetTransform(&before);
        }
    }

    /// The picture of a window, a file or a tray icon, `size` DIPs square at `(x, y)`.
    pub fn picture(&mut self, p: &Picture, x: f32, y: f32, size: f32, opacity: f32) {
        let rt = self.rt;
        let made = || unsafe {
            match p.handle() {
                Handle::Icon(h) => bitmap_from_icon(rt, h),
                Handle::Bitmap(h) => bitmap_from_hbitmap(rt, h),
            }
        };
        let Some(b) = self.bitmaps.get(Of::Picture(p.id()), || Some(p.trace()), made) else { return };
        unsafe { self.rt.DrawBitmap(&b, Some(&rf(x, y, size, size)), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
    }

    /// The bitmap of a decoded picture, kept after the first time.
    fn bitmap_of(&mut self, img: &crate::sys::image::Image) -> Option<ID2D1Bitmap> {
        let rt = self.rt;
        self.bitmaps.get(Of::Image(img.id), || None, || {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            unsafe { rt.CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.px.as_ptr() as *const _), img.w * 4, &props) }.ok()
        })
    }

    /// A decoded picture in `r`, with rounded corners of `radius` (0: square).
    pub fn image(&mut self, img: &crate::sys::image::Image, r: R, radius: f32, opacity: f32) {
        let Some(b) = self.bitmap_of(img) else { return };
        // Cover: crop the picture to the box's shape.
        let (iw, ih) = (img.w as f32, img.h as f32);
        let k = (r.w / iw).max(r.h / ih);
        let (sw, sh) = (r.w / k, r.h / k);
        let src = rf((iw - sw) / 2.0, (ih - sh) / 2.0, sw, sh);
        let draw = |c: &mut Canvas| unsafe { c.rt.DrawBitmap(&b, Some(&rf(r.x, r.y, r.w, r.h)), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src)) };
        if radius > 0.0 {
            self.with_clip(r.x, r.y, r.w, r.h, radius, 1.0, draw);
        } else {
            draw(self);
        }
    }

    /// Text in a font of its own (a theme's, on its card), one line, centred on `cy`.
    pub fn text_in(&mut self, family: &str, s: &str, x: f32, cy: f32, w: f32, size: f32, weight: i32, col: Color) {
        let r = res();
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(f) = r.dw.CreateTextFormat(&HSTRING::from(family), home(&r.own, family).as_ref(), DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from("en-us")) else { return };
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(l) = r.dw.CreateTextLayout(&wide, &f, w, size * 2.0) {
                self.rt.DrawTextLayout(Vector2 { x, y: cy - size }, &l, self.paint(col), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    /// A key cap (`Esc`, `↵`) with its left edge at `x`, centred on `cy`. Returns its width.
    pub fn kbd(&mut self, label: &str, x: f32, cy: f32) -> f32 {
        let t = Text::new(11.0, theme::muted()).mono().center();
        let w = (measure(label, &t) + 10.0).max(20.0);
        self.rrect(x, cy - 10.0, w, 20.0, 5.0, theme::fill());
        self.rrect_line(x, cy - 10.0, w, 20.0, 5.0, theme::border(), 1.0);
        self.text(label, x, cy - 10.0, w, 20.0, &t);
        w
    }

    /// An empty rounded tile, tinted with the accent. Returns the colour for what goes on it.
    fn tinted_tile(&mut self, r: R, radius: f32) -> Color {
        let c = theme::accent();
        self.rrect(r.x, r.y, r.w, r.h, radius, c.alpha(0.24));
        self.rrect_line(r.x, r.y, r.w, r.h, radius, c.alpha(0.34), 1.0);
        // Any colour can be the accent: it goes towards the text's until it can be read.
        c.lerp(theme::text(), 0.3)
    }

    /// A tinted tile with one of our own icons.
    pub fn icon_tile(&mut self, id: &'static str, r: R, radius: f32) {
        let c = self.tinted_tile(r, radius);
        self.icon(id, r.cx(), r.cy(), r.h * 0.56, c, 1.8);
    }

    /// An app's logo as a tile. One that is only a shape goes on a tinted tile, in its colour; so does a tiny one (a tray
    /// icon's 16 pixels), which would be a blur at the whole size.
    pub fn logo_tile(&mut self, img: &crate::sys::image::Image, r: R, radius: f32) {
        if !img.symbol && img.w.max(img.h) >= 32 {
            // One with a shape of its own is shown whole; a full square is rounded, never so far that it cuts into the logo.
            let round = if img.shaped() { 0.0 } else { corner(r.w, r.h, radius).min(r.w * LOGO_CORNER) };
            return self.with_shape(Shape::Exact, |c| c.image(img, r, round, 1.0));
        }
        let c = self.tinted_tile(r, radius);
        let inner = r.inset(r.h * 0.25);
        if !img.symbol {
            return self.image(img, inner, 0.0, 1.0);
        }
        let Some(b) = self.bitmap_of(img) else { return };
        unsafe {
            // Direct2D takes a mask only with its own smoothing off; the shape's edges are in the mask.
            let before = self.rt.GetAntialiasMode();
            self.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            self.rt.FillOpacityMask(&b, self.paint(c), D2D1_OPACITY_MASK_CONTENT_GRAPHICS, Some(&rf(inner.x, inner.y, inner.w, inner.h)), None);
            self.rt.SetAntialiasMode(before);
        }
    }

    /// The logo of the company behind an AI plan, `size` square; the first letter of one Hull has no logo of.
    pub fn company(&mut self, name: &str, cx: f32, cy: f32, size: f32) {
        match name {
            "Claude" => self.icon(icon::CLAUDE, cx, cy, size, hex(0xd97757, 1.0), 0.0),
            "Codex" => self.icon(icon::OPENAI, cx, cy, size, theme::text(), 0.0),
            "Gemini" => self.icon(icon::GEMINI, cx, cy, size, hex(0x6f9df7, 1.0), 0.0),
            _ if name.eq_ignore_ascii_case("opencode") => self.icon(icon::OPENCODE, cx, cy, size, theme::text(), 0.0),
            _ => self.letter_tile(name, R::new(cx - size / 2.0, cy - size / 2.0, size, size), size * 0.28),
        }
    }

    /// A tinted tile with a name's first letter.
    pub fn letter_tile(&mut self, name: &str, r: R, radius: f32) {
        let c = self.tinted_tile(r, radius);
        let letter: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
        self.text(&letter, r.x, r.y, r.w, r.h, &Text::new(r.h * 0.42, c).w(600).center());
    }

    /// Clips what follows to a rectangle until `pop_clip`.
    pub fn push_clip(&mut self, r: R) {
        unsafe { self.rt.PushAxisAlignedClip(&rf(r.x, r.y, r.w, r.h), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn pop_clip(&mut self) {
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    /// A brush that runs from `(x0, y0)` to `(x1, y1)` through `stops` (offset 0..1, colour).
    fn gradient(&self, x0: f32, y0: f32, x1: f32, y1: f32, stops: &[(f32, Color)]) -> Option<ID2D1LinearGradientBrush> {
        let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(o, c)| D2D1_GRADIENT_STOP { position: *o, color: c.d2d() }).collect();
        unsafe {
            let coll = self.rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { x: x0, y: y0 }, endPoint: Vector2 { x: x1, y: y1 } };
            self.rt.CreateLinearGradientBrush(&props, None, &coll).ok()
        }
    }

    /// Part of a circle, from the top on and with the clock: `part` of it, 0 to 1.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, part: f32, c: Color, width: f32) {
        let part = part.clamp(0.0, 1.0);
        if part > 0.995 {
            return self.circle_line(cx, cy, r, c, width);
        }
        if part < 0.005 {
            return;
        }
        let a = part * std::f32::consts::TAU;
        let draw = || -> windows::core::Result<()> {
            unsafe {
                let g = res().d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                s.BeginFigure(Vector2 { x: cx, y: cy - r }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: Vector2 { x: cx + r * a.sin(), y: cy - r * a.cos() },
                    size: D2D_SIZE_F { width: r, height: r },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if part > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.Close()?;
                self.brush.SetColor(&c.d2d());
                self.rt.DrawGeometry(&g, self.brush, width, &res().round);
            }
            Ok(())
        };
        let _ = draw();
    }

    /// Lines from point to point with round ends, each place painted once.
    pub fn polyline(&mut self, p: &[(f32, f32)], c: Color, width: f32) {
        let Some(&(x, y)) = p.first() else { return };
        if p.len() < 2 {
            return self.circle(x, y, width / 2.0, c);
        }
        let draw = || -> windows::core::Result<()> {
            unsafe {
                let g = res().d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                s.BeginFigure(Vector2 { x, y }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddLines(&p[1..].iter().map(|p| Vector2 { x: p.0, y: p.1 }).collect::<Vec<_>>());
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.Close()?;
                self.brush.SetColor(&c.d2d());
                self.rt.DrawGeometry(&g, self.brush, width, &res().round);
            }
            Ok(())
        };
        let _ = draw();
    }

    /// How full something is, as a ring.
    pub fn gauge(&mut self, cx: f32, cy: f32, r: f32, part: f32, c: Color, width: f32) {
        let out = r + width / 2.0;
        self.knob(cx, cy, out, theme::fill_sel().alpha(1.8), Some(width));
        self.knob_arc(cx, cy, out, r, part, c, width);
    }

    /// The last readings of something, 0 to 1 each, as a row of thin bars; the newest at the right.
    pub fn bars(&mut self, r: R, values: &[f32], c: Color) {
        const STEP: f32 = 3.0;
        let n = (r.w / STEP) as usize;
        let from = values.len().saturating_sub(n);
        for i in 0..n {
            // Where there is no reading yet, the ground line alone.
            let v = (i + values.len()).checked_sub(n).and_then(|k| values.get(k.max(from))).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            let h = (v * r.h).max(1.5);
            self.rrect(r.right() - (n - i) as f32 * STEP, r.bottom() - h, 2.0, h, 1.0, if v > 0.0 { c } else { c.alpha(0.35) });
        }
    }

    /// A rounded rectangle filled with a top-to-bottom gradient.
    pub fn rrect_vgrad(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, stops: &[(f32, Color)]) {
        let Some(b) = self.gradient(x, y, x, y + h, stops) else { return };
        let r = corner(w, h, r);
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        unsafe { self.rt.FillRoundedRectangle(&rr, &b) };
    }

    /// The same from left to right.
    pub fn rrect_hgrad(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, stops: &[(f32, Color)]) {
        let Some(b) = self.gradient(x, y, x + w, y, stops) else { return };
        let r = corner(w, h, r);
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        unsafe { self.rt.FillRoundedRectangle(&rr, &b) };
    }

    /// Hull's logo, "Keel", in `col`: the picture rendered from assets/icon.html, recoloured; drawn with shapes if that
    /// picture cannot be decoded.
    pub fn keel(&mut self, r: R, col: Color) {
        // The picture has corners of its own: it is drawn a little larger and cut to the theme's.
        const GROW: f32 = 1.15;
        let (mut dx, mut dy) = (96.0f32, 96.0f32);
        unsafe { self.rt.GetDpi(&mut dx, &mut dy) };
        let px = (r.w * GROW * dx / 96.0).round().max(8.0) as u32;
        let Some(img) = keel_picture(col, px) else {
            self.keel_shapes(r, col);
            return;
        };
        let rad = r.w * LOGO_CORNER;
        let g = r.w * (GROW - 1.0) / 2.0;
        self.with_clip(r.x, r.y, r.w, r.h, rad, 1.0, |c| {
            c.rect(r.x, r.y, r.w, r.h, hex(0x0f0f14, 1.0));
            c.image(&img, R::new(r.x - g, r.y - g, r.w + g * 2.0, r.h + g * 2.0), 0.0, 1.0);
        });
        self.rrect_line(r.x, r.y, r.w, r.h, rad, hex(0xffffff, 0.08), (r.w * 0.02).min(1.0));
    }

    /// The logo drawn with shapes (same proportions as assets/icon.html).
    fn keel_shapes(&mut self, r: R, col: Color) {
        let s = r.w;
        let (x, y) = (r.x, r.y);
        let white = hex(0xffffff, 1.0);
        let black = hex(0x000000, 1.0);
        let rad = s * 0.225;
        // The tile, tinted a little towards the colour at the top.
        self.rrect_vgrad(x, y, s, s, rad, &[(0.0, hex(0x1b1b22, 1.0).lerp(col, 0.16)), (0.55, hex(0x0f0f14, 1.0)), (1.0, hex(0x08080b, 1.0))]);
        self.with_clip(x, y, s, s, rad, 1.0, |c| {
            // Light from the water line, and a glow under the hull.
            if let Some(b) = c.gradient(x, y + s * 0.7, x, y + s, &[(0.0, col.alpha(0.0)), (1.0, col.alpha(0.22))]) {
                unsafe { c.rt.FillRectangle(&rf(x, y + s * 0.7, s, s * 0.3), &b) };
            }
            for i in 0..8 {
                let t = i as f32 / 8.0;
                c.circle(x + s * 0.5, y + s * 0.5, s * (0.36 + t * 0.12), col.alpha(0.05 * (1.0 - t)));
            }
            // The hull: exactly half a circle, 64% of the tile across.
            let (cx, top, hr) = (x + s * 0.5, y + s * 0.36, s * 0.32);
            unsafe {
                if let (Ok(geo), Some(b)) = (
                    res().d2d.CreatePathGeometry(),
                    c.gradient(x, top, x, top + hr, &[(0.0, col.lerp(white, 0.45)), (0.45, col), (1.0, col.lerp(black, 0.4))]),
                ) {
                    if let Ok(sink) = geo.Open() {
                        sink.BeginFigure(Vector2 { x: cx - hr, y: top }, D2D1_FIGURE_BEGIN_FILLED);
                        sink.AddLine(Vector2 { x: cx + hr, y: top });
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 { x: cx - hr, y: top },
                            size: D2D_SIZE_F { width: hr, height: hr },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        let _ = sink.Close();
                        c.rt.FillGeometry(&geo, &b, None);
                    }
                }
            }
            // A lit rim along its top edge.
            c.rect(cx - hr, top, hr * 2.0, (s * 0.014).max(0.5), white.alpha(0.45));
            // The deck, with its shadow.
            c.rrect(x + s * 0.12, y + s * 0.29 + s * 0.015, s * 0.76, s * 0.07, s * 0.035, black.alpha(0.35));
            c.rrect_vgrad(x + s * 0.12, y + s * 0.29, s * 0.76, s * 0.07, s * 0.035, &[(0.0, hex(0xf6f6f9, 1.0)), (1.0, hex(0xc8c9d4, 1.0))]);
            // Sheen.
            if let Some(b) = c.gradient(x, y, x + s * 0.6, y + s * 0.6, &[(0.0, white.alpha(0.08)), (1.0, white.alpha(0.0))]) {
                unsafe { c.rt.FillRectangle(&rf(x, y, s, s), &b) };
            }
        });
        self.rrect_line(x + 0.5, y + 0.5, s - 1.0, s - 1.0, rad, white.alpha(0.07), 1.0);
    }

    /// Hull's logo in the settings' icon colour, with room for its shadow.
    pub fn app_mark(&mut self, r: R) {
        self.shadow(r.x, r.y, r.w, r.h, r.w * LOGO_CORNER, 0.35);
        self.keel(r, theme::icon());
    }

    /// Draws `f` clipped to a rounded rectangle, at `opacity`.
    pub fn with_clip(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, opacity: f32, f: impl FnOnce(&mut Canvas)) {
        let r = corner(w, h, r);
        // A plain rectangle needs no layer, which is a picture of its own.
        if r <= 0.0 && opacity >= 1.0 {
            self.push_clip(R::new(x, y, w, h));
            f(self);
            return self.pop_clip();
        }
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        match unsafe { res().d2d.CreateRoundedRectangleGeometry(&rr) }.ok().and_then(|g| g.cast::<ID2D1Geometry>().ok()) {
            Some(geo) => self.with_mask(geo, Some(R::new(x, y, w, h)), opacity, f),
            None => f(self),
        }
    }

    /// Draws `f` inside a shape only. `bounds`: the room it takes (None: everywhere), which is how big the layer gets.
    fn with_mask(&mut self, geo: ID2D1Geometry, bounds: Option<R>, opacity: f32, f: impl FnOnce(&mut Canvas)) {
        // A layer of its own: clips nest (the logo inside a scrolled page), and one layer cannot be pushed twice.
        let Some(layer) = (unsafe { self.rt.CreateLayer(None) }).ok().or_else(|| self.layer.clone()) else {
            f(self);
            return;
        };
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: bounds.map_or(D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 }, |b| rf(b.x, b.y, b.w, b.h)),
            geometricMask: std::mem::ManuallyDrop::new(Some(geo)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe { self.rt.PushLayer(&params, &layer) };
        f(self);
        unsafe { self.rt.PopLayer() };
        let mut params = params;
        unsafe { std::mem::ManuallyDrop::drop(&mut params.geometricMask) };
    }

    /// Draws `f` scaled by `s` around `(ox, oy)`, moved by `(dx, dy)`.
    /// Draws `f` turned by `deg` degrees (clockwise) around (`ox`, `oy`).
    pub fn with_rotation(&mut self, deg: f32, ox: f32, oy: f32, f: impl FnOnce(&mut Canvas)) {
        let (s, c) = deg.to_radians().sin_cos();
        let mut before = Matrix3x2::default();
        unsafe { self.rt.GetTransform(&mut before) };
        let m = Matrix3x2 { m11: c, m12: s, m21: -s, m22: c, m31: ox - c * ox + s * oy, m32: oy - s * ox - c * oy } * before;
        unsafe { self.rt.SetTransform(&m) };
        f(self);
        unsafe { self.rt.SetTransform(&before) };
    }

    pub fn with_transform(&mut self, s: f32, ox: f32, oy: f32, dx: f32, dy: f32, f: impl FnOnce(&mut Canvas)) {
        let mut before = Matrix3x2::default();
        unsafe { self.rt.GetTransform(&mut before) };
        let m = Matrix3x2 { m11: s, m12: 0.0, m21: 0.0, m22: s, m31: ox - ox * s + dx, m32: oy - oy * s + dy } * before;
        unsafe { self.rt.SetTransform(&m) };
        f(self);
        unsafe { self.rt.SetTransform(&before) };
    }
}

unsafe fn bitmap_from_icon(rt: &ID2D1DCRenderTarget, h: HICON) -> Option<ID2D1Bitmap> {
    unsafe {
        let wic = &res().wic;
        let src = wic.CreateBitmapFromHICON(h).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        rt.CreateBitmapFromWicBitmap(&conv, None).ok()
    }
}

unsafe fn bitmap_from_hbitmap(rt: &ID2D1DCRenderTarget, h: HBITMAP) -> Option<ID2D1Bitmap> {
    unsafe {
        let wic = &res().wic;
        // The shell's image factory hands back straight (not premultiplied) alpha: read as premultiplied, edges fringe.
        let src = wic.CreateBitmapFromHBITMAP(h, HPALETTE::default(), WICBitmapUseAlpha).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        rt.CreateBitmapFromWicBitmap(&conv, None).ok()
    }
}

// --------------------------------------------------------------------------------------------------------------- windows

/// A layered pop-up of ours: no taskbar button, not in Alt+Tab, painted with [`Surface`].
pub fn layered_popup(class: windows::core::PCWSTR, ex: WINDOW_EX_STYLE) -> HWND {
    super::gdi::popup(class, WS_EX_LAYERED | ex)
}

/// Shows a layered window without moving it in front of the one being used (`activate`: give it the keyboard).
/// WM_NCHITTEST for a window that is a panel with `m` DIPs of shadow around it: the shadow is not the panel, so a click on
/// it goes to what is under it (the dock, the bar), which a panel open close by would otherwise cover.
pub fn panel_hit(hwnd: HWND, lparam: windows::Win32::Foundation::LPARAM, m: f32) -> windows::Win32::Foundation::LRESULT {
    let (x, y) = crate::util::lparam_point(lparam);
    let r = super::gdi::window_rect(hwnd);
    let m = super::gdi::px(hwnd, m as i32);
    let inside = x >= r.left + m && x < r.right - m && y >= r.top + m && y < r.bottom - m;
    // HTCLIENT, HTTRANSPARENT.
    windows::Win32::Foundation::LRESULT(if inside { 1 } else { -1 })
}

pub fn show(hwnd: HWND, topmost: bool, activate: bool) {
    unsafe {
        let after = if topmost { HWND_TOPMOST } else { HWND_TOP };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | if activate { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOACTIVATE };
        let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags);
        if activate {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hull_carries_its_font() {
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
        let own = own_fonts(&dw).unwrap();
        // One family, every weight a face of it.
        assert_eq!(unsafe { own.GetFontFamilyCount() }, 1);
        let (mut i, mut e) = (0u32, windows::core::BOOL(0));
        unsafe { own.FindFamilyName(&HSTRING::from(OWN_MONO), &mut i, &mut e).unwrap() };
        assert!(e.as_bool());
        let family = unsafe { own.GetFontFamily(i).unwrap() };
        let real = (0..unsafe { family.GetFontCount() }).filter(|&f| unsafe { family.GetFont(f).unwrap().GetSimulations() } == DWRITE_FONT_SIMULATIONS_NONE).count();
        assert_eq!(real, OWN_FILES.len());
        // Only it is looked for there.
        let own = Some(own);
        assert!(home(&own, "jetbrains mono").is_some());
        assert!(home(&own, "Segoe UI").is_none());
    }

    #[test]
    fn tokens() {
        let t: Vec<String> = tokenize("M2.5 9a14 14 0 0 1 19 0M-1.5.5").map(|t| format!("{t:?}")).collect();
        assert_eq!(t.len(), 14);
        assert!(t[t.len() - 1].contains("0.5"));
    }

    #[test]
    fn three_shapes_are_three() {
        let all = [Shape::Sharp, Shape::Soft, Shape::Round];
        let of = |w, h, r| all.map(|s| s.corner(w, h, r));
        let apart = |v: [f32; 3]| v[1] - v[0] > 2.0 && v[2] - v[1] > 2.0;
        // A pop-up, a switch, a button, a field, a panel, a tile of the control centre.
        for (w, h, r) in [(220.0, 44.0, 22.0), (42.0, 24.0, 12.0), (90.0, 30.0, 9.0), (230.0, 32.0, 9.0), (360.0, 500.0, 16.0), (150.0, 52.0, 14.0)] {
            assert!(apart(of(w, h, r)), "{w} by {h}: {:?}", of(w, h, r));
        }
        assert!(apart(all.map(|s| s.knob(26.0))));
        // Never more than half, never less than nothing, and a line stays round unless it is to be sharp.
        for s in all {
            for (w, h) in [(300.0, 6.0), (20.0, 20.0), (57.0, 58.0), (400.0, 56.0), (0.0, 10.0)] {
                for r in [0.0, 3.0, 9.0, 30.0] {
                    let c = s.corner(w, h, r);
                    assert!((0.0..=w.min(h) / 2.0 + 0.001).contains(&c), "{s:?} {w} {h} {r}: {c}");
                }
            }
        }
        assert_eq!(of(100.0, 4.0, 2.0), [1.0, 2.0, 2.0]);
        // The colour picker's glass is a circle in each; an app's picture never becomes one.
        assert_eq!(of(120.0, 120.0, 60.0), [60.0; 3]);
        assert!(Shape::Round.corner(42.0, 42.0, 10.0) < 21.0);
    }

    #[test]
    fn a_part_of_the_way_around_a_square() {
        let end = |part| *square_part(10.0, 4.0, part).last().unwrap();
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05;
        assert!(near(end(0.25), (10.0, 0.0)) && near(end(0.5), (0.0, 10.0)) && near(end(0.75), (-10.0, 0.0)) && near(end(1.0), (0.0, -10.0)));
    }

    #[test]
    fn fill_split() {
        assert_eq!(split_fill("F:M1 1z"), vec![(true, "M1 1z")]);
        assert_eq!(split_fill("M1 1 F:M2 2z"), vec![(false, "M1 1 "), (true, "M2 2z")]);
    }

    #[test]
    fn colour() {
        let c = hex(0x7c8cff, 1.0);
        assert!((c.0 - 124.0 / 255.0).abs() < 1e-6);
        assert_eq!(theme::CLEAR.lerp(theme::BLACK, 1.0), theme::BLACK);
    }

    #[test]
    fn copies_go_with_their_pictures_and_when_unused() {
        use windows::Win32::UI::WindowsAndMessaging::HICON;
        let lent = || Picture::lent(HICON::default());
        let mut c = Copies::<u32>::default();
        let (kept, gone) = (lent(), lent());
        for (p, v) in [(&kept, 1), (&gone, 2)] {
            assert_eq!(c.get(Of::Picture(p.id()), || Some(p.trace()), || Some(v)), Some(v));
        }
        assert_eq!(c.get(Of::Image(kept.id()), || None, || Some(3)), Some(3), "a picture and an image with one number");
        drop(gone);
        c.drawn();
        assert_eq!(c.all.len(), 2, "its window closed: the copy went with the picture");
        // An icon that changes with every drawing leaves one copy, not one for each.
        for i in 0..1000 {
            let p = lent();
            c.get(Of::Picture(p.id()), || Some(p.trace()), || Some(i));
            c.get(Of::Picture(kept.id()), || None, || unreachable!());
            c.drawn();
        }
        // The image was not shown for long.
        c.drawn();
        assert_eq!(c.all.len(), 1);
    }
}
