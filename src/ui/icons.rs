//! Pictures of programs and files for the panels, fetched from Windows' shell by a thread of their own. The shell reads the
//! program from the disk for one, and loads whatever draws it: half a second for the first few after the PC starts, and no
//! panel waits for that. Until a picture is there its place is left plain; then the panels draw again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};

use super::{gdi, with_app};
use crate::sys::tasks::{self, Picture};

/// What there is of a picture.
#[derive(Clone)]
pub enum Icon {
    Ready(Picture),
    /// On its way.
    Coming,
    /// The shell has none.
    None,
}

type Key = (String, i32);

thread_local! {
    static KNOWN: RefCell<Recent<Key, Icon>> = RefCell::new(Recent::new(MOST));
    static WORKER: RefCell<Option<Sender<Key>>> = const { RefCell::new(None) };
}

/// The pictures kept: more than any list shows at once, and far fewer than the files somebody searches through in a week.
const MOST: usize = 256;

/// What was asked for last, up to so many: the one not asked for the longest goes when another comes.
struct Recent<K, V> {
    most: usize,
    now: u64,
    all: HashMap<K, (u64, V)>,
}

impl<K: Clone + Eq + std::hash::Hash, V> Recent<K, V> {
    fn new(most: usize) -> Self {
        Recent { most, now: 0, all: HashMap::new() }
    }

    fn get(&mut self, k: &K) -> Option<&V> {
        self.now += 1;
        let now = self.now;
        self.all.get_mut(k).map(|e| {
            e.0 = now;
            &e.1
        })
    }

    fn insert(&mut self, k: K, v: V) {
        self.now += 1;
        if self.all.len() >= self.most && !self.all.contains_key(&k) {
            if let Some(old) = self.all.iter().min_by_key(|(_, e)| e.0).map(|(k, _)| k.clone()) {
                self.all.remove(&old);
            }
        }
        self.all.insert(k, (self.now, v));
    }
}

/// The picture of a file, program or Apps-folder entry at `size` pixels; asked for when it is not known yet.
pub fn get(source: &str, size: i32) -> Icon {
    let key = (source.to_string(), size);
    KNOWN.with(|k| {
        if let Some(i) = k.borrow_mut().get(&key) {
            return i.clone();
        }
        let now = if ask(key.clone()) { Icon::Coming } else { Icon::None };
        k.borrow_mut().insert(key, now.clone());
        now
    })
}

fn ask(key: Key) -> bool {
    WORKER.with(|w| w.borrow_mut().get_or_insert_with(start).send(key).is_ok())
}

/// The thread, which sleeps until something is asked of it.
fn start() -> Sender<Key> {
    let (tx, rx) = channel::<Key>();
    let _ = std::thread::Builder::new().name("hull-icons".into()).spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        while let Ok(first) = rx.recv() {
            // All that were asked for together are shown together.
            let mut got = Vec::new();
            let since = std::time::Instant::now();
            let mut next = Some(first);
            while let Some(key) = next {
                let pic = tasks::file_picture(&key.0, key.1);
                got.push((key, pic));
                next = if since.elapsed().as_millis() < 60 { rx.try_recv().ok() } else { None };
            }
            super::ui_call(move || arrived(got));
        }
    });
    tx
}

fn arrived(got: Vec<(Key, Option<Picture>)>) {
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        for (key, pic) in got {
            k.insert(key, pic.map_or(Icon::None, Icon::Ready));
        }
    });
    with_app(|a| {
        if a.launcher.open {
            gdi::invalidate(a.launcher.hwnd);
        }
        if a.quick.pres.open {
            gdi::invalidate(a.quick.hwnd);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_not_asked_for_the_longest_goes() {
        let mut r = Recent::new(3);
        for k in 0..3 {
            r.insert(k, k * 10);
        }
        let ask = |r: &mut Recent<i32, i32>, k| r.get(&k).copied();
        assert_eq!(ask(&mut r, 0), Some(0));
        r.insert(3, 30);
        assert_eq!([1, 0, 3].map(|k| ask(&mut r, k)), [None, Some(0), Some(30)]);
        // One that is there already takes nobody's place.
        r.insert(0, 1);
        assert_eq!([0, 2, 3].map(|k| ask(&mut r, k)), [Some(1), Some(20), Some(30)]);
        for k in 0..10_000 {
            r.insert(k, k);
        }
        assert_eq!(r.all.len(), 3);
    }
}
