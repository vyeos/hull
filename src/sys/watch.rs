//! Waiting for a folder or a registry key to change, instead of looking every so often.

use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, ResetEvent, WaitForMultipleObjects};
use windows::core::HSTRING;

/// What of a folder is waited for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Of {
    /// Files and folders that come, go or are renamed, in the folders below too.
    Names,
    /// Folders that come or go in the folder itself.
    Folders,
    /// Files written in the folder itself.
    Files,
}

struct Dir {
    handle: HANDLE,
    of: Of,
    // Windows writes to both while it waits: they stay where they are.
    buf: Box<[u32; 4096]>,
    over: Box<OVERLAPPED>,
}

enum Source {
    Dir(Dir),
    Key(HKEY),
}

struct One {
    id: usize,
    event: HANDLE,
    source: Source,
}

/// Something changed.
#[derive(Debug, PartialEq)]
pub struct Change {
    pub id: usize,
    /// The names of what did, from the folder on. None: too many to say, or not a folder.
    pub names: Option<Vec<String>>,
}

#[derive(Default)]
pub struct Watch {
    all: Vec<One>,
}

impl Watch {
    /// Waits for a folder too; its changes come with `id`. False: this one cannot be watched (it is not there, or on a server
    /// that does not tell).
    pub fn folder(&mut self, id: usize, path: &std::path::Path, of: Of) -> bool {
        unsafe {
            let Ok(handle) = CreateFileW(
                &HSTRING::from(path),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            ) else {
                return false;
            };
            self.add(id, Source::Dir(Dir { handle, of, buf: Box::new([0; 4096]), over: Box::default() }))
        }
    }

    /// Waits for a key of the user's registry and those below it.
    pub fn key(&mut self, id: usize, path: &str) -> bool {
        let mut key = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_NOTIFY, &mut key) }.is_err() {
            return false;
        }
        self.add(id, Source::Key(key))
    }

    fn add(&mut self, id: usize, source: Source) -> bool {
        let Ok(event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            source.close();
            return false;
        };
        let mut one = One { id, event, source };
        if one.begin() {
            self.all.push(one);
            return true;
        }
        one.end();
        false
    }

    pub fn has(&self, id: usize) -> bool {
        self.all.iter().any(|o| o.id == id)
    }

    /// Sleeps until something changes, at most this long (None: as long as it takes). What can no longer be watched (its
    /// drive went) is reported once and then left out.
    pub fn wait(&mut self, most: Option<Duration>) -> Option<Change> {
        let ms = most.map_or(INFINITE, |d| d.as_millis().min(INFINITE as u128 - 1) as u32);
        if self.all.is_empty() {
            std::thread::sleep(Duration::from_millis(ms as u64));
            return None;
        }
        let events: Vec<HANDLE> = self.all.iter().map(|o| o.event).collect();
        let r = unsafe { WaitForMultipleObjects(&events, false, ms) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        let one = self.all.get_mut(r)?;
        let change = Change { id: one.id, names: one.taken() };
        if !one.begin() {
            self.all.remove(r).end();
        }
        Some(change)
    }
}

impl Source {
    fn close(&self) {
        unsafe {
            match self {
                Source::Dir(d) => {
                    let _ = CloseHandle(d.handle);
                }
                Source::Key(k) => {
                    let _ = RegCloseKey(*k);
                }
            }
        }
    }
}

impl One {
    /// Asks to be told of the next change.
    fn begin(&mut self) -> bool {
        unsafe {
            let _ = ResetEvent(self.event);
            match &mut self.source {
                Source::Dir(d) => {
                    let what = match d.of {
                        Of::Names => FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
                        Of::Folders => FILE_NOTIFY_CHANGE_DIR_NAME,
                        Of::Files => FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
                    };
                    *d.over = OVERLAPPED { hEvent: self.event, ..Default::default() };
                    ReadDirectoryChangesW(d.handle, d.buf.as_mut_ptr() as *mut _, size_of_val(&*d.buf) as u32, d.of == Of::Names, what, None, Some(&mut *d.over), None).is_ok()
                }
                Source::Key(k) => RegNotifyChangeKeyValue(*k, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC, Some(self.event), true).is_ok(),
            }
        }
    }

