//! Motion: easing curves, values that move between two states over time, and the frame clock.
//!
//! The rules (Studio): strong ease-out for things that appear or respond, ease-in-out for things that move on screen, the
//! drawer curve for the island's morph; under 300 ms; leaving is faster than arriving; nothing grows from nothing; nothing a
//! key opens animates at all. With Windows' "Animation effects" off, every duration is zero.
//!
//! Frames: a window that is still moving calls [`frame`] at the end of drawing; a thread waits for the screen's next refresh
//! and tells the main window, which asks each of those windows to draw again. With none asking, the thread sleeps. (A
//! Windows timer comes at best 64 times a second, unevenly, and only after everything else: motion stuttered.)

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// cubic-bezier(.23, 1, .32, 1): entering, responding.
    Out,
    /// cubic-bezier(.77, 0, .175, 1): moving on screen.
    InOut,
    /// cubic-bezier(.32, .72, 0, 1): the island's morph.
    Drawer,
    Linear,
}

impl Curve {
    fn points(self) -> (f64, f64, f64, f64) {
        match self {
            Curve::Out => (0.23, 1.0, 0.32, 1.0),
            Curve::InOut => (0.77, 0.0, 0.175, 1.0),
            Curve::Drawer => (0.32, 0.72, 0.0, 1.0),
            Curve::Linear => (0.0, 0.0, 1.0, 1.0),
        }
    }

    /// Progress `t` (0..=1 of the time) to progress of the value.
    pub fn ease(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        if self == Curve::Linear || t == 0.0 || t == 1.0 {
            return t;
        }
        let (x1, y1, x2, y2) = self.points();
        bezier(x1, y1, x2, y2, t)
    }
}

