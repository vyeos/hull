//! The programs Windows starts at sign-in. Explorer runs them only when it is the shell, so in Shell mode Hull must.
//!
//! Sources, in Explorer's order (RustyFiles' `startup/mod.rs`, ManagedShell's `StartupRunner.cs`):
//! 1. `...\Policies\Explorer\Run` (HKLM, HKLM 32-bit, HKCU)
//! 2. `...\CurrentVersion\Run` (HKLM, HKLM 32-bit, HKCU), minus what the user switched off in `Explorer\StartupApproved`
//! 3. `...\CurrentVersion\RunOnce` (HKCU only: HKLM's cannot be deleted without admin rights, so they would run at every sign-in)
//! 4. the user's and the common Startup folders, minus what is switched off in `StartupApproved\StartupFolder`
//!
//! `list()` only reads. `run()` starts programs and deletes RunOnce values, and refuses unless Hull is the shell.

use std::path::PathBuf;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::sys::mode::{self, Mode};
use crate::util;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    PolicyRun,
    Run,
    RunOnce,
    StartupFolder,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub source: Source,
    /// Where it was found, for the listing (`HKCU\...\Run`, a folder).
    #[allow(dead_code)]
    pub place: String,
    pub name: String,
    pub command: String,
    pub enabled: bool,
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const POLICY_RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// The values of a key as (name, string data), with `%VARIABLES%` expanded.
fn values(root: HKEY, path: &str, wow32: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        let access = KEY_READ | if wow32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY };
        if RegOpenKeyExW(root, &HSTRING::from(path), None, access, &mut key) != ERROR_SUCCESS {
            return out;
        }
        for i in 0.. {
            let mut name = vec![0u16; 512];
            let mut name_len = name.len() as u32;
            let mut data = vec![0u8; 8192];
            let mut data_len = data.len() as u32;
            let mut ty = 0u32;
            let r = RegEnumValueW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut name_len, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut data_len));
            if r != ERROR_SUCCESS {
                break;
            }
            if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
                continue;
            }
            let units: Vec<u16> = data[..data_len as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let cmd = expand(&util::from_wide(&units));
            out.push((util::from_wide(&name[..name_len as usize]), cmd));
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// `StartupApproved` values: the first byte even means on, odd means off. Missing means on. Pure.
pub fn approved_from_bytes(bytes: &[u8]) -> bool {
    bytes.first().is_none_or(|b| b % 2 == 0)
}

fn approved(root: HKEY, sub: &str, name: &str) -> bool {
    unsafe {
        let mut data = [0u8; 16];
        let mut len = data.len() as u32;
        let path = HSTRING::from(format!("{APPROVED}\\{sub}"));
        let r = RegGetValueW(root, &path, &HSTRING::from(name), RRF_RT_REG_BINARY, None, Some(data.as_mut_ptr() as *mut _), Some(&mut len));
        if r != ERROR_SUCCESS {
            return true;
        }
        approved_from_bytes(&data[..len as usize])
    }
}

pub fn expand(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let w = util::wide(s);
    let mut buf = vec![0u16; 4096];
    let n = unsafe { ExpandEnvironmentStringsW(PCWSTR(w.as_ptr()), Some(&mut buf)) };
    if n == 0 { s.to_string() } else { util::from_wide(&buf) }
}

/// Everything Windows would start, in order, enabled or not. Read-only.
pub fn list() -> Vec<Item> {
    let mut out = Vec::new();
    let roots = [(HKEY_LOCAL_MACHINE, "HKLM", false), (HKEY_LOCAL_MACHINE, "HKLM32", true), (HKEY_CURRENT_USER, "HKCU", false)];
    for (root, label, wow) in roots {
        for (name, command) in values(root, POLICY_RUN, wow) {
            out.push(Item { source: Source::PolicyRun, place: format!("{label}\\{POLICY_RUN}"), name, command, enabled: true });
        }
    }
    for (root, label, wow) in roots {
        let sub = if wow { "Run32" } else { "Run" };
        for (name, command) in values(root, RUN, wow) {
            let enabled = approved(root, sub, &name);
            out.push(Item { source: Source::Run, place: format!("{label}\\{RUN}"), name, command, enabled });
        }
    }
    for (name, command) in values(HKEY_CURRENT_USER, RUN_ONCE, false) {
        out.push(Item { source: Source::RunOnce, place: format!("HKCU\\{RUN_ONCE}"), name, command, enabled: true });
    }
    for (id, root) in [(FOLDERID_Startup, HKEY_CURRENT_USER), (FOLDERID_CommonStartup, HKEY_LOCAL_MACHINE)] {
        let Some(dir) = known(&id) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let enabled = approved(root, "StartupFolder", &name);
            out.push(Item {
                source: Source::StartupFolder,
                place: dir.to_string_lossy().into_owned(),
                name,
                command: e.path().to_string_lossy().into_owned(),
                enabled,
            });
        }
    }
    out
}

fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = util::pwstr_to_string(p);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        Some(PathBuf::from(s))
    }
}

/// Splits a command line into program and arguments as `CreateProcess` does: a quoted program, or the text up to the first
/// space after which an existing file ends. Pure apart from the file check `exists`.
pub fn split_command(cmd: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    // Unquoted paths with spaces: try each space from the left and take the first prefix that is a file.
    for (i, _) in cmd.match_indices(' ') {
        let head = &cmd[..i];
        if exists(head) || exists(&format!("{head}.exe")) {
            return (head.to_string(), cmd[i + 1..].trim().to_string());
        }
    }
    match cmd.split_once(' ') {
        Some((a, b)) if !exists(cmd) => (a.to_string(), b.trim().to_string()),
        _ => (cmd.to_string(), String::new()),
    }
}

/// Starts every enabled item, deleting each RunOnce value before its program starts (as Windows does). Shell mode only.
pub fn run() -> Result<usize, String> {
    run_filtered(|_| true)
}

/// `run`, for the entries `keep` accepts only (the self-test starts just its own entry).
pub fn run_filtered(keep: impl Fn(&Item) -> bool) -> Result<usize, String> {
    if mode::detect() != Mode::Shell {
        return Err("Explorer is the shell and has already started these programs".into());
    }
    let mut started = 0;
    for item in list().into_iter().filter(|i| i.enabled && keep(i)) {
        if item.source == Source::RunOnce {
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_ONCE), &HSTRING::from(item.name.trim_start_matches(['!', '*'])));
            }
        }
        let (program, args) = split_command(&item.command, |p| std::path::Path::new(p).is_file());
        if start(&program, &args) {
            started += 1;
        } else {
            crate::log!("startup: could not start {}", item.name);
        }
        // A short stagger, so sign-in is not one burst of disk reads.
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    Ok(started)
}

fn start(program: &str, args: &str) -> bool {
    use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let p = HSTRING::from(program);
    let a = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(p.as_ptr()),
        lpParameters: if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info).is_ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_bytes() {
        assert!(approved_from_bytes(&[]));
        assert!(approved_from_bytes(&[2, 0, 0]));
        assert!(approved_from_bytes(&[6]));
        assert!(!approved_from_bytes(&[3, 0, 0]));
    }

    #[test]
    fn splits_commands() {
        let none = |_: &str| false;
        assert_eq!(split_command("\"C:\\Program Files\\A\\a.exe\" --min", none), ("C:\\Program Files\\A\\a.exe".into(), "--min".into()));
        assert_eq!(split_command("C:\\x\\b.exe /s", none), ("C:\\x\\b.exe".into(), "/s".into()));
        let exists = |p: &str| p == "C:\\Program Files\\C\\c.exe";
        assert_eq!(split_command("C:\\Program Files\\C\\c.exe -t", exists), ("C:\\Program Files\\C\\c.exe".into(), "-t".into()));
        assert_eq!(split_command("notepad.exe", none), ("notepad.exe".into(), "".into()));
    }
}
