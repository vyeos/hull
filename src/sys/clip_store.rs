//! Clipboard history: the entries, how long they are kept, and their files.
//!
//! What was copied is there again after Hull was updated or restarted: every entry is a file in
//! `%LOCALAPPDATA%\Hull\clipboard`, encrypted for this Windows account (DPAPI), as what is copied can be anything. A
//! picture's own bytes are a second file beside it, read only when the picture is looked at or pasted: in memory there is a
//! small one for the list. So is a text's formatting when there is much of it (a few cells of a spreadsheet are 50 KB),
//! encrypted and deleted the same. Nothing here is ever logged.
//!
//! One thread reads the clipboard and writes the files, in the order it is asked to, so neither makes the UI wait.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::clip::{self, Copied};
use super::image::{self, Image};

/// The small picture in the list, at most this many pixels either way.
const THUMB: u32 = 96;
/// The biggest picture kept (pixels), and how much all pictures that are not pinned may take on the disk (bytes).
const MAX_PIXELS: u64 = 100_000_000;
const MAX_BYTES: u64 = 512 << 20;

/// A text's formatting.
#[derive(Clone, Debug)]
pub enum Rich {
    None,
    Here(Arc<Formats>),
    /// In a file of its own (`rich_of`).
    Filed,
}

#[derive(Debug, Default, PartialEq)]
pub struct Formats {
    pub html: Option<Vec<u8>>,
    pub rtf: Option<Vec<u8>>,
}

/// Formatting of more than this many bytes gets a file of its own.
const MUCH: usize = 16 << 10;

impl Rich {
    pub fn new(html: Option<Vec<u8>>, rtf: Option<Vec<u8>>) -> Rich {
        if html.is_none() && rtf.is_none() { Rich::None } else { Rich::Here(Arc::new(Formats { html, rtf })) }
    }

    /// What is here, when it is so much that it goes in a file.
    fn much(&self) -> Option<&Formats> {
        match self {
            Rich::Here(f) if [&f.html, &f.rtf].iter().map(|v| v.as_ref().map_or(0, Vec::len)).sum::<usize>() > MUCH => Some(f),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Body {
    Text {
        text: Arc<str>,
        /// Its formatting, as the program that copied it gave it.
        rich: Rich,
    },
    Picture {
        w: u32,
        h: u32,
        /// How big its file is, and what tells it from another.
        bytes: u64,
        hash: u64,
        thumb: Arc<Image>,
        /// The PNG, until it is in its file.
        png: Option<Arc<[u8]>>,
    },
}

impl Body {
    /// The same thing was copied (its formatting aside).
    fn same(&self, o: &Body) -> bool {
        match (self, o) {
            (Body::Text { text: a, .. }, Body::Text { text: b, .. }) => a == b,
            (Body::Picture { w, h, bytes, hash, .. }, Body::Picture { w: w2, h: h2, bytes: b2, hash: h3, .. }) => (w, h, bytes, hash) == (w2, h2, b2, h3),
            _ => false,
        }
    }

    pub fn text(&self) -> Option<&Arc<str>> {
        if let Body::Text { text, .. } = self { Some(text) } else { None }
    }

    /// What is in a file of its own now is no longer kept in memory.
    pub fn filed(&mut self) {
        match self {
            Body::Picture { png, .. } => *png = None,
            Body::Text { rich, .. } if rich.much().is_some() => *rich = Rich::Filed,
            Body::Text { .. } => {}
        }
    }

    /// It has formatting to paste with it.
    pub fn is_rich(&self) -> bool {
        matches!(self, Body::Text { rich: Rich::Here(_) | Rich::Filed, .. })
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    /// When it was last copied or pasted (milliseconds since 1970).
    pub at: u64,
    pub pinned: bool,
    pub body: Body,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A new entry, copied now.
pub fn entry(body: Body) -> Entry {
    static LAST: Mutex<u64> = Mutex::new(0);
    let at = now();
    let mut last = LAST.lock().unwrap_or_else(|l| l.into_inner());
    // Two in one millisecond are still two.
    *last = at.max(*last + 1);
    Entry { id: *last, at, pinned: false, body }
}

// ------------------------------------------------------------------------------------------------------------------ list

/// Adds a copied entry to the list, newest first: one that was copied before moves up instead, and keeps its pin and its
/// files. Returns whether it is new. Pure.
pub fn remember(list: &mut Vec<Entry>, new: Entry) -> bool {
    let Some(i) = list.iter().position(|e| e.body.same(&new.body)) else {
        list.insert(0, new);
        return true;
    };
    let mut old = list.remove(i);
    old.at = new.at;
    // The formatting is the one it was copied with last.
    if let Body::Text { .. } = new.body {
        old.body = new.body;
    }
    list.insert(0, old);
    false
}

/// Takes out what is over the limits: more than `most` entries, older than `days` (0: any age), or pictures past the room
/// there is for them. Pinned entries stay and do not count. Returns the ones taken out. Pure.
pub fn trim(list: &mut Vec<Entry>, most: usize, days: u32, now: u64) -> Vec<u64> {
    let oldest = if days == 0 { 0 } else { now.saturating_sub(days as u64 * 86_400_000) };
    let (mut n, mut room, mut gone) = (0, MAX_BYTES, Vec::new());
    list.retain(|e| {
        if e.pinned {
            return true;
        }
        let size = if let Body::Picture { bytes, .. } = e.body { bytes } else { 0 };
        let keep = n < most && e.at >= oldest && size <= room;
        if keep {
            n += 1;
            room -= size;
        } else {
            gone.push(e.id);
        }
        keep
    });
    gone
}

// ----------------------------------------------------------------------------------------------------------------- files

fn folder() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Hull").join("clipboard")
}

fn file(dir: &Path, id: u64, what: &str) -> PathBuf {
    dir.join(format!("{id:016x}.{what}"))
}

/// Encrypts for this Windows account, or decrypts.
fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    use windows::core::PCWSTR;
    let from = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr() as *mut u8 };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock {
            CryptProtectData(&from, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        } else {
            CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        }
        if to.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(to.pbData as *mut _)));
        Some(out)
    }
}

