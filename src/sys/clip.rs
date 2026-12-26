//! The Windows clipboard: hearing that something was copied, reading it, and putting an entry back on it.
//!
//! Hull's main window is a clipboard format listener (`AddClipboardFormatListener`): Windows sends `WM_CLIPBOARDUPDATE`
//! after each change, and what is there is read then, on the clipboard's own thread (see `clip_store`): another program may
//! hold the clipboard a moment, or make what it copied only when it is asked for.
//! What a program asks to keep out of histories is skipped, as Windows' own history does: the formats
//! `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, and `CanIncludeInClipboardHistory` set to 0
//! (password managers set them). Text (with its formatting: HTML and RTF) and pictures; files are not kept.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::{PCWSTR, w};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
/// The longest text kept (characters), the most formatting kept with it, and the biggest picture read (bytes).
const MAX_CHARS: usize = 100_000;
const MAX_RICH: usize = 2 << 20;
const MAX_PICTURE: usize = 256 << 20;

const HTML: PCWSTR = w!("HTML Format");
const RTF: PCWSTR = w!("Rich Text Format");
const PNG: PCWSTR = w!("PNG");

/// What was on the clipboard.
pub enum Copied {
    Text { text: String, html: Option<Vec<u8>>, rtf: Option<Vec<u8>> },
    /// A picture file (PNG or BMP), as bytes.
    Picture(Vec<u8>),
}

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

/// The window of whoever put there what is on the clipboard.
pub fn owner() -> Option<HWND> {
    unsafe { GetClipboardOwner() }.ok().filter(|h| !h.is_invalid())
}

/// Whether what is on the clipboard was put there by `hwnd`.
pub fn is_from(hwnd: HWND) -> bool {
    unsafe { GetClipboardOwner() }.is_ok_and(|o| o == hwnd)
}

