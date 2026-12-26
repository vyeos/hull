//! Files on their way from one program to another: reading what is dragged or copied, and handing files on (a drag, the
//! clipboard).
//!
//! What is dragged comes as a data object. Files on this PC are in it as their paths. A browser's picture or a mail's
//! attachment is no file yet: the program gives its name and its bytes, and Hull writes them to a folder of its own
//! (`folder`). So is what another program put in the temporary folder for the drag: it deletes that as soon as it is over.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STREAM_SEEK_SET, TYMED_HGLOBAL, TYMED_ISTREAM};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, OleFlushClipboard, OleGetClipboard, OleSetClipboard, ReleaseStgMedium};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT, DragQueryFileW, HDROP, ILFree, SHCreateDataObject, SHCreateShellItemArrayFromIDLists,
    SHDoDragDrop, SHParseDisplayName,
};
use windows::core::{HSTRING, PCWSTR};

/// The most that is written for things that are no files yet. They are read while the drop waits, on the UI thread.
const MOST: usize = 256 << 20;

/// What came out of a data object.
#[derive(Default, Debug)]
pub struct Taken {
    pub paths: Vec<String>,
    /// Something in it was over `MOST` and left out.
    pub too_big: bool,
}

// --------------------------------------------------------------------------------------------------------- reading one

fn format(cf: u16, index: i32, tymed: u32) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: index, tymed }
}

fn named(name: PCWSTR) -> u16 {
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn has(d: &IDataObject, f: &FORMATETC) -> bool {
    // S_FALSE says no, and is no error.
    unsafe { d.QueryGetData(f) }.0 == 0
}

const MEM: u32 = TYMED_HGLOBAL.0 as u32;

/// Whether files on this PC are in it.
pub fn has_files(d: &IDataObject) -> bool {
    has(d, &format(CF_HDROP.0, -1, MEM))
}

/// Whether there is anything in it that can be kept as files.
pub fn can_take(d: &IDataObject) -> bool {
    has_files(d) || has(d, &format(named(CFSTR_FILEDESCRIPTORW), -1, MEM)) || only_picture(d)
}

/// A picture and nothing else (text and tables come with a picture of themselves).
fn only_picture(d: &IDataObject) -> bool {
    has(d, &format(CF_DIB.0, -1, MEM)) && !has(d, &format(CF_UNICODETEXT.0, -1, MEM))
}

/// The paths of the files in it.
pub fn files_of(d: &IDataObject) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mut m) = d.GetData(&format(CF_HDROP.0, -1, MEM)) else { return out };
        let drop = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            out.push(String::from_utf16_lossy(&buf[..len]));
        }
        ReleaseStgMedium(&mut m);
    }
    out
}

/// A block of memory's bytes, `most` of them.
fn bytes_of(g: HGLOBAL, most: usize) -> Vec<u8> {
    unsafe {
        let n = GlobalSize(g).min(most);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return Vec::new();
        }
        let v = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(g);
        v
    }
}

fn memory(d: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    unsafe {
        let mut m = d.GetData(&format(cf, -1, MEM)).ok()?;
        let v = (m.tymed == MEM).then(|| bytes_of(m.u.hGlobal, usize::MAX));
        ReleaseStgMedium(&mut m);
        v
    }
}

/// A file that a program has ready but that is nowhere on the disk.
#[derive(Debug, PartialEq)]
struct Promised {
    /// Its name, with the folders it is in when a whole folder is dragged.
    name: String,
    folder: bool,
    size: Option<u64>,
}

/// Reads a `FILEGROUPDESCRIPTORW`: a count, then 592 bytes for each file. Pure.
fn promised(b: &[u8]) -> Vec<Promised> {
    const EACH: usize = 592;
    let u32_at = |i: usize| b.get(i..i + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]])).unwrap_or(0);
    let n = (u32_at(0) as usize).min(b.len().saturating_sub(4) / EACH);
    (0..n)
        .map(|i| {
            let at = 4 + i * EACH;
            let (flags, attributes) = (u32_at(at), u32_at(at + 36));
            let name: Vec<u16> = b[at + 72..at + EACH].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            Promised {
                name: String::from_utf16_lossy(&name),
                // FD_ATTRIBUTES, FILE_ATTRIBUTE_DIRECTORY; FD_FILESIZE.
                folder: flags & 0x4 != 0 && attributes & 0x10 != 0,
                size: (flags & 0x40 != 0).then(|| (u32_at(at + 64) as u64) << 32 | u32_at(at + 68) as u64),
            }
        })
        .collect()
}

