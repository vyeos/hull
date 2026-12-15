//! The windows a taskbar shows and Alt+Tab lists, found with Explorer's rules (as RustyFiles' `tasklist.rs` documents them),
//! and the actions on them. Reading never changes a window.
//!
//! A window is a task when it is visible, not cloaked by DWM (another virtual desktop, a suspended Store app), top-level, and
//! either has no owner and isn't a tool window, or asks for a button with `WS_EX_APPWINDOW`.

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use crate::util;

#[derive(Clone, Debug)]
pub struct Task {
    pub hwnd: HWND,
    pub title: String,
    pub pid: u32,
    pub exe: Option<String>,
    pub minimized: bool,
}

// HWND is a raw pointer; tasks are only ever used on the UI thread or copied as plain data.
unsafe impl Send for Task {}

/// The style rules alone (testable without windows).
pub fn is_task_style(visible: bool, cloaked: bool, has_owner: bool, ex_style: u32, title_empty: bool, has_size: bool, minimized: bool) -> bool {
    if !visible || cloaked {
        return false;
    }
    let tool = ex_style & WS_EX_TOOLWINDOW.0 != 0;
    let app = ex_style & WS_EX_APPWINDOW.0 != 0;
    let noactivate = ex_style & WS_EX_NOACTIVATE.0 != 0;
    let wants_button = app || (!has_owner && !tool && !noactivate);
    if !wants_button {
        return false;
    }
    // An untitled window of no size is a helper. A minimized one reports no size, so it still counts.
    !(title_empty && !has_size && !minimized)
}

pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0
    }
}

pub fn is_task(hwnd: HWND) -> bool {
    unsafe {
        let visible = IsWindowVisible(hwnd).as_bool();
        if !visible {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let has_size = rc.right > rc.left && rc.bottom > rc.top;
        let minimized = IsIconic(hwnd).as_bool();
        let title_empty = GetWindowTextLengthW(hwnd) == 0;
        is_task_style(visible, is_cloaked(hwnd), !owner.is_invalid(), ex, title_empty, has_size, minimized)
    }
}

/// Every task window, in z-order (front to back), leaving out Hull's own windows.
pub fn list() -> Vec<Task> {
    if let Some(v) = crate::ui::film::tasks() {
        return v;
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        v.push(hwnd);
        BOOL(1)
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize));
    }
    let me = std::process::id();
    all.into_iter()
        .filter(|&h| is_task(h))
        .filter_map(|h| {
            let pid = util::window_pid(h);
            // Hull's own windows are not tasks, except its Settings app.
            if pid == me && util::class_name(h) != "HullSettings" {
                return None;
            }
            Some(Task {
                hwnd: h,
                title: util::window_text(h),
                pid,
                exe: util::process_path(pid),
                minimized: unsafe { IsIconic(h).as_bool() },
            })
        })
        .collect()
}

/// The window in front.
pub fn front() -> HWND {
    crate::ui::film::front().unwrap_or_else(|| unsafe { GetForegroundWindow() })
}

/// The window's small icon: what it says, then its class, then its program's.
pub fn small_icon(hwnd: HWND, exe: Option<&str>) -> Option<HICON> {
    unsafe {
        let mut res: usize = 0;
        for kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
            let ok = SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 50, Some(&mut res));
            if ok.0 != 0 && res != 0 {
                return Some(HICON(res as *mut _));
            }
        }
        for idx in [GCLP_HICONSM, GCLP_HICON] {
            let h = GetClassLongPtrW(hwnd, idx);
            if h != 0 {
                return Some(HICON(h as *mut _));
            }
        }
        exe.and_then(file_icon)
    }
}

/// A window's large picture (the dock, Alt+Tab).
#[derive(Clone, Copy, Debug)]
pub enum Picture {
    Icon(HICON),
    /// 32-bit with alpha, from the shell's image factory.
    Bitmap(windows::Win32::Graphics::Gdi::HBITMAP),
}

/// Its program's icon at 96 px from the shell (sharp at any scale), else the window's own big icon, else its small one.
/// Store apps run inside ApplicationFrameHost, whose own icon is not the app's: they get the window's icon.
pub fn big_picture(hwnd: HWND, exe: Option<&str>) -> Option<Picture> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
    let framed = exe.is_none_or(|e| util::file_name(e).eq_ignore_ascii_case("ApplicationFrameHost.exe"));
    // Store and system apps (Settings, Calculator...) name their app on the window: its Apps-folder entry has the logo.
    if framed {
        if let Some(p) = app_id(hwnd).and_then(|id| file_picture(&format!("shell:AppsFolder\\{id}"), 96)) {
            return Some(p);
        }
    }
    if let Some(exe) = exe.filter(|_| !framed) {
        let got = unsafe {
            SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&windows::core::HSTRING::from(exe), None)
                .and_then(|f| f.GetImage(SIZE { cx: 96, cy: 96 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK))
        };
        if let Ok(b) = got {
            return Some(Picture::Bitmap(b));
        }
    }
    unsafe {
        let mut res: usize = 0;
        let ok = SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 50, Some(&mut res));
        if ok.0 != 0 && res != 0 {
            return Some(Picture::Icon(HICON(res as *mut _)));
        }
        let h = GetClassLongPtrW(hwnd, GCLP_HICON);
        if h != 0 {
            return Some(Picture::Icon(HICON(h as *mut _)));
        }
    }
    small_icon(hwnd, exe).map(Picture::Icon)
}

