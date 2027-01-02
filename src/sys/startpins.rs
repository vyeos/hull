//! The apps pinned to Windows' own Start menu, to pin them to Hull's search too. Only read.
//!
//! Windows keeps them in a file of its Start menu that is not for others to read. What it has for them is a command of its
//! own, `Export-StartLayout` (PowerShell's StartLayout module, on Windows 11), which writes the pins in their order:
//! `{"pinnedList":[{"desktopAppLink":"%APPDATA%\\...\\Notes.lnk"},{"packagedAppId":"Paint_1!App"},{"desktopAppId":"MSEdge"}]}`.
//! It is asked for that, in a file of its own that is read and removed.

use std::path::Path;

use super::apps::{self, Entry, Target};
use crate::cli::json::J;
use crate::util;

/// One of Start's pins, as Windows names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pin {
    /// A Store app's ID, or the name another app has in "All apps" (`packagedAppId`, `desktopAppId`).
    App(String),
    /// A shortcut of the Start menu (`desktopAppLink`): its file, with the `%NAMES%` of the environment still in it.
    Link(String),
}

/// What Start's pins are in the search: the apps of "All apps" they are, by the name the search keeps for each, in Start's
/// order. None: Windows did not tell (an older Windows, or PowerShell is not there). On a worker thread: it starts a
/// program and waits for it, and asks the shell what the shortcuts start.
pub fn read(apps: &[Entry]) -> Option<Vec<String>> {
    let Some(pins) = parse(&export()?) else {
        crate::log!("start pins: what Export-StartLayout wrote is no list of pins");
        return None;
    };
    let pins: Vec<(Pin, Option<(String, String)>)> = pins
        .into_iter()
        .map(|p| {
            let starts = match &p {
                Pin::Link(file) => apps::shortcut(Path::new(&expand(file, |name| std::env::var(name).ok()))),
                Pin::App(_) => None,
            };
            (p, starts)
        })
        .collect();
    Some(for_search(&pins, apps))
}

