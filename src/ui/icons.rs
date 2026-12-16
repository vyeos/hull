//! Pictures of programs and files for the panels, fetched from Windows' shell by a thread of their own. The shell reads the
//! program from the disk for one, and loads whatever draws it: half a second for the first few after the PC starts, and no
//! panel waits for that. Until a picture is there its place is left plain; then the panels draw again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};

use super::{gdi, with_app};
use crate::sys::tasks::{self, Picture};

/// What there is of a picture.
#[derive(Clone, Copy)]
pub enum Icon {
    Ready(Picture),
    /// On its way.
    Coming,
    /// The shell has none.
    None,
}

type Key = (String, i32);

thread_local! {
    static KNOWN: RefCell<HashMap<Key, Icon>> = RefCell::new(HashMap::new());
    static WORKER: RefCell<Option<Sender<Key>>> = const { RefCell::new(None) };
}

/// A picture handed from the worker to the UI thread, which keeps it from then on.
struct Handed(Option<Picture>);
unsafe impl Send for Handed {}

impl Handed {
    fn take(self) -> Option<Picture> {
        self.0
    }
}

/// The picture of a file, program or Apps-folder entry at `size` pixels; asked for when it is not known yet.
pub fn get(source: &str, size: i32) -> Icon {
    let key = (source.to_string(), size);
    KNOWN.with(|k| {
        if let Some(i) = k.borrow().get(&key) {
            return *i;
        }
        let now = if ask(key.clone()) { Icon::Coming } else { Icon::None };
        k.borrow_mut().insert(key, now);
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
                let pic = Handed(tasks::file_picture(&key.0, key.1));
                got.push((key, pic));
                next = if since.elapsed().as_millis() < 60 { rx.try_recv().ok() } else { None };
            }
            super::ui_call(move || arrived(got));
        }
    });
    tx
}

fn arrived(got: Vec<(Key, Handed)>) {
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        for (key, pic) in got {
            k.insert(key, pic.take().map_or(Icon::None, Icon::Ready));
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
