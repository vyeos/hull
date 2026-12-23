//! What search looks through, kept as things are: the apps and the names of the user's files are read when Hull starts, and
//! again when Windows says that a program was installed or a file came or went. On a thread of its own, which sleeps until
//! then.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Programs, FOLDERID_PublicDesktop, FOLDERID_Videos};

use super::apps::{self, Entry};
use super::find::Files;
use super::watch::{Of, Watch};

/// The most files kept, of all folders together.
pub const MOST: usize = 200_000;

/// What was read. Parts that did not change are `None`.
pub struct News {
    pub apps: Option<Vec<Entry>>,
    pub files: Option<Vec<Arc<Files>>>,
}

/// The folders whose files are listed.
fn roots() -> Vec<PathBuf> {
    let ids = [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos];
    ids.iter().filter_map(apps::known_folder).collect()
}

const SKIP: [&str; 8] = ["node_modules", "target", ".git", "$recycle.bin", "appdata", "__pycache__", ".venv", "venv"];
/// How many folders deep.
const DEEP: usize = 6;

fn skipped(name: &str) -> bool {
    name.starts_with('.') || SKIP.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// The names below a folder, a few levels deep, `most` of them. Hidden folders and build/dependency folders are skipped.
pub fn read(root: &Path, most: usize) -> Files {
    fn walk(dir: &Path, depth: usize, out: &mut Files, most: usize) {
        if depth > DEEP || out.len() >= most {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut folder = None;
        for e in rd.flatten() {
            if out.len() >= most {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if skipped(&name) {
                continue;
            }
            let at = *folder.get_or_insert_with(|| out.folder(&dir.to_string_lossy()));
            out.file(at, &name);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&e.path(), depth + 1, out, most);
            }
        }
    }
    let mut out = Files::default();
    walk(root, 0, &mut out, most);
    out.done()
}

/// Every folder's files, read now.
pub fn read_all() -> Vec<Arc<Files>> {
    let mut left = MOST;
    roots()
        .iter()
        .map(|r| {
            let f = read(r, left);
            left -= f.len();
            Arc::new(f)
        })
        .collect()
}

/// Whether a change (its path below a watched folder) is one that search shows. Pure.
fn matters(path: &str) -> bool {
    let mut n = 0;
    path.split('\\').all(|p| {
        n += 1;
        !skipped(p)
    }) && n <= DEEP + 1
}

/// When something that changed is read again: once it has been quiet for a moment, or a while after the first change when it
/// never is; and never so often that reading takes more than a fiftieth of the time.
#[derive(Default)]
struct Due {
    first: Option<Instant>,
    last: Option<Instant>,
    /// When it may be read again at the earliest.
    not_before: Option<Instant>,
}

const QUIET: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(30);

impl Due {
    fn changed(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    fn at(&self) -> Option<Instant> {
        let at = (self.last? + QUIET).min(self.first? + LONGEST);
        Some(self.not_before.map_or(at, |n| at.max(n)))
    }

    fn read(&mut self, now: Instant, took: Duration) {
        *self = Due { not_before: Some(now + took * 50), ..Due::default() };
    }
}

/// How often everything is read again, whatever Windows says; and what cannot be watched (a folder on a server).
const REGULARLY: Duration = Duration::from_secs(6 * 3600);
const UNWATCHED: Duration = Duration::from_secs(30 * 60);

/// Reads everything, tells it, and goes on telling what changes. Never returns: for a thread of its own, with COM.
pub fn follow(tell: impl Fn(News)) {
    let folders = roots();
    let mut w = Watch::default();
    // Watched before it is read: nothing comes in between unnoticed.
    for (i, r) in folders.iter().enumerate() {
        w.folder(i, r, Of::Names);
    }
    // Where installers put shortcuts, and where each Store app gets a folder.
    let apps_id = folders.len();
    for id in [FOLDERID_Programs, FOLDERID_CommonPrograms, FOLDERID_PublicDesktop] {
        if let Some(p) = apps::known_folder(&id) {
            w.folder(apps_id, &p, Of::Names);
        }
    }
    if let Some(p) = apps::known_folder(&FOLDERID_LocalAppData) {
        w.folder(apps_id, &p.join("Packages"), Of::Folders);
    }

    let mut files = read_all();
    tell(News { apps: Some(apps::list_apps()), files: Some(files.clone()) });
    // From here on it is nobody's hurry: Windows gives this thread the processor and the disk when nobody else wants them.
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }

    let mut due: Vec<Due> = (0..=apps_id).map(|_| Due::default()).collect();
    // An installer is not done when its shortcut is there: the apps are read once more a little later.
    let mut apps_again: Option<Instant> = None;
    let start = Instant::now();
    let (mut regular, mut unwatched) = (start + REGULARLY, start + UNWATCHED);
    loop {
        let next = due.iter().filter_map(Due::at).chain(apps_again).chain([regular, unwatched]).min().unwrap_or(regular);
        if let Some(c) = w.wait(Some(next.saturating_duration_since(Instant::now()))) {
            let all = c.id == apps_id;
            if c.names.is_none_or(|n| all || n.iter().any(|n| matters(n))) {
                due[c.id].changed(Instant::now());
            }
            continue;
        }
        let now = Instant::now();
        if now >= regular {
            regular = now + REGULARLY;
            due.iter_mut().for_each(|d| d.changed(now));
        }
        if now >= unwatched {
            unwatched = now + UNWATCHED;
            (0..=apps_id).filter(|i| !w.has(*i)).for_each(|i| due[i].changed(now));
        }
        let ready = |d: &Due| d.at().is_some_and(|t| t <= now);
        let mut news = News { apps: None, files: None };
        for (i, root) in folders.iter().enumerate() {
            if ready(&due[i]) {
                let others: usize = files.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, f)| f.len()).sum();
                let t = Instant::now();
                files[i] = Arc::new(read(root, MOST.saturating_sub(others)));
                due[i].read(Instant::now(), t.elapsed());
                news.files = Some(files.clone());
            }
        }
        let again = apps_again.is_some_and(|t| t <= now);
        if ready(&due[apps_id]) || again {
            let t = Instant::now();
            news.apps = Some(apps::list_apps());
            due[apps_id].read(Instant::now(), t.elapsed());
            apps_again = (!again).then(|| Instant::now() + LONGEST);
        }
        if news.apps.is_some() || news.files.is_some() {
            tell(news);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_folder() {
        let dir = std::env::temp_dir().join(format!("hull-index-test-{}", std::process::id()));
        for d in ["a\\b", "node_modules\\x", ".hidden", "1\\2\\3\\4\\5\\6\\7\\8"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["Plan.txt", "a\\b\\deep.txt", "node_modules\\x\\no.txt", ".hidden\\no.txt", "1\\2\\3\\4\\5\\6\\in.txt", "1\\2\\3\\4\\5\\6\\7\\out.txt"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let files = [Arc::new(read(&dir, MOST))];
        let find = |q: &str| crate::sys::find::files_only(&files, q, 9).into_iter().map(|e| e.target).collect::<Vec<_>>();
        assert_eq!(find("deep"), [apps::Target::Path(dir.join("a\\b\\deep.txt").to_string_lossy().into_owned())]);
        assert_eq!((find("plan").len(), find("in.txt").len(), find("no").len(), find("out").len()), (1, 1, 0, 0));
        assert_eq!(read(&dir, 3).len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_changes_that_show_matter() {
        assert!(matters("new.txt") && matters(r"a\b\new.txt") && matters(r"1\2\3\4\5\6\in.txt"));
        for no in [r"app\target\debug\x.o", r"web\Node_Modules\y.js", r".git\index.lock", r"1\2\3\4\5\6\7\out.txt"] {
            assert!(!matters(no), "{no}");
        }
    }

    #[test]
    fn read_again_soon_but_not_all_the_time() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut d = Due::default();
        assert_eq!(d.at(), None);
        d.changed(t);
        assert_eq!(d.at(), Some(t + QUIET));
        // One after another without end: read all the same.
        for i in 1..100 {
            d.changed(t + s(i));
        }
        assert_eq!(d.at(), Some(t + LONGEST));
        // A slow one is not read again and again.
        d.read(t + s(30), s(4));
        assert_eq!(d.at(), None);
        d.changed(t + s(31));
        assert_eq!(d.at(), Some(t + s(230)));
    }
}
