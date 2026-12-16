//! The tray icons Windows has, found without waiting for their programs to say so.
//!
//! A program sends its icon once, to whichever tray is in front, and again only when it hears `TaskbarCreated`. Some never
//! listen for that (Stremio, and everything made with its toolkit), and some icons go to Explorer in the moment its tray is
//! in front of Hull's. Explorer does not list its icons, but two things tell them: it keeps a key for every icon there
//! ever was (`HKCU\Control Panel\NotifyIconSettings`: the program, the icon's number or GUID, its name and picture), and
//! `Shell_NotifyIconGetRect` says whether a window has an icon of that number now. The question passes through Hull's own
//! tray to Explorer's, and is answered while Explorer's taskbar is hidden too.

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID};

use crate::util;

/// An icon there has been, as Windows remembers it.
#[derive(Clone, Debug, Default)]
struct Kept {
    /// The program, lower case. Windows names some folders by a GUID.
    program: String,
    uid: u32,
    guid: Option<GUID>,
    tip: String,
    /// A PNG.
    picture: Vec<u8>,
}

/// An icon Windows shows and Hull does not know.
#[derive(Clone, Debug)]
pub struct Found {
    /// Windows of its program to ask for it (of an icon that goes by its window, that one alone).
    pub ask: Vec<isize>,
    /// The icon's window and number (None: it goes by a GUID, and nobody says whose window it is).
    pub icon: Option<(u32, u32)>,
    /// The message its window takes clicks with, where its toolkit is known to use one (else 0).
    pub callback: u32,
    pub tip: String,
    pub picture: Vec<u8>,
}

/// `{6D80…}\Steam\steam.exe` and `C:\Program Files\Steam\steam.exe` are one program. Pure.
fn is_program(kept: &str, path: &str) -> bool {
    match kept.strip_prefix('{').and_then(|k| k.split_once('}')) {
        Some((_, rest)) => rest.len() > 1 && path.ends_with(rest),
        None => !kept.is_empty() && kept == path,
    }
}

/// A GUID as programs send it: its bytes as they are in memory. Pure.
fn bytes_of(g: &GUID) -> [u8; 16] {
    let mut b = [0; 16];
    b[..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..].copy_from_slice(&g.data4);
    b
}

/// `{6BBAE539-2232-434A-A4E5-9A33560C6283}`, or None for anything else. Pure.
fn guid_from(s: &str) -> Option<GUID> {
    let hex: String = s.trim_matches(['{', '}']).split('-').collect();
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok()).flatten().map(GUID::from_u128)
}

/// Every icon Windows remembers, but Explorer's own: it adds those again for every new tray.
fn kept() -> Vec<Kept> {
    use windows::Win32::System::Registry::*;
    use windows::core::{HSTRING, PWSTR};
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(r"Control Panel\NotifyIconSettings"), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        let bytes = |sub: &HSTRING, name: &str, kind: REG_ROUTINE_FLAGS| -> Option<Vec<u8>> {
            let name = HSTRING::from(name);
            let mut n = 0u32;
            RegGetValueW(key, sub, &name, kind, None, None, Some(&mut n)).ok().ok()?;
            let mut b = vec![0u8; n as usize];
            RegGetValueW(key, sub, &name, kind, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).ok().ok()?;
            b.truncate(n as usize);
            Some(b)
        };
        let text = |sub: &HSTRING, name: &str| -> String {
            let b = bytes(sub, name, RRF_RT_REG_SZ).unwrap_or_default();
            util::from_wide(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        };
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            let sub = HSTRING::from(String::from_utf16_lossy(&name[..len as usize]));
            let program = text(&sub, "ExecutablePath").to_lowercase();
            let guid = guid_from(&text(&sub, "IconGuid"));
            let uid = bytes(&sub, "UID", RRF_RT_REG_DWORD).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
            if program.is_empty() || program.ends_with(r"\explorer.exe") || (uid.is_none() && guid.is_none()) {
                continue;
            }
            out.push(Kept { program, uid: uid.unwrap_or(0), guid, tip: text(&sub, "InitialTooltip"), picture: bytes(&sub, "IconSnapshot", RRF_RT_REG_BINARY).unwrap_or_default() });
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// Every window that could own an icon, by process: the top-level ones, and those only for messages.
fn windows_by_process() -> HashMap<u32, Vec<HWND>> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { &mut *(l.0 as *mut Vec<HWND>) }.push(h);
        BOOL(1)
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let mut after = None;
        // A window that goes meanwhile ends this early; the next look finds the rest.
        while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), after, None, None) {
            all.push(h);
            after = Some(h);
        }
    }
    let mut by: HashMap<u32, Vec<HWND>> = HashMap::new();
    for h in all {
        by.entry(util::window_pid(h)).or_default().push(h);
    }
    by.remove(&std::process::id());
    by
}

