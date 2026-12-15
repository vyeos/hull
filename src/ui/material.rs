//! What the dock, the bar and every panel are made of: Mica (the wallpaper's colours), Mica Alt (more of them), Acrylic
//! (what is behind, blurred) or Solid.
//!
//! The blur is Windows' own, done by its compositor: the blurred wallpaper and the blurred background its own materials are
//! made from, with the theme's background over them the way Windows does it (the background's lightness, the picture's
//! colour), so text reads over anything. Windows' ready-made setting (`DWMWA_SYSTEMBACKDROP_TYPE`) is not used: it takes
//! no layered windows, only its own two corner sizes, and turns grey under a window that is not the active one.
//!
//! A composition drawn into a layered window covers that window's picture, so each panel has a sheet: a window of the same
//! size right under it, that lets every click through and has a pane for every shape the panel draws on. It follows the
//! panel by itself (shown, hidden, moved in the stack, destroyed). With Solid there are no sheets at all.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBackdropBrush, CompositionBrush, CompositionEffectSourceParameter, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::{COLORREF, E_BOUNDS, E_INVALIDARG, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, GUID, HSTRING, Interface, PCWSTR, Result, h, implement};
use windows_numerics::{Vector2, Vector3};

use super::gdi;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Material {
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

pub const ALL: [Material; 4] = [Material::Mica, Material::MicaAlt, Material::Acrylic, Material::Solid];

impl Material {
    /// As the settings file says it.
    pub fn id(self) -> &'static str {
        match self {
            Material::Mica => "mica",
            Material::MicaAlt => "mica-alt",
            Material::Acrylic => "acrylic",
            Material::Solid => "solid",
        }
    }

    /// From its name, or from the number older settings have (how solid the bars were, in percent). Pure.
    pub fn parse(s: &str) -> Option<Material> {
        if let Ok(n) = s.parse::<u32>() {
            return Some(match n {
                0..=80 => Material::Acrylic,
                81..=99 => Material::Mica,
                _ => Material::Solid,
            });
        }
        let s = s.to_lowercase().replace([' ', '_'], "-");
        ALL.into_iter().find(|m| m.id() == s)
    }

    /// How much of the lightness, then of the colour, is the theme's own. Windows' own measures, but for Acrylic, whose
    /// colour comes through a little more.
    fn measures(self) -> (f32, f32) {
        match self {
            Material::Mica => (1.0, 0.8),
            Material::MicaAlt => (1.0, 0.0),
            _ => (0.93, 0.4),
        }
    }
}

/// Windows lets windows be see-through now (its own switch is on, no energy saver).
static ALLOWED: AtomicBool = AtomicBool::new(true);
/// Nothing is drawn under the panels: screenshot mode, whose pictures are Hull's own drawing.
static PLAIN: AtomicBool = AtomicBool::new(false);

pub fn plain(on: bool) {
    PLAIN.store(on, Ordering::Relaxed);
}

/// What panels are made of now, for the material asked for.
pub fn in_use(m: Material) -> Material {
    if ALLOWED.load(Ordering::Relaxed) && !PLAIN.load(Ordering::Relaxed) { m } else { Material::Solid }
}

/// Windows' own settings may have changed; says whether what can be used did.
pub fn look_again() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut p = SYSTEM_POWER_STATUS::default();
    let saver = unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.SystemStatusFlag == 1;
    let see_through = crate::util::reg_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency").unwrap_or(1) != 0;
    let now = see_through && !saver;
    ALLOWED.swap(now, Ordering::Relaxed) != now
}

/// One shape a panel is drawn on, in pixels: (x, y, w, h), its corner, and the part of it that shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    pub at: [f32; 4],
    pub corner: f32,
    pub within: Option<[f32; 4]>,
}

// ---------------------------------------------------------------------------------------------------------- effects

/// One step of what is done to the picture: a Direct2D effect by its ID, as Windows' compositor takes it.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Step {
    id: GUID,
    values: Vec<Value>,
    from: Vec<IGraphicsEffectSource>,
}

enum Value {
    Mode(u32),
    Colour([f32; 4]),
}

