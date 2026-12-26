//! Everything Hull can be told to do, in one list: an id, a name, the keys it comes with and what runs. The search
//! palette (`>`), the shortcuts in Settings, the trackpad's clicks and `hull run <id>` all read it, so a command added
//! here is everywhere.
//!
//! Keys are written "Win+Shift+C". "Win" alone is a tap of the Windows key. The user's own are in the settings file
//! (`[keys]`), only where they differ from the ones here.

use super::config::Config;
use super::draw::icon;
use super::{launcher, notif, quick, with_app};
use crate::sys;

#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub icon: &'static str,
    /// The shortcuts it comes with.
    pub keys: &'static [&'static str],
}

const fn cmd(group: &'static str, id: &'static str, label: &'static str, icon: &'static str, keys: &'static [&'static str]) -> Command {
    Command { id, label, group, icon, keys }
}

const OPEN: &str = "Open";
const WIN: &str = "Windows";
const DOCK: &str = "Dock apps";
const SWITCH: &str = "Switches";
const SOUND: &str = "Sound and media";
const CAPTURE: &str = "Capture";
const HULL: &str = "Hull";
const POWER: &str = "Power";

pub const COMMANDS: [Command; 65] = [
    cmd(OPEN, "search", "Search", icon::SEARCH, &["Win", "Win+S", "Win+R"]),
    cmd(OPEN, "commands", "Search commands", icon::SEARCH, &[]),
    cmd(OPEN, "control", "Control centre", icon::CONTROLS, &["Win+A"]),
    cmd(OPEN, "notifications", "Notifications", icon::BELL, &["Win+N"]),
    cmd(OPEN, "calendar", "Calendar", icon::CLOCK, &[]),
    cmd(OPEN, "clipboard", "Clipboard history", icon::CLIPBOARD, &["Win+V"]),
    cmd(OPEN, "shelf", "Shelf", icon::SHELF, &[]),
    cmd(OPEN, "overview", "Task View", icon::GRID, &["Win+Tab"]),
    cmd(OPEN, "files", "File manager", icon::FOLDER, &["Win+E"]),
    cmd(OPEN, "wifi-networks", "Wi-Fi networks", icon::WIFI, &[]),
    cmd(OPEN, "bluetooth-devices", "Bluetooth devices", icon::BLUETOOTH, &[]),
    cmd(OPEN, "mixer", "App volumes and output", icon::MIXER, &[]),
    cmd(OPEN, "project", "Project to a screen", icon::PROJECT, &[]),
    cmd(OPEN, "cast", "Cast", icon::CAST, &[]),
    cmd(OPEN, "keyboard", "Keyboard layouts", icon::KEYBOARD, &[]),
    cmd(OPEN, "windows-settings", "Windows settings", icon::SETTINGS, &[]),
    cmd(WIN, "desktop", "Show desktop", icon::DESKTOP, &["Win+D"]),
    cmd(WIN, "minimize-all", "Minimize all windows", icon::MINIMIZE, &["Win+M"]),
    cmd(WIN, "snap", "Snap layouts", icon::WINDOW, &["Win+Z"]),
    cmd(WIN, "snap-left", "Snap left", icon::WINDOW, &["Win+Left"]),
    cmd(WIN, "snap-right", "Snap right", icon::WINDOW, &["Win+Right"]),
    cmd(WIN, "snap-up", "Maximize or snap up", icon::WINDOW, &["Win+Up"]),
    cmd(WIN, "snap-down", "Restore or snap down", icon::WINDOW, &["Win+Down"]),
    cmd(WIN, "close-window", "Close the window in front", icon::CLOSE, &[]),
    cmd(WIN, "switch-windows", "Switch to the last window", icon::WINDOW, &[]),
    cmd(WIN, "desktop-next", "Next desktop", icon::CHEVRON, &[]),
    cmd(WIN, "desktop-previous", "Previous desktop", icon::CHEVRON_LEFT, &[]),
    cmd(DOCK, "app-1", "App 1 on the dock", icon::DOCK, &["Win+1"]),
    cmd(DOCK, "app-2", "App 2 on the dock", icon::DOCK, &["Win+2"]),
    cmd(DOCK, "app-3", "App 3 on the dock", icon::DOCK, &["Win+3"]),
    cmd(DOCK, "app-4", "App 4 on the dock", icon::DOCK, &["Win+4"]),
    cmd(DOCK, "app-5", "App 5 on the dock", icon::DOCK, &["Win+5"]),
    cmd(DOCK, "app-6", "App 6 on the dock", icon::DOCK, &["Win+6"]),
    cmd(DOCK, "app-7", "App 7 on the dock", icon::DOCK, &["Win+7"]),
    cmd(DOCK, "app-8", "App 8 on the dock", icon::DOCK, &["Win+8"]),
    cmd(DOCK, "app-9", "App 9 on the dock", icon::DOCK, &["Win+9"]),
    cmd(SWITCH, "wifi", "Wi-Fi on or off", icon::WIFI, &[]),
    cmd(SWITCH, "bluetooth", "Bluetooth on or off", icon::BLUETOOTH, &[]),
    cmd(SWITCH, "airplane", "Airplane mode", icon::PLANE, &[]),
    cmd(SWITCH, "dnd", "Do not disturb", icon::DND, &[]),
    cmd(SWITCH, "dark", "Dark mode", icon::CONTRAST, &[]),
    cmd(SWITCH, "awake", "Keep awake", icon::CUP, &[]),
    cmd(SWITCH, "hotspot", "Mobile hotspot", icon::HOTSPOT, &[]),
    cmd(SWITCH, "nightlight", "Night light settings", icon::SUNSET, &[]),
    cmd(SOUND, "mic", "Mute the microphone", icon::MIC, &[]),
    cmd(SOUND, "mute", "Mute", icon::SPEAKER, &[]),
    cmd(SOUND, "volume-up", "Volume up", icon::VOLUME, &[]),
    cmd(SOUND, "volume-down", "Volume down", icon::VOLUME, &[]),
    cmd(SOUND, "play", "Play or pause", icon::PLAY, &[]),
    cmd(SOUND, "next", "Next track", icon::NEXT, &[]),
    cmd(SOUND, "previous", "Previous track", icon::PREV, &[]),
    cmd(CAPTURE, "screenshot", "Screenshot", icon::CROP, &[]),
    cmd(CAPTURE, "record", "Record the screen", icon::RECORD, &[]),
    cmd(CAPTURE, "color-picker", "Colour picker", icon::DROPPER, &["Win+Shift+C"]),
    cmd(HULL, "settings", "Hull settings", icon::SLIDERS, &[]),
    cmd(HULL, "shortcuts", "Hull's shortcuts", icon::KEYBOARD, &[]),
    cmd(HULL, "next-theme", "Next theme", icon::CONTRAST, &[]),
    cmd(HULL, "edit-controls", "Edit the control centre", icon::PENCIL, &[]),
    cmd(HULL, "restart-hull", "Restart Hull", icon::RESET, &[]),
    cmd(HULL, "quit", "Quit Hull", icon::CLOSE, &[]),
    cmd(POWER, "power-menu", "Power menu", icon::POWER, &["Win+X"]),
    cmd(POWER, "lock", "Lock screen", icon::LOCK, &[]),
    cmd(POWER, "sleep", "Sleep", icon::SLEEP, &[]),
    cmd(POWER, "brightness-up", "Brightness up", icon::SUN, &[]),
    cmd(POWER, "brightness-down", "Brightness down", icon::SUN, &[]),
];

