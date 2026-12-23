//! Keeps Hull's tray to what Windows has (see `sys::tray_find`): after Hull starts, when Explorer's tray was found in front
//! of Hull's, as the arrow's panel opens, and every two minutes. An icon Hull lacks is asked for from its program alone,
//! once; what does not answer is shown from what Windows keeps about it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::SendNotifyMessageW;

use super::{gdi, with_app};
use crate::sys::picture::Picture;
use crate::sys::tray::{self, MODEL};
use crate::sys::tray_find::{self, Found};

/// How long a program has to send its icon again.
const ANSWER: Duration = Duration::from_millis(1500);

static BUSY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The windows that were asked already.
    static ASKED: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

/// Looks for icons Hull lacks, `wait` from now, on a thread of its own. One look at a time.
pub fn look(wait: Duration) {
    if !tray::relaying() || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    super::spawn("hull-tray-sync", move || {
        std::thread::sleep(wait);
        // What Hull has at that moment, from the UI thread.
        let (tx, rx) = std::sync::mpsc::channel();
        super::ui_call(move || {
            let _ = tx.send(tray::known());
        });
        if let Ok((icons, guids)) = rx.recv_timeout(Duration::from_secs(5)) {
            let t = Instant::now();
            let found = tray_find::missing(&icons, &guids);
            let took = t.elapsed().as_millis();
            if !found.is_empty() {
                let ask = found.clone();
                super::ui_call(move || ask_again(&ask, took));
                std::thread::sleep(ANSWER);
                super::ui_call(move || take_in(found));
            }
        }
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// Tells the programs of these icons that there is a new tray, the ones not told before.
fn ask_again(found: &[Found], took: u128) {
    let msg = tray::taskbar_created_msg();
    let new = ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let mut new = false;
        for h in found.iter().flat_map(|f| &f.ask) {
            if a.insert(*h) {
                new = true;
                unsafe {
                    let _ = SendNotifyMessageW(HWND(*h as *mut _), msg, WPARAM(0), LPARAM(0));
                }
            }
        }
        new
    });
    if new {
        crate::log!("tray: Windows has {} icons Hull lacks (found in {took} ms): their programs are asked", found.len());
    }
}

fn take_in(found: Vec<Found>) {
    let px = with_app(|a| gdi::px(a.taskbar.hwnd, 16)).unwrap_or(16) as u32;
    let mut n = 0;
    for f in found {
        let Some((owner, uid)) = f.icon else { continue };
        let picture = || crate::sys::image::decode(&f.picture, px).and_then(|i| crate::sys::image::to_icon(&i)).map(Picture::icon);
        n += MODEL.with(|m| m.borrow_mut().adopt(owner, uid, f.callback, &f.tip, picture)) as usize;
    }
    if n > 0 {
        crate::log!("tray: {n} icons taken from what Windows keeps: their programs did not answer");
        super::taskbar::tray_changed();
    }
}
