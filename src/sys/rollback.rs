//! The way back from an update that does not work. Before the installer runs, Hull puts a copy of itself aside and starts
//! that copy as a minder: it waits for the new Hull to be there and to stay for a while. One that does not come up, dies or
//! hangs is taken away again, the old one put back and started, and the version is noted, so Hull does not put it in by
//! itself a second time.
//!
//! The copy stays in `%LOCALAPPDATA%\Hull\previous` until the next update.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL};
use windows::core::{PCWSTR, w};

use super::update::{self, Version};
use crate::util;

const FILES: [&str; 2] = ["hull.exe", "hull.com"];
/// The installer has this long, then the new Hull this long to show, and to stay.
const INSTALLS: Duration = Duration::from_secs(5 * 60);
const SHOWS: Duration = Duration::from_secs(45);
const STAYS: u32 = 20_000;
const DETACHED: u32 = 0x0000_0008 | 0x0800_0000 | 0x0000_0200;

fn data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Hull")
}

fn aside() -> PathBuf {
    data().join("previous")
}

fn note() -> PathBuf {
    data().join("update-did-not-start")
}

/// The version that was put in and did not work, if any.
pub fn failed() -> Option<Version> {
    std::fs::read_to_string(note()).ok().and_then(|s| update::parse(&s))
}

/// The version is about to be put in: this Hull goes aside, and its copy minds the new one. Without it the update goes on as
/// ever, only without a way back.
pub fn prepare(new: Version) -> Result<(), String> {
    let _ = std::fs::remove_file(note());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = exe.parent().ok_or("no folder")?;
    let to = aside();
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    for f in FILES {
        std::fs::copy(home.join(f), to.join(f)).map_err(|e| format!("{f}: {e}"))?;
    }
    std::process::Command::new(to.join(FILES[0])).arg("--mind-update").arg(home).arg(update::name(new)).creation_flags(DETACHED).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// What became of the new Hull.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// It never showed.
    None,
    /// It ended, with this code.
    Exit(u32),
    /// It is still there, and answers or not.
    There(bool),
}

/// Whether the new Hull is good to stay. One that was quit (code 0) worked: the user, or a sign-out, ended it. Pure.
fn good(e: End) -> bool {
    matches!(e, End::There(true) | End::Exit(0))
}

/// The minder's whole life: `hull --mind-update <folder> <version>`.
pub fn mind(args: &[String]) {
    let [home, new, ..] = args else { return };
    let (home, old) = (PathBuf::from(home), aside());
    let exe = home.join(FILES[0]);
    // The installer that failed, or was refused, left the old one where it is.
    if !wait_replaced(&exe, &old.join(FILES[0])) {
        return;
    }
    if good(watch(&exe)) {
        return;
    }
    end_all(&exe);
    let back = FILES.iter().all(|f| (0..20).any(|_| std::fs::copy(old.join(f), home.join(f)).is_ok() || { std::thread::sleep(Duration::from_millis(250)); false }));
    if !back {
        // Then at least Windows has its taskbar.
        return super::guard::give_back();
    }
    let _ = std::fs::write(note(), new);
    let _ = std::process::Command::new(&exe).creation_flags(DETACHED).spawn();
}

fn wait_replaced(exe: &Path, old: &Path) -> bool {
    let until = Instant::now() + INSTALLS;
    let Ok(was) = std::fs::read(old) else { return false };
    while Instant::now() < until {
        std::thread::sleep(Duration::from_secs(1));
        // Another size, or as large with something else in it.
        let differs = std::fs::metadata(exe).is_ok_and(|m| m.len() > 0 && m.len() != was.len() as u64) || std::fs::read(exe).is_ok_and(|b| !b.is_empty() && b != was);
        if differs {
            return true;
        }
    }
    false
}

fn watch(exe: &Path) -> End {
    let until = Instant::now() + SHOWS;
    loop {
        if let Some((h, pid)) = window_of(exe) {
            let end = unsafe {
                let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return End::None };
                let end = if WaitForSingleObject(p, STAYS) == WAIT_TIMEOUT {
                    End::There(SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 4000, None).0 != 0)
                } else {
                    let mut code = 1;
                    let _ = GetExitCodeProcess(p, &mut code);
                    End::Exit(code)
                };
                let _ = CloseHandle(p);
                end
            };
            return end;
        }
        if Instant::now() > until {
            return End::None;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

fn is_at(pid: u32, exe: &Path) -> bool {
    util::process_path(pid).is_some_and(|p| p.eq_ignore_ascii_case(&exe.to_string_lossy()))
}

fn window_of(exe: &Path) -> Option<(HWND, u32)> {
    let h = unsafe { FindWindowW(w!("HullTaskbar"), PCWSTR::null()) }.ok().filter(|h| !h.is_invalid())?;
    let pid = util::window_pid(h);
    is_at(pid, exe).then_some((h, pid))
}

/// Ends every process of the program, its guard too: one of them holds the file.
fn end_all(exe: &Path) {
    let mut ids = [0u32; 4096];
    let mut n = 0;
    unsafe {
        if EnumProcesses(ids.as_mut_ptr(), std::mem::size_of_val(&ids) as u32, &mut n).is_err() {
            return;
        }
        for pid in ids.iter().take(n as usize / 4).filter(|p| is_at(**p, exe)) {
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, *pid) {
                let _ = TerminateProcess(p, 1);
                WaitForSingleObject(p, 3000);
                let _ = CloseHandle(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hull_that_works_stays() {
        assert!(good(End::There(true)));
        assert!(good(End::Exit(0)), "somebody quit it, so it was up");
        for e in [End::None, End::There(false), End::Exit(1), End::Exit(0xC000_0005)] {
            assert!(!good(e), "{e:?}");
        }
    }
}
