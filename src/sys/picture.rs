//! The pictures of windows, programs and tray icons, as Windows hands them out: icons and bitmaps that live until somebody
//! destroys them. A shell keeps thousands of them over the days, and Windows gives a program ten thousand at most; so each
//! is held here, and destroyed when the last one to use it lets go.
//!
//! Not all of them are Hull's to destroy: the icon a window says it has (`WM_GETICON`, or its class) stays the window's.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

#[derive(Clone, Copy, Debug)]
pub enum Handle {
    Icon(HICON),
    /// 32-bit with alpha, from the shell's image factory.
    Bitmap(HBITMAP),
}

struct Held {
    id: u64,
    handle: Handle,
    own: bool,
}

// Icons and bitmaps belong to the process, not to the thread that made them.
unsafe impl Send for Held {}
unsafe impl Sync for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.own {
            return;
        }
        unsafe {
            match self.handle {
                Handle::Icon(h) => {
                    let _ = DestroyIcon(h);
                }
                Handle::Bitmap(h) => {
                    let _ = DeleteObject(h.into());
                }
            }
        }
    }
}

/// A picture that is shared by whoever shows it.
#[derive(Clone)]
pub struct Picture(Arc<Held>);

/// What the drawing side remembers of a picture it has a copy of: whether anyone still has it.
pub struct Trace(Weak<Held>);

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0.handle)
    }
}

impl Picture {
    fn new(handle: Handle, own: bool) -> Picture {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Picture(Arc::new(Held { id: NEXT.fetch_add(1, Ordering::Relaxed), handle, own }))
    }

    /// An icon that is Hull's from now on.
    pub fn icon(h: HICON) -> Picture {
        Picture::new(Handle::Icon(h), true)
    }

    /// A bitmap that is Hull's from now on.
    pub fn bitmap(h: HBITMAP) -> Picture {
        Picture::new(Handle::Bitmap(h), true)
    }

    /// An icon that stays its window's: never destroyed here.
    pub fn lent(h: HICON) -> Picture {
        Picture::new(Handle::Icon(h), false)
    }

    pub fn handle(&self) -> Handle {
        self.0.handle
    }

    /// Its own for good. (A handle is not: Windows gives the number of a destroyed one to the next.)
    pub fn id(&self) -> u64 {
        self.0.id
    }

    pub fn trace(&self) -> Trace {
        Trace(Arc::downgrade(&self.0))
    }
}

impl Trace {
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::CreateBitmap;
    use windows::Win32::System::Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources};
    use windows::Win32::UI::WindowsAndMessaging::{CopyIcon, IDI_APPLICATION, LoadIconW};

    fn counts() -> (i64, i64) {
        unsafe { (GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) as i64, GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) as i64) }
    }

    fn a_bitmap() -> Picture {
        Picture::bitmap(unsafe { CreateBitmap(48, 48, 1, 32, None) })
    }

    fn an_icon() -> Picture {
        Picture::icon(crate::sys::image::to_icon(&crate::sys::image::new(16, 16, vec![255; 16 * 16 * 4])).unwrap())
    }

    #[test]
    fn pictures_leave_nothing_behind() {
        drop((a_bitmap(), an_icon()));
        let before = counts();
        // Other tests make a few objects meanwhile: far fewer than the thousands this would leave.
        for _ in 0..2000 {
            let (b, i) = (a_bitmap(), an_icon());
            let (b2, i2) = (b.clone(), i.clone());
            drop((b, i));
            assert!(b2.trace().alive());
            drop((b2, i2));
        }
        let after = counts();
        assert!(after.0 - before.0 < 200 && after.1 - before.1 < 200, "GDI and USER objects before {before:?}, after {after:?}");
    }

    #[test]
    fn a_window_keeps_the_icon_it_lent() {
        let h = unsafe { CopyIcon(LoadIconW(None, IDI_APPLICATION).unwrap()).unwrap() };
        let p = Picture::lent(h);
        let t = p.trace();
        drop(p);
        assert!(!t.alive());
        // Still an icon: it can be copied and destroyed.
        unsafe {
            DestroyIcon(CopyIcon(h).unwrap()).unwrap();
            DestroyIcon(h).unwrap();
        }
    }

    #[test]
    fn no_two_pictures_are_taken_for_each_other() {
        let first = a_bitmap();
        let id = first.id();
        drop(first);
        // Windows may well hand out the same number again.
        assert_ne!(a_bitmap().id(), id);
    }
}