/// A name another program gave, as a path that stays inside the folder it is put in: no drives, no way up, nothing Windows
/// takes for a device. None when nothing is left of it. Pure.
fn safe_name(name: &str) -> Option<PathBuf> {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let mut out = PathBuf::new();
    for part in name.split(['\\', '/']) {
        let p: String = part.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
        let p = p.trim().trim_end_matches(['.', ' ']);
        if p.is_empty() {
            continue;
        }
        let stem = p.split('.').next().unwrap_or("").trim_end().to_uppercase();
        let port = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
        out.push(if port || DEVICES.contains(&stem.as_str()) { format!("_{p}") } else { p.to_string() });
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// The bytes of the `i`th promised file. Err: more than `most`.
fn contents(d: &IDataObject, i: usize, size: Option<u64>, most: usize) -> Result<Option<Vec<u8>>, ()> {
    if size.is_some_and(|s| s > most as u64) {
        return Err(());
    }
    unsafe {
        let Ok(mut m) = d.GetData(&format(named(CFSTR_FILECONTENTS), i as i32, MEM | TYMED_ISTREAM.0 as u32)) else { return Ok(None) };
        let out = read_medium(&m, size, most);
        ReleaseStgMedium(&mut m);
        out
    }
}

unsafe fn read_medium(m: &STGMEDIUM, size: Option<u64>, most: usize) -> Result<Option<Vec<u8>>, ()> {
    unsafe {
        if m.tymed == MEM {
            // Memory comes in whole steps: the file ends where the program said.
            let v = bytes_of(m.u.hGlobal, size.map_or(usize::MAX, |s| s as usize));
            return if v.len() > most { Err(()) } else { Ok(Some(v)) };
        }
        if m.tymed != TYMED_ISTREAM.0 as u32 {
            return Ok(None);
        }
        let Some(s) = m.u.pstm.as_ref() else { return Ok(None) };
        // Some programs hand it over read to its end.
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
        let (mut v, mut buf) = (Vec::new(), vec![0u8; 1 << 16]);
        loop {
            let mut n = 0u32;
            let hr = s.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut n));
            if hr.is_err() {
                return Ok(None);
            }
            if n == 0 {
                return Ok(Some(v));
            }
            v.extend_from_slice(&buf[..n as usize]);
            if v.len() > most {
                return Err(());
            }
        }
    }
}

/// Takes what is in a data object as files: where they are, or written to (or kept in) Hull's folder.
pub fn take(d: &IDataObject) -> Taken {
    let mut out = Taken::default();
    let paths = files_of(d);
    if !paths.is_empty() {
        out.paths = paths.into_iter().map(|p| if passing(Path::new(&p)) { keep(&p).unwrap_or(p) } else { p }).collect();
        return out;
    }
    let list = memory(d, named(CFSTR_FILEDESCRIPTORW)).map(|b| promised(&b)).unwrap_or_default();
    if list.is_empty() {
        if only_picture(d) {
            let png = memory(d, CF_DIB.0).filter(|b| b.len() <= MOST).and_then(|b| super::image::to_png(&super::clip::bmp_of(&b)?));
            out.paths.extend(png.and_then(|png| write_new(Path::new("Picture.png"), &png)));
        }
        return out;
    }
    let Some(dir) = new_folder() else { return out };
    let mut room = MOST;
    for (i, f) in list.iter().enumerate() {
        let Some(name) = safe_name(&f.name) else { continue };
        let to = dir.join(&name);
        if f.folder {
            let _ = std::fs::create_dir_all(&to);
        } else {
            match contents(d, i, f.size, room) {
                Ok(Some(v)) => {
                    room -= v.len();
                    let _ = to.parent().map(std::fs::create_dir_all);
                    if std::fs::write(&to, &v).is_err() {
                        continue;
                    }
                    mark_foreign(&to);
                }
                Ok(None) => continue,
                Err(()) => {
                    out.too_big = true;
                    continue;
                }
            }
        }
        // A folder is one thing, whatever is in it.
        if let Some(Component::Normal(top)) = name.components().next() {
            let top = dir.join(top).to_string_lossy().into_owned();
            if !out.paths.contains(&top) {
                out.paths.push(top);
            }
        }
    }
    out
}

