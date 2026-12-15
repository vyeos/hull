//! Pinned apps on the dock, and which tile an unread notification belongs to.
//!
//! A pin is a program's path, or a Store app's ID (`Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`), kept in order in
//! `[dock] pinned`. On the dock an app has one tile, whatever the number of its windows. Each pin keeps its place: it
//! holds its open windows, and with none its tile starts the app. Apps that are not pinned follow, in the order they were
//! opened (or dragged to).

use crate::sys::apps::{self, Entry, Target};
use crate::sys::tasks::{self, Picture, Task};
use crate::util;

/// Where a tile on the dock comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A pinned app with no window open (index into the pins).
    Pin(usize),
    /// An app's windows (indices into the windows), never none.
    Windows(Vec<usize>),
}

/// The dock's tiles in order, from the number of pins and, for each window in its order, the pin it belongs to and the app
/// it is of (None: not known, so a tile of its own). Pure.
pub fn arrange(pins: usize, windows: &[(Option<usize>, Option<String>)]) -> Vec<Slot> {
    let mut out: Vec<Slot> = (0..pins)
        .map(|p| {
            let w: Vec<usize> = windows.iter().enumerate().filter(|(_, w)| w.0 == Some(p)).map(|(i, _)| i).collect();
            if w.is_empty() { Slot::Pin(p) } else { Slot::Windows(w) }
        })
        .collect();
    let mut apps: Vec<(&Option<String>, Vec<usize>)> = Vec::new();
    for (i, (_, app)) in windows.iter().enumerate().filter(|(_, w)| w.0.is_none_or(|p| p >= pins)) {
        match apps.iter_mut().find(|(a, _)| app.is_some() && *a == app) {
            Some((_, w)) => w.push(i),
            None => apps.push((app, vec![i])),
        }
    }
    out.extend(apps.into_iter().map(|(_, w)| Slot::Windows(w)));
    out
}

/// A site installed as an app by a browser, which has the browser's program and an ID of its own. Pure.
fn is_web_app(app_id: Option<&str>) -> bool {
    app_id.is_some_and(|a| a.contains("_crx_"))
}

/// What windows of the same app have in common: the Store app or the program (None: not known). Pure.
pub fn app_of(exe: Option<&str>, app_id: Option<&str>) -> Option<String> {
    match exe {
        Some(e) if !in_package(e) && !is_web_app(app_id) => Some(e.to_lowercase()),
        _ => app_id.map(str::to_lowercase),
    }
}

/// A Store app's ID (else a program's path). Pure.
pub fn is_store(pin: &str) -> bool {
    matches!(apps::classify(pin), Target::Packaged(_))
}

/// Whether a program runs from inside a Store package (it cannot be started by its path).
fn in_package(exe: &str) -> bool {
    exe.to_ascii_lowercase().contains("\\windowsapps\\") || util::file_name(exe).eq_ignore_ascii_case("ApplicationFrameHost.exe")
}

/// What pinning a window keeps: its Store app's ID for a Store app, else its program's path. None for Hull's own windows
/// and windows whose program is not known. Pure.
pub fn key_of(exe: Option<&str>, app_id: Option<&str>, own_exe: &str) -> Option<String> {
    let store_id = app_id.filter(|a| is_store(a)).map(str::to_string);
    match exe {
        Some(e) if e.eq_ignore_ascii_case(own_exe) => None,
        Some(e) if in_package(e) => store_id,
        Some(e) => Some(e.to_string()),
        None => store_id,
    }
}

/// Whether a window (its program, its app ID) belongs to a pin. Pure.
pub fn matches(pin: &str, exe: Option<&str>, app_id: Option<&str>) -> bool {
    if is_store(pin) {
        app_id.is_some_and(|a| a.eq_ignore_ascii_case(pin))
    } else {
        exe.is_some_and(|e| e.eq_ignore_ascii_case(pin)) && !is_web_app(app_id)
    }
}

/// Hull's own program, as windows report it.
pub fn own_exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// An app's name: from "All apps" when it is listed there, else from its program's file name or its Store ID.
pub fn name(pin: &str, index: &[Entry]) -> String {
    let listed = index.iter().find(|e| {
        e.is_app
            && match &e.target {
                Target::Packaged(id) => id.eq_ignore_ascii_case(pin),
                Target::Path(p) => p.eq_ignore_ascii_case(pin),
                Target::Shell(_) => e.link.as_ref().is_some_and(|(prog, _)| prog.eq_ignore_ascii_case(pin)),
            }
    });
    if let Some(e) = listed {
        return e.name.clone();
    }
    fallback_name(pin)
}

/// A readable name without "All apps": `notepad.exe` → Notepad, `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App` →
/// WindowsCalculator. Pure.
pub fn fallback_name(pin: &str) -> String {
    let base = if is_store(pin) {
        let family = pin.split('!').next().unwrap_or(pin);
        let family = family.split('_').next().unwrap_or(family);
        family.rsplit('.').next().unwrap_or(family).to_string()
    } else {
        let f = util::file_name(pin);
        f.rsplit_once('.').map_or(f, |(s, _)| s).to_string()
    };
    let mut c = base.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => base,
    }
}

