//! Hiding what is left of Windows' shell beside Explorer, while Hull takes over (Explorer has to keep running: Store apps
//! need it on Windows Home).
//!
//! * Notification banners. Windows still shows its own banner (ShellExperienceHost's window of class
//!   `Windows.UI.Core.CoreWindow`, titled "New notification") although Hull's island shows the same notification. A WinEvent
//!   hook hears that window being shown or moved and moves it off the screen; the banner's own timer then dismisses it as
//!   usual, so nothing about the notification itself changes (it is still in Windows' list, which Hull reads). Found and
//!   measured by RustyFiles (`rf-win/src/dock/toastpos.rs`), which moves the same window next to its dock instead.
//! * The snap bar (dragging a window to the top of the screen) and the snap flyout (hovering the maximize button): two of
//!   the user's settings in `HKCU\...\Explorer\Advanced` (`EnableSnapBar`, `EnableSnapAssistFlyout`, what Settings >
//!   System > Multitasking writes), set off while Hull runs. The user's values are written to a marker file first and put
//!   back on every way out, and by `hull --restore` after a crash. Hull shows its own snap layouts on a drag instead.
//!
//! * Windows' volume and brightness pop-up. Hull takes the volume keys in its keyboard layer, but brightness keys never
//!   pass through the keyboard, and some laptops' hotkey software changes the volume itself: Windows then shows its pill
//!   over Hull's. On Windows 11 the pill lives in a small window of Explorer's (`XamlExplorerHostIslandWindow`, holding a
//!   `Windows.UI.Composition.DesktopWindowContentBridge`): minimized, it shows nothing, and the volume still changes.
//!   It is put back as it was when Hull stops. Found by the Windhawk mod "hide-volume-brightness-osd" (louis141414),
//!   which minimizes the same window.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

static ON: AtomicBool = AtomicBool::new(false);
static OSD_ON: AtomicBool = AtomicBool::new(false);
/// Whether Windows' notification banners are moved away (the take-over part "banners").
static BANNERS: AtomicBool = AtomicBool::new(true);
/// ShellExperienceHost's process id, once found (0: not yet).
static SEH_PID: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static HOOKS: std::cell::RefCell<Vec<HWINEVENTHOOK>> = const { std::cell::RefCell::new(Vec::new()) };
    static SEEN: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The hooks that keep Windows' pop-up window minimized, and the windows minimized.
    static OSD_HOOKS: std::cell::RefCell<Vec<HWINEVENTHOOK>> = const { std::cell::RefCell::new(Vec::new()) };
    static OSD_HOSTS: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The moves hook, for ShellExperienceHost only (a system-wide one hears every caret blink and window move).
    static MOVES: std::cell::Cell<Option<(HWINEVENTHOOK, u32)>> = const { std::cell::Cell::new(None) };
}

/// Hears moves of `pid`'s windows only (again when ShellExperienceHost has restarted with a new id).
fn watch_moves(pid: u32) {
    if pid == 0 || MOVES.with(|m| m.get().is_some_and(|(_, p)| p == pid)) {
        return;
    }
    unsafe {
        if let Some((h, _)) = MOVES.with(|m| m.take()) {
            let _ = UnhookWinEvent(h);
        }
        let h = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT);
        if !h.is_invalid() {
            MOVES.with(|m| m.set(Some((h, pid))));
        }
    }
}

/// ShellExperienceHost's process id, from its windows (0: not running).
fn find_seh() -> u32 {
    let mut after = None;
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, after, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) }) else { return 0 };
        if h.is_invalid() {
            return 0;
        }
        let pid = crate::util::window_pid(h);
        if crate::util::process_path(pid).is_some_and(|p| crate::util::file_name(&p).eq_ignore_ascii_case("ShellExperienceHost.exe")) {
            return pid;
        }
        after = Some(h);
    }
    0
}

/// Starts hiding (call on the UI thread: the hooks are out of context and need its message loop). `banners`: Windows'
/// notification banners too.
pub fn start(banners: bool) {
    BANNERS.store(banners, Ordering::Relaxed);
    if ON.swap(true, Ordering::SeqCst) {
        return;
    }
    // Windows appearing anywhere (rare); moves only of ShellExperienceHost's windows, once it is known.
    let h = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
    let ok = !h.is_invalid();
    if ok {
        HOOKS.with(|v| v.borrow_mut().push(h));
    }
    let seh = find_seh();
    if seh != 0 {
        SEH_PID.store(seh, Ordering::Relaxed);
        watch_moves(seh);
    }
    crate::log!("shell hide: notification banners {}", if ok { "hidden" } else { "could not be watched" });
    snap_settings_off();
}

