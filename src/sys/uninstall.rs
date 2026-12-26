//! Which uninstaller belongs to an app. Windows has a list of apps and a list of uninstallers and nothing that ties them
//! together, so they are matched by name, by the program the entry shows as its icon and by its folder. Two entries that fit
//! equally well are none: the wrong program must never go.

use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR};

use super::apps::{Entry, Target};
use crate::util;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Installed {
    pub name: String,
    pub command: String,
    icon: String,
    folder: String,
}

const LIST: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

fn text(k: HKEY, name: &str) -> String {
    let mut buf = [0u16; 2048];
    let mut n = (buf.len() * 2) as u32;
    let ok = unsafe { RegGetValueW(k, None, &HSTRING::from(name), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut n)) }.is_ok();
    if ok { util::from_wide(&buf) } else { String::new() }
}

fn number(k: HKEY, name: &str) -> u32 {
    let (mut v, mut n) = (0u32, 4u32);
    let ok = unsafe { RegGetValueW(k, None, &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)) }.is_ok();
    if ok { v } else { 0 }
}

/// What can be uninstalled, for this user and for all.
fn installed() -> Vec<Installed> {
    let mut out: Vec<Installed> = Vec::new();
    for (root, view) in [(HKEY_CURRENT_USER, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY)] {
        unsafe {
            let mut list = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(LIST), None, KEY_READ | view, &mut list).is_err() {
                continue;
            }
            let mut i = 0;
            let mut buf = [0u16; 512];
            loop {
                let mut n = buf.len() as u32;
                if RegEnumKeyExW(list, i, Some(PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                    break;
                }
                i += 1;
                let mut k = HKEY::default();
                if RegOpenKeyExW(list, &HSTRING::from(String::from_utf16_lossy(&buf[..n as usize])), None, KEY_READ | view, &mut k).is_err() {
                    continue;
                }
                let e = Installed { name: text(k, "DisplayName"), command: text(k, "UninstallString"), icon: text(k, "DisplayIcon"), folder: text(k, "InstallLocation") };
                // Parts of Windows and of other programs are not for the user to remove.
                if !e.name.is_empty() && !e.command.is_empty() && number(k, "SystemComponent") == 0 && text(k, "ParentKeyName").is_empty() && !out.contains(&e) {
                    out.push(e);
                }
                let _ = RegCloseKey(k);
            }
            let _ = RegCloseKey(list);
        }
    }
    out
}

/// A name without its version and what goes with it: "Git version 2.47.1" → "git", "7-Zip 24.08 (x64)" → "7-zip". Pure.
fn bare(name: &str) -> String {
    let low = name.to_lowercase();
    let low = low.split(" (").next().unwrap_or(&low).to_string();
    let mut words: Vec<&str> = low.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| ["version", "x64", "x86", "64-bit", "-"].contains(w) || w.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit())) {
        words.pop();
    }
    words.join(" ")
}

/// "\"C:\x\a.exe\",0" → "c:\x\a.exe". Pure.
fn icon_file(s: &str) -> String {
    let s = s.trim().trim_start_matches('"');
    let s = s.split('"').next().unwrap_or(s);
    let s = match s.rsplit_once(',') {
        Some((a, n)) if n.trim().trim_start_matches('-').bytes().all(|b| b.is_ascii_digit()) => a,
        _ => s,
    };
    s.trim().to_lowercase()
}

/// The entry an app belongs to. Pure.
fn choose(name: &str, program: Option<&str>, list: &[Installed]) -> Option<Installed> {
    let program = program.map(str::to_lowercase);
    let app = bare(name);
    let score = |e: &Installed| {
        let mut s = 0;
        if bare(&e.name) == app {
            s += 4;
        }
        if let Some(p) = &program {
            if icon_file(&e.icon) == *p {
                s += 4;
            }
            let dir = e.folder.trim().trim_matches('"').trim_end_matches('\\').to_lowercase();
            // Not a folder that everything is in.
            let own = dir.matches('\\').count() >= 2 && !dir.ends_with("\\windows\\system32");
            if own && p.starts_with(&(dir + "\\")) {
                s += 3;
            }
        }
        s
    };
    let best = list.iter().map(score).max().filter(|s| *s > 0)?;
    let mut fit = list.iter().filter(|e| score(e) == best);
    let one = fit.next()?.clone();
    // The same program listed twice is one program.
    fit.all(|e| e.command == one.command).then_some(one)
}