impl IGraphicsEffect_Impl for Step_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}
impl IGraphicsEffectSource_Impl for Step_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Step_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.values.len() as u32)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        match self.values.get(i as usize).ok_or(Error::from(E_BOUNDS))? {
            Value::Mode(m) => PropertyValue::CreateUInt32(*m),
            Value::Colour(c) => PropertyValue::CreateSingleArray(c),
        }?
        .cast()
    }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> {
        self.from.get(i as usize).cloned().ok_or(E_BOUNDS.into())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.from.len() as u32)
    }
}

const FLOOD: GUID = GUID::from_u128(0x61c23c20_ae69_4d8e_94cf_50078df638f2);
const BLEND: GUID = GUID::from_u128(0x81c5b77b_13f8_4cdd_ad20_c890547ac65d);
/// Direct2D's blend modes "colour" and "luminosity", which Windows' compositor has the other way round.
const TAKE_LIGHTNESS: u32 = 22;
const TAKE_COLOUR: u32 = 23;

fn step(id: GUID, values: Vec<Value>, from: Vec<IGraphicsEffectSource>) -> Result<IGraphicsEffectSource> {
    let e: IGraphicsEffect = Step { id, values, from }.into();
    e.cast()
}

fn flood(c: [f32; 3], a: f32) -> Result<IGraphicsEffectSource> {
    step(FLOOD, vec![Value::Colour([c[0] * a, c[1] * a, c[2] * a, a])], Vec::new())
}

// --------------------------------------------------------------------------------------------------------- compositor

struct Maker {
    comp: Compositor,
    /// Keeps the queue the compositor works from, which this thread's message loop runs.
    _queue: DispatcherQueueController,
    /// The paint in use and the blur in it.
    brushes: RefCell<HashMap<(Material, u32), (CompositionBrush, CompositionBackdropBrush)>>,
}

thread_local! {
    static MAKER: RefCell<Option<Option<&'static Maker>>> = const { RefCell::new(None) };
    /// Each panel's sheet.
    static SHEETS: RefCell<HashMap<isize, isize>> = RefCell::new(HashMap::new());
}

/// Made when the first see-through panel shows; None where Windows has none of this (before Windows 11).
fn maker() -> Option<&'static Maker> {
    MAKER.with(|m| {
        *m.borrow_mut().get_or_insert_with(|| {
            let make = || -> Result<Maker> {
                let opts = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
                let queue = unsafe { CreateDispatcherQueueController(opts) }?;
                let comp = Compositor::new()?;
                // Windows 11's: asked for now, so that without it everything is solid rather than half of it.
                comp.TryCreateBlurredWallpaperBackdropBrush()?;
                // Only Hull's own windows, and only this.
                unsafe { SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_cloak), std::process::id(), 0, WINEVENT_OUTOFCONTEXT) };
                Ok(Maker { comp, _queue: queue, brushes: RefCell::new(HashMap::new()) })
            };
            match make() {
                // Lives as long as the program, which has one drawing thread.
                Ok(m) => Some(&*Box::leak(Box::new(m))),
                Err(e) => {
                    crate::log!("materials: not available ({e}); panels are solid");
                    ALLOWED.store(false, Ordering::Relaxed);
                    None
                }
            }
        })
    })
}

impl Maker {
    /// What a pane is painted with: the blur, with the background's lightness and some of its colour. One for all panes.
    fn brush(&self, m: Material, bg: u32) -> Result<CompositionBrush> {
        if let Some(b) = self.brushes.borrow().get(&(m, bg)) {
            return Ok(b.0.clone());
        }
        let blur: CompositionBackdropBrush = if m == Material::Acrylic { self.comp.CreateHostBackdropBrush()? } else { self.comp.TryCreateBlurredWallpaperBackdropBrush()? };
        let c = [16, 8, 0].map(|s| ((bg >> s) & 255) as f32 / 255.0);
        let (lightness, colour) = m.measures();
        let behind: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(h!("behind"))?.cast()?;
        let mut e = step(BLEND, vec![Value::Mode(TAKE_LIGHTNESS)], vec![behind, flood(c, lightness)?])?;
        if colour > 0.0 {
            e = step(BLEND, vec![Value::Mode(TAKE_COLOUR)], vec![e, flood(c, colour)?])?;
        }
        let b = self.comp.CreateEffectFactory(&e.cast::<IGraphicsEffect>()?)?.CreateBrush()?;
        b.SetSourceParameter(h!("behind"), &blur)?;
        let b: CompositionBrush = b.cast()?;
        // One theme at a time: the colour picker goes through many.
        let mut all = self.brushes.borrow_mut();
        all.clear();
        all.insert((m, bg), (b.clone(), blur));
        Ok(b)
    }
}