/// The y of a CSS-style cubic Bézier at x = `x` (Newton's method, then bisection when that stalls).
fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;
    let sx = |t: f64| ((ax * t + bx) * t + cx) * t;
    let dx = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
    let mut t = x;
    for _ in 0..8 {
        let err = sx(t) - x;
        if err.abs() < 1e-6 {
            return ((ay * t + by) * t + cy) * t;
        }
        let d = dx(t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= err / d;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    t = x;
    for _ in 0..40 {
        let v = sx(t);
        if (v - x).abs() < 1e-6 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    ((ay * t + by) * t + cy) * t
}

thread_local! {
    static FROZEN: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// The clock stands still from here until `thaw`: everything in one drawing sees the same moment. Without it a motion can
/// end half way through a frame: drawn as still moving, then not asked to be drawn again, it would stay like that.
pub fn freeze() {
    FROZEN.with(|f| f.set(None));
    let now = clock();
    FROZEN.with(|f| f.set(Some(now)));
}

pub fn thaw() {
    FROZEN.with(|f| f.set(None));
}

fn clock() -> f64 {
    thread_local! {
        static START: Instant = Instant::now();
    }
    FROZEN.with(|f| f.get()).or_else(super::film::clock).unwrap_or_else(|| START.with(|s| s.elapsed().as_secs_f64()))
}

/// Whether Windows' "Animation effects" setting is off (then nothing moves).
pub fn reduced() -> bool {
    if super::config::reduce_motion() {
        return true;
    }
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    !on.as_bool()
}

/// A value that moves to a new target over time, from wherever it is now (so a change mid-way never jumps).
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: f64,
    dur: f64,
    curve: Curve,
}

impl Tween {
    pub fn new(v: f32) -> Tween {
        Tween { from: v, to: v, start: 0.0, dur: 0.0, curve: Curve::Out }
    }

    /// Moves to `to` over `ms` milliseconds (none with reduced motion).
    pub fn to(&mut self, to: f32, ms: u32, curve: Curve) {
        if (to - self.to).abs() < f32::EPSILON && !self.done() {
            return;
        }
        let now = self.value();
        self.from = now;
        self.to = to;
        self.start = clock();
        self.dur = if reduced() { 0.0 } else { ms as f64 / 1000.0 };
        self.curve = curve;
    }

    /// Jumps to `v` (no motion: keyboard-opened surfaces, first values).
    pub fn set(&mut self, v: f32) {
        *self = Tween::new(v);
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn value(&self) -> f32 {
        if self.dur <= 0.0 {
            return self.to;
        }
        let t = (clock() - self.start) / self.dur;
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.ease(t) as f32
    }

    pub fn done(&self) -> bool {
        self.dur <= 0.0 || clock() - self.start >= self.dur
    }
}

thread_local! {
    static WANT: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    static MAIN: RefCell<isize> = const { RefCell::new(0) };
}

/// The window that is told of frames (Hull's main window).
pub fn init(main: HWND) {
    MAIN.with(|m| *m.borrow_mut() = main.0 as isize);
}

/// The thread that waits for the screen: sent a window, it posts `WM_HULL_FRAME` to it at the next refresh.
fn pacer() -> &'static Sender<isize> {
    static PACER: OnceLock<Sender<isize>> = OnceLock::new();
    PACER.get_or_init(|| {
        let (tx, rx) = channel::<isize>();
        let _ = std::thread::Builder::new().name("hull-frames".into()).spawn(move || {
            while let Ok(main) = rx.recv() {
                let asked = Instant::now();
                let ok = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_ok();
                // It can return at once (no screen to wait for): never a busy loop.
                if !ok || asked.elapsed() < Duration::from_millis(1) {
                    std::thread::sleep(Duration::from_millis(4));
                }
                unsafe {
                    let _ = PostMessageW(Some(HWND(main as *mut _)), super::WM_HULL_FRAME, WPARAM(0), LPARAM(0));
                }
            }
        });
        tx
    })
}

/// Asks for `hwnd` to be drawn again on the next frame.
pub fn frame(hwnd: HWND) {
    // Nothing is seen while the screen is off: the last picture stands until it comes back.
    if super::idle::screen_off() {
        return;
    }
    let first = WANT.with(|w| {
        let mut w = w.borrow_mut();
        let was_empty = w.is_empty();
        w.insert(hwnd.0 as isize);
        was_empty
    });
    if first {
        let _ = pacer().send(MAIN.with(|m| *m.borrow()));
    }
}

/// The next frame: every window that asked draws again.
pub fn tick() {
    let want: Vec<isize> = WANT.with(|w| w.borrow_mut().drain().collect());
    for h in want {
        super::gdi::invalidate(HWND(h as *mut _));
    }
}

/// A pop-up's presence: 0 closed, 1 open, with the close running to the end before the window is hidden.
#[derive(Clone, Copy, Debug)]
pub struct Presence {
    pub open: bool,
    pub t: Tween,
}

impl Presence {
    pub fn new() -> Presence {
        Presence { open: false, t: Tween::new(0.0) }
    }

    pub fn show(&mut self, animate: bool) {
        self.open = true;
        if animate {
            self.t.to(1.0, 200, Curve::Out);
        } else {
            self.t.set(1.0);
        }
    }

    pub fn hide(&mut self, animate: bool) {
        self.open = false;
        if animate {
            self.t.to(0.0, 130, Curve::Out);
        } else {
            self.t.set(0.0);
        }
    }

    /// Whether the window can be hidden now (closed and done moving).
    pub fn gone(&self) -> bool {
        !self.open && self.t.done()
    }

    pub fn moving(&self) -> bool {
        !self.t.done()
    }
}

impl Default for Presence {
    fn default() -> Self {
        Presence::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_ends() {
        for c in [Curve::Out, Curve::InOut, Curve::Drawer, Curve::Linear] {
            assert!((c.ease(0.0)).abs() < 1e-6);
            assert!((c.ease(1.0) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn ease_out_is_fast_first() {
        // Strong ease-out: well past half way at a quarter of the time.
        assert!(Curve::Out.ease(0.25) > 0.6);
        // Ease-in-out: slow start; this curve is slightly ahead at half time (0.596, as CSS computes it).
        assert!(Curve::InOut.ease(0.2) < 0.1);
        assert!((Curve::InOut.ease(0.5) - 0.596).abs() < 0.01);
    }

    #[test]
    fn a_motion_does_not_end_inside_a_frame() {
        let mut t = Tween::new(0.0);
        t.to(1.0, 30, Curve::Linear);
        freeze();
        let (was, v) = (t.done(), t.value());
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert_eq!((t.done(), t.value()), (was, v));
        thaw();
        assert!(t.done());
    }

    #[test]
    fn tween_jumps_when_set() {
        let mut t = Tween::new(0.0);
        t.set(1.0);
        assert_eq!(t.value(), 1.0);
        assert!(t.done());
    }
}