/// Windows' own list of them, as it writes it.
fn export() -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let file = std::env::temp_dir().join(format!("hull-start-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&file);
    // The file's name goes by the environment: it is no part of the command, whatever is in it.
    let mut p = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Export-StartLayout -Path $env:HULL_START_FILE"])
        .env("HULL_START_FILE", &file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| crate::log!("start pins: PowerShell did not start: {e}"))
        .ok()?;
    // It answers in a moment; one that does not is ended.
    let mut ended = false;
    for _ in 0..150 {
        if !matches!(p.try_wait(), Ok(None)) {
            ended = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if !ended {
        let _ = p.kill();
        let _ = p.wait();
        crate::log!("start pins: Export-StartLayout did not end");
    }
    let bytes = std::fs::read(&file).ok();
    let _ = std::fs::remove_file(&file);
    let text = decode(&bytes?);
    if text.trim().is_empty() {
        crate::log!("start pins: Export-StartLayout wrote nothing");
        return None;
    }
    Some(text)
}

/// The text of a file that is UTF-8 or UTF-16, with or without its mark. Pure.
fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The pins Windows wrote, in their order; a pin of another kind is left out. None: it is not that list (an older
/// Windows writes its Start menu in another form). Pure.
pub fn parse(json: &str) -> Option<Vec<Pin>> {
    let all = J::parse(json.trim())?;
    let named = |p: &J, key: &str| p.get(key).and_then(J::str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    let pins = all.get("pinnedList")?.list().iter();
    Some(pins.filter_map(|p| named(p, "packagedAppId").or_else(|| named(p, "desktopAppId")).map(Pin::App).or_else(|| named(p, "desktopAppLink").map(Pin::Link))).collect())
}

/// A path with the `%NAMES%` of the environment filled in; one that `env` does not know stays as it is. Pure.
fn expand(path: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(a) = rest.find('%') {
        let Some(b) = rest[a + 1..].find('%') else { break };
        let name = &rest[a + 1..a + 1 + b];
        out.push_str(&rest[..a]);
        match env(name) {
            Some(v) if !name.is_empty() => out.push_str(&v),
            _ => out.push_str(&rest[a..a + b + 2]),
        }
        rest = &rest[a + b + 2..];
    }
    out + rest
}

/// What the search pins for Start's pins (each with what its shortcut starts, where it is one and that is known). The
/// search keeps an app of "All apps" by the name that has for it. A pin that names an app is that app. A shortcut is the
/// app of its own name (the one that starts the same, when several have it), else the app that starts the same. A pin that
/// is no app of "All apps" is left out. In the same order, each once. Pure.
pub fn for_search(pins: &[(Pin, Option<(String, String)>)], apps: &[Entry]) -> Vec<String> {
    let id = |e: &Entry| match &e.target {
        Target::Packaged(s) | Target::Path(s) | Target::Shell(s) => s.clone(),
    };
    let apps = || apps.iter().filter(|e| e.is_app);
    let same = |a: &(String, String), b: &(String, String)| a.0.eq_ignore_ascii_case(&b.0) && a.1.trim() == b.1.trim();
    let mut out: Vec<String> = Vec::new();
    for (pin, starts) in pins {
        let app = match pin {
            Pin::App(name) => apps().find(|e| id(e).eq_ignore_ascii_case(name)),
            Pin::Link(file) => {
                let file = util::file_name(file);
                let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
                let starts_same = |e: &&Entry| matches!((&e.link, starts), (Some(a), Some(b)) if same(a, b));
                let named: Vec<&Entry> = apps().filter(|e| e.name.eq_ignore_ascii_case(name)).collect();
                named.iter().copied().find(starts_same).or_else(|| named.first().copied()).or_else(|| apps().find(starts_same))
            }
        };
        if let Some(i) = app.map(id) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&i)) {
                out.push(i);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_pins_are_read_in_their_order() {
        let json = r#"{"pinnedList":[{"packagedAppId":"Paint_1!App"},{"desktopAppLink":"%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Notes.lnk"},{"desktopAppId":"MSEdge"},{"somethingNew":"x"},{"packagedAppId":""}]}"#;
        assert_eq!(parse(json), Some(vec![Pin::App("Paint_1!App".into()), Pin::Link(r"%APPDATA%\Microsoft\Windows\Start Menu\Programs\Notes.lnk".into()), Pin::App("MSEdge".into())]));
        // Nothing pinned is a list too; what is no such list is not.
        assert_eq!(parse(r#"{"pinnedList":[]}"#), Some(Vec::new()));
        assert!(parse("").is_none() && parse("{}").is_none() && parse("<LayoutModificationTemplate/>").is_none());
        // As a file may come: with a mark, or in UTF-16.
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'{', b'}']), "{}");
        assert_eq!(decode(&[0xFF, 0xFE, b'{', 0, b'}', 0]), "{}");
        assert_eq!(decode(b"{}"), "{}");
    }

    #[test]
    fn names_of_the_environment_are_filled_in() {
        let env = |n: &str| (n.eq_ignore_ascii_case("APPDATA")).then(|| r"C:\Users\me\AppData\Roaming".to_string());
        assert_eq!(expand(r"%APPDATA%\Start\Notes.lnk", env), r"C:\Users\me\AppData\Roaming\Start\Notes.lnk");
        assert_eq!(expand(r"%NOWHERE%\x.lnk", env), r"%NOWHERE%\x.lnk");
        assert_eq!(expand(r"C:\50%\x.lnk", env), r"C:\50%\x.lnk");
        assert_eq!(expand(r"C:\a%%b%APPDATA%", env), r"C:\a%%bC:\Users\me\AppData\Roaming");
    }

    #[test]
    fn starts_pins_are_found_among_all_apps() {
        let app = |name: &str, target: Target, link: Option<(&str, &str)>| Entry { name: name.into(), target, is_app: true, link: link.map(|(p, w)| (p.to_string(), w.to_string())) };
        let apps = [
            app("Notes", Target::Shell(r"{6D809377}\Notes\notes.exe".into()), Some((r"C:\Program Files\Notes\notes.exe", ""))),
            app("Paint", Target::Packaged("Paint_1!App".into()), None),
            app("File Explorer", Target::Shell("Microsoft.Windows.Explorer".into()), None),
            app("Game", Target::Shell("steam://rungameid/1".into()), None),
            app("Tool", Target::Shell("Tool.Beta".into()), Some((r"C:\tool.exe", "--beta"))),
            app("Tool", Target::Shell("Tool.Plain".into()), Some((r"C:\tool.exe", ""))),
            app("Werkzeug", Target::Shell("Kit".into()), Some((r"C:\kit.exe", ""))),
        ];
        let link = |file: &str, starts: Option<(&str, &str)>| (Pin::Link(file.into()), starts.map(|(p, w)| (p.to_string(), w.to_string())));
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let pins = [
            (Pin::App("paint_1!app".into()), None),
            // By its name, whether or not what it starts is known: a shortcut to a folder, a game's address.
            link(r"%APPDATA%\Programs\File Explorer.lnk", None),
            link(r"%APPDATA%\Programs\Steam\Game.url", None),
            link(r"C:\Start\notes.lnk", Some((r"c:\program files\notes\NOTES.exe", ""))),
            // Two of one name: the one that starts the same.
            link(r"C:\Start\Tool.lnk", Some((r"C:\tool.exe", ""))),
            // Under another name in "All apps": by what it starts.
            link(r"C:\Start\Kit.lnk", Some((r"C:\kit.exe", ""))),
            // Not among all apps, and one that is there already.
            link(r"C:\Start\Gone.lnk", Some((r"C:\gone.exe", ""))),
            (Pin::App("Not.Installed".into()), None),
            (Pin::App("Paint_1!App".into()), None),
        ];
        assert_eq!(for_search(&pins, &apps), v(&["Paint_1!App", "Microsoft.Windows.Explorer", "steam://rungameid/1", r"{6D809377}\Notes\notes.exe", "Tool.Plain", "Kit"]));
        assert!(for_search(&[], &apps).is_empty());
    }
}