/// Says the file came from elsewhere, as a browser does with a download: Windows and Office are careful with it.
fn mark_foreign(p: &Path) {
    let mut s = p.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    let _ = std::fs::write(s, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

// ---------------------------------------------------------------------------------------------------------- Hull's folder

/// Saved things are the real Hull's; a self-test or a Hull started for pictures has a folder of its own.
static REAL: AtomicBool = AtomicBool::new(false);

pub fn use_real_folder() {
    REAL.store(true, Ordering::SeqCst);
}

/// Where Hull keeps what it holds that has no other place.
pub fn folder() -> PathBuf {
    if !REAL.load(Ordering::SeqCst) {
        return std::env::temp_dir().join(format!("hull-shelf-{}", std::process::id()));
    }
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Hull").join("shelf")
}

/// A folder in it for one drop, so that names never meet.
fn new_folder() -> Option<PathBuf> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let base = folder();
    (0..1000).map(|i| base.join(format!("{:x}", now + i))).find(|d| !d.exists() && std::fs::create_dir_all(d).is_ok())
}

fn write_new(name: &Path, bytes: &[u8]) -> Option<String> {
    let to = new_folder()?.join(name);
    std::fs::write(&to, bytes).ok()?;
    Some(to.to_string_lossy().into_owned())
}

/// Writes something of Hull's own there, to be dragged out: where it is.
pub fn hold(name: &str, bytes: &[u8]) -> Option<String> {
    write_new(Path::new(name), bytes)
}

/// Whether `p` is inside `dir`, however either is written. Pure.
fn inside(p: &Path, dir: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
    low(p).strip_prefix(&low(dir)).is_some_and(|rest| rest.starts_with('\\'))
}

/// Whether a file is only there for the drag: in the temporary folder (and not in Hull's own).
fn passing(p: &Path) -> bool {
    let temp = std::env::temp_dir();
    if inside(p, &folder()) {
        return false;
    }
    inside(p, &temp) || temp.canonicalize().is_ok_and(|t| p.canonicalize().is_ok_and(|p| inside(&p, &t)))
}

/// Keeps a file (or folder) that is about to be deleted: a second name for the same bytes, which takes no time and no room,
/// or a copy where that cannot be.
fn keep(p: &str) -> Option<String> {
    let from = Path::new(p);
    let to = new_folder()?.join(from.file_name()?);
    link(from, &to).ok()?;
    Some(to.to_string_lossy().into_owned())
}

fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    let kind = std::fs::symlink_metadata(from)?.file_type();
    if kind.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            link(&e.path(), &to.join(e.file_name()))?;
        }
        return Ok(());
    }
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(|_| ()))
}

/// Deletes what Hull kept and holds no more. Not what is younger than a day: a program it was dropped into may still be
/// reading it.
pub fn sweep(held: &[String]) {
    let Ok(all) = std::fs::read_dir(folder()) else { return };
    for e in all.flatten() {
        let p = e.path();
        let old = e.metadata().ok().filter(|m| m.is_dir()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 86_400);
        if old && !held.iter().any(|h| inside(Path::new(h), &p)) {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------- handing them on

/// A data object with these files, as Explorer makes one: every program that takes files takes it.
pub fn object_of(paths: &[String]) -> Option<IDataObject> {
    unsafe {
        let mut ids: Vec<*const ITEMIDLIST> = Vec::new();
        for p in paths {
            let mut id = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut id, 0, None).is_ok() && !id.is_null() {
                ids.push(id);
            }
        }
        let out = (!ids.is_empty())
            .then(|| {
                // From several folders too; the second way for where the first does not do that.
                let a = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject));
                a.ok().filter(|d| files_of(d).len() == ids.len()).or_else(|| SHCreateDataObject::<_, IDataObject>(None, Some(&ids), None).ok())
            })
            .flatten();
        for id in ids {
            ILFree(Some(id));
        }
        out
    }
}

/// How a drag ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ended {
    /// Let go where nothing took it, or given up with Esc.
    Nowhere,
    Dropped,
}

/// Drags files out of `hwnd`, until the button comes up. Windows runs this thread's messages meanwhile.
pub fn drag(hwnd: HWND, paths: &[String]) -> Ended {
    let Some(d) = object_of(paths) else { return Ended::Nowhere };
    let done = unsafe { SHDoDragDrop(Some(hwnd), &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) };
    // Explorer moves files itself and answers "nothing" so that nobody deletes them again; what it did it writes into the
    // data object.
    let said = |name| memory(&d, named(name)).and_then(|b| b.first().copied()).unwrap_or(0) as u32;
    let took = done.is_ok_and(|e| e != DROPEFFECT_NONE) || said(CFSTR_LOGICALPERFORMEDDROPEFFECT) != 0 || said(CFSTR_PERFORMEDDROPEFFECT) != 0;
    if took { Ended::Dropped } else { Ended::Nowhere }
}

/// Puts files on the clipboard, to paste as from Explorer.
pub fn copy(paths: &[String]) -> bool {
    let Some(d) = object_of(paths) else { return false };
    unsafe {
        // Flushed, they stay there when Hull restarts.
        OleSetClipboard(&d).and_then(|_| OleFlushClipboard()).is_ok()
    }
}

/// What is on the clipboard, taken as files.
pub fn paste() -> Taken {
    unsafe { OleGetClipboard() }.map(|d| take(&d)).unwrap_or_default()
}

