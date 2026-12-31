//! The workspaces the desktops item shows: Windows' desktops, or those of a tiling program (komorebi, GlazeWM) while one
//! runs. All of them are turned into the same few plain things here, so that whoever draws them does not need to know
//! whose they are.
//!
//! A tiling program that runs is followed by a thread that waits for what it says. For one that is not followed yet Hull
//! looks only when it is nudged: at its start, when the setting changes, when komorebi makes its socket or a program puts an
//! icon in the tray (that is how these two are seen to start), and when a window opens or comes to the front.

mod glazewm;
pub mod komorebi;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// How to get to a workspace.
#[derive(Clone, Debug, Hash, PartialEq)]
pub enum Go {
    /// Windows' desktop, by its place.
    Desktop(usize),
    /// komorebi's: the screen's place and the workspace's on it.
    Komorebi(usize, usize),
    /// GlazeWM's: the messages to send, in order.
    Glaze(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub name: String,
    /// The one its screen shows.
    pub here: bool,
    /// It holds a window.
    pub filled: bool,
    pub go: Go,
}

/// A screen and its workspaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Its top left corner in pixels. None: these are on every screen (Windows' desktops).
    pub at: Option<(i32, i32)>,
    pub spaces: Vec<Space>,
}

/// No bar has room for more.
const MOST: usize = 20;

/// Windows' desktops: how many, and which one shows. Pure.
pub fn windows(count: usize, current: usize) -> Vec<Screen> {
    let spaces = (0..count.clamp(1, 9)).map(|i| Space { name: (i + 1).to_string(), here: i == current, filled: true, go: Go::Desktop(i) }).collect();
    vec![Screen { at: None, spaces }]
}

/// Whose workspaces show, by the setting (`config::SPACES_FROM`) and what each program that runs has. None: Windows' desktops.
/// Pure.
pub fn choose<T>(from: &str, komorebi: Option<T>, glaze: Option<T>) -> Option<T> {
    match from {
        "auto" => komorebi.or(glaze),
        "komorebi" => komorebi,
        "glazewm" => glaze,
        _ => None,
    }
}

/// The place in the list of the screen with this top left corner. Pure.
pub fn on_screen(v: &[Screen], at: (i32, i32)) -> Option<usize> {
    v.iter().position(|s| s.at.is_none_or(|a| a == at))
}

/// The places of the workspaces that show. `empty`: the ones without a window too; `squeeze`: how little room there is (0 to
/// 2). Pure.
pub fn shown(spaces: &[Space], empty: bool, squeeze: u8) -> Vec<usize> {
    if spaces.iter().any(|s| matches!(s.go, Go::Desktop(_))) {
        return (0..spaces.len()).collect();
    }
    let v: Vec<usize> = (0..spaces.len()).filter(|i| spaces[*i].here || squeeze < 2 && (empty || spaces[*i].filled)).collect();
    // Around the one in view, when there are too many.
    let here = v.iter().position(|i| spaces[*i].here).unwrap_or(0);
    let from = here.saturating_sub(MOST / 2).min(v.len().saturating_sub(MOST));
    v.into_iter().skip(from).take(MOST).collect()
}

impl Space {
    /// Tells it from the others of its screen, also when some of those come or go.
    pub fn key(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        self.go.hash(&mut h);
        h.finish()
    }
}

/// A workspace by its screen's place and its key. None: it is gone since it was drawn. Pure.
pub fn find(v: &[Screen], screen: usize, key: u64) -> Option<&Space> {
    v.get(screen)?.spaces.iter().find(|s| s.key() == key)
}

/// How to get to a workspace. None: it is gone since it was drawn. Pure.
pub fn go_of(v: &[Screen], screen: usize, key: u64) -> Option<Go> {
    find(v, screen, key).map(|s| s.go.clone())
}

/// Whether the highlight moves over to another workspace; else it is at its place at once. Pure.
pub fn slides(was: &Screen, now: &Screen) -> bool {
    let here = |s: &Screen| s.spaces.iter().find(|x| x.here).map(Space::key);
    was.at == now.at && here(was) != here(now)
}

/// What a workspace is called: its name, else its number. Pure.
pub fn called(name: Option<&str>, index: usize) -> String {
    name.map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| (index + 1).to_string(), str::to_string)
}

// ------------------------------------------------------------------------------------------------------------- following

/// The tiling programs Hull knows, by their files. Everything below has them in this order.
const PROGRAMS: [&str; 2] = ["komorebi.exe", "glazewm.exe"];

struct Now {
    from: String,
    /// What each one said last. None: it is not connected.
    said: [Option<Vec<Screen>>; 2],
    /// A thread follows it, or tries to.
    followed: [bool; 2],
}

static NOW: Mutex<Now> = Mutex::new(Now { from: String::new(), said: [None, None], followed: [false; 2] });

fn now() -> MutexGuard<'static, Now> {
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tiling program's workspaces, by the setting. None: Windows' desktops are to show.
pub fn read(from: &str) -> Option<Vec<Screen>> {
    if crate::ui::film::on() {
        return None;
    }
    let n = now();
    choose(from, n.said[0].as_ref(), n.said[1].as_ref()).cloned()
}