/// Writes a file whole or not at all: one that Hull ends in the middle of is not half there.
fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let locked = crypt(data, true).ok_or("could not be encrypted")?;
    let new = path.with_extension("new");
    std::fs::write(&new, locked).map_err(|e| e.to_string())?;
    std::fs::rename(&new, path).map_err(|e| e.to_string())
}

fn read_file(path: &Path) -> Option<Vec<u8>> {
    crypt(&std::fs::read(path).ok()?, false)
}

const MAGIC: &[u8; 4] = b"HCL1";
const NONE: u32 = u32::MAX;

fn part(o: &mut Vec<u8>, v: Option<&[u8]>) {
    o.extend(v.map_or(NONE, |v| v.len() as u32).to_le_bytes());
    o.extend(v.unwrap_or_default());
}

/// Formatting as its own file has it. Pure.
fn formats_to_bytes(f: &Formats) -> Vec<u8> {
    let mut o = MAGIC.to_vec();
    part(&mut o, f.html.as_deref());
    part(&mut o, f.rtf.as_deref());
    o
}

fn formats_from_bytes(b: &[u8]) -> Option<Formats> {
    let mut i = In(b);
    (i.take(4)? == MAGIC).then_some(())?;
    Some(Formats { html: i.part()?.map(<[u8]>::to_vec), rtf: i.part()?.map(<[u8]>::to_vec) })
}

/// An entry as its file has it (without what is in a file of its own). Pure.
fn to_bytes(e: &Entry) -> Vec<u8> {
    let mut o = MAGIC.to_vec();
    o.extend(e.at.to_le_bytes());
    o.push(e.pinned as u8);
    match &e.body {
        Body::Text { text, rich } => {
            o.push(0);
            part(&mut o, Some(text.as_bytes()));
            let f = if let Rich::Here(f) = rich { Some(f).filter(|_| rich.much().is_none()) } else { None };
            part(&mut o, f.and_then(|f| f.html.as_deref()));
            part(&mut o, f.and_then(|f| f.rtf.as_deref()));
        }
        Body::Picture { w, h, bytes, hash, thumb, .. } => {
            o.push(1);
            for v in [*w, *h, thumb.w, thumb.h] {
                o.extend(v.to_le_bytes());
            }
            o.extend(bytes.to_le_bytes());
            o.extend(hash.to_le_bytes());
            part(&mut o, Some(&thumb.px));
        }
    }
    o
}

