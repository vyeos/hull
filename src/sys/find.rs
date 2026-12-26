//! The names of the user's files, made to be searched at every letter typed.
//!
//! There can be 200,000 of them. Kept as so many entries they took 53 MB, and a search made each name small letters again:
//! some 50 ms on the thread that draws. So all names stand one after another in one text, in small letters already, and a
//! search goes through that text once; only the few files that are shown become entries. The names as they are
//! written are not kept a second time: one bit for each letter says whether it is a capital.

use std::sync::Arc;

use super::apps::{Entry, Target, score};

/// Between two names. No file's name can have it.
const END: char = '\n';

/// Texts one after another.
#[derive(Default)]
struct Row {
    text: String,
    /// Where each ends.
    ends: Vec<u32>,
}

impl Row {
    fn push(&mut self, s: impl Iterator<Item = char>, end: Option<char>) {
        self.text.extend(s);
        self.text.extend(end);
        self.ends.push(self.text.len() as u32);
    }

    fn start(&self, i: usize) -> usize {
        if i == 0 { 0 } else { self.ends[i - 1] as usize }
    }

    fn get(&self, i: usize) -> &str {
        &self.text[self.start(i)..self.ends[i] as usize]
    }

    fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
}

/// Whether a name can be made again from its small letters and which of them were capitals: letter for letter, and of the same
/// length. ("İ" becomes two, "ẞ" comes back as another.)
fn comes_back(name: &str) -> bool {
    fn one(mut c: impl Iterator<Item = char>) -> Option<char> {
        c.next().filter(|_| c.next().is_none())
    }
    // Greek has a small letter that is another one at the end of a word: only the whole name knows.
    let whole = name.to_lowercase();
    let mut small = whole.chars();
    name.chars().all(|c| {
        let s = small.next();
        c != END && s.is_some_and(|s| s == c || s.len_utf8() == c.len_utf8() && one(c.to_lowercase()) == Some(s) && one(s.to_uppercase()) == Some(c))
    }) && small.next().is_none()
}

/// The files of one folder and those below it.
#[derive(Default)]
pub struct Files {
    /// The names in small letters, each with its end.
    small: Row,
    /// A bit for each byte of them: a capital begins there.
    capitals: Vec<u8>,
    /// The few names that cannot be had back that way, by their number.
    odd: Vec<(u32, Box<str>)>,
    /// The first letters of each name's words, the same way ("vsc" for "Visual Studio Code").
    initials: Row,
    folders: Row,
    /// The folder each file is in.
    within: Vec<u32>,
}

impl Files {
    /// A folder files are in: its number, for `file`.
    pub fn folder(&mut self, path: &str) -> u32 {
        self.folders.push(path.chars(), None);
        self.folders.ends.len() as u32 - 1
    }

    pub fn file(&mut self, folder: u32, name: &str) {
        let small = name.to_lowercase().replace(END, " ");
        let from = self.small.text.len();
        self.capitals.resize((from + small.len() + 1).div_ceil(8), 0);
        if comes_back(name) {
            for ((at, c), s) in name.char_indices().zip(small.chars()) {
                if c != s {
                    self.capitals[(from + at) / 8] |= 1 << ((from + at) % 8);
                }
            }
        } else {
            self.odd.push((self.within.len() as u32, name.into()));
        }
        self.initials.push(small.split([' ', '-', '_']).filter_map(|w| w.chars().next()), Some(END));
        self.small.push(small.chars(), Some(END));
        self.within.push(folder);
    }

    /// No more will come.
    pub fn done(mut self) -> Files {
        for r in [&mut self.small, &mut self.initials, &mut self.folders] {
            r.shrink();
        }
        self.within.shrink_to_fit();
        self.capitals.shrink_to_fit();
        self.odd.shrink_to_fit();
        self
    }

    pub fn len(&self) -> usize {
        self.within.len()
    }

    fn odd(&self, i: usize) -> Option<&str> {
        self.odd.binary_search_by_key(&(i as u32), |o| o.0).ok().map(|k| &*self.odd[k].1)
    }

    /// How long a name is, as it is written.
    fn name_len(&self, i: usize) -> usize {
        self.odd(i).map_or_else(|| self.small.get(i).len() - END.len_utf8(), str::len)
    }

    fn name(&self, i: usize) -> String {
        if let Some(n) = self.odd(i) {
            return n.to_string();
        }
        let from = self.small.start(i);
        let small = self.small.get(i);
        let capital = |at: usize| self.capitals[(from + at) / 8] & 1 << ((from + at) % 8) != 0;
        small[..small.len() - END.len_utf8()].char_indices().map(|(at, c)| if capital(at) { c.to_uppercase().next().unwrap_or(c) } else { c }).collect()
    }

    fn entry(&self, i: usize) -> Entry {
        let (dir, name) = (self.folders.get(self.within[i] as usize), self.name(i));
        let sep = if dir.ends_with('\\') { "" } else { "\\" };
        Entry { target: Target::Path(format!("{dir}{sep}{name}")), name, is_app: false, link: None }
    }