/// The uninstaller of an app (None: a Store app, or none that is surely its own).
pub fn of(e: &Entry) -> Option<Installed> {
    let program = match (&e.link, &e.target) {
        (_, Target::Packaged(_)) => return None,
        (Some((p, _)), _) => Some(p.clone()),
        (None, Target::Path(p)) => Some(p.clone()),
        _ => None,
    };
    choose(&e.name, program.as_deref(), &installed())
}

/// A command line in two: the program and the rest. Pure, but for looking whether a file is there.
fn split(command: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some((p, args)) = rest.split_once('"') {
            return (p.to_string(), args.trim().to_string());
        }
    }
    // Without quotes, with spaces: the longest start that is a file.
    let ends = c.match_indices(' ').map(|(i, _)| i).chain([c.len()]);
    for i in ends {
        if exists(&c[..i]) {
            return (c[..i].to_string(), c[i..].trim().to_string());
        }
    }
    let (p, args) = c.split_once(' ').unwrap_or((c, ""));
    (p.to_string(), args.trim().to_string())
}

pub fn run(i: &Installed) -> Result<(), String> {
    let (program, mut args) = split(&i.command, |p| std::path::Path::new(p).is_file());
    // Windows Installer's entries often say "change" (/I); asked to remove, it means /X.
    if util::file_name(&program).to_lowercase().trim_end_matches(".exe") == "msiexec" {
        args = args.replace("/I{", "/X{").replace("/i{", "/X{");
    }
    super::apps::run_program(&program, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, icon: &str, folder: &str) -> Installed {
        Installed { name: name.into(), command: format!("{name}-uninstall"), icon: icon.into(), folder: folder.into() }
    }

    #[test]
    fn the_right_one_or_none() {
        let list = [
            e("Git version 2.47.1", "C:\\Program Files\\Git\\git.ico", "C:\\Program Files\\Git\\"),
            e("7-Zip 24.08 (x64)", "C:\\Program Files\\7-Zip\\7zFM.exe", ""),
            e("Python 3.12.1 (64-bit)", "", ""),
            e("Python 3.13.0 (64-bit)", "", ""),
            e("Everything", "", "C:\\"),
        ];
        let of = |n: &str, p: Option<&str>| choose(n, p, &list).map(|e| e.name);
        assert_eq!(of("Git Bash", Some("C:\\Program Files\\Git\\git-bash.exe")).as_deref(), Some("Git version 2.47.1"), "by its folder");
        assert_eq!(of("7-Zip File Manager", Some("C:\\Program Files\\7-Zip\\7zFM.exe")).as_deref(), Some("7-Zip 24.08 (x64)"), "by its program");
        assert_eq!(of("7-Zip", None).as_deref(), Some("7-Zip 24.08 (x64)"), "by its name");
        assert_eq!(of("Python", None), None, "two that fit equally well");
        assert_eq!(of("Notepad", Some("C:\\Windows\\System32\\notepad.exe")), None);
    }

    #[test]
    fn commands_come_apart() {
        let there = |p: &str| p == "C:\\Program Files\\A B\\un.exe";
        assert_eq!(split("\"C:\\x y\\u.exe\" /S", there), ("C:\\x y\\u.exe".into(), "/S".into()));
        assert_eq!(split("C:\\Program Files\\A B\\un.exe /quiet x", there), ("C:\\Program Files\\A B\\un.exe".into(), "/quiet x".into()));
        assert_eq!(split("MsiExec.exe /I{AB}", there), ("MsiExec.exe".into(), "/I{AB}".into()));
        assert_eq!((bare("Git version 2.47.1"), bare("7-Zip 24.08 (x64)"), bare("2048")), ("git".into(), "7-zip".into(), "2048".into()));
        assert_eq!(icon_file("\"C:\\X\\a.exe\",-101"), "c:\\x\\a.exe");
    }
}