/// Stops hiding and puts the user's snap settings back.
pub fn stop() {
    if !ON.swap(false, Ordering::SeqCst) {
        restore_settings();
        return;
    }
    HOOKS.with(|v| {
        for h in v.borrow_mut().drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    });
    if let Some((h, _)) = MOVES.with(|m| m.take()) {
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
    restore_settings();
}

/// Whether a window is Windows' volume and brightness pop-up: Explorer's island window with a content bridge inside,
/// smaller than its screen (Explorer's other island windows cover the whole screen).
fn is_osd_host(h: HWND) -> bool {
    if crate::util::class_name(h) != "XamlExplorerHostIslandWindow" {
        return false;
    }
    let bridge = unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Composition.DesktopWindowContentBridge"), PCWSTR::null()) };
    if !bridge.is_ok_and(|b| !b.is_invalid()) {
        return false;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    let m = monitor_of(h);
    let (w, ht) = (r.right - r.left, r.bottom - r.top);
    w > 0 && ht > 0 && (w < m.right - m.left || ht < m.bottom - m.top)
        && crate::util::process_path(crate::util::window_pid(h)).is_some_and(|p| crate::util::file_name(&p).eq_ignore_ascii_case("explorer.exe"))
}

/// Minimizes the pop-up window if it is one (and is not already).
fn tuck_osd(h: HWND) {
    if !is_osd_host(h) {
        return;
    }
    unsafe {
        if !IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        }
    }
    OSD_HOSTS.with(|v| {
        let mut v = v.borrow_mut();
        if !v.contains(&(h.0 as isize)) {
            crate::log!("shell hide: Windows' volume and brightness pop-up kept minimized");
            v.push(h.0 as isize);
        }
    });
}

unsafe extern "system" fn on_osd_event(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object == OBJID_WINDOW.0 && id_child == 0 && !hwnd.is_invalid() && OSD_ON.load(Ordering::Relaxed) {
        tuck_osd(hwnd);
    }
}

/// Keeps Windows' own volume and brightness pop-up from showing (Hull shows its own), or lets it show again. On the UI
/// thread.
pub fn hide_osd(on: bool) {
    if OSD_ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if on {
        let mut after = None;
        for _ in 0..64 {
            let Ok(h) = (unsafe { FindWindowExW(None, after, w!("XamlExplorerHostIslandWindow"), PCWSTR::null()) }) else { break };
            if h.is_invalid() {
                break;
            }
            tuck_osd(h);
            after = Some(h);
        }
        // Windows restoring it, or Explorer showing a new one (after a restart): minimized again. Only these two events:
        // they are rare, where "an object was created" comes for every window, menu and text cursor anywhere, and woke
        // Hull's thread hundreds of times a second.
        for (a, b) in [(EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW)] {
            let h = unsafe { SetWinEventHook(a, b, None, Some(on_osd_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
            if !h.is_invalid() {
                OSD_HOOKS.with(|v| v.borrow_mut().push(h));
            }
        }
    } else {
        OSD_HOOKS.with(|v| {
            for h in v.borrow_mut().drain(..) {
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        });
        OSD_HOSTS.with(|v| v.borrow_mut().clear());
        release_osd();
    }
}

/// Puts Windows' pop-up window back as it was: not minimized, and hidden until Windows next shows it. Also what the
/// guard does after a crash.
pub fn release_osd() {
    let mut after = None;
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, after, w!("XamlExplorerHostIslandWindow"), PCWSTR::null()) }) else { break };
        if h.is_invalid() {
            break;
        }
        unsafe {
            if IsIconic(h).as_bool() && is_osd_host(h) {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        after = Some(h);
    }
}

/// Whether a window of ShellExperienceHost's with this size and place is a notification banner (not the notification
/// centre, Quick settings or the calendar, which are taller). Sizes in DIPs, `monitor` in the same units. Pure.
pub fn is_banner(title: &str, w: f32, h: f32, r: (f32, f32, f32, f32), monitor: (f32, f32, f32, f32)) -> bool {
    if title == "New notification" {
        return true;
    }
    let (_, _, rr, b) = r;
    let (_, mt, mr, mb) = monitor;
    w <= 480.0 && h >= 24.0 && h <= 420.0 && rr >= mr - 120.0 && b >= mt + (mb - mt) * 0.5
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() || !ON.load(Ordering::Relaxed) || !BANNERS.load(Ordering::Relaxed) {
        return;
    }
    if crate::util::class_name(hwnd) != "Windows.UI.Core.CoreWindow" {
        return;
    }
    let pid = crate::util::window_pid(hwnd);
    let seh = SEH_PID.load(Ordering::Relaxed);
    if seh != pid {
        let is_seh = crate::util::process_path(pid).is_some_and(|p| crate::util::file_name(&p).eq_ignore_ascii_case("ShellExperienceHost.exe"));
        if !is_seh {
            return;
        }
        SEH_PID.store(pid, Ordering::Relaxed);
        watch_moves(pid);
    }
    let mut r = RECT::default();
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
    }
    if r.left <= -20_000 {
        return;
    }
    // Whatever it is, a banner or not to Hull: a notification may have come.
    crate::ui::notif::look_now();
    let k = crate::ui::gdi::dpi(hwnd).max(96) as f32 / 96.0;
    let mon = monitor_of(hwnd);
    let d = |v: i32| v as f32 / k;
    let title = crate::util::window_text(hwnd);
    if !is_banner(&title, d(r.right - r.left), d(r.bottom - r.top), (d(r.left), d(r.top), d(r.right), d(r.bottom)), (d(mon.left), d(mon.top), d(mon.right), d(mon.bottom))) {
        return;
    }
    unsafe {
        let _ = SetWindowPos(hwnd, None, -32_000, -32_000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    let first = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        let k = hwnd.0 as isize;
        let new = !s.contains(&k);
        if new {
            s.push(k);
        }
        new
    });
    if first {
        crate::log!("shell hide: a Windows notification banner was moved off the screen ({}x{} px)", r.right - r.left, r.bottom - r.top);
    }
}

fn monitor_of(hwnd: HWND) -> RECT {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    unsafe {
        let m = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut mi).as_bool() { mi.rcMonitor } else { crate::ui::gdi::screen() }
    }
}

// ------------------------------------------------------------------------------------------------------- snap settings

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const SNAP_VALUES: [&str; 2] = ["EnableSnapBar", "EnableSnapAssistFlyout"];

fn marker() -> std::path::PathBuf {
    std::env::temp_dir().join("hull").join("explorer-snap-settings")
}

fn read_dword(name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(ADVANCED), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n))
    };
    r.is_ok().then_some(v)
}