pub fn find(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Whether the panel a command opens is open (None: it has none of its own).
pub fn is_open(id: &str) -> Option<bool> {
    with_app(|a| {
        Some(match id {
            "search" | "commands" => a.launcher.open,
            "control" | "wifi-networks" | "bluetooth-devices" | "mixer" | "project" | "keyboard" => a.quick.pres.open,
            "notifications" => a.notif.pres.open,
            "calendar" => a.calendar.open,
            "shelf" => a.shelf.open,
            "color-picker" => a.picker.open || a.picker.picking(),
            "overview" => a.overview.open,
            "power-menu" => a.power.open,
            _ => return None,
        })
    })
    .flatten()
}

pub fn run(id: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Some(c) = find(id) else { return false };
    crate::log!("command: {id}");
    super::screens::forget_anchor();
    let fg = unsafe { GetForegroundWindow() };
    match c.id {
        "search" => launcher::toggle(),
        "commands" if is_open("commands") == Some(true) => launcher::toggle(),
        "commands" => launcher::open_with(">"),
        "control" => quick::toggle(),
        "notifications" => notif::toggle_panel(),
        "calendar" => super::calendar::toggle(),
        "clipboard" => super::clipboard::toggle(),
        "shelf" => super::shelf::toggle(),
        "color-picker" => super::picker::toggle(),
        "overview" => super::overview::toggle(),
        "files" => super::opening::start("the file manager", Default::default(), || {
            sys::apps::open_file_manager();
            Ok(())
        }),
        "wifi-networks" => quick::toggle_detail("wifi"),
        "bluetooth-devices" => quick::toggle_detail("bluetooth"),
        "mixer" | "project" | "keyboard" => quick::toggle_detail(c.id),
        "windows-settings" => {
            super::opening::uri("ms-settings:");
        }
        "desktop" => super::show_desktop(),
        "minimize-all" => {
            let done = sys::tasks::minimize_all();
            with_app(|a| a.shown_desktop = done);
        }
        "snap" => super::snap_picker::open(fg),
        "snap-left" => sys::snap::arrow(fg, sys::snap::Arrow::Left),
        "snap-right" => sys::snap::arrow(fg, sys::snap::Arrow::Right),
        "snap-up" => sys::snap::arrow(fg, sys::snap::Arrow::Up),
        "snap-down" => sys::snap::arrow(fg, sys::snap::Arrow::Down),
        "close-window" if sys::tasks::is_task(fg) => sys::tasks::close(fg),
        // Held by the fingers on the trackpad, it is the whole switcher (`ui::on_swipe`).
        "switch-windows" => {
            super::switcher::next(false, false);
            super::switcher::commit();
        }
        "desktop-next" => sys::desktops::switch(1),
        "desktop-previous" => sys::desktops::switch(-1),
        "mute" => {
            sys::audio::toggle_mute();
        }
        "volume-up" => quick::nudge("volume", true),
        "volume-down" => quick::nudge("volume", false),
        "brightness-up" => quick::nudge("brightness", true),
        "brightness-down" => quick::nudge("brightness", false),
        "play" | "next" | "previous" => {
            let what = match c.id {
                "next" => sys::media::Cmd::Next,
                "previous" => sys::media::Cmd::Prev,
                _ => sys::media::Cmd::Toggle,
            };
            super::spawn("hull-media-command", move || {
                sys::media::send(what);
                quick::refresh_media();
            });
        }
        "settings" => super::settings::open(),
        "shortcuts" => super::settings::open_at("shortcuts"),
        "next-theme" => {
            let mut now = super::config::Config::clone(&super::config::get());
            let l = super::looks::next(&now);
            super::looks::apply(&mut now, l);
            super::settings::apply(|c| super::looks::apply(c, l));
            super::island::hint(icon::CONTRAST, l.name);
        }
        "edit-controls" => quick::edit_controls(),
        "restart-hull" => super::settings::restart(&[]),
        "quit" => super::quit(),
        "power-menu" => super::power_menu::toggle_at_start(),
        "sleep" => unsafe {
            let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
        },
        id if id.starts_with("app-") => super::taskbar::activate_nth(id[4..].parse::<usize>().unwrap_or(1).saturating_sub(1)),
        // The rest are the control centre's own controls.
        id => quick::run(id),
    }
    true
}

// ----------------------------------------------------------------------------------------------------------------- chords

pub const ALT: u32 = 1 << 16;
pub const CTRL: u32 = 2 << 16;
pub const SHIFT: u32 = 4 << 16;
pub const WINKEY: u32 = 8 << 16;

/// Keys by name. Letters, digits and F1 to F24 are worked out.
const KEYS: [(&str, u32); 32] = [
    ("Tab", 0x09), ("Enter", 0x0D), ("Esc", 0x1B), ("Space", 0x20), ("Backspace", 0x08), ("Delete", 0x2E), ("Insert", 0x2D), ("Home", 0x24), ("End", 0x23), ("PageUp", 0x21), ("PageDown", 0x22),
    ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28), ("Print", 0x2C), ("Pause", 0x13), ("Menu", 0x5D), (",", 0xBC), (".", 0xBE), ("/", 0xBF), (";", 0xBA), ("'", 0xDE), ("[", 0xDB),
    ("]", 0xDD), ("\\", 0xDC), ("-", 0xBD), ("=", 0xBB), ("`", 0xC0), ("NumAdd", 0x6B), ("NumSubtract", 0x6D), ("CapsLock", 0x14),
];