    /// Every file `q` (small letters, not empty) finds, with what `score` gives it.
    fn each(&self, q: &str, mut found: impl FnMut(usize, u32)) {
        // The file a place in a row belongs to; places come in order.
        fn owner(r: &Row, i: &mut usize, at: usize) {
            // Often one of the next; with few finds, far off.
            for _ in 0..8 {
                if r.ends[*i] as usize > at {
                    return;
                }
                *i += 1;
            }
            *i += r.ends[*i..].partition_point(|e| *e as usize <= at);
        }
        // How good what is found at a place is: the whole name, its start, the start of a word, or within one.
        let row = &self.small;
        let len = |i: usize| (row.get(i).len() - END.len_utf8()).min(300) as u32;
        let mut now: Option<(usize, u32)> = None;
        let mut i = 0;
        for (at, _) in row.text.match_indices(q) {
            owner(row, &mut i, at);
            let from = row.start(i);
            let word = || row.text[from..at].ends_with([' ', '-', '_', '.']) && !q.contains([' ', '-', '_', '.']);
            let s = if at == from && row.get(i).len() == q.len() + END.len_utf8() {
                1000
            } else if at == from {
                800 - len(i)
            } else if word() {
                600 - len(i)
            } else {
                400 - len(i)
            };
            now = match now {
                Some((j, t)) if j == i => Some((i, t.max(s))),
                before => {
                    if let Some((j, t)) = before {
                        found(j, t);
                    }
                    Some((i, s))
                }
            };
        }
        if let Some((j, t)) = now {
            found(j, t);
        }
        if q.len() < 2 {
            return;
        }
        let row = &self.initials;
        let mut i = 0;
        for (at, _) in row.text.match_indices(q) {
            owner(row, &mut i, at);
            if row.start(i) == at && !self.small.get(i).contains(q) {
                found(i, 300);
            }
        }
    }
}

/// How a find is ranked: the better score, then the shorter name, then the one listed first. (Apps are in list 0.)
type Rank = (std::cmp::Reverse<u32>, u32, u32, u32);

/// The best so many of all that is found.
struct Best {
    most: usize,
    all: Vec<Rank>,
}

impl Best {
    fn add(&mut self, r: Rank) {
        self.all.push(r);
        if self.all.len() >= self.most * 4 + 1024 {
            self.cut();
        }
    }

    fn cut(&mut self) {
        if self.most == 0 {
            self.all.clear();
        } else if self.all.len() > self.most {
            self.all.select_nth_unstable(self.most - 1);
            self.all.truncate(self.most);
        }
    }

    fn sorted(mut self) -> Vec<Rank> {
        self.cut();
        self.all.sort_unstable();
        self.all
    }
}

fn add_files(best: &mut Best, files: &[Arc<Files>], q: &str) {
    for (l, f) in files.iter().enumerate() {
        f.each(q, |i, s| best.add((std::cmp::Reverse(s), f.name_len(i) as u32, l as u32 + 1, i as u32)));
    }
}

/// The best `max` apps and files for `query`, each with its score; apps rank above files at the same quality.
pub fn search(apps: &[Entry], files: &[Arc<Files>], query: &str, max: usize) -> Vec<(u32, Entry)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return apps.iter().take(max).map(|e| (151, e.clone())).collect();
    }
    let mut best = Best { most: max, all: Vec::new() };
    for (i, e) in apps.iter().enumerate() {
        if let Some(s) = score(&e.name, &q) {
            best.add((std::cmp::Reverse(s + 150), e.name.len() as u32, 0, i as u32));
        }
    }
    add_files(&mut best, files, &q);
    best.sorted().into_iter().map(|(s, _, l, i)| (s.0, if l == 0 { apps[i as usize].clone() } else { files[l as usize - 1].entry(i as usize) })).collect()
}