fn write_dword(name: &str, v: Option<u32>) {
    unsafe {
        match v {
            Some(v) => {
                let _ = set_dword(name, v);
            }
            None => {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(ADVANCED), &HSTRING::from(name));
            }
        }
    }
}

unsafe fn set_dword(name: &str, v: u32) -> windows::core::Result<()> {
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(ADVANCED), &HSTRING::from(name), REG_DWORD.0, Some(&v as *const _ as *const _), 4).ok()
    }
}

/// Tells Explorer its settings changed (what Settings does after writing them). On a worker: a broadcast can wait.
fn announce() {
    std::thread::spawn(|| unsafe {
        for what in [w!("TraySettings"), w!("ShellState"), PCWSTR::null()] {
            let mut r = 0usize;
            let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.0 as isize), SMTO_ABORTIFHUNG, 300, Some(&mut r));
        }
    });
}

fn snap_settings_off() {
    let m = marker();
    // A marker left by a run that ended badly holds the user's values: keep it, do not overwrite it with ours.
    if !m.exists() {
        let saved: Vec<String> = SNAP_VALUES.iter().map(|n| format!("{n}={}", read_dword(n).map(|v| v.to_string()).unwrap_or_else(|| "none".into()))).collect();
        if let Some(d) = m.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::write(&m, saved.join("\n")).is_err() {
            crate::log!("shell hide: could not save the snap settings, left as they are");
            return;
        }
    }
    for n in SNAP_VALUES {
        write_dword(n, Some(0));
    }
    announce();
    crate::log!("shell hide: Windows' snap bar and snap flyout off while Hull runs");
}

/// Puts the user's snap settings back if Hull changed them (also after a crash: `hull --restore`, or the next start).
pub fn restore_settings() {
    super::touchpad::restore();
    let m = marker();
    let Ok(text) = std::fs::read_to_string(&m) else { return };
    for line in text.lines() {
        let Some((name, v)) = line.split_once('=') else { continue };
        if SNAP_VALUES.contains(&name) {
            write_dword(name, v.trim().parse().ok());
        }
    }
    let _ = std::fs::remove_file(&m);
    announce();
    crate::log!("shell hide: Windows' snap settings put back");
}

#[cfg(test)]
mod tests {
    use super::is_banner;

    const MON: (f32, f32, f32, f32) = (0.0, 0.0, 1440.0, 900.0);

    #[test]
    fn banners_and_not() {
        // A banner, bottom right.
        assert!(is_banner("", 396.0, 150.0, (1030.0, 690.0, 1426.0, 840.0), MON));
        // Its title says so wherever it is.
        assert!(is_banner("New notification", 396.0, 150.0, (0.0, 0.0, 396.0, 150.0), MON));
        // The notification centre: tall.
        assert!(!is_banner("", 380.0, 820.0, (1050.0, 20.0, 1430.0, 840.0), MON));
        // Something small at the top left: not a banner.
        assert!(!is_banner("", 300.0, 100.0, (10.0, 10.0, 310.0, 110.0), MON));
    }
}