    /// What the last change was.
    fn taken(&mut self) -> Option<Vec<String>> {
        let Source::Dir(d) = &mut self.source else { return None };
        let mut n = 0u32;
        unsafe { GetOverlappedResult(d.handle, &*d.over, &mut n, false) }.ok()?;
        let bytes = unsafe { std::slice::from_raw_parts(d.buf.as_ptr() as *const u8, size_of_val(&*d.buf)) };
        (n > 0).then(|| names(&bytes[..(n as usize).min(bytes.len())]))
    }

    fn end(mut self) {
        unsafe {
            if let Source::Dir(d) = &mut self.source {
                // Windows must be done with the buffer before it goes.
                if CancelIoEx(d.handle, Some(&*d.over)).is_ok() {
                    let _ = GetOverlappedResult(d.handle, &*d.over, &mut 0, true);
                }
            }
            self.source.close();
            let _ = CloseHandle(self.event);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for o in self.all.drain(..) {
            o.end();
        }
    }
}

/// The names in a list of `FILE_NOTIFY_INFORMATION`: how far to the next, what happened, how long the name is, the name.
/// Pure.
fn names(mut b: &[u8]) -> Vec<String> {
    let num = |b: &[u8], at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
    let mut out = Vec::new();
    while let (Some(next), Some(len)) = (num(b, 0), num(b, 8)) {
        if let Some(name) = b.get(12..12 + len) {
            out.push(String::from_utf16_lossy(&name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()));
        }
        match b.get(next..) {
            Some(rest) if next > 0 => b = rest,
            _ => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_names() {
        let one = |name: &str, last: bool| {
            let w: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let len = (12 + w.len()).next_multiple_of(4);
            let mut b: Vec<u8> = [if last { 0 } else { len as u32 }, 1, w.len() as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
            b.extend(w);
            b.resize(len, 0);
            b
        };
        let b = [one("a.txt", false), one("Ordner\\größe", true)].concat();
        assert_eq!(names(&b), ["a.txt", "Ordner\\größe"]);
        for n in 0..b.len() {
            names(&b[..n]);
        }
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn hears_files_and_keys() {
        let dir = std::env::temp_dir().join(format!("hull-watch-test-{}", std::process::id()));
        let below = dir.join("below");
        std::fs::create_dir_all(&below).unwrap();
        let mut w = Watch::default();
        assert!(w.folder(3, &dir, Of::Names));
        assert!(!w.folder(4, &dir.join("missing"), Of::Names) && !w.has(4));
        assert_eq!(w.wait(Some(Duration::from_millis(50))), None, "nothing happened");
        for round in 0..3 {
            let name = format!("new {round}.txt");
            std::fs::write(below.join(&name), "x").unwrap();
            let c = w.wait(Some(Duration::from_secs(20))).unwrap();
            assert_eq!((c.id, c.names.unwrap()[0].as_str()), (3, format!("below\\{name}").as_str()));
        }
        // A key of the user's, by another watch.
        const KEY: &str = r"Software\Hull\watch-test";
        let mut key = HKEY::default();
        unsafe { RegCreateKeyW(HKEY_CURRENT_USER, &HSTRING::from(KEY), &mut key) }.ok().unwrap();
        let mut k = Watch::default();
        assert!(k.key(7, KEY) && !k.key(8, r"Software\Hull\no such key"));
        for v in 0..3u32 {
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(KEY), windows::core::w!("n"), REG_DWORD.0, Some(&v as *const _ as *const _), 4) }.ok().unwrap();
            assert_eq!(k.wait(Some(Duration::from_secs(20))), Some(Change { id: 7, names: None }));
        }
        drop((w, k));
        unsafe {
            let _ = RegCloseKey(key);
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(KEY));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
