//! Clipboard history: the text copied while Hull runs, newest first, to paste again from Win+V.
//!
//! Hull's main window is a clipboard format listener (`AddClipboardFormatListener`): Windows sends `WM_CLIPBOARDUPDATE`
//! after each change, and the text is read then. Kept IN MEMORY ONLY, never written or logged, and gone when Hull ends.
//! What a program asks to keep out of histories is skipped, as Windows' own history does: the formats
//! `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, and `CanIncludeInClipboardHistory` set to 0
//! (password managers set them). Text only: pictures and files are not kept.

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::w;

const CF_UNICODETEXT: u32 = 13;
/// The most entries kept, and the longest text kept (characters).
pub const MAX_ITEMS: usize = 30;
const MAX_CHARS: usize = 100_000;

/// Starts listening on `hwnd` (Hull's main window gets `WM_CLIPBOARDUPDATE`).
pub fn listen(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            let _ = AddClipboardFormatListener(hwnd);
        } else {
            let _ = RemoveClipboardFormatListener(hwnd);
        }
    }
}

/// Whether the program that copied asked to keep this out of clipboard histories.
fn private() -> bool {
    unsafe {
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let ignore = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
        if IsClipboardFormatAvailable(exclude).is_ok() || IsClipboardFormatAvailable(ignore).is_ok() {
            return true;
        }
        let can = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(can).is_ok() {
            if let Ok(h) = GetClipboardData(can) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u32;
                let allowed = p.is_null() || GlobalSize(g) < 4 || *p != 0;
                let _ = GlobalUnlock(g);
                return !allowed;
            }
        }
        false
    }
}

/// The clipboard's text now, unless it is marked private (None: no text, private, or the clipboard is busy).
pub fn read_new() -> Option<String> {
    unsafe {
        // Another program may hold it a moment after it changed.
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !opened {
            return None;
        }
        let mut out = None;
        if !private() {
            if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u16;
                if !p.is_null() {
                    let cap = (GlobalSize(g) / 2).min(MAX_CHARS * 2);
                    let mut n = 0;
                    while n < cap && *p.add(n) != 0 {
                        n += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                    let _ = GlobalUnlock(g);
                }
            }
        }
        let _ = CloseClipboard();
        out.filter(|s| !s.trim().is_empty())
    }
}

/// Puts text on the clipboard (to paste it).
pub fn write(owner: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = (|| {
            let g = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let p = GlobalLock(g) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(g.0))).ok()
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// Adds a copied text to the history: first, once (an earlier copy of the same text moves up), at most `MAX_ITEMS`, with
/// pinned entries kept. Pure.
pub fn remember(list: &mut Vec<(String, bool)>, text: String) {
    let pinned = list.iter().find(|(t, _)| *t == text).is_some_and(|(_, p)| *p);
    list.retain(|(t, _)| *t != text);
    list.insert(0, (text, pinned));
    while list.len() > MAX_ITEMS {
        match list.iter().rposition(|(_, p)| !*p) {
            Some(i) => {
                list.remove(i);
            }
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_once_and_bounded() {
        let mut l = Vec::new();
        remember(&mut l, "a".into());
        remember(&mut l, "b".into());
        remember(&mut l, "a".into());
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        l[1].1 = true; // "b" pinned
        for i in 0..(MAX_ITEMS + 5) {
            remember(&mut l, format!("x{i}"));
        }
        assert_eq!(l.len(), MAX_ITEMS);
        assert!(l.iter().any(|(t, p)| t == "b" && *p), "a pinned entry stays");
    }
}
