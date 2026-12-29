//! Frosted glass: what is behind a panel, blurred as it changes. Windows' compositor does it: a window of its own under each
//! see-through panel shows the blur in the panel's shapes, and Hull draws nothing for it. It is there only while the settings ask
//! for glass and Windows' "Transparency effects" are on; without those Windows gives one flat colour, so panels are plainly
//! see-through then (`draw::Canvas::ground`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, Result};
use windows_numerics::{Vector2, Vector3};

use super::gdi;

/// A see-through part of a window: a rounded rectangle, in pixels from the window's corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// Whether panels are blurred behind now. Drawing asks on every panel.
static ON: AtomicBool = AtomicBool::new(false);

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

struct Shape {
    visual: SpriteVisual,
    geometry: CompositionRoundedRectangleGeometry,
}

/// The window under one panel.
struct Pane {
    hwnd: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    shapes: Vec<Shape>,
    drawn: Vec<Ground>,
    alpha: f32,
}

struct Glass {
    compositor: Compositor,
    brush: CompositionBrush,
    /// The compositor needs it on its thread for as long as it lives.
    _queue: DispatcherQueueController,
    panes: HashMap<isize, Pane>,
}

thread_local! {
    static GLASS: RefCell<Option<Glass>> = const { RefCell::new(None) };
}

impl Glass {
    fn make() -> Result<Glass> {
        let how = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
        let queue = unsafe { CreateDispatcherQueueController(how)? };
        let compositor = Compositor::new()?;
        let brush = compositor.CreateHostBackdropBrush()?.cast()?;
        Ok(Glass { compositor, brush, _queue: queue, panes: HashMap::new() })
    }

    fn pane(&self, over: HWND) -> Result<Pane> {
        let class = gdi::register_class("HullGlass", Some(proc_));
        let top = unsafe { GetWindowLongW(over, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0;
        // Clicks go through it: the parts of it beside the panel are over other programs.
        let hwnd = gdi::popup(class, WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WINDOW_EX_STYLE(top));
        let made = (|| {
            let yes = BOOL(1);
            unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &yes as *const _ as *const _, 4)? };
            let target = unsafe { self.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
            let root = self.compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            Ok(Pane { hwnd, _target: target, root, shapes: Vec::new(), drawn: Vec::new(), alpha: 1.0 })
        })();
        unsafe {
            match &made {
                // The panel's own moves, and its coming to the front, are followed.
                Ok(_) => _ = SetWindowSubclass(over, Some(followed), 1, 0),
                Err(_) => _ = DestroyWindow(hwnd),
            }
        }
        made
    }

    fn shape(&self) -> Result<Shape> {
        let visual = self.compositor.CreateSpriteVisual()?;
        visual.SetBrush(&self.brush)?;
        let geometry = self.compositor.CreateRoundedRectangleGeometry()?;
        visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&geometry)?)?;
        Ok(Shape { visual, geometry })
    }

    fn follow(&mut self, over: HWND, grounds: &[Ground], alpha: f32) -> Result<()> {
        let key = over.0 as isize;
        if !self.panes.contains_key(&key) {
            if grounds.is_empty() {
                return Ok(());
            }
            let p = self.pane(over)?;
            self.panes.insert(key, p);
        }
        let Some(mut p) = self.panes.remove(&key) else { return Ok(()) };
        let done = self.fit(&mut p, grounds, alpha);
        place(p.hwnd, over);
        self.panes.insert(key, p);
        done
    }

    fn fit(&self, p: &mut Pane, grounds: &[Ground], alpha: f32) -> Result<()> {
        if (p.alpha - alpha).abs() > 0.001 {
            p.root.SetOpacity(alpha)?;
            p.alpha = alpha;
        }
        if p.drawn == grounds {
            return Ok(());
        }
        while p.shapes.len() < grounds.len() {
            let s = self.shape()?;
            p.root.Children()?.InsertAtTop(&s.visual)?;
            p.shapes.push(s);
        }
        while p.shapes.len() > grounds.len() {
            if let Some(s) = p.shapes.pop() {
                p.root.Children()?.Remove(&s.visual)?;
            }
        }
        for (s, g) in p.shapes.iter().zip(grounds) {
            // Under the panel's border, not past it.
            let g = Ground { x: g.x + 0.5, y: g.y + 0.5, w: (g.w - 1.0).max(0.0), h: (g.h - 1.0).max(0.0), r: g.r };
            let size = Vector2 { x: g.w, y: g.h };
            s.visual.SetOffset(Vector3 { x: g.x, y: g.y, z: 0.0 })?;
            s.visual.SetSize(size)?;
            s.geometry.SetSize(size)?;
            let r = g.r.min(g.w.min(g.h) / 2.0).max(0.0);
            s.geometry.SetCornerRadius(Vector2 { x: r, y: r })?;
        }
        p.drawn = grounds.to_vec();
        Ok(())
    }
}