/// The app's logo, from the shell.
pub fn picture(pin: &str) -> Option<Picture> {
    if is_store(pin) { tasks::file_picture(&format!("shell:AppsFolder\\{pin}"), 96) } else { tasks::file_picture(pin, 96) }
}

/// Starts the app, with files to open when given (a program only: Store apps start without them).
pub fn launch(pin: &str, files: &[String]) {
    let r = if is_store(pin) {
        apps::activate_packaged(pin)
    } else {
        let args = files.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(" ");
        apps::run_program(pin, &args)
    };
    if let Err(e) = r {
        crate::log!("dock: {e}");
    }
}

/// Opens the program's folder with it selected (programs only).
pub fn show_in_folder(pin: &str) {
    if is_store(pin) {
        return;
    }
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{pin}")).spawn();
}

/// The pin a window belongs to, if any.
pub fn pin_of(pins: &[String], t: &Task, app_id: Option<&str>) -> Option<usize> {
    pins.iter().position(|p| matches(p, t.exe.as_deref(), app_id))
}

/// Whether an unread notification (its app's ID and name) is from this app (its program, app ID and name). Pure.
pub fn note_is_from(note_id: &str, note_app: &str, exe: Option<&str>, app_id: Option<&str>, name: &str) -> bool {
    if !note_id.is_empty() {
        if app_id.is_some_and(|a| a.eq_ignore_ascii_case(note_id)) {
            return true;
        }
        // Desktop programs without an ID of their own are named by their path (`{known folder}\...\app.exe`).
        if note_id.contains('\\') && exe.is_some_and(|e| util::file_name(e).eq_ignore_ascii_case(util::file_name(note_id))) {
            return true;
        }
    }
    !note_app.is_empty() && note_app.eq_ignore_ascii_case(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_keep_their_place_and_hold_their_windows() {
        // Pins 0 (two windows open) and 1 (none); windows 1, 3 and 4 are not pinned, 1 and 4 of the same app.
        let of = |p: Option<usize>, app: &str| (p, (!app.is_empty()).then(|| app.to_string()));
        let w = [of(Some(0), "a"), of(None, "b"), of(Some(0), "a"), of(None, "c"), of(None, "b")];
        assert_eq!(arrange(2, &w), vec![Slot::Windows(vec![0, 2]), Slot::Pin(1), Slot::Windows(vec![1, 4]), Slot::Windows(vec![3])]);
        assert_eq!(arrange(0, &[of(None, ""), of(None, "")]), vec![Slot::Windows(vec![0]), Slot::Windows(vec![1])], "not known: apart");
        assert_eq!(arrange(1, &[]), vec![Slot::Pin(0)]);
    }

    #[test]
    fn windows_of_one_app() {
        let brave = Some(r"C:\Brave\brave.exe");
        assert_eq!(app_of(brave, Some("Brave")), app_of(Some(r"c:\brave\BRAVE.exe"), Some("Brave.Profile1")), "its profiles too");
        assert_ne!(app_of(brave, Some("Brave._crx_abc")), app_of(brave, None), "a site installed as an app is its own");
        assert!(!matches(r"C:\Brave\brave.exe", brave, Some("Brave._crx_abc")));
        let host = Some(r"C:\Windows\System32\ApplicationFrameHost.exe");
        assert_ne!(app_of(host, Some("Calc_8!App")), app_of(host, Some("Photos_8!App")));
        assert_eq!(app_of(host, None), None);
    }

    #[test]
    fn what_a_pin_keeps() {
        let own = r"C:\hull\hull.exe";
        assert_eq!(key_of(Some(r"C:\Windows\notepad.exe"), None, own).as_deref(), Some(r"C:\Windows\notepad.exe"));
        assert_eq!(key_of(Some(r"C:\hull\hull.exe"), None, own), None, "Hull's own windows");
        let calc = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        assert_eq!(key_of(Some(r"C:\Windows\System32\ApplicationFrameHost.exe"), Some(calc), own).as_deref(), Some(calc));
        assert_eq!(key_of(Some(r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0\wt.exe"), Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), own).as_deref(), Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"));
        assert_eq!(key_of(Some(r"C:\Program Files\WindowsApps\x\x.exe"), Some("Chrome"), own), None, "no Store ID to start it by");
        assert!(matches(calc, None, Some(calc)));
        assert!(matches(r"c:\windows\NOTEPAD.exe", Some(r"C:\Windows\notepad.exe"), None));
        assert!(!matches(r"C:\Windows\notepad.exe", None, None));
    }

    #[test]
    fn names() {
        assert_eq!(fallback_name(r"C:\Windows\notepad.exe"), "Notepad");
        assert_eq!(fallback_name("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "WindowsCalculator");
    }

    #[test]
    fn whose_notification() {
        assert!(note_is_from("Chrome", "Google Chrome", Some(r"C:\x\chrome.exe"), Some("Chrome"), "Chrome"));
        assert!(note_is_from(r"{6D809377-6AF0-444B-8957-A3773F02200E}\App\app.exe", "", Some(r"C:\Program Files\App\APP.exe"), None, "App"));
        assert!(note_is_from("", "Discord", Some(r"C:\d\Discord.exe"), None, "discord"));
        assert!(!note_is_from("Chrome", "Google Chrome", Some(r"C:\Windows\notepad.exe"), None, "Notepad"));
    }
}