/// Opens the clipboard, which another program may hold a moment after it changed.
fn open(owner: Option<HWND>, tries: u32) -> bool {
    for i in 0..tries {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return true;
        }
        if i + 1 < tries {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    false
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

/// The bytes of one format (None: not there, or more than `most`). The clipboard is open.
fn bytes_of(format: u32, most: usize) -> Option<Vec<u8>> {
    unsafe {
        IsClipboardFormatAvailable(format).ok()?;
        let g = HGLOBAL(GetClipboardData(format).ok()?.0);
        let n = GlobalSize(g);
        if n == 0 || n > most {
            return None;
        }
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(g);
        Some(out)
    }
}

fn text() -> Option<String> {
    unsafe {
        let g = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let p = GlobalLock(g) as *const u16;
        if p.is_null() {
            return None;
        }
        let cap = (GlobalSize(g) / 2).min(MAX_CHARS * 2);
        let all = std::slice::from_raw_parts(p, cap);
        let n = all.iter().position(|c| *c == 0).unwrap_or(cap);
        let out = String::from_utf16_lossy(&all[..n]);
        let _ = GlobalUnlock(g);
        Some(out)
    }
}

/// Formatting that comes as text: what is after its end is not part of it. Pure.
fn until_nul(mut v: Vec<u8>) -> Option<Vec<u8>> {
    let n = v.iter().position(|b| *b == 0).unwrap_or(v.len());
    v.truncate(n);
    (!v.is_empty()).then_some(v)
}

/// What is on the clipboard now, unless it is marked private (None: nothing to keep, private, or the clipboard is busy).
pub fn read() -> Option<Copied> {
    if !open(None, 15) {
        return None;
    }
    let out = (|| {
        if private() {
            return None;
        }
        if let Some(text) = text().filter(|t| !t.trim().is_empty()) {
            let rich = |name| until_nul(bytes_of(unsafe { RegisterClipboardFormatW(name) }, MAX_RICH)?);
            return Some(Copied::Text { text, html: rich(HTML), rtf: rich(RTF) });
        }
        // PNG first: it knows what is see-through.
        let png = bytes_of(unsafe { RegisterClipboardFormatW(PNG) }, MAX_PICTURE).filter(|b| b.starts_with(b"\x89PNG"));
        png.or_else(|| bmp_of(&bytes_of(CF_DIB, MAX_PICTURE)?)).map(Copied::Picture)
    })();
    unsafe {
        let _ = CloseClipboard();
    }
    out
}

/// A bitmap as it is on the clipboard (header, colours, pixels) as a BMP file: the file's own header before it. Pure.
pub fn bmp_of(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| dib.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let head = u32_at(0)?;
    if head < 40 || head as usize > dib.len() {
        return None;
    }
    let bits = u32_at(12)? >> 16;
    let (compression, used) = (u32_at(16)?, u32_at(32)?);
    let colours = if used > 0 { used.min(1 << bits.min(8)) } else if bits <= 8 { 1 << bits } else { 0 };
    // The colour masks come after the oldest header, and are part of the newer ones.
    let masks = match (head, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let pixels = 14 + head + masks + colours * 4;
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend(b"BM");
    out.extend((dib.len() as u32 + 14).to_le_bytes());
    out.extend([0; 4]);
    out.extend(pixels.to_le_bytes());
    out.extend(dib);
    Some(out)
}

/// Puts `bytes` on the clipboard, which is open, as one format.
fn set(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        // Windows owns it from here.
        SetClipboardData(format, Some(HANDLE(g.0))).is_ok()
    }
}

/// Empties the clipboard, which belongs to `owner` then, and has `f` fill it.
fn fill(owner: HWND, f: impl FnOnce() -> bool) -> bool {
    if !open(Some(owner), 5) {
        return false;
    }
    unsafe {
        let _ = EmptyClipboard();
        let ok = f();
        let _ = CloseClipboard();
        ok
    }
}

/// Puts plain text on the clipboard.
pub fn write(owner: HWND, text: &str) -> bool {
    write_rich(owner, text, None, None)
}

/// Puts text on the clipboard, with its formatting for the programs that take it.
pub fn write_rich(owner: HWND, text: &str, html: Option<&[u8]>, rtf: Option<&[u8]>) -> bool {
    let wide: Vec<u8> = text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
    fill(owner, || {
        for (name, v) in [(HTML, html), (RTF, rtf)] {
            if let Some(v) = v {
                let ended: Vec<u8> = v.iter().copied().chain(std::iter::once(0)).collect();
                set(unsafe { RegisterClipboardFormatW(name) }, &ended);
            }
        }
        set(CF_UNICODETEXT, &wide)
    })
}

/// Puts a picture on the clipboard: the PNG as it is, and a bitmap for the programs that know only those (`dib_of`).
pub fn write_picture(owner: HWND, png: &[u8], dib: &[u8]) -> bool {
    fill(owner, || {
        set(unsafe { RegisterClipboardFormatW(PNG) }, png);
        set(CF_DIB, dib)
    })
}

/// A picture as a clipboard bitmap: 32 bits, the bottom row first, on white where it is see-through (programs that take
/// only bitmaps know nothing of that). Pure.
pub fn dib_of(i: &super::image::Image) -> Vec<u8> {
    let mut out = Vec::with_capacity(40 + i.px.len());
    out.extend(40u32.to_le_bytes());
    out.extend((i.w as i32).to_le_bytes());
    out.extend((i.h as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 24]);
    for row in i.px.chunks_exact((i.w * 4) as usize).rev() {
        for p in row.chunks_exact(4) {
            // Premultiplied: what is missing to solid is white.
            let w = 255 - p[3];
            out.extend([p[0].saturating_add(w), p[1].saturating_add(w), p[2].saturating_add(w), 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_there_and_back() {
        // Two by two, one pixel half see-through: (blue, green / red, clear).
        let px = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 128, 128, 0, 0, 0, 0];
        let dib = dib_of(&crate::sys::image::new(2, 2, px));
        assert_eq!(dib.len(), 40 + 16);
        // The bottom row first; on white.
        assert_eq!(dib[40..48], [127, 127, 255, 255, 255, 255, 255, 255]);
        let bmp = bmp_of(&dib).unwrap();
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54, "where the pixels begin");
        let back = crate::util::with_mta(|| crate::sys::image::decode(&bmp, 100)).unwrap();
        assert_eq!((back.w, back.h), (2, 2));
        assert_eq!(back.px[..8], [255, 0, 0, 255, 0, 255, 0, 255]);
    }

    /// With a clipboard of the test's own: each window station has one, and a process can make itself another.
    #[test]
    fn copied_and_read_again() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
        windows::core::link!("user32.dll" "system" fn CreateWindowStationW(name: PCWSTR, flags: u32, access: u32, security: *const u8) -> *mut u8);
        windows::core::link!("user32.dll" "system" fn SetProcessWindowStation(station: *mut u8) -> i32);
        windows::core::link!("user32.dll" "system" fn CreateDesktopW(name: PCWSTR, device: PCWSTR, mode: *const u8, flags: u32, access: u32, security: *const u8) -> *mut u8);
        windows::core::link!("user32.dll" "system" fn SetThreadDesktop(desktop: *mut u8) -> i32);
        let hwnd = unsafe {
            let station = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, std::ptr::null());
            assert!(!station.is_null() && SetProcessWindowStation(station) != 0);
            let desktop = CreateDesktopW(w!("hull-test"), PCWSTR::null(), std::ptr::null(), 0, 0x1FF, std::ptr::null());
            assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap()
        };
        assert!(read().is_none(), "nothing there yet, and not the user's clipboard");

        assert!(write_rich(hwnd, "naïve ✓", Some(b"Version:0.9 <b>x</b>"), Some(b"{\\rtf1 x}")) && is_from(hwnd));
        let Some(Copied::Text { text, html, rtf }) = read() else { panic!("no text") };
        assert_eq!((text.as_str(), html.as_deref(), rtf.as_deref()), ("naïve ✓", Some(&b"Version:0.9 <b>x</b>"[..]), Some(&b"{\\rtf1 x}"[..])));
        assert!(write(hwnd, "plain"));
        assert!(matches!(read(), Some(Copied::Text { text, html: None, rtf: None }) if text == "plain"), "the formatting is gone");

        crate::util::with_mta(|| {
            let picture = crate::sys::image::new(3, 2, [10, 20, 30, 255].repeat(6));
            let dib = dib_of(&picture);
            let png = crate::sys::image::to_png(&bmp_of(&dib).unwrap()).unwrap();
            assert!(write_picture(hwnd, &png, &dib));
            assert!(matches!(read(), Some(Copied::Picture(p)) if p.starts_with(b"\x89PNG")));
            // From a program that gives only a bitmap.
            assert!(fill(hwnd, || set(CF_DIB, &dib)));
            let Some(Copied::Picture(p)) = read() else { panic!("no picture") };
            let back = crate::sys::image::decode(&p, 100).unwrap();
            assert_eq!((back.w, back.h, &back.px), (3, 2, &picture.px));
        });

        // As a password manager marks what it copies.
        for (mark, v) in [(w!("ExcludeClipboardContentFromMonitorProcessing"), 1u32), (w!("CanIncludeInClipboardHistory"), 0)] {
            assert!(fill(hwnd, || set(unsafe { RegisterClipboardFormatW(mark) }, &v.to_le_bytes()) && set(CF_UNICODETEXT, &[65, 0, 0, 0])));
            assert!(read().is_none(), "private");
        }
    }

    #[test]
    fn bitmaps_that_are_not() {
        assert!(bmp_of(&[]).is_none());
        assert!(bmp_of(&[40, 0, 0, 0, 1]).is_none());
        assert!(bmp_of(&[255; 60]).is_none());
        // Colours and masks before the pixels.
        let mut head = vec![0u8; 48];
        head[0] = 40;
        head[14] = 8;
        assert_eq!(u32::from_le_bytes(bmp_of(&head).unwrap()[10..14].try_into().unwrap()), 54 + 1024);
        (head[14], head[16]) = (32, 3);
        assert_eq!(u32::from_le_bytes(bmp_of(&head).unwrap()[10..14].try_into().unwrap()), 54 + 12);
    }

    #[test]
    fn formatting_ends_at_its_end() {
        assert_eq!(until_nul(b"<b>a</b>\0junk".to_vec()).unwrap(), b"<b>a</b>");
        assert!(until_nul(vec![0, 1]).is_none());
    }
}