/// Whose workspaces may show by the setting. Pure.
fn allowed(from: &str) -> [bool; 2] {
    [choose(from, Some(()), None).is_some(), choose(from, None, Some(())).is_some()]
}

/// Which programs are to be looked for: those the setting allows that nobody follows. Pure.
fn wanted(from: &str, followed: [bool; 2]) -> [bool; 2] {
    let allowed = allowed(from);
    [allowed[0] && !followed[0], allowed[1] && !followed[1]]
}

/// Something happened that may mean that a tiling program started: looks for one, in a second. Costs next to nothing when
/// none is wanted. `from`: the setting ("windows" when nothing shows workspaces).
pub fn nudge(from: &str) {
    {
        let mut n = now();
        if n.from != from {
            n.from = from.into();
        }
    }
    look();
}

fn look() {
    static WAITS: AtomicBool = AtomicBool::new(false);
    {
        let n = now();
        if !wanted(&n.from, n.followed).contains(&true) {
            return;
        }
    }
    if WAITS.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::ui::spawn("hull-workspaces", || {
        std::thread::sleep(Duration::from_secs(1));
        // From here on a nudge begins another look.
        WAITS.store(false, Ordering::SeqCst);
        let runs = running(&PROGRAMS);
        let mut n = now();
        let wanted = wanted(&n.from, n.followed);
        for i in (0..PROGRAMS.len()).filter(|i| wanted[*i] && runs[*i]) {
            n.followed[i] = true;
            crate::ui::spawn("hull-workspaces-follow", move || follow(i));
        }
    });
}

/// Follows a program until it ends, or the setting is about another. One that has just started may not listen yet: it is
/// asked a few times.
fn follow(i: usize) {
    let (mut was_there, mut refused) = (false, true);
    for wait in [0, 500, 1000, 2000, 4000] {
        std::thread::sleep(Duration::from_millis(wait));
        if !allowed(&now().from)[i] || !running(&PROGRAMS)[i] {
            refused = false;
            break;
        }
        was_there = match i {
            0 => komorebi::follow(|v| said(i, v)),
            _ => glazewm::follow(glazewm::PORT, |v| said(i, v)),
        };
        if was_there {
            refused = false;
            break;
        }
    }
    {
        let mut n = now();
        n.said[i] = None;
        n.followed[i] = false;
    }
    if was_there {
        crate::ui::ui_call(crate::ui::topbar::refresh);
    }
    // It may have been started again, or the setting is about it again. One that runs and does not answer (komorebi while it
    // is paused) is not asked over and over: the next nudge has it looked for.
    if !refused {
        look();
    }
}

/// Keeps what a program said. Whether the setting still asks for it.
fn said(i: usize, v: Vec<Screen>) -> bool {
    let mut n = now();
    let goes_on = allowed(&n.from)[i];
    if n.said[i].as_ref() != Some(&v) {
        n.said[i] = Some(v);
        drop(n);
        crate::ui::ui_call(crate::ui::topbar::refresh);
    }
    goes_on
}

/// Goes to a workspace of a tiling program's, on a thread of its own.
pub fn go(to: Go) {
    crate::ui::spawn("hull-workspaces-go", move || match to {
        Go::Komorebi(monitor, workspace) => komorebi::go(monitor, workspace),
        Go::Glaze(messages) => glazewm::go(glazewm::PORT, &messages),
        Go::Desktop(_) => {}
    });
}

