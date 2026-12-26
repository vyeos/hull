//! The apps pinned to Windows' own taskbar, to pin them on Hull's dock too. Only read.
//!
//! Desktop programs are shortcuts in a folder of the user's. Store apps, and the order, are in a list Windows keeps in the
//! registry for itself: its form is not documented, so only the names in it are looked for.

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
use windows::core::w;

use super::apps::{self, Entry, Target};

fn list() -> Vec<u8> {
    let (key, value) = (w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband"), w!("Favorites"));
    let mut n = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_BINARY, None, None, Some(&mut n)).is_err() {
            return Vec::new();
        }
        let mut b = vec![0u8; n as usize];
        if RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).is_err() {
            return Vec::new();
        }
        b.truncate(n as usize);
        b
    }
}

/// The pins (as `[dock] pinned` has them) in the order of the taskbar. `apps`: "All apps", for the Store's. On a worker with
/// COM.
pub fn read(apps: &[Entry]) -> Vec<String> {
    let mut all: Vec<(String, String)> = Vec::new();
    let folder = std::env::var_os("APPDATA").map(|d| std::path::Path::new(&d).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    for f in folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if !name.to_lowercase().ends_with(".lnk") {
            continue;
        }
        if let Some(p) = pin_of(&name, apps::shortcut(&f.path()), &std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into())) {
            all.push((name, p));
        }
    }
    all.extend(apps.iter().filter_map(|e| if let Target::Packaged(id) = &e.target { Some((id.clone(), id.clone())) } else { None }));
    in_order(&list(), all)
}

/// What a shortcut on the taskbar pins: its program. None for one that starts it in a way of its own (a site as an app), as
/// a pin is the program alone. Explorer's names no file. Pure.
fn pin_of(name: &str, link: Option<(String, String)>, windir: &str) -> Option<String> {
    match link {
        Some((program, args)) if args.trim().is_empty() && program.to_lowercase().ends_with(".exe") => Some(program),
        None if name.eq_ignore_ascii_case("File Explorer.lnk") => Some(format!(r"{windir}\explorer.exe")),
        _ => None,
    }
}

/// Those whose name is in the list, by where it is there; each pin once. Pure.
fn in_order(list: &[u8], all: Vec<(String, String)>) -> Vec<String> {
    let list = list.to_ascii_lowercase();
    let place = |name: &str| {
        let n: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>().to_ascii_lowercase();
        list.windows(n.len().max(1)).position(|w| w == n)
    };
    let mut found: Vec<(usize, String)> = all.into_iter().filter_map(|(name, pin)| Some((place(&name)?, pin))).collect();
    found.sort();
    let mut out: Vec<String> = Vec::new();
    for (_, p) in found {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_in_the_taskbars_order() {
        let mut b = vec![0u8, 7, 1];
        for s in ["File Explorer.lnk", "x", "Microsoft.WindowsStore_8wekyb3d8bbwe!App", "Größe.lnk", "FILE explorer.lnk"] {
            b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
            b.push(0);
        }
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        let all = vec![
            s("Größe.lnk", r"C:\g.exe"),
            s("Left behind.lnk", r"C:\old.exe"),
            s("microsoft.windowsstore_8wekyb3d8bbwe!App", "Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
            s("Other.App_1!App", "Other.App_1!App"),
            s("file explorer.lnk", r"C:\Windows\explorer.exe"),
            s("File Explorer.lnk", r"c:\windows\EXPLORER.exe"),
        ];
        assert_eq!(in_order(&b, all.clone()), [r"C:\Windows\explorer.exe", "Microsoft.WindowsStore_8wekyb3d8bbwe!App", r"C:\g.exe"]);
        assert!(in_order(&[], all).is_empty());
    }

    #[test]
    fn a_pin_is_a_program_alone() {
        let l = |p: &str, a: &str| Some((p.to_string(), a.to_string()));
        assert_eq!(pin_of("Edit.lnk", l(r"C:\e.exe", ""), "W"), Some(r"C:\e.exe".into()));
        assert_eq!(pin_of("Mail.lnk", l(r"C:\chrome_proxy.exe", "--app-id=x"), "W"), None);
        assert_eq!(pin_of("Notes.lnk", l(r"C:\notes.txt", ""), "W"), None);
        assert_eq!(pin_of("File Explorer.lnk", None, r"D:\Windows"), Some(r"D:\Windows\explorer.exe".into()));
        assert_eq!(pin_of("Gone.lnk", None, "W"), None);
    }
}
