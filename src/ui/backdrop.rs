//! What is behind every window in Shell mode, where Explorer does not run and there is no desktop: the user's wallpaper
//! (`PaintDesktop`), on a window that is also the shell window a shell must have. No icons. Beside Explorer, Windows' own
//! desktop is there and Hull makes nothing.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, PaintDesktop};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::gdi;

pub fn create() -> HWND {
    let h = gdi::popup(gdi::register_class("HullBackdrop", Some(proc_)), Default::default());
    place(h);
    h
}

fn place(h: HWND) {
    // The screen less its bottom pixel row: a window covering a whole screen counts as a full-screen app.
    let s = gdi::screen();
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, s.right, s.bottom - 1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let _ = PaintDesktop(dc);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        WM_LBUTTONDOWN => {
            super::close_popups_except(HWND::default());
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGING => {
            // Below every other window, whatever asks to move it.
            let wp = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            if wp.flags.0 & SWP_NOZORDER.0 == 0 {
                wp.hwndInsertAfter = HWND_BOTTOM;
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            place(hwnd);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
