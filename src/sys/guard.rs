//! The guard: a second, tiny Hull process that waits for the first to end. If it ended any way but cleanly (a crash,
//! or ended from Task Manager), the guard puts Windows back as Hull would have on the way out: Explorer's taskbar, the
//! screen's work area and the snap settings. A Hull that had been running a minute or more is started again once
//! (it starts its own guard); one that dies sooner is left down, so a crash at start-up cannot repeat forever.
//!
//! It costs nothing while it waits: one thread blocked on the process handle, nothing drawn, no timers.

use std::os::windows::process::CommandExt;
use std::time::Instant;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// Starts the guard for this process, passing Hull's own arguments so it can start Hull again.
pub fn spawn(args: &[String]) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--guard").arg(std::process::id().to_string()).arg("--").args(args);
    cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    match cmd.spawn() {
        Ok(c) => crate::log!("guard started (pid {})", c.id()),
        Err(e) => crate::log!("guard not started: {e}"),
    }
}

/// The guard's whole life: `hull --guard <pid> -- <hull's arguments>`.
pub fn run(args: &[String]) {
    let Some(pid) = args.first().and_then(|s| s.parse::<u32>().ok()) else { return };
    let rest: Vec<String> = args.iter().skip_while(|a| *a != "--").skip(1).cloned().collect();
    let started = Instant::now();
    let code = unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return };
        WaitForSingleObject(h, INFINITE);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(h, &mut code);
        let _ = CloseHandle(h);
        code
    };
    if !needs_restore(code) {
        return;
    }
    // Hull did not tidy up: do it for it.
    super::appbar::show_explorer_taskbar();
    super::shell_hide::restore_settings();
    super::shell_hide::release_osd();
    if should_restart(code, started.elapsed().as_secs()) && !hull_running() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).args(&rest).creation_flags(DETACHED_PROCESS).spawn();
        }
    }
}

/// Exit code 0 is a clean exit (Hull put everything back itself). Pure.
pub fn needs_restore(code: u32) -> bool {
    code != 0
}

/// Started again only after a crash that came at least a minute in. Code 1 is "ended from Task Manager": the user
/// meant it, so Hull stays down. Pure.
pub fn should_restart(code: u32, ran_secs: u64) -> bool {
    code != 0 && code != 1 && ran_secs >= 60
}

/// Another Hull (restarted by Settings, or by hand) is already up.
fn hull_running() -> bool {
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(windows::core::w!("HullTaskbar"), windows::core::PCWSTR::null()) }.is_ok_and(|h| !h.is_invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_exits_are_left_alone_and_crashes_restart_late_only() {
        assert!(!needs_restore(0));
        assert!(needs_restore(1));
        assert!(needs_restore(0xC000_0409));
        assert!(!should_restart(1, 600), "ended from Task Manager: stays down");
        assert!(!should_restart(0xC000_0409, 5), "a crash at start-up is not repeated");
        assert!(should_restart(0xC000_0409, 600));
    }
}