/// Bytes that are read from the front.
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    /// None: cut short. Some(None): there was none.
    fn part(&mut self) -> Option<Option<&'a [u8]>> {
        match self.u32()? {
            NONE => Some(None),
            n => Some(Some(self.take(n as usize)?)),
        }
    }
}

/// Reads what `to_bytes` wrote; None when it is anything else. Pure.
fn from_bytes(id: u64, b: &[u8]) -> Option<Entry> {
    let mut i = In(b);
    if i.take(4)? != MAGIC {
        return None;
    }
    let at = i.u64()?;
    let pinned = i.take(1)?[0] != 0;
    let body = match i.take(1)?[0] {
        0 => Body::Text { text: std::str::from_utf8(i.part()??).ok()?.into(), rich: Rich::new(i.part()?.map(<[u8]>::to_vec), i.part()?.map(<[u8]>::to_vec)) },
        1 => {
            let (w, h, tw, th) = (i.u32()?, i.u32()?, i.u32()?, i.u32()?);
            let (bytes, hash) = (i.u64()?, i.u64()?);
            let px = i.part()??;
            // Drawn straight from memory: it has to be as big as it says.
            if tw == 0 || th == 0 || tw > THUMB || th > THUMB || px.len() != (tw * th * 4) as usize {
                return None;
            }
            Body::Picture { w, h, bytes, hash, thumb: image::new(tw, th, px.to_vec()), png: None }
        }
        _ => return None,
    };
    Some(Entry { id, at, pinned, body })
}

fn save(dir: &Path, e: &Entry) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // The picture or the formatting first: an entry that is there has everything.
    let much = if let Body::Text { rich, .. } = &e.body { rich.much() } else { None };
    match &e.body {
        Body::Picture { png: Some(png), .. } => write_file(&file(dir, e.id, "pic"), png)?,
        _ => much.map_or(Ok(()), |f| write_file(&file(dir, e.id, "rich"), &formats_to_bytes(f)))?,
    }
    write_file(&file(dir, e.id, "clip"), &to_bytes(e))?;
    // Copied again with little formatting or none: what was there is not its formatting any more.
    if much.is_none() && matches!(e.body, Body::Text { rich: Rich::None | Rich::Here(_), .. }) {
        let _ = std::fs::remove_file(file(dir, e.id, "rich"));
    }
    Ok(())
}

fn delete(dir: &Path, id: u64) {
    // The entry first, for the same reason.
    let _ = std::fs::remove_file(file(dir, id, "clip"));
    let _ = std::fs::remove_file(file(dir, id, "pic"));
    let _ = std::fs::remove_file(file(dir, id, "rich"));
}

/// Every entry that can be read, newest first. What was left half done goes. A file that cannot be read stays where it is:
/// it may be Windows that cannot decrypt just now.
fn load(dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(all) = std::fs::read_dir(dir) else { return out };
    for path in all.flatten().map(|f| f.path()) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| u64::from_str_radix(s, 16).ok()) else { continue };
        match path.extension().and_then(|e| e.to_str()) {
            Some("new") => drop(std::fs::remove_file(&path)),
            Some("pic" | "rich") if !file(dir, id, "clip").exists() => drop(std::fs::remove_file(&path)),
            Some("clip") => match read_file(&path).and_then(|b| from_bytes(id, &b)) {
                Some(e) if matches!(e.body, Body::Picture { .. }) && !file(dir, id, "pic").exists() => delete(dir, id),
                Some(mut e) => {
                    if let Body::Text { rich: rich @ Rich::None, .. } = &mut e.body && file(dir, id, "rich").exists() {
                        *rich = Rich::Filed;
                    }
                    // From before formatting had files.
                    if matches!(&e.body, Body::Text { rich, .. } if rich.much().is_some()) && save(dir, &e).is_ok() {
                        e.body.filed();
                    }
                    out.push(e);
                }
                None => crate::log!("clipboard: a saved entry could not be read"),
            },
            _ => {}
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse((e.at, e.id)));
    out
}

/// A picture entry's PNG.
pub fn png_of(e: &Entry) -> Option<Arc<[u8]>> {
    match &e.body {
        Body::Picture { png: Some(p), .. } => Some(p.clone()),
        Body::Picture { .. } => read_file(&file(&folder(), e.id, "pic")).map(Arc::from),
        Body::Text { .. } => None,
    }
}