struct Pane {
    /// Cuts the pane to the part of it that shows.
    frame: ContainerVisual,
    v: SpriteVisual,
    geo: CompositionRoundedRectangleGeometry,
    shape: Option<Shape>,
}

/// The sheet under a panel.
pub struct Sheet {
    hwnd: HWND,
    panel: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    panes: Vec<Pane>,
    painted: Option<(Material, u32)>,
    alpha: f32,
}

impl Sheet {
    pub fn new(panel: HWND) -> Option<Sheet> {
        let m = maker()?;
        let class = gdi::register_class("HullSheet", Some(proc_));
        // Layered and transparent to the pointer: clicks go to whatever is under the panel's shadow, in any program.
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = gdi::popup(class, ex);
        let make = || -> Result<Sheet> {
            let on: BOOL = true.into();
            unsafe {
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
                DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as *const _, std::mem::size_of::<BOOL>() as u32)?;
            }
            let target = unsafe { m.comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false) }?;
            let root = m.comp.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            Ok(Sheet { hwnd, panel, _target: target, root, panes: Vec::new(), painted: None, alpha: 1.0 })
        };
        match make() {
            Ok(s) => {
                SHEETS.with(|all| all.borrow_mut().insert(panel.0 as isize, hwnd.0 as isize));
                unsafe {
                    let _ = SetWindowSubclass(panel, Some(follow), 1, 0);
                }
                Some(s)
            }
            Err(e) => {
                crate::log!("materials: no sheet ({e})");
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                None
            }
        }
    }

    /// The panel is at `at` (x, y, w, h in pixels) now, this see-through, drawn on these shapes.
    pub fn update(&mut self, at: (i32, i32, i32, i32), alpha: f32, shapes: &[Shape], m: Material, bg: u32) {
        if self.lay(alpha, shapes, m, bg).is_err() {
            return;
        }
        // Where it is, not where it was last put: it also follows its panel by itself.
        let r = gdi::window_rect(self.hwnd);
        if at != (r.left, r.top, r.right - r.left, r.bottom - r.top) {
            unsafe {
                let _ = SetWindowPos(self.hwnd, None, at.0, at.1, at.2, at.3, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW);
            }
        }
        if shows(self.panel) != gdi::visible(self.hwnd) {
            under(self.panel, self.hwnd);
        }
    }

    fn lay(&mut self, alpha: f32, shapes: &[Shape], m: Material, bg: u32) -> Result<()> {
        let Some(mk) = maker() else { return Ok(()) };
        while self.panes.len() < shapes.len() {
            let frame = mk.comp.CreateContainerVisual()?;
            let v = mk.comp.CreateSpriteVisual()?;
            let geo = mk.comp.CreateRoundedRectangleGeometry()?;
            v.SetClip(&mk.comp.CreateGeometricClipWithGeometry(&geo)?)?;
            frame.Children()?.InsertAtTop(&v)?;
            self.root.Children()?.InsertAtTop(&frame)?;
            self.painted = None;
            self.panes.push(Pane { frame, v, geo, shape: None });
        }
        while self.panes.len() > shapes.len() {
            if let Some(p) = self.panes.pop() {
                self.root.Children()?.Remove(&p.frame)?;
            }
        }
        if self.painted != Some((m, bg)) {
            let b = mk.brush(m, bg)?;
            for p in &self.panes {
                p.v.SetBrush(&b)?;
            }
            self.painted = Some((m, bg));
        }
        for (p, s) in self.panes.iter_mut().zip(shapes) {
            if p.shape == Some(*s) {
                continue;
            }
            let size = Vector2 { X: s.at[2].max(0.0), Y: s.at[3].max(0.0) };
            let f = s.within.unwrap_or(s.at);
            p.frame.SetOffset(Vector3 { X: f[0], Y: f[1], Z: 0.0 })?;
            p.frame.SetSize(Vector2 { X: f[2].max(0.0), Y: f[3].max(0.0) })?;
            match s.within {
                Some(_) => p.frame.SetClip(&mk.comp.CreateInsetClip()?)?,
                None => p.frame.SetClip(None)?,
            }
            p.v.SetOffset(Vector3 { X: s.at[0] - f[0], Y: s.at[1] - f[1], Z: 0.0 })?;
            p.v.SetSize(size)?;
            p.geo.SetSize(size)?;
            p.geo.SetCornerRadius(Vector2 { X: s.corner, Y: s.corner })?;
            p.shape = Some(*s);
        }
        if alpha != self.alpha {
            self.root.SetOpacity(alpha.clamp(0.0, 1.0))?;
            self.alpha = alpha;
        }
        Ok(())
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // As Hull ends this can come after the list itself is gone.
        let _ = SHEETS.try_with(|all| all.borrow_mut().remove(&(self.panel.0 as isize)));
        unsafe {
            let _ = RemoveWindowSubclass(self.panel, Some(follow), 1);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Whether a panel is on the screen: shown, and on the virtual desktop in front (Windows "cloaks" those on others).
fn shows(panel: HWND) -> bool {
    gdi::visible(panel) && !crate::sys::tasks::is_cloaked(panel)
}

/// One of Hull's windows went to or came from another virtual desktop, which no message tells it.
unsafe extern "system" fn on_cloak(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 {
        if let Some(s) = sheet_of(hwnd) {
            under(hwnd, s);
        }
    }
}

/// Puts a sheet right under its panel, shown when the panel is.
fn under(panel: HWND, sheet: HWND) {
    unsafe {
        let top = |h: HWND| GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if top(panel) != top(sheet) {
            let _ = SetWindowPos(sheet, Some(if top(panel) { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, keep);
        }
        let show = if shows(panel) { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        let _ = SetWindowPos(sheet, Some(panel), 0, 0, 0, 0, keep | show);
    }
}

/// The panel's own messages, seen before it gets them: its sheet goes where it goes.
unsafe extern "system" fn follow(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    let sheet = || sheet_of(hwnd);
    if msg == WM_WINDOWPOSCHANGED && lparam.0 != 0 {
        let flags = unsafe { (*(lparam.0 as *const WINDOWPOS)).flags };
        // Moved by Windows (dragged by its title, snapped): Hull draws nothing then.
        if !flags.contains(SWP_NOMOVE) || !flags.contains(SWP_NOSIZE) {
            if let Some(s) = sheet() {
                let r = gdi::window_rect(hwnd);
                unsafe {
                    let _ = SetWindowPos(s, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW);
                }
            }
        }
        if !flags.contains(SWP_NOZORDER) || flags.contains(SWP_SHOWWINDOW) || flags.contains(SWP_HIDEWINDOW) {
            if let Some(s) = sheet() {
                under(hwnd, s);
            }
        }
    }
    if msg == WM_NCDESTROY {
        if let Some(s) = sheet() {
            unsafe {
                let _ = ShowWindow(s, SW_HIDE);
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        // Asked to close with the rest (the installer, Task Manager): the panel's own window answers.
        WM_CLOSE => LRESULT(0),
        // Its size is the panel's.
        WM_DPICHANGED => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The sheet under a panel, if it has one.
pub fn sheet_of(panel: HWND) -> Option<HWND> {
    SHEETS.try_with(|all| all.borrow().get(&(panel.0 as isize)).copied()).ok().flatten().map(|h| HWND(h as *mut _))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_by_name_and_by_the_old_number() {
        for m in ALL {
            assert_eq!(Material::parse(m.id()), Some(m));
        }
        assert_eq!(Material::parse("Mica Alt"), Some(Material::MicaAlt));
        assert_eq!([50, 70, 86, 100].map(|n: u32| Material::parse(&n.to_string()).unwrap()), [Material::Acrylic, Material::Acrylic, Material::Mica, Material::Solid]);
        assert_eq!(Material::parse("wood"), None);
    }
}
