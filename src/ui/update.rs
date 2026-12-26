//! Updates as Settings shows them, and automatic ones: once a day Hull asks whether there is a newer version, and puts it in
//! while nobody is at the PC, as the dock and the bar are gone for the few seconds that takes.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use super::{settings, spawn, ui_call};
use crate::sys::{rollback, update::{self, Version}};

#[derive(Clone, PartialEq)]
enum State {
    /// Not asked since Hull started.
    Unknown,
    Checking,
    Latest,
    Available(Version),
    Installing(Version),
    /// What went wrong, and the version that was being put in (None: asking failed).
    Failed(String, Option<Version>),
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::Unknown) };
    /// After asking or downloading failed (no network, say), not again by itself before this.
    static NOT_BEFORE: Cell<Option<Instant>> = const { Cell::new(None) };
    /// This is the Hull in daily use, not one for tests or pictures.
    static ON: Cell<bool> = const { Cell::new(false) };
}

const DAY: u64 = 24 * 60 * 60;
/// Nobody has touched the PC for this long: they are not at it.
const AWAY: u64 = 5 * 60;

fn state() -> State {
    STATE.with(|s| s.borrow().clone())
}

fn set(s: State) {
    if let State::Failed(why, _) = &s {
        crate::log!("update: {why}");
    }
    STATE.with(|x| *x.borrow_mut() = s);
    settings::refresh();
}

/// What Settings says about updates: the title, the explanation and the button.
pub fn row() -> (String, String, &'static str) {
    let me = env!("CARGO_PKG_VERSION");
    let restarts = "Hull downloads it from GitHub, checks it and starts again: the dock and the bar are gone for a few seconds.";
    match state() {
        State::Unknown => (format!("Hull {me}"), "Asks GitHub whether there is a newer version.".into(), "Check"),
        State::Checking => ("Checking for updates…".into(), String::new(), "Check"),
        State::Latest => (format!("Hull {me} is the latest"), "Asks GitHub again.".into(), "Check"),
        State::Available(v) => (format!("Hull {} is out", update::name(v)), format!("This is Hull {me}. {restarts}"), "Update"),
        State::Installing(v) => (format!("Updating to Hull {}…", update::name(v)), restarts.into(), "Update"),
        State::Failed(why, None) => ("Could not check for updates".into(), format!("{}.", capital(&why)), "Check"),
        State::Failed(why, Some(v)) => (format!("Could not update to Hull {}", update::name(v)), format!("{}. This is still Hull {me}.", capital(&why)), "Update"),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The button: asks, or updates when there is something to update to.
pub fn press() {
    match state() {
        State::Checking | State::Installing(_) => {}
        State::Available(v) | State::Failed(_, Some(v)) => install(v, false),
        _ => check(),
    }
}

fn check() {
    set(State::Checking);
    spawn("hull-update", || {
        update::clean();
        let found = update::newer();
        if found.is_ok() {
            update::mark_checked();
        }
        ui_call(move || {
            set(match found {
                Ok(Some(v)) => State::Available(v),
                Ok(None) => State::Latest,
                Err(why) => {
                    wait_an_hour();
                    State::Failed(why, None)
                }
            })
        });
    });
}

fn wait_an_hour() {
    NOT_BEFORE.with(|n| n.set(Some(Instant::now() + Duration::from_secs(60 * 60))));
}

/// `quietly`: only if still nobody is there once it is downloaded.
fn install(v: Version, quietly: bool) {
    set(State::Installing(v));
    let sign_in = settings::sign_in_enabled();
    spawn("hull-update", move || {
        let next = match update::fetch(v) {
            Ok(_) if quietly && update::untouched_for() < AWAY => State::Available(v),
            // Returns only when it did not work: the installer ends this Hull.
            Ok(setup) => {
                if let Err(e) = rollback::prepare(v) {
                    crate::log!("update: no way back: {e}");
                }
                State::Failed(update::install(&setup, sign_in), Some(v))
            }
            Err(why) if quietly => {
                crate::log!("update: {why}; again in an hour");
                ui_call(wait_an_hour);
                State::Available(v)
            }
            Err(why) => State::Failed(why, Some(v)),
        };
        ui_call(move || set(next));
    });
}

/// This Hull keeps itself up to date, when the settings say so.
pub fn start() {
    ON.with(|o| o.set(update::installed()));
    // The last update did not work, and this is the Hull from before it.
    if let Some(v) = rollback::failed().filter(|v| Some(*v) > update::parse(env!("CARGO_PKG_VERSION"))) {
        set(State::Failed("it did not start, so Hull went back to the version before".into(), Some(v)));
    }
}

/// Once a minute.
pub fn tick() {
    if !ON.with(|o| o.get()) || !super::config::get().auto_update {
        return;
    }
    if NOT_BEFORE.with(|n| n.get()).is_some_and(|t| Instant::now() < t) {
        return;
    }
    match state() {
        State::Checking | State::Installing(_) => {}
        State::Available(v) => {
            // One that did not start is put in only when asked to; the next version is tried again.
            if update::untouched_for() >= AWAY && !super::fullscreen() && rollback::failed() != Some(v) {
                install(v, true);
            }
        }
        // An installer that failed is tried again with the next day's check.
        _ => {
            if !update::checked_within(DAY) {
                check();
            }
        }
    }
}
