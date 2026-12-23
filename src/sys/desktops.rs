//! Virtual desktops: how many there are and which one is shown (read from Explorer's registry key), and moving between
//! them (the same Ctrl+Win+Left/Right Windows answers; Hull's keyboard layer lets injected keys through).
//!
//! The documented interface (`IVirtualDesktopManager`) only says which desktop a window is on; the count and the current one
//! are kept by Explorer under `HKCU\...\Explorer\VirtualDesktops` as GUID lists, which every Windows 10 and 11 build writes.
//! Without Explorer (Shell mode) there are no virtual desktops: the switcher then shows one.

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
use windows::core::w;

const KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");

fn binary(name: windows::core::PCWSTR) -> Vec<u8> {
    let mut len: u32 = 0;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_BINARY, None, None, Some(&mut len)).is_err() || len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; len as usize];
        if RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)).is_err() {
            return Vec::new();
        }
        buf.truncate(len as usize);
        buf
    }
}

/// Where Windows keeps the desktops, in the user's registry: it says when that changes.
pub const WHERE: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

/// (count, current index). At least one desktop.
pub fn read() -> (usize, usize) {
    if let Some(d) = crate::ui::film::desks() {
        return d;
    }
    let ids = binary(w!("VirtualDesktopIDs"));
    let cur = binary(w!("CurrentVirtualDesktop"));
    position(&ids, &cur)
}

/// Where `cur` (16 bytes) is in `ids` (16 bytes each). Pure.
pub fn position(ids: &[u8], cur: &[u8]) -> (usize, usize) {
    let n = (ids.len() / 16).max(1);
    let i = if cur.len() == 16 { ids.chunks(16).position(|c| c == cur).unwrap_or(0) } else { 0 };
    (n, i)
}

/// Moves `delta` desktops to the right (negative: left), on a worker: each step is Ctrl+Win+Arrow, then a short pause.
pub fn switch(delta: i32) {
    if delta == 0 {
        return;
    }
    std::thread::spawn(move || {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let arrow = if delta > 0 { VK_RIGHT } else { VK_LEFT };
        let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) } | if vk == VK_RIGHT || vk == VK_LEFT { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) },
                    ..Default::default()
                },
            },
        };
        for _ in 0..delta.unsigned_abs() {
            let seq = [key(VK_LCONTROL, false), key(VK_LWIN, false), key(arrow, false), key(arrow, true), key(VK_LWIN, true), key(VK_LCONTROL, true)];
            unsafe {
                SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
            }
            std::thread::sleep(std::time::Duration::from_millis(180));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_current() {
        let mut ids = vec![1u8; 16];
        ids.extend([2u8; 16]);
        ids.extend([3u8; 16]);
        assert_eq!(position(&ids, &[3u8; 16]), (3, 2));
        assert_eq!(position(&ids, &[9u8; 16]), (3, 0));
        assert_eq!(position(&[], &[]), (1, 0));
    }
}
