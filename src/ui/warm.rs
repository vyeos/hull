//! Every panel is drawn once, unseen, shortly after Hull starts, so the first click on one finds everything there: the
//! fonts, the blur, its sheet and drawing target. One panel at a time, so whatever is clicked meanwhile never waits for
//! more than one of them.
//!
//! Once the search index is there and things have settled, Hull lets go of what starting up took and draws them once more:
//! what is in memory then is what the panels need, and that is kept there (see `idle::keep_resident`).

use std::cell::Cell;

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{App, with_app};

pub const TIMER_WARM: usize = 42;

const PANELS: [fn(&mut App); 9] = [
    super::launcher::warm,
    super::quick::warm,
    super::notif::warm,
    super::calendar::warm,
    super::menu::warm,
    super::power_menu::warm,
    super::clipboard::warm,
    super::shelf::warm,
    super::picker::warm,
];

/// How long after the index arrived starting up counts as done.
const SETTLE_MS: u32 = 3000;

thread_local! {
    /// The panel next in turn.
    static NEXT: Cell<usize> = const { Cell::new(0) };
    /// The second time round, after which the memory is kept.
    static SETTLED: Cell<bool> = const { Cell::new(false) };
}

fn begin(first_in_ms: u32) {
    // Films and pictures draw panels of their own, one by one.
    if super::film::on() || std::env::args().any(|a| a == "--shots") {
        return;
    }
    with_app(|a| unsafe {
        let _ = SetTimer(Some(a.taskbar.hwnd), TIMER_WARM, first_in_ms, None);
    });
}

/// Hull is ready: its panels are drawn.
pub fn start() {
    begin(40);
}

/// The search index is there: drawn again soon, and what that takes is kept.
pub fn settle() {
    if !SETTLED.with(|s| s.replace(true)) {
        NEXT.with(|n| n.set(0));
        begin(SETTLE_MS);
    }
}

/// The timer: the next panel.
pub fn step() {
    let i = NEXT.with(|n| n.replace(n.get() + 1));
    let settled = SETTLED.with(|s| s.get());
    if i == 0 && settled {
        super::idle::let_go();
        begin(40);
    }
    if let Some(warm) = PANELS.get(i) {
        with_app(warm);
        return;
    }
    with_app(|a| unsafe {
        let _ = KillTimer(Some(a.taskbar.hwnd), TIMER_WARM);
    });
    if settled {
        super::idle::keep_resident();
    }
}