/// The app ID of the Store package a window's program runs from (Claude and other desktop apps come in one, and their
/// windows do not always say so themselves).
fn packaged_id(hwnd: HWND) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, util::window_pid(hwnd)).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let r = GetApplicationUserModelId(h, &mut n, Some(windows::core::PWSTR(buf.as_mut_ptr())));
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.is_ok().then(|| util::from_wide(&buf)).filter(|s| !s.is_empty())
    }
}

/// The app ID (AppUserModelID) of a window: its Store app's, whether the window or its program names it, else the one the
/// window carries, as the taskbar groups by it.
pub fn app_id(hwnd: HWND) -> Option<String> {
    let own = window_app_id(hwnd);
    if own.as_deref().is_some_and(|i| matches!(super::apps::classify(i), super::apps::Target::Packaged(_))) {
        return own;
    }
    packaged_id(hwnd).or(own)
}

fn window_app_id(hwnd: HWND) -> Option<String> {
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let v = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = util::pwstr_to_string(p);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        (!s.is_empty()).then_some(s)
    }
}

/// A file's large icon picture from the shell (the search palette's apps and files).
pub fn file_picture(path: &str, size: i32) -> Option<Picture> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
    unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&windows::core::HSTRING::from(path), None)
            .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK))
            .ok()
            .map(Picture::Bitmap)
    }
}

/// A file's small icon from the shell. The caller owns it (`DestroyIcon`).
pub fn file_icon(path: &str) -> Option<HICON> {
    let w = util::wide(path);
    let mut info = SHFILEINFOW::default();
    let r = unsafe {
        SHGetFileInfoW(windows::core::PCWSTR(w.as_ptr()), Default::default(), Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON)
    };
    (r != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
}

/// Brings a window to the front, restoring it when minimized. Windows only lets the process with the last input hand the
/// foreground on; when it refuses, this thread joins the foreground window's input queue for the moment of the switch. (The
/// other common trick, tapping Alt, opens the menu bar of some apps.)
pub fn activate(hwnd: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

pub fn minimize(hwnd: HWND) {
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
    }
}

pub fn close(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}

pub fn is_foreground(hwnd: HWND) -> bool {
    front() == hwnd
}

/// One press and release of a key, sent as input.
pub fn chord(keys: &[u16]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let one = |vk: u16, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
    let input: Vec<INPUT> = keys.iter().map(|k| one(*k, false)).chain(keys.iter().rev().map(|k| one(*k, true))).collect();
    unsafe {
        SendInput(&input, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Show Desktop: minimize every task window, or restore the ones we minimized.
/// Whether a process runs as administrator (elevated). A process Hull cannot even ask counts as elevated.
fn elevated(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let mut tok = HANDLE::default();
        let opened = OpenProcessToken(p, TOKEN_QUERY, &mut tok).is_ok();
        let _ = CloseHandle(p);
        if !opened {
            return true;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, Some(&mut e as *mut _ as *mut _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len).is_ok();
        let _ = CloseHandle(tok);
        ok && e.TokenIsElevated != 0
    }
}

/// A window of an administrator process while Hull is not one: Windows (UIPI) ignores Hull's minimize, restore and move
/// requests to it. Explorer has the same limit; such windows are left alone.
pub fn out_of_reach(hwnd: HWND) -> bool {
    use std::sync::OnceLock;
    static SELF_ELEVATED: OnceLock<bool> = OnceLock::new();
    let me = *SELF_ELEVATED.get_or_init(|| elevated(std::process::id()));
    !me && elevated(util::window_pid(hwnd))
}

pub fn minimize_all() -> Vec<HWND> {
    let tasks = list();
    let mut done = Vec::new();
    for t in tasks {
        if !t.minimized && !out_of_reach(t.hwnd) {
            // Not SW_MINIMIZE: that activates the next window each time, and the focus would end on a window left open.
            unsafe {
                let _ = ShowWindowAsync(t.hwnd, SW_SHOWMINNOACTIVE);
            }
            done.push(t.hwnd);
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_rules() {
        // A plain window is a task.
        assert!(is_task_style(true, false, false, 0, false, true, false));
        // Hidden, cloaked, tool and owned windows are not.
        assert!(!is_task_style(false, false, false, 0, false, true, false));
        assert!(!is_task_style(true, true, false, 0, false, true, false));
        assert!(!is_task_style(true, false, false, WS_EX_TOOLWINDOW.0, false, true, false));
        assert!(!is_task_style(true, false, true, 0, false, true, false));
        // An owned window that asks for a button is one.
        assert!(is_task_style(true, false, true, WS_EX_APPWINDOW.0, false, true, false));
        // An untitled window of no size is a helper, unless minimized.
        assert!(!is_task_style(true, false, false, 0, true, false, false));
        assert!(is_task_style(true, false, false, 0, true, false, true));
    }
}