/// "Win+Shift+C" → the modifiers and the key, in one number ("Win" alone: the modifier, with no key). Pure.
pub fn parse_chord(s: &str) -> Option<u32> {
    let mut mods = 0;
    let mut key = None;
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    for p in parts {
        match p.to_ascii_lowercase().as_str() {
            "win" | "super" | "meta" => mods |= WINKEY,
            "ctrl" | "control" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "" => return None,
            k => {
                if key.is_some() {
                    return None;
                }
                key = Some(key_code(k)?);
            }
        }
    }
    match key {
        Some(k) => Some(mods | k),
        None if mods == WINKEY => Some(mods),
        None => None,
    }
}

fn key_code(k: &str) -> Option<u32> {
    let b = k.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    KEYS.iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| x.1)
}

/// The parts of a chord as they are shown: ["Win", "Shift", "C"]. Pure.
pub fn chord_parts(c: u32) -> Vec<String> {
    let mut out: Vec<String> = [(WINKEY, "Win"), (CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")].iter().filter(|m| c & m.0 != 0).map(|m| m.1.to_string()).collect();
    let vk = c & 0xFFFF;
    if vk != 0 {
        out.push(match vk {
            0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
            0x70..=0x87 => format!("F{}", vk - 0x6F),
            _ => KEYS.iter().find(|k| k.1 == vk).map(|k| k.0.to_string()).unwrap_or_else(|| format!("Key{vk}")),
        });
    }
    out
}

pub fn chord_name(c: u32) -> String {
    chord_parts(c).join("+")
}

/// Why a chord cannot be a shortcut (None: it can). Pure.
pub fn refuse(c: u32) -> Option<&'static str> {
    let (mods, vk) = (c & !0xFFFF, c & 0xFFFF);
    if vk == 0 {
        return (mods != WINKEY).then_some("Add a key");
    }
    if chord_parts(c).last().is_some_and(|k| k.starts_with("Key")) {
        return Some("Hull does not know that key");
    }
    if mods & (WINKEY | CTRL | ALT) == 0 && !(0x70..=0x87).contains(&vk) {
        return Some("Add Win, Ctrl or Alt");
    }
    if c == WINKEY | 0x4C {
        return Some("Windows keeps Win+L for locking");
    }
    if c == CTRL | ALT | 0x2E {
        return Some("Windows keeps Ctrl+Alt+Delete");
    }
    if c == ALT | 0x09 || c == ALT | SHIFT | 0x09 {
        return Some("Alt+Tab is the window switcher");
    }
    None
}

/// A command's shortcuts now: the user's, else the ones it comes with. Pure.
pub fn keys_of(c: &Config, cmd: &Command) -> Vec<u32> {
    match c.keys.iter().find(|k| k.0 == cmd.id) {
        Some((_, v)) => v.iter().filter_map(|s| parse_chord(s)).collect(),
        None => cmd.keys.iter().filter_map(|s| parse_chord(s)).collect(),
    }
}

/// Every shortcut in use: chord and command. One the user gave a command stays with it, also when a new command comes with
/// the same. Win+V is Hull's only while it keeps a clipboard history. Pure.
pub fn bindings(c: &Config) -> Vec<(u32, &'static str)> {
    let mut out: Vec<(u32, &'static str)> = Vec::new();
    let own = |cmd: &&Command| c.keys.iter().any(|k| k.0 == cmd.id);
    for cmd in COMMANDS.iter().filter(own).chain(COMMANDS.iter().filter(|x| !own(x))) {
        if cmd.id == "clipboard" && !c.clipboard_history {
            continue;
        }
        for k in keys_of(c, cmd) {
            if !out.iter().any(|o| o.0 == k) {
                out.push((k, cmd.id));
            }
        }
    }
    out
}

/// Gives a command its shortcuts (as chords). Taken from whichever other commands had them; returns those commands. What
/// matches how a command comes is not written down. Pure.
pub fn set_keys(c: &mut Config, id: &'static str, chords: Vec<u32>) -> Vec<&'static str> {
    let mut lost = Vec::new();
    for cmd in COMMANDS.iter().filter(|x| x.id != id) {
        let now = keys_of(c, cmd);
        let left: Vec<u32> = now.iter().copied().filter(|k| !chords.contains(k)).collect();
        if left.len() != now.len() {
            lost.push(cmd.id);
            store(c, cmd, left);
        }
    }
    if let Some(cmd) = find(id) {
        store(c, cmd, chords);
    }
    lost
}

fn store(c: &mut Config, cmd: &Command, chords: Vec<u32>) {
    c.keys.retain(|k| k.0 != cmd.id);
    let default: Vec<u32> = cmd.keys.iter().filter_map(|s| parse_chord(s)).collect();
    if chords != default {
        c.keys.push((cmd.id.to_string(), chords.into_iter().map(chord_name).collect()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_read_and_write() {
        for s in ["Win+Shift+C", "Win", "Ctrl+Alt+F12", "Win+Tab", "Win+,", "Alt+Space", "Win+1"] {
            assert_eq!(chord_name(parse_chord(s).unwrap()), s, "{s}");
        }
        assert_eq!(parse_chord("shift+win+c"), parse_chord("Win+Shift+C"));
        for s in ["", "Ctrl", "Win+", "Win+A+B", "Win+Nope"] {
            assert_eq!(parse_chord(s), None, "{s}");
        }
        assert!(refuse(parse_chord("C").unwrap()).is_some() && refuse(parse_chord("Win+L").unwrap()).is_some());
        assert!(refuse(parse_chord("F9").unwrap()).is_none() && refuse(WINKEY).is_none());
    }

    #[test]
    fn commands_are_sound() {
        let mut seen = std::collections::HashSet::new();
        let mut keys = std::collections::HashSet::new();
        for c in &COMMANDS {
            assert!(seen.insert(c.id), "{} twice", c.id);
            for k in c.keys {
                assert!(keys.insert(parse_chord(k).expect(k)), "{k} twice");
            }
        }
        for g in super::super::config::GESTURES.iter().filter(|g| g.0 != "none") {
            assert!(find(g.0).is_some(), "gesture {}", g.0);
        }
    }

    #[test]
    fn a_shortcut_moves_to_its_new_command() {
        let mut c = Config::default();
        let n = parse_chord("Win+N").unwrap();
        assert_eq!(set_keys(&mut c, "calendar", vec![n]), ["notifications"]);
        assert_eq!(keys_of(&c, find("calendar").unwrap()), [n]);
        assert!(keys_of(&c, find("notifications").unwrap()).is_empty());
        assert!(bindings(&c).contains(&(n, "calendar")));
        // Back as they came: nothing left to write down.
        set_keys(&mut c, "calendar", vec![]);
        set_keys(&mut c, "notifications", vec![n]);
        assert!(c.keys.is_empty());
        // One a later command comes with.
        let p = parse_chord("Win+Shift+C").unwrap();
        assert!(bindings(&c).contains(&(p, "color-picker")));
        c.keys = vec![("quit".into(), vec!["Win+Shift+C".into()])];
        assert!(bindings(&c).contains(&(p, "quit")));
        c.clipboard_history = false;
        assert!(!bindings(&c).iter().any(|b| b.1 == "clipboard"));
    }
}