/// The best `max` files alone; for an empty query the first ones.
pub fn files_only(files: &[Arc<Files>], query: &str, max: usize) -> Vec<Entry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return files.iter().flat_map(|f| (0..f.len()).map(move |i| (f, i))).take(max).map(|(f, i)| f.entry(i)).collect();
    }
    let mut best = Best { most: max, all: Vec::new() };
    add_files(&mut best, files, &q);
    best.sorted().into_iter().map(|(_, _, l, i)| files[l as usize - 1].entry(i as usize)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::apps;

    /// Numbers that are the same at every run.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    const WORDS: [&str; 30] = [
        "Report", "invoice", "IMG", "screenshot", "final", "Übersicht", "notes", "budget", "2025", "2026", "project", "code", "draft", "Meeting", "photo", "data", "export",
        "main", "İndex", "test", "holiday", "scan", "Rechnung", "copy", "v2", "aaa", "track", "日本語", "backup", "config",
    ];

    /// The same files as the entries they once were, and as they are kept now; and some apps.
    fn sample(n: usize) -> (Vec<Entry>, Vec<Entry>, Vec<Arc<Files>>) {
        let mut d = Dice(0x9e37_79b9_7f4a_7c15);
        let apps: Vec<Entry> = (0..60)
            .map(|i| Entry { name: format!("{} {} {i}", WORDS[d.below(30)], ["Studio", "Tools", "Player"][d.below(3)]), target: Target::Packaged(format!("Pub.App{i}_8wekyb3d8bbwe!App")), is_app: true, link: None })
            .collect();
        let (mut old, mut lists) = (Vec::new(), Vec::new());
        for root in ["C:\\", "C:\\Users\\someone\\Documents", "D:\\Bilder"] {
            let mut f = Files::default();
            let (mut dir, mut at) = (String::new(), 0);
            for i in 0..n / 3 {
                if i % 18 == 0 {
                    dir = if i == 0 { root.to_string() } else { format!("{}\\{} {}", root.trim_end_matches('\\'), WORDS[d.below(30)], d.below(500)) };
                    at = f.folder(&dir);
                }
                let sep = [" ", "_", "-", ".", ""];
                let name = format!("{}{}{}{}{}.{}", WORDS[d.below(30)], sep[d.below(5)], WORDS[d.below(30)], sep[d.below(5)], d.below(1000), ["pdf", "docx", "rs", "png"][d.below(4)]);
                f.file(at, &name);
                old.push(Entry { target: Target::Path(std::path::Path::new(&dir).join(&name).to_string_lossy().into_owned()), name, is_app: false, link: None });
            }
            lists.push(Arc::new(f.done()));
        }
        (apps, old, lists)
    }

    const ASKED: [&str; 27] = [
        "r", "re", "rep", "report", "report f", "report-", "rf", "vs", "zzz", "über", "ü", "2026", "2", "aa", "aaa", "a", ".", "-", " a", "日本", "i̇ndex", "dr", "main.pdf", "photo_scan", "Report", "ii", "\n",
    ];

    #[test]
    fn finds_and_ranks_as_the_search_through_entries_did() {
        let (apps, old, lists) = sample(2400);
        let all: Vec<Entry> = apps.iter().chain(&old).cloned().collect();
        for q in ASKED {
            for max in [1, 24, 300] {
                let was: Vec<(u32, &Entry)> = apps::search(&all, q, max).into_iter().map(|e| (score(&e.name, &q.trim().to_lowercase()).unwrap() + if e.is_app { 150 } else { 0 }, e)).collect();
                let is = search(&apps, &lists, q, max);
                if q.trim().is_empty() {
                    assert!(is.len() <= max && is.iter().all(|(_, e)| e.is_app));
                    continue;
                }
                assert_eq!(was.len(), is.len(), "'{q}'");
                for ((s, a), (t, b)) in was.iter().zip(&is) {
                    assert_eq!((s, &a.name, &a.target), (t, &b.name, &b.target), "'{q}'");
                }
                let was: Vec<&Entry> = apps::search(&old, q, max);
                let is = files_only(&lists, q, max);
                assert!(was.len() == is.len() && was.iter().zip(&is).all(|(a, b)| a.name == b.name && a.target == b.target), "/{q}");
            }
        }
        let first = files_only(&lists, "", 60);
        assert!(first.len() == 60 && first.iter().zip(&old).all(|(a, b)| a.target == b.target));
    }

    #[test]
    fn names_come_back_as_they_are_written() {
        let names = ["README.md", "Übersicht Größe.PDF", "İstanbul.txt", "ΟΔΟΣ.txt", "STRAẞE", "a\nB", "Ⱥx", "日本語 ABC", "", "MiXeD.CaSe", "ǅ"];
        let mut f = Files::default();
        let at = f.folder("C:\\x");
        names.iter().for_each(|n| f.file(at, n));
        let f = f.done();
        for (i, n) in names.iter().enumerate() {
            assert_eq!((f.name(i).as_str(), f.name_len(i)), (*n, n.len()));
        }
        assert!(f.odd.len() < 7, "most need nothing of their own");
    }

    #[test]
    fn nothing_there() {
        assert!(search(&[], &[], "a", 5).is_empty() && files_only(&[], "", 5).is_empty());
        let empty = [Arc::new(Files::default().done())];
        assert!(search(&[], &empty, "a", 5).is_empty() && files_only(&empty, "ab", 5).is_empty());
        let (apps, _, lists) = sample(300);
        assert!(search(&apps, &lists, "r", 0).is_empty());
    }

    /// `cargo test --release -- --ignored --nocapture how_long`: what a search takes, before and now.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn how_long_a_search_takes() {
        for n in [20_000, 200_000] {
            let (apps, old, lists) = sample(n);
            let all: Vec<Entry> = apps.iter().chain(&old).cloned().collect();
            let time = |f: &dyn Fn() -> usize| (0..9).map(|_| { let t = std::time::Instant::now(); std::hint::black_box(f()); t.elapsed().as_secs_f64() * 1e3 }).fold(f64::MAX, f64::min);
            for q in ["r", "rep", "report", "zzz"] {
                println!("{n} files, '{q}': {:.2} ms, was {:.2} ms", time(&|| search(&apps, &lists, q, 24).len()), time(&|| apps::search(&all, q, 24).len()));
            }
        }
    }
}