/// A text entry's formatting (None: it has none, or its file cannot be read).
pub fn rich_of(e: &Entry) -> Option<Arc<Formats>> {
    rich_in(&folder(), e)
}

fn rich_in(dir: &Path, e: &Entry) -> Option<Arc<Formats>> {
    match &e.body {
        Body::Text { rich: Rich::Here(f), .. } => Some(f.clone()),
        Body::Text { rich: Rich::Filed, .. } => formats_from_bytes(&read_file(&file(dir, e.id, "rich"))?).map(Arc::new),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------- thread

enum Job {
    Read,
    Load,
    Save(Entry),
    Delete(Vec<u64>),
    Flush(Sender<()>),
}

/// Who hears what the thread has done (called on that thread).
pub struct Told {
    pub copied: Box<dyn Fn(Body) + Send>,
    pub loaded: Box<dyn Fn(Vec<Entry>) + Send>,
    /// An entry's files are written.
    pub saved: Box<dyn Fn(u64) + Send>,
}

static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
/// Entries go to the disk (not in self-tests, nor for pictures of Hull).
static ON_DISK: AtomicBool = AtomicBool::new(false);

fn ask(j: Job) {
    if let Some(s) = JOBS.get() {
        let _ = s.send(j);
    }
}

/// Starts the clipboard's thread. `on_disk`: what was saved is loaded, and what is copied is saved.
pub fn start(on_disk: bool, told: Told) {
    let (tx, rx) = channel();
    if JOBS.set(tx).is_err() {
        return;
    }
    ON_DISK.store(on_disk, Ordering::Relaxed);
    let work = move || {
        let dir = folder();
        for j in rx {
            match j {
                Job::Read => {
                    if let Some(b) = read_new() {
                        (told.copied)(b);
                    }
                }
                Job::Load => (told.loaded)(if on_disk { load(&dir) } else { Vec::new() }),
                Job::Save(e) => match save(&dir, &e) {
                    Ok(()) => (told.saved)(e.id),
                    Err(why) => crate::log!("clipboard: an entry was not saved: {why}"),
                },
                Job::Delete(ids) => ids.into_iter().for_each(|id| delete(&dir, id)),
                Job::Flush(done) => drop(done.send(())),
            }
        }
    };
    let _ = std::thread::Builder::new().name("hull-clipboard".into()).spawn(move || crate::util::with_mta(work));
    ask(Job::Load);
}

/// Something was copied: it is read soon.
pub fn changed() {
    ask(Job::Read);
}

pub fn keep(e: &Entry) {
    if ON_DISK.load(Ordering::Relaxed) {
        ask(Job::Save(e.clone()));
    }
}

pub fn forget(ids: Vec<u64>) {
    if ON_DISK.load(Ordering::Relaxed) && !ids.is_empty() {
        ask(Job::Delete(ids));
    }
}

/// Waits until everything asked for is on the disk (Hull is about to end), but not for long.
pub fn flush() {
    let (tx, rx) = channel();
    ask(Job::Flush(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

/// Reads the clipboard into an entry's body.
fn read_new() -> Option<Body> {
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    static READ: AtomicU64 = AtomicU64::new(0);
    // A program that copies in several steps is heard each time: what is there is read once.
    let seq = unsafe { GetClipboardSequenceNumber() } as u64;
    if seq != 0 && READ.swap(seq, Ordering::Relaxed) == seq {
        return None;
    }
    match clip::read()? {
        Copied::Text { text, html, rtf } => Some(Body::Text { text: text.into(), rich: Rich::new(html, rtf) }),
        Copied::Picture(b) => picture(b),
    }
}

/// A copied picture (PNG or BMP) as an entry's body, as PNG.
pub fn picture(file: Vec<u8>) -> Option<Body> {
    let (w, h) = image::size(&file).filter(|(w, h)| *w as u64 * *h as u64 <= MAX_PIXELS)?;
    let thumb = image::decode(&file, THUMB)?;
    let png = if file.starts_with(b"\x89PNG") { file } else { image::to_png(&file)? };
    Some(Body::Picture { w, h, bytes: png.len() as u64, hash: hash(&png), thumb, png: Some(png.into()) })
}

/// FNV-1a: the same in every version of Hull, as it is kept in the files. Pure.
fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn text(id: u64, at: u64, s: &str) -> Entry {
        Entry { id, at, pinned: false, body: Body::Text { text: s.into(), rich: Rich::None } }
    }

    fn shot(id: u64, at: u64, bytes: u64) -> Entry {
        Entry { id, at, pinned: false, body: Body::Picture { w: 10, h: 10, bytes, hash: id, thumb: image::new(1, 1, vec![1, 2, 3, 4]), png: None } }
    }

    fn ids(l: &[Entry]) -> Vec<u64> {
        l.iter().map(|e| e.id).collect()
    }

    #[test]
    fn newest_first_and_once() {
        let mut l = Vec::new();
        assert!(remember(&mut l, text(1, 10, "a")));
        assert!(remember(&mut l, text(2, 20, "b")));
        l[1].pinned = true;
        let mut again = text(3, 30, "a");
        again.body = Body::Text { text: "a".into(), rich: Rich::new(Some(b"<b>a</b>".to_vec()), None) };
        assert!(!remember(&mut l, again));
        assert_eq!(ids(&l), [1, 2], "the one that was there moves up");
        assert!(l[0].pinned && l[0].at == 30 && l[0].body.is_rich());
        assert!(remember(&mut l, shot(4, 40, 5)) && !remember(&mut l, shot(4, 50, 5)));
    }

    #[test]
    fn limits_leave_pins_alone() {
        const DAY: u64 = 86_400_000;
        let now = 100 * DAY;
        let mut l: Vec<Entry> = (0..40u64).map(|i| text(i, now - i * DAY, &i.to_string())).collect();
        for e in &mut l[10..40] {
            e.pinned = true;
        }
        // As many pins as the limit and more: what is copied is still kept.
        assert_eq!(trim(&mut l, 30, 0, now), Vec::<u64>::new());
        assert_eq!(trim(&mut l, 8, 0, now), [8, 9]);
        assert_eq!(trim(&mut l, 8, 5, now), [6, 7], "older than five days");
        assert_eq!(l.len(), 36);
        // Pictures have so much room.
        let mut l = vec![shot(1, now, MAX_BYTES - 10), shot(2, now, 20), shot(3, now, 10), text(4, now, "x")];
        assert_eq!(trim(&mut l, 100, 0, now), [2]);
    }

    #[test]
    fn files_there_and_back() {
        let mut e = text(7, 1234, "naïve ✓");
        e.pinned = true;
        e.body = Body::Text { text: "naïve ✓".into(), rich: Rich::new(Some(b"<i>x</i>".to_vec()), None) };
        let b = to_bytes(&e);
        let r = from_bytes(7, &b).unwrap();
        assert_eq!((r.id, r.at, r.pinned), (7, 1234, true));
        assert!(r.body.same(&e.body));
        assert!(matches!(&r.body, Body::Text { rich: Rich::Here(f), .. } if **f == Formats { html: Some(b"<i>x</i>".to_vec()), rtf: None }));
        let p = to_bytes(&shot(8, 5, 99));
        assert!(from_bytes(8, &p).unwrap().body.same(&shot(8, 5, 99).body));
        // Cut anywhere, or something else: not an entry, and no harm.
        for (n, all) in [(b.len(), &b), (p.len(), &p)] {
            assert!((0..n).all(|i| from_bytes(1, &all[..i]).is_none()));
        }
        assert!(from_bytes(1, b"something else entirely").is_none());
    }

    #[test]
    fn saved_and_loaded() {
        let dir = std::env::temp_dir().join(format!("hull-clip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = shot(2, 200, 4);
        if let Body::Picture { png, .. } = &mut s.body {
            *png = Some(Arc::from(&b"\x89PNG"[..]));
        }
        save(&dir, &text(1, 100, "hunter2 hunter2")).unwrap();
        save(&dir, &s).unwrap();
        save(&dir, &text(3, 300, "c")).unwrap();
        let raw = std::fs::read(file(&dir, 1, "clip")).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"hunter2"), "not readable on the disk");
        assert_eq!(read_file(&file(&dir, 2, "pic")).unwrap(), b"\x89PNG");
        // Left half done, and one that cannot be read.
        std::fs::write(file(&dir, 9, "pic"), b"x").unwrap();
        std::fs::write(file(&dir, 9, "new"), b"x").unwrap();
        std::fs::write(file(&dir, 10, "clip"), b"x").unwrap();
        assert_eq!(ids(&load(&dir)), [3, 2, 1]);
        assert!(!file(&dir, 9, "pic").exists() && !file(&dir, 9, "new").exists() && file(&dir, 10, "clip").exists());
        delete(&dir, 2);
        assert!(!file(&dir, 2, "pic").exists());
        assert_eq!(ids(&load(&dir)), [3, 1]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn much_formatting_has_a_file_of_its_own() {
        let dir = std::env::temp_dir().join(format!("hull-clip-rich-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let much = || Rich::new(Some(b"<b>secret</b>".repeat(4000)), Some(b"{\\rtf1 x}".to_vec()));
        let mut e = text(1, 100, "cells");
        e.body = Body::Text { text: "cells".into(), rich: much() };
        save(&dir, &e).unwrap();
        assert!(std::fs::metadata(file(&dir, 1, "clip")).unwrap().len() < 1000);
        let raw = std::fs::read(file(&dir, 1, "rich")).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"), "not readable on the disk");
        e.body.filed();
        assert!(e.body.is_rich() && matches!(e.body, Body::Text { rich: Rich::Filed, .. }));
        // Written again (pinned) without it in memory, and loaded: it is all still there.
        e.pinned = true;
        save(&dir, &e).unwrap();
        let l = load(&dir);
        assert!(l[0].pinned && matches!(l[0].body, Body::Text { rich: Rich::Filed, .. }));
        let f = rich_in(&dir, &l[0]).unwrap();
        assert_eq!((f.html.as_ref().unwrap().len(), f.rtf.as_deref()), (52_000, Some(&b"{\\rtf1 x}"[..])));
        // An entry of an older Hull has it all in one file; it is taken apart.
        let old = |rich: &Formats| {
            let mut o = [&MAGIC[..], &200u64.to_le_bytes(), &[0, 0]].concat();
            for v in [Some(&b"old"[..]), rich.html.as_deref(), rich.rtf.as_deref()] {
                part(&mut o, v);
            }
            o
        };
        write_file(&file(&dir, 2, "clip"), &old(&f)).unwrap();
        let l = load(&dir);
        assert!(l[0].id == 2 && matches!(l[0].body, Body::Text { rich: Rich::Filed, .. }) && *rich_in(&dir, &l[0]).unwrap() == *f);
        assert!(std::fs::metadata(file(&dir, 2, "clip")).unwrap().len() < 1000);
        // Copied again plain: the formatting goes. Deleted, or left without its entry: so does its file.
        save(&dir, &text(2, 300, "old")).unwrap();
        assert!(!file(&dir, 2, "rich").exists() && !load(&dir)[0].body.is_rich());
        delete(&dir, 1);
        std::fs::write(file(&dir, 9, "rich"), b"x").unwrap();
        assert_eq!(ids(&load(&dir)), [2]);
        assert!(!file(&dir, 1, "rich").exists() && !file(&dir, 9, "rich").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        // A little stays with its entry.
        let mut e = text(3, 1, "x");
        e.body = Body::Text { text: "x".into(), rich: Rich::new(Some(b"<b>x</b>".to_vec()), None) };
        e.body.filed();
        assert!(matches!(e.body, Body::Text { rich: Rich::Here(_), .. }));
    }

    #[test]
    fn a_copied_bitmap_is_kept_as_png() {
        crate::util::with_mta(|| {
            let dib = clip::dib_of(&image::new(200, 100, vec![120; 200 * 100 * 4]));
            let mut bmp = b"BM".to_vec();
            bmp.extend((dib.len() as u32 + 14).to_le_bytes());
            bmp.extend([0, 0, 0, 0, 54, 0, 0, 0]);
            bmp.extend(dib);
            let Some(Body::Picture { w, h, thumb, png: Some(png), .. }) = picture(bmp) else { panic!("no picture") };
            assert_eq!((w, h, thumb.w, thumb.h), (200, 100, 96, 48));
            assert!(png.starts_with(b"\x89PNG"));
            assert_eq!(image::size(&png), Some((200, 100)));
        });
    }

    #[test]
    fn ids_are_never_the_same() {
        let mut v: Vec<u64> = (0..1000).map(|_| entry(text(0, 0, "").body).id).collect();
        v.dedup();
        assert_eq!(v.len(), 1000);
    }
}