/// Whether the tray has this icon now.
fn shows(owner: HWND, uid: u32, guid: Option<GUID>) -> bool {
    let id = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: owner, uID: uid, guidItem: guid.unwrap_or_default() };
    unsafe { Shell_NotifyIconGetRect(&id) }.is_ok_and(|r| r.right > r.left)
}

/// The message a toolkit has its icons' clicks sent with, by the class of the window that owns them.
const TOOLKITS: [(&str, u32); 1] = [
    // native-windows-gui (Rust programs): its NWG_TRAY.
    ("NativeWindowsGuiWindow", WM_USER + 102),
];

/// The icons Windows shows that are not among `known` (window, number) or `guids`. Asks Explorer up to a few hundred times:
/// not for the UI thread, which has to pass the questions on.
pub fn missing(known: &[(u32, u32)], guids: &[[u8; 16]]) -> Vec<Found> {
    let programs: Vec<(String, Vec<HWND>)> = windows_by_process()
        .into_iter()
        .filter_map(|(pid, w)| util::process_path(pid).map(|p| (p.to_lowercase(), w)))
        .collect();
    let mut out: Vec<Found> = Vec::new();
    for k in kept() {
        let own: Vec<HWND> = programs.iter().filter(|p| is_program(&k.program, &p.0)).flat_map(|p| p.1.iter().copied()).collect();
        if own.is_empty() {
            continue;
        }
        if let Some(g) = k.guid {
            if !guids.contains(&bytes_of(&g)) && shows(HWND::default(), 0, k.guid) {
                out.push(Found { ask: own.iter().map(|h| h.0 as isize).collect(), icon: None, callback: 0, tip: k.tip, picture: k.picture });
            }
            continue;
        }
        for h in own {
            let id = (h.0 as usize as u32, k.uid);
            if known.contains(&id) || out.iter().any(|f| f.icon == Some(id)) || !shows(h, k.uid, None) {
                continue;
            }
            let class = util::class_name(h);
            let callback = TOOLKITS.iter().find(|t| t.0 == class).map_or(0, |t| t.1);
            out.push(Found { ask: vec![h.0 as isize], icon: Some(id), callback, tip: k.tip.clone(), picture: k.picture.clone() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_by_the_path_windows_keeps() {
        assert!(is_program(r"c:\apps\stremio.exe", r"c:\apps\stremio.exe"));
        assert!(is_program(r"{7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e}\steam\steam.exe", r"c:\program files (x86)\steam\steam.exe"));
        assert!(!is_program(r"{7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e}\steam\steam.exe", r"c:\program files (x86)\other\steam.exe"));
        assert!(!is_program("", r"c:\x.exe") && !is_program("{7c5a40ef}", r"c:\x.exe"));
    }

    #[test]
    fn guids_as_they_are_sent() {
        let g = guid_from("{6BBAE539-2232-434A-A4E5-9A33560C6283}").unwrap();
        assert_eq!(bytes_of(&g), [0x39, 0xE5, 0xBA, 0x6B, 0x32, 0x22, 0x4A, 0x43, 0xA4, 0xE5, 0x9A, 0x33, 0x56, 0x0C, 0x62, 0x83]);
        assert!(guid_from("").is_none() && guid_from("{nonsense}").is_none());
    }
}
