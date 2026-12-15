//! Which mode Hull runs in, and the calls only a real shell makes.
//!
//! Beside: Explorer owns the shell window. Shell: nobody does (Hull was started by Winlogon, or Explorer was closed).
//! Everything here that CHANGES the system runs only in Shell mode, and checks the mode again right before it acts.

use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    ARW_HIDE, GetShellWindow, MINIMIZEDMETRICS, SPI_GETMINIMIZEDMETRICS, SPI_SETMINIMIZEDMETRICS, SPI_SETWORKAREA,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;

use crate::util;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Explorer is the shell; Hull runs beside it and changes as little as it can.
    Beside,
    /// No other shell: Hull is the shell.
    Shell,
}

/// Who owns the shell window now (read-only).
pub fn detect() -> Mode {
    let hwnd = unsafe { GetShellWindow() };
    if hwnd.is_invalid() {
        return Mode::Shell;
    }
    let pid = util::window_pid(hwnd);
    if pid == std::process::id() {
        return Mode::Shell;
    }
    Mode::Beside
}

/// The program that owns the shell window, for the probe.
pub fn shell_owner() -> String {
    let hwnd = unsafe { GetShellWindow() };
    if hwnd.is_invalid() {
        return "(nobody)".into();
    }
    let pid = util::window_pid(hwnd);
    let path = util::process_path(pid).unwrap_or_else(|| format!("pid {pid}"));
    format!("{} [{}]", util::file_name(&path), util::class_name(hwnd))
}

/// Undocumented but stable user32 exports every shell replacement uses (ManagedShell, Cairo, bbLean, ReactOS). They are
/// not in the SDK's import library, so they are looked up at run time.
fn user32_fn(name: &[u8]) -> Option<unsafe extern "system" fn(HWND) -> i32> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let m = GetModuleHandleW(w!("user32.dll")).ok()?;
        let f = GetProcAddress(m, windows::core::PCSTR(name.as_ptr()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(HWND) -> i32>(f))
    }
}

/// Makes `desktop` the shell window and `taskman` the task manager window (Shell mode only).
pub fn become_shell(desktop: HWND, taskman: HWND) -> bool {
    if detect() != Mode::Shell {
        return false;
    }
    let a = user32_fn(b"SetShellWindow\0").map(|f| unsafe { f(desktop) }).unwrap_or(0);
    let b = user32_fn(b"SetTaskmanWindow\0").map(|f| unsafe { f(taskman) }).unwrap_or(0);
    crate::log!("shell: SetShellWindow={a} SetTaskmanWindow={b}");
    signal_shell_ready();
    a != 0
}

/// Tells programs that wait for the shell (some installers, Windows' own components) that it is ready.
/// The event exists only in a session where Winlogon started a shell; beside Explorer it was signalled long ago.
pub fn signal_shell_ready() {
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, w!("ShellDesktopSwitchEvent")) {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
            crate::log!("shell: ShellDesktopSwitchEvent signalled");
        }
    }
}

/// Without a shell Windows draws minimized windows as small title bars at the bottom left. A shell hides them off-screen
/// (`ARW_HIDE`), as Explorer does. Not written to the profile and not broadcast. Shell mode only.
pub fn hide_minimized_bars() {
    if detect() != Mode::Shell {
        return;
    }
    unsafe {
        let mut m = MINIMIZEDMETRICS { cbSize: std::mem::size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
        let size = m.cbSize;
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, size, Some(&mut m as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() {
            m.iArrange.0 |= ARW_HIDE;
            let _ = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, size, Some(&mut m as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
    }
}

/// Sets the primary monitor's work area (the part maximized windows fill). Shell mode only: beside Explorer the work area is
/// Explorer's to manage, and Hull asks for its strip through `SHAppBarMessage` instead.
pub fn set_work_area(rc: RECT) -> bool {
    if detect() != Mode::Shell {
        return false;
    }
    let mut rc = rc;
    unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut rc as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() }
}