/// What to answer a program that drags something here, from what it allows: never "move", or it would delete its files. Pure.
pub fn answer(allowed: DROPEFFECT) -> DROPEFFECT {
    [DROPEFFECT_COPY, DROPEFFECT_LINK].into_iter().find(|e| allowed.0 & e.0 != 0).unwrap_or(DROPEFFECT_NONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_elsewhere_stay_in_their_folder() {
        let s = |n| safe_name(n).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(s("photo 1.jpg").as_deref(), Some("photo 1.jpg"));
        assert_eq!(s(r"trip\a.jpg").as_deref(), Some(r"trip\a.jpg"));
        assert_eq!(s(r"..\..\Startup\x.lnk").as_deref(), Some(r"Startup\x.lnk"));
        assert_eq!(s(r"C:\Windows\x.dll").as_deref(), Some(r"C_\Windows\x.dll"));
        assert_eq!(s("/etc/x").as_deref(), Some(r"etc\x"));
        assert_eq!(s("a.txt:hidden").as_deref(), Some("a.txt_hidden"));
        assert_eq!(s("nul.txt").as_deref(), Some("_nul.txt"));
        assert_eq!(s("COM1").as_deref(), Some("_COM1"));
        assert_eq!(s("what?.png. ").as_deref(), Some("what_.png"));
        assert_eq!(s(".."), None);
        assert_eq!(s(""), None);
    }

    #[test]
    fn promised_files_are_read() {
        let one = |flags: u32, attributes: u32, size: u64, name: &str| {
            let mut b = vec![0u8; 592];
            b[0..4].copy_from_slice(&flags.to_le_bytes());
            b[36..40].copy_from_slice(&attributes.to_le_bytes());
            b[64..68].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
            b[68..72].copy_from_slice(&(size as u32).to_le_bytes());
            for (i, c) in name.encode_utf16().enumerate() {
                b[72 + i * 2..74 + i * 2].copy_from_slice(&c.to_le_bytes());
            }
            b
        };
        let mut b = 2u32.to_le_bytes().to_vec();
        b.extend(one(0x44, 0x10, 0, "trip"));
        b.extend(one(0x40, 0, 5 << 32 | 7, "é.mp4"));
        let v = promised(&b);
        assert_eq!((v[0].name.as_str(), v[0].folder), ("trip", true));
        assert_eq!(v[1], Promised { name: "é.mp4".into(), folder: false, size: Some(5 << 32 | 7) });
        // Fewer than it says, or nothing.
        assert_eq!(promised(&b[..700]).len(), 1);
        assert!(promised(&[9, 0]).is_empty());
    }

    #[test]
    fn inside_a_folder() {
        let i = |p: &str, d: &str| inside(Path::new(p), Path::new(d));
        assert!(i(r"C:\Temp\7z1\a.txt", r"c:\temp\"));
        assert!(i(r"\\?\C:\Temp\a", r"C:\Temp"));
        assert!(!i(r"C:\Temporary\a", r"C:\Temp"));
        assert!(!i(r"C:\Temp", r"C:\Temp"));
    }

    #[test]
    fn never_a_move() {
        assert_eq!(answer(DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_COPY);
        assert_eq!(answer(DROPEFFECT_LINK | DROPEFFECT_MOVE), DROPEFFECT_LINK);
        assert_eq!(answer(DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }

    /// Files from two folders, through a data object and back; those in the temporary folder are kept when it is emptied.
    #[test]
    fn files_go_round() {
        unsafe {
            let _ = windows::Win32::System::Ole::OleInitialize(None);
        }
        let base = std::env::temp_dir().join(format!("hull-files-test-{}", std::process::id()));
        let (a, b) = (base.join("one").join("a.txt"), base.join("two").join("b"));
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(&a, "first").unwrap();
        std::fs::write(b.join("c.txt"), "inside").unwrap();
        let paths: Vec<String> = [&a, &b].iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let d = object_of(&paths).expect("a data object");
        assert!(has_files(&d) && can_take(&d));
        assert_eq!(files_of(&d).len(), 2, "from both folders");
        let t = take(&d);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(t.paths.len(), 2);
        assert!(t.paths.iter().all(|p| inside(Path::new(p), &folder())), "{:?}", t.paths);
        assert_eq!(std::fs::read_to_string(&t.paths[0]).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(Path::new(&t.paths[1]).join("c.txt")).unwrap(), "inside");
        // Not a day old: they stay, held or not.
        sweep(&[]);
        assert!(Path::new(&t.paths[0]).exists());
        assert!(object_of(&[base.join("gone").to_string_lossy().into_owned()]).is_none());
        let _ = std::fs::remove_dir_all(folder());
    }
}