/// Puts a pane where its panel is, right under it; away while the panel is.
fn place(pane: HWND, over: HWND) {
    unsafe {
        if !IsWindowVisible(over).as_bool() || IsIconic(over).as_bool() {
            if IsWindowVisible(pane).as_bool() {
                let _ = ShowWindow(pane, SW_HIDE);
            }
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(over, &mut r).is_ok() {
            let _ = SetWindowPos(pane, Some(over), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        }
    }
}

/// A panel's picture was handed to Windows: the glass under it takes its shapes and its place.
pub fn follow(over: HWND, grounds: &[Ground], alpha: f32) {
    if !on() {
        return;
    }
    let _ = GLASS.try_with(|g| {
        // Moving a window can call back here.
        let Ok(mut g) = g.try_borrow_mut() else { return };
        let Some(glass) = g.as_mut() else { return };
        if let Err(e) = glass.follow(over, grounds, alpha) {
            crate::log!("glass: {e}");
        }
    });
}

/// The settings, or Windows' own, may ask for something else now.
pub fn refresh(wanted: bool) {
    let want = wanted && (crate::sys::status::transparency() || TRYING.load(Ordering::Relaxed)) && !super::shots::active() && !super::film::on();
    if want == on() {
        return;
    }
    let _ = GLASS.try_with(|g| {
        let Ok(mut g) = g.try_borrow_mut() else { return };
        if want {
            // Made once: it costs little, and the thread can have only one of its queues.
            if g.is_none() {
                *g = Glass::make().inspect_err(|e| crate::log!("glass: {e}")).ok();
            }
            ON.store(g.is_some(), Ordering::Relaxed);
        } else {
            ON.store(false, Ordering::Relaxed);
            if let Some(g) = g.as_mut() {
                for (over, p) in g.panes.drain() {
                    unsafe {
                        let _ = RemoveWindowSubclass(HWND(over as *mut _), Some(followed), 1);
                        let _ = DestroyWindow(p.hwnd);
                    }
                }
            }
        }
    });
}

/// `selftest glass`: made also where Windows would blur nothing (it is black there then).
pub static TRYING: AtomicBool = AtomicBool::new(false);

/// How the glass under a panel stands: shown, at the panel's place, and right under it (`selftest glass`).
pub fn state(over: HWND) -> Option<(bool, bool, bool)> {
    let pane = GLASS.with(|g| g.borrow().as_ref()?.panes.get(&(over.0 as isize)).map(|p| p.hwnd))?;
    let (mut a, mut b) = (RECT::default(), RECT::default());
    unsafe {
        let _ = GetWindowRect(over, &mut a);
        let _ = GetWindowRect(pane, &mut b);
        Some((IsWindowVisible(pane).as_bool(), a == b, GetWindow(over, GW_HWNDNEXT).ok() == Some(pane)))
    }
}

/// Hears of a panel's moves that are not drawings: hidden, minimized, brought to the front.
unsafe extern "system" fn followed(over: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    let done = unsafe { DefSubclassProc(over, msg, w, l) };
    let key = over.0 as isize;
    match msg {
        WM_WINDOWPOSCHANGED | WM_SIZE => {
            let pane = GLASS.try_with(|g| g.try_borrow().ok().and_then(|g| g.as_ref()?.panes.get(&key).map(|p| p.hwnd))).ok().flatten();
            if let Some(pane) = pane {
                place(pane, over);
            }
        }
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(over, Some(followed), 1);
            let pane = GLASS.try_with(|g| g.try_borrow_mut().ok().and_then(|mut g| g.as_mut()?.panes.remove(&key))).ok().flatten();
            if let Some(p) = pane {
                let _ = DestroyWindow(p.hwnd);
            }
        },
        _ => {}
    }
    done
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // It goes with its panel only.
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
