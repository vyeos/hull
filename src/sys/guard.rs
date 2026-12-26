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
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// Starts the guard for this process, passing Hull's own arguments so it can start Hull again.
///
/// Not directly: "End process tree" in Task Manager ends a process and every one it started, so a guard of Hull's own would
/// go with it and leave Windows without its taskbar. A process in between starts the guard and ends at once (`detach`): the
/// guard then belongs to nobody.
pub fn spawn(args: &[String]) {
    match start("--guard-for", std::process::id(), args) {
        Ok(_) => crate::log!("guard started"),
        Err(e) => crate::log!("guard not started: {e}"),
    }
}

/// The process in between: `hull --guard-for <pid> -- <hull's arguments>`.
pub fn detach(args: &[String]) {
    let Some(pid) = args.first().and_then(|s| s.parse::<u32>().ok()) else { return };
    let _ = start("--guard", pid, &after_dashes(args));
}

fn start(how: &str, pid: u32, args: &[String]) -> std::io::Result<std::process::Child> {
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg(how).arg(pid.to_string()).arg("--").args(args);
    // A group of its own: Ctrl+C in the terminal Hull was started from is not for it.
    cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.spawn()
}

/// Hull's own arguments, after the "--". Pure.
fn after_dashes(args: &[String]) -> Vec<String> {
    args.iter().skip_while(|a| *a != "--").skip(1).cloned().collect()
}

/// The guard's whole life: `hull --guard <pid> -- <hull's arguments>`.
pub fn run(args: &[String]) {
    let Some(pid) = args.first().and_then(|s| s.parse::<u32>().ok()) else { return };
    let rest = after_dashes(args);
    let started = Instant::now();
    let code = unsafe {
        // Gone before it could be watched: as good as crashed. (Nothing is done twice: a Hull that ended cleanly left nothing hidden.)
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            if !hull_running() {
                give_back();
            }
            return;
        };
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
    give_back();
    if should_restart(code, started.elapsed().as_secs()) && !hull_running() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).args(&rest).creation_flags(DETACHED_PROCESS).spawn();
        }
    }
}

pub(super) fn give_back() {
    super::appbar::show_explorer_taskbar();
    super::shell_hide::restore_settings();
    super::shell_hide::release_osd();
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
    fn hulls_own_arguments_reach_the_guard() {
        let args: Vec<String> = ["123", "--", "--all", "--", "x"].map(String::from).into();
        assert_eq!(after_dashes(&args), ["--all", "--", "x"]);
        assert!(after_dashes(&args[..1]).is_empty());
    }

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