/// Which of these programs run in this user's session, by the names of their files.
fn running<const N: usize>(names: &[&str; N]) -> [bool; N] {
    use windows::Win32::System::RemoteDesktop::*;
    let mut found = [false; N];
    unsafe {
        let mut session = 0u32;
        let (mut list, mut count) = (std::ptr::null_mut(), 0u32);
        if ProcessIdToSessionId(std::process::id(), &mut session).is_err() || WTSEnumerateProcessesW(None, 0, 1, &mut list, &mut count).is_err() {
            return found;
        }
        for p in std::slice::from_raw_parts(list, count as usize).iter().filter(|p| p.SessionId == session && !p.pProcessName.is_null()) {
            let name = p.pProcessName.to_string().unwrap_or_default();
            for (f, n) in found.iter_mut().zip(names) {
                *f |= name.eq_ignore_ascii_case(n);
            }
        }
        WTSFreeMemory(list as *mut _);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(name: &str, here: bool, filled: bool) -> Space {
        Space { name: name.into(), here, filled, go: Go::Komorebi(0, 0) }
    }

    fn at(x: i32, y: i32) -> Screen {
        Screen { at: Some((x, y)), spaces: vec![] }
    }

    #[test]
    fn windows_desktops_are_one_to_nine() {
        assert_eq!(windows(0, 0)[0].spaces.len(), 1);
        assert_eq!(windows(12, 3)[0].spaces.len(), 9);
        let v = windows(3, 1);
        assert_eq!(v[0].spaces.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(v[0].spaces.iter().map(|s| s.here).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!(v[0].spaces[2].go, Go::Desktop(2));
        assert_eq!(v[0].at, None);
    }

    #[test]
    fn the_setting_says_whose_workspaces() {
        assert_eq!(choose("auto", Some(1), Some(2)), Some(1));
        assert_eq!(choose("auto", None, Some(2)), Some(2));
        assert_eq!(choose("auto", None::<i32>, None), None);
        assert_eq!(choose("glazewm", Some(1), None), None);
        assert_eq!(choose("glazewm", Some(1), Some(2)), Some(2));
        assert_eq!(choose("komorebi", None, Some(2)), None);
        assert_eq!(choose("windows", Some(1), Some(2)), None);
    }

    #[test]
    fn a_workspace_keeps_its_key_when_others_go() {
        let all = |names: &[&str]| vec![Screen { at: None, spaces: names.iter().map(|n| Space { go: Go::Glaze(vec![n.to_string()]), ..sp(n, false, true) }).collect() }];
        let (drawn, now) = (all(&["1", "2", "3", "4"]), all(&["1", "3", "4"]));
        let key = |i: usize| drawn[0].spaces[i].key();
        assert_eq!(go_of(&now, 0, key(1)), None, "it is gone: its neighbour is not meant");
        assert_eq!(go_of(&now, 0, key(2)), Some(Go::Glaze(vec!["3".into()])));
        assert_eq!(go_of(&now, 0, key(3)), Some(Go::Glaze(vec!["4".into()])));
        assert_eq!(go_of(&now, 1, key(0)), None);
    }

    #[test]
    fn the_highlight_only_slides_to_another_workspace() {
        let on = |x: i32, here: usize, from: usize| Screen { spaces: (from..4).map(|i| Space { go: Go::Komorebi(0, i), ..sp("", i == here, true) }).collect(), ..at(x, 0) };
        assert!(!slides(&on(0, 2, 0), &on(0, 2, 1)), "others came or went: it stays on its own");
        assert!(slides(&on(0, 2, 0), &on(0, 3, 0)));
        assert!(!slides(&on(0, 2, 0), &on(1920, 3, 0)), "another screen's");
    }

    #[test]
    fn only_who_the_setting_allows_is_followed() {
        assert_eq!(allowed("auto"), [true, true]);
        assert_eq!(allowed("komorebi"), [true, false]);
        assert_eq!(allowed("glazewm"), [false, true]);
        assert_eq!(allowed("windows"), [false, false]);
    }

    #[test]
    fn only_who_is_wanted_and_missing_is_looked_for() {
        assert_eq!(wanted("auto", [false, false]), [true, true]);
        assert_eq!(wanted("auto", [true, false]), [false, true]);
        assert_eq!(wanted("auto", [true, true]), [false, false]);
        assert_eq!(wanted("komorebi", [false, false]), [true, false]);
        assert_eq!(wanted("glazewm", [true, false]), [false, true]);
        assert_eq!(wanted("windows", [false, false]), [false, false]);
    }

    #[test]
    fn programs_that_run_are_found_by_name() {
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_uppercase();
        assert_eq!(running(&[&me, "nobody-has-this-name.exe"]), [true, false]);
    }

    #[test]
    fn each_screen_has_its_own() {
        let two = [at(0, 0), at(-1920, 0)];
        assert_eq!(on_screen(&two, (-1920, 0)), Some(1));
        assert_eq!(on_screen(&two, (1920, 0)), None, "a screen it does not know");
        assert_eq!(on_screen(&windows(2, 0), (1920, 0)), Some(0), "Windows' desktops are on all");
    }

    #[test]
    fn empty_ones_show_when_asked_for() {
        let v = [sp("1", false, true), sp("2", true, false), sp("3", false, false)];
        assert_eq!(shown(&v, false, 0), [0, 1]);
        assert_eq!(shown(&v, true, 1), [0, 1, 2]);
        assert_eq!(shown(&v, true, 2), [1], "no room: only the one in view");
        assert_eq!(shown(&windows(4, 0)[0].spaces, false, 2), [0, 1, 2, 3], "Windows' stay as they were");
        assert!(shown(&[], true, 2).is_empty());
    }

    #[test]
    fn many_are_cut_around_the_one_in_view() {
        for here in [0, 12, 25, 29] {
            let many: Vec<Space> = (0..30).map(|i| sp("x", i == here, true)).collect();
            let v = shown(&many, true, 0);
            assert!(v.len() == 20 && v.contains(&here), "{here}: {v:?}");
        }
    }

    #[test]
    fn a_click_on_what_is_gone_does_nothing() {
        let key = |i: usize| windows(5, 0)[0].spaces[i].key();
        assert_eq!(go_of(&windows(3, 0), 0, key(2)), Some(Go::Desktop(2)));
        assert_eq!(go_of(&windows(3, 0), 0, key(4)), None);
        assert_eq!(go_of(&windows(3, 0), 7, key(0)), None);
    }

    #[test]
    fn one_without_a_name_has_its_number() {
        assert_eq!([called(None, 2), called(Some("  "), 0), called(Some("web"), 5)], ["3", "1", "web"]);
    }
}
