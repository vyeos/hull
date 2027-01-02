//! Hull's settings: one TOML file, `%APPDATA%\Hull\hull.toml`, written by the Settings app and readable (and editable) by
//! hand or by an agent. Hull notices when the file changes and applies it at once.
//!
//! Only a small TOML subset is read: `[section]` headers and `key = value` lines with strings, booleans and integers.
//! Unknown keys are kept out of the way (ignored), so the file can grow without breaking older builds.

use crate::sys::touchpad::Dir;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    // [look]
    pub accent: u32,
    /// Panels and bars (#rrggbb); every grey, border and fill is worked out from it and the foreground.
    pub background: u32,
    pub foreground: u32,
    /// Hull's logo colour (None: the accent).
    pub icon_color: Option<u32>,
    /// Font families ("" = Segoe UI Variable / JetBrains Mono).
    pub font: String,
    pub mono_font: String,
    /// How round corners are: "sharp", "soft", "round", "windows" (as Windows 11's own).
    pub corners: String,
    /// Text size in percent, 80..=130.
    pub text_size: u32,
    pub clock_24h: bool,
    pub show_app_name: bool,
    pub reduce_motion: bool,
    /// How see-through panels and bars are: 0 (not at all) to 100.
    pub glass: u32,
    /// The background, text and accent come from the wallpaper (the three above are kept for when it is off).
    pub wallpaper_colours: bool,
    // [items]
    /// Items on the bar or the dock that are not in the size they come in: "cpu:l" (see `ITEM_SIZES`).
    pub item_sizes: Vec<String>,
    // [island]
    /// What the island may show beside the clock (see `ISLAND_SHOWS`).
    pub island: Vec<String>,
    // [search]
    /// Where the search opens: "center" (the middle of the screen) or "icon" (at the icon that opens it).
    pub search_position: String,
    /// Search finds files on every disk Windows keeps an index of, not only in the user's own folders.
    pub search_everywhere: bool,
    /// What the web is searched with (see `ENGINES`), or "off".
    pub search_web: String,
    /// The apps pinned to the empty search, in order: each as "All apps" names it (a Store app's ID, a path, or the shell's own
    /// name for a desktop app).
    pub search_pinned: Vec<String>,
    /// "small", "medium" or "large": their tiles.
    pub search_pinned_size: String,
    // [weather]
    /// The place whose weather is shown ("": none, and nobody is asked), and where that is ("52.5200,13.4050").
    pub weather_place: String,
    pub weather_at: String,
    pub fahrenheit: bool,
    // [scroll]
    /// Scrolling turns volume and brightness the other way: up is quieter and darker. Lists and pages scroll as ever.
    pub reverse_levels: bool,
    // [calendar]
    /// Calendars of other programs, only read: .ics files or https addresses.
    pub calendars: Vec<String>,
    /// How many minutes before an event the island says so (0: it does not).
    pub remind: u32,
    // [limits]
    /// Whose plan it is: the whole address, or only its beginning.
    pub limit_emails: bool,
    /// More folders of Codex and Claude Code, for more accounts; and accounts that are not to show.
    pub limit_folders: Vec<String>,
    pub limits_off: Vec<String>,
    // [dock]
    /// A window that asks for attention lights its tile up.
    pub dock_attention: bool,
    pub dock_auto_hide: bool,
    /// With `dock_auto_hide`: it stays out while no window lies where it is, and hides for one that does.
    pub dock_hide_for_windows: bool,
    /// Shown always, the dock takes its strip of the screen (windows stop above it); false: it floats over them.
    pub dock_reserve: bool,
    /// Resting on a window's tile shows its live picture above the dock.
    pub dock_previews: bool,
    /// Minimized windows show their last picture in the dock's previews and in Alt+Tab; false: their icon or "Minimized".
    pub dock_preview_minimized: bool,
    /// How much tiles grow under the pointer, pushing their neighbours aside: 0 off, up to 100 (twice the size).
    pub dock_magnify: u32,
    /// A dock on every screen (else on the main one only).
    pub dock_all_monitors: bool,
    /// With a dock on every screen: "all" shows every window on each; "here" only the windows on that screen.
    pub dock_windows: String,
    /// Minimized windows are left off the dock (Alt+Tab and Task View still have them).
    pub dock_hide_minimized: bool,
    /// Every window has a tile of its own, instead of one for all of its app's.
    pub dock_separate_windows: bool,
    /// The shelf, where dragged files wait: "auto" (its tile shows while files are dragged to the dock and while it holds
    /// some), "always" or "off".
    pub dock_shelf: String,
    /// What was dragged out of the shelf stays on it too.
    pub dock_shelf_keep: bool,
    /// A top bar on every screen.
    pub bar_all_monitors: bool,
    /// How long the dock stays after the pointer leaves it, in ms.
    pub dock_hide_delay: u32,
    /// Auto-hidden, the dock comes and goes at once: no slide, and no wait once the pointer has left it.
    pub dock_instant: bool,
    /// "small", "medium" or "large".
    pub dock_size: String,
    /// Items that can stand above each other on the dock do: the processor, the graphics card and the memory, and two rows of small tray icons.
    pub dock_two_rows: bool,
    /// "windows", "search" or "image".
    pub start_button: String,
    pub start_image: String,
    // [topbar]
    pub bar_auto_hide: bool,
    /// With `bar_auto_hide`: it stays out while no window lies where it is, and hides for one that does.
    pub bar_hide_for_windows: bool,
    pub bar_hide_delay: u32,
    pub bar_instant: bool,
    /// Shown always, the top bar takes its strip of the screen; false: it floats over windows.
    pub bar_reserve: bool,
    /// What the bar looks like (see `BarForm`): "islands", "floating", "hanging", "bar" or "clear".
    pub bar_style: String,
    /// "small", "medium" or "large": the bar and everything on it.
    pub bar_size: String,
    /// Items in each part of the bar, in order: desktops, app, island, clock, search, media, tray, awake, status, bell.
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
    /// Tray icons on the bar: "windows" (the ones Windows shows on its taskbar) or "all"; then per program, by file name.
    pub tray: String,
    pub tray_show: Vec<String>,
    pub tray_hide: Vec<String>,
    /// The order tray icons were dragged into, on the bar and behind the arrow alike: programs that are not running keep
    /// their place. The ones not here come after, as they came.
    pub tray_order: Vec<String>,
    // [popups]
    /// Volume, brightness and confirmations: "top" (just below the bar) or "bottom" (just above the dock).
    pub osd_pos: String,
    /// Notifications: "top" (the middle, below the bar), "top-right" or "bottom-right".
    pub note_pos: String,
    /// Do not disturb: notifications go quietly to the panel, no banner.
    pub dnd: bool,
    // [dock]
    /// Apps kept on the dock, in order: a program's path, or a Store app's ID (`Publisher.App_hash!App`).
    pub dock_pinned: Vec<String>,
    // [desktop]
    /// A right click on the empty desktop opens Hull's own menu; false: Windows'.
    pub desktop_menu: bool,
    // [clipboard]
    /// Keep what is copied (texts and pictures), to paste again from Win+V.
    pub clipboard_history: bool,
    /// The most entries kept, and for how many days (0: always). Pinned ones stay and do not count.
    pub clipboard_items: u32,
    pub clipboard_days: u32,
    // [picker]
    /// How a picked colour is copied, and shown while picking: "hex", "rgba", "oklch" or "hsl".
    pub picker_format: String,
    /// What a click on a colour does: "copy" it, open the panel with all its "values", or "both"; with the right button
    /// "values", "copy" or "cancel".
    pub picker_left: String,
    pub picker_right: String,
    // [updates]
    /// What Hull does about newer versions by itself: nothing ("off"), ask GitHub once a day and say so ("tell"), or also put
    /// them in while nobody is at the PC ("install").
    pub updates: String,
    // [dock] left / right: the top bar's items, at the dock's ends (as on Windows' taskbar).
    pub dock_left: Vec<String>,
    pub dock_right: Vec<String>,
    /// The dock's far ends: islands of their own at the screen's corners (or the ends of the one bar).
    pub dock_far_left: Vec<String>,
    pub dock_far_right: Vec<String>,
    /// The screen edge each sits on: "top", "bottom", "left", "right" (never the same one).
    pub dock_edge: Edge,
    pub bar_edge: Edge,
    /// "islands": the dock's parts float on their own; "bar": one bar along the whole edge.
    pub dock_style: String,
    /// Where the apps sit along the dock: "start", "center", "end".
    pub dock_align: String,
    /// Pinned apps and open windows on the dock (off: only the start button and items).
    pub dock_apps: bool,
    // [control_centre]
    /// The control centre's controls, in order: "id" or "id:size" (see `CONTROLS`), with "|" where a new page begins.
    pub controls: Vec<String>,
    // [trackpad]
    /// What three and four fingers open ("click": a press or a tap): see `GESTURES`.
    pub three_click: String,
    pub four_click: String,
    /// What swipes with them do, in the order of `SWIPES`.
    pub swipes: [String; SWIPES.len()],
    // [keys]
    /// Shortcuts that differ from the ones commands come with: command id, its chords (none: no shortcut).
    pub keys: Vec<(String, Vec<String>)>,
    // [state]: switches of Hull's own, as they were left; on again when Hull starts. (Wi-Fi, Bluetooth, dark mode, the
    // microphone, volumes and the power mode are Windows' own, which keeps them.)
    pub keep_awake: bool,
    pub airplane: bool,
    /// The radios airplane mode turned off, to turn on again after it: "wifi", "bluetooth".
    pub airplane_off: Vec<String>,
    /// The Settings window's size, as it was left (DIPs).
    pub settings_size: (u32, u32),
    // [takeover]: used when Hull starts with no options.
    pub takeover: bool,
    /// With take-over on, each part Hull replaces (off: Windows keeps that part).
    pub take_alt_tab: bool,
    pub take_win_keys: bool,
    pub take_banners: bool,
    pub take_osd: bool,
}

/// An edge of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

pub const EDGES: [(Edge, &str); 4] = [(Edge::Top, "top"), (Edge::Bottom, "bottom"), (Edge::Left, "left"), (Edge::Right, "right")];

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
    pub fn name(self) -> &'static str {
        EDGES.iter().find(|e| e.0 == self).map(|e| e.1).unwrap_or("top")
    }
    pub fn parse(s: &str) -> Option<Edge> {
        EDGES.iter().find(|e| e.1 == s).map(|e| e.0)
    }
    pub fn opposite(self) -> Edge {
        match self {
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
        }
    }
}

/// A swipe on the trackpad: the setting's name, its key in the file, the fingers, the way, and what it does at first (as
/// Windows comes).
pub struct Swipe {
    pub key: &'static str,
    pub toml: &'static str,
    pub label: &'static str,
    pub fingers: usize,
    pub dir: Dir,
    pub comes: &'static str,
}

const fn swipe(key: &'static str, toml: &'static str, label: &'static str, fingers: usize, dir: Dir, comes: &'static str) -> Swipe {
    Swipe { key, toml, label, fingers, dir, comes }
}

pub const SWIPES: [Swipe; 8] = [
    swipe("three_left", "three_finger_left", "Three fingers left", 3, Dir::Left, "switch-windows"),
    swipe("three_right", "three_finger_right", "Three fingers right", 3, Dir::Right, "switch-windows"),
    swipe("three_up", "three_finger_up", "Three fingers up", 3, Dir::Up, "overview"),
    swipe("three_down", "three_finger_down", "Three fingers down", 3, Dir::Down, "desktop"),
    // The desktops go with the fingers: to the left, and the one on the right comes.
    swipe("four_left", "four_finger_left", "Four fingers left", 4, Dir::Left, "desktop-next"),
    swipe("four_right", "four_finger_right", "Four fingers right", 4, Dir::Right, "desktop-previous"),
    swipe("four_up", "four_finger_up", "Four fingers up", 4, Dir::Up, "overview"),
    swipe("four_down", "four_finger_down", "Four fingers down", 4, Dir::Down, "desktop"),
];

/// What a trackpad gesture can do: id, label.
pub const GESTURES: [(&str, &str); 15] = [
    ("none", "Nothing"),
    ("search", "Search"),
    ("notifications", "Notifications"),
    ("control", "Control centre"),
    ("calendar", "Calendar"),
    ("overview", "Task View"),
    ("desktop", "Desktop"),
    ("switch-windows", "Switch windows"),
    ("desktop-next", "Next desktop"),
    ("desktop-previous", "Previous desktop"),
    ("play", "Play or pause"),
    ("next", "Next track"),
    ("previous", "Previous track"),
    ("volume-up", "Volume up"),
    ("volume-down", "Volume down"),
];

/// Everything the top bar and the dock can show. The last ones are the control centre's controls, dragged out of it.
pub const BAR_ITEMS: [(&str, &str); 42] = [
    ("desktops", "Desktops"),
    ("app", "App in front"),
    ("island", "Island (what goes on now)"),
    ("clock", "Clock"),
    ("search", "Search button"),
    // Beside the apps on the dock unless it is put somewhere (as the shelf).
    ("start", "Start button"),
    ("media", "Now playing"),
    ("tray", "Tray icons"),
    ("awake", "Keep-awake cup"),
    ("status", "Control centre"),
    ("bell", "Notifications"),
    ("shelf", "Shelf"),
    ("wifi", "Wi-Fi"),
    ("bluetooth", "Bluetooth"),
    ("airplane", "Airplane mode"),
    ("dnd", "Do not disturb"),
    ("dark", "Dark mode"),
    ("nightlight", "Night light"),
    ("volume", "Volume"),
    ("brightness", "Brightness"),
    ("mic", "Microphone"),
    ("mixer", "App volumes and output"),
    ("project", "Project"),
    ("cast", "Cast"),
    ("keyboard", "Keyboard layout"),
    ("hotspot", "Mobile hotspot"),
    ("screenshot", "Screenshot"),
    ("record", "Screen recording"),
    ("color-picker", "Colour picker"),
    ("lock", "Lock screen"),
    ("battery", "Battery"),
    ("cpu", "Processor"),
    ("gpu", "Graphics card"),
    ("memory", "Memory"),
    ("disk", "Disk space"),
    ("network", "Network speed"),
    ("weather", "Weather"),
    ("timer", "Timer"),
    ("event", "Next event"),
    ("todo", "To-do list"),
    ("in-use", "Microphone and camera in use"),
    ("limits", "AI plan limits"),
];

/// The sizes an item can have on the bar and the dock, the first being how it comes: small is its picture alone, medium adds the
/// number or word that matters, large says it in full. Those not here have one.
pub const ITEM_SIZES: [(&str, &[Size]); 34] = [
    ("clock", SM),
    ("media", MSL),
    ("wifi", SM),
    ("bluetooth", SM),
    ("airplane", SM),
    ("dnd", SM),
    ("dark", SM),
    ("nightlight", SM),
    ("volume", SML),
    ("brightness", SML),
    ("mic", SM),
    ("mixer", SM),
    ("project", SM),
    ("cast", SM),
    ("keyboard", SM),
    ("hotspot", SM),
    ("screenshot", SM),
    ("record", SM),
    ("color-picker", SM),
    ("lock", SM),
    ("battery", MS),
    ("awake", SM),
    ("search", SM),
    ("cpu", MSL),
    ("gpu", MSL),
    ("memory", MSL),
    ("disk", MSL),
    ("network", MSL),
    ("weather", MSL),
    ("timer", MSL),
    ("event", &[Size::Large, Size::Medium, Size::Small]),
    ("todo", MSL),
    ("in-use", SM),
    ("limits", MSL),
];

const SML: &[Size] = &[Size::Small, Size::Medium, Size::Large];
const MSL: &[Size] = &[Size::Medium, Size::Small, Size::Large];

/// The sizes an item comes in, the smallest first, as they are offered.
pub fn sizes_offered(item: &str) -> Vec<Size> {
    let has = sizes_of(item);
    [Size::Small, Size::Medium, Size::Large].into_iter().filter(|s| has.contains(s)).collect()
}

/// The sizes an item can have (none: only one).
pub fn sizes_of(item: &str) -> &'static [Size] {
    ITEM_SIZES.iter().find(|i| i.0 == item).map(|i| i.1).unwrap_or(&[])
}

/// What the island can show beside the date and time: id, name, and what it is.
pub const ISLAND_SHOWS: [(&str, &str, &str); 7] = [
    ("timer", "A running timer", "What is left of it, beside the time. A click opens it."),
    ("event", "The next event", "Today's or tomorrow's: when it begins, by the minute in the last hour."),
    ("in-use", "Microphone and camera", "A dot while a program uses one of them. Rest on it to see which."),
    ("media", "What is playing", "The title of it, beside the time."),
    ("codes", "Sign-in codes", "A code that arrives in a notification waits in the island: a click copies it. It is found on this PC and written nowhere."),
    ("shots", "Screenshots", "A screenshot waits under the island for a few seconds: drag it into any window, draw on it, or let it go."),
    ("agents", "Coding agents", "When Claude Code or Codex is done or waits for you, once their hooks run hull agent (see the guide)."),
];

/// Search engines: id, name, and the address the words go behind.
pub const ENGINES: [(&str, &str, &str); 5] = [
    ("google", "Google", "https://www.google.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("brave", "Brave", "https://search.brave.com/search?q="),
    ("qwant", "Qwant", "https://www.qwant.com/?q="),
];

/// The control centre's button has the id "status" inside Hull and the name "control" in the settings file and on the
/// command line (files that still say "status" are read too).
pub fn item_name(id: &str) -> &str {
    if id == "status" { "control" } else { id }
}

pub fn item_id(name: &str) -> &str {
    if name == "control" { "status" } else { name }
}

/// A control's size: how many of the four columns it takes, and how much it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
pub enum Size {
    /// A round button, its name under it.
    Small,
    /// Half the width: the button, its name and state.
    Medium,
    /// The whole width.
    Large,
    /// The whole width and taller: a list (networks, devices, apps) or the cover.
    Full,
}

pub const SIZES: [(Size, &str, &str); 4] = [(Size::Small, "s", "Small"), (Size::Medium, "m", "Medium"), (Size::Large, "l", "Large"), (Size::Full, "xl", "Extra large")];

/// What a size of an item is called. The clock's say what they look like: on the dock it is the time over the date, or both on one
/// line.
pub fn size_word(c: &Config, item: &str, s: Size) -> &'static str {
    let on_dock = c.zone_of(item).is_some_and(|z| z > 2);
    match (item, s) {
        ("clock", Size::Small) if on_dock => "Time over date",
        ("clock", Size::Small) => "Time",
        ("clock", _) if on_dock => "Side by side",
        ("clock", _) => "Date and time",
        (_, Size::Small) => "Small",
        (_, Size::Medium) => "Medium",
        _ => "Large",
    }
}

/// One control the control centre can show.
pub struct Control {
    pub id: &'static str,
    pub label: &'static str,
    /// The sizes it can have; the first is how it comes.
    pub sizes: &'static [Size],
}

const fn ctl(id: &'static str, label: &'static str, sizes: &'static [Size]) -> Control {
    Control { id, label, sizes }
}

const SM: &[Size] = &[Size::Small, Size::Medium];
const MS: &[Size] = &[Size::Medium, Size::Small];
const SMF: &[Size] = &[Size::Small, Size::Medium, Size::Full];
const LM: &[Size] = &[Size::Large, Size::Medium];


const MF: &[Size] = &[Size::Medium, Size::Small, Size::Full];

pub const CONTROLS: [Control; 34] = [
    ctl("wifi", "Wi-Fi", SMF),
    ctl("bluetooth", "Bluetooth", SMF),
    ctl("airplane", "Airplane", SM),
    ctl("dnd", "Do not disturb", SM),
    ctl("dark", "Dark mode", MS),
    ctl("awake", "Keep awake", MS),
    ctl("nightlight", "Night light", MS),
    ctl("hullsettings", "Hull settings", MS),
    ctl("power", "Power mode", LM),
    ctl("brightness", "Brightness", LM),
    ctl("volume", "Volume", &[Size::Large, Size::Medium, Size::Full]),
    ctl("media", "Now playing", &[Size::Large, Size::Medium, Size::Full]),
    ctl("mixer", "App volumes", &[Size::Medium, Size::Small, Size::Full]),
    ctl("mic", "Microphone", SM),
    ctl("project", "Project", SM),
    ctl("cast", "Cast", SM),
    ctl("keyboard", "Keyboard layout", SM),
    ctl("hotspot", "Mobile hotspot", SM),
    ctl("screenshot", "Screenshot", SM),
    ctl("record", "Record screen", SM),
    ctl("color-picker", "Colour picker", SM),
    ctl("lock", "Lock", SM),
    ctl("battery", "Battery", &[Size::Medium, Size::Small]),
    ctl("accessibility", "Accessibility", SM),
    ctl("cpu", "Processor", MSL),
    ctl("gpu", "Graphics card", MSL),
    ctl("memory", "Memory", MSL),
    ctl("disk", "Disk space", MSL),
    ctl("network", "Network", MSL),
    ctl("weather", "Weather", MF),
    ctl("timer", "Timer", MF),
    ctl("event", "Next event", MF),
    ctl("todo", "To-do list", MF),
    ctl("limits", "AI limits", MF),
];

/// What the control centre shows at first: the everyday controls on one page, the rest on a second.
const CONTROLS_AT_FIRST: [&str; 21] = [
    "wifi:m", "bluetooth:m", "airplane", "dnd", "dark:s", "awake:s", "power", "brightness", "volume", "media", "|", "mixer", "battery", "project", "cast", "keyboard", "hotspot", "mic", "screenshot", "record", "lock",
];

/// Where a new page of controls begins.
pub const PAGE: &str = "|";

/// "wifi:m" → wifi, medium. The size it comes in when none (or one it cannot have) is named. Pure.
pub fn control_entry(e: &str) -> Option<(&'static Control, Size)> {
    let (id, size) = e.split_once(':').unwrap_or((e, ""));
    let c = CONTROLS.iter().find(|c| c.id == id)?;
    let size = SIZES.iter().find(|s| s.1 == size).map(|s| s.0).filter(|s| c.sizes.contains(s)).unwrap_or(c.sizes[0]);
    Some((c, size))
}

/// The entry for a control at a size ("wifi:m"; the size it comes in is left out). Pure.
pub fn entry_of(id: &str, size: Size) -> String {
    match CONTROLS.iter().find(|c| c.id == id) {
        Some(c) if c.sizes[0] != size => format!("{id}:{}", SIZES.iter().find(|s| s.0 == size).map(|s| s.1).unwrap_or("s")),
        _ => id.to_string(),
    }
}

/// An entry's id: "wifi:m" → "wifi".
pub fn entry_id(e: &str) -> &str {
    e.split(':').next().unwrap_or(e)
}

/// A control's label (see `CONTROLS`).
pub fn control(id: &str) -> Option<&'static Control> {
    CONTROLS.iter().find(|c| c.id == id)
}

/// How many places items can go: the top bar's three parts (0 to 2), beside the dock's apps (3 before, 4 after), and the
/// dock's far ends (5 and 6).
pub const ZONE_COUNT: usize = 7;

/// No empty pages, and no page break at either end. Pure.
pub fn tidy_pages(v: &mut Vec<String>) {
    let mut out: Vec<String> = Vec::new();
    for e in v.drain(..) {
        if e == PAGE && out.last().is_none_or(|l| l == PAGE) {
            continue;
        }
        out.push(e);
    }
    while out.last().is_some_and(|l| l == PAGE) {
        out.pop();
    }
    *v = out;
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            accent: 0x7c8cff,
            background: 0x141417,
            foreground: 0xfafafa,
            icon_color: None,
            font: String::new(),
            mono_font: String::new(),
            corners: "soft".into(),
            text_size: 100,
            clock_24h: true,
            show_app_name: true,
            reduce_motion: false,
            glass: 0,
            wallpaper_colours: false,
            item_sizes: Vec::new(),
            island: list(&["timer", "event", "in-use", "codes", "shots", "agents"]),
            search_position: "center".into(),
            search_everywhere: true,
            search_web: "google".into(),
            search_pinned: Vec::new(),
            search_pinned_size: "medium".into(),
            weather_place: String::new(),
            weather_at: String::new(),
            fahrenheit: false,
            reverse_levels: false,
            calendars: Vec::new(),
            remind: 10,
            limit_emails: false,
            limit_folders: Vec::new(),
            limits_off: Vec::new(),
            dock_attention: true,
            dock_auto_hide: false,
            dock_hide_for_windows: false,
            dock_reserve: true,
            dock_previews: true,
            dock_preview_minimized: false,
            dock_magnify: 0,
            dock_all_monitors: false,
            dock_windows: "all".into(),
            dock_hide_minimized: false,
            dock_separate_windows: false,
            dock_two_rows: false,
            dock_shelf: "auto".into(),
            dock_shelf_keep: false,
            bar_all_monitors: false,
            dock_hide_delay: 500,
            dock_instant: false,
            dock_size: "medium".into(),
            start_button: "windows".into(),
            start_image: String::new(),
            bar_auto_hide: false,
            bar_hide_for_windows: false,
            bar_hide_delay: 500,
            bar_instant: false,
            bar_reserve: true,
            bar_style: "islands".into(),
            bar_size: "medium".into(),
            left: list(&["desktops", "app"]),
            center: list(&["island"]),
            right: list(&["tray", "awake", "status", "bell"]),
            tray: "windows".into(),
            tray_show: Vec::new(),
            tray_hide: Vec::new(),
            tray_order: Vec::new(),
            osd_pos: "top".into(),
            note_pos: "top".into(),
            dnd: false,
            dock_pinned: Vec::new(),
            clipboard_history: true,
            clipboard_items: 200,
            clipboard_days: 30,
            picker_format: "hex".into(),
            picker_left: "copy".into(),
            picker_right: "values".into(),
            updates: "off".into(),
            dock_left: Vec::new(),
            dock_right: Vec::new(),
            dock_far_left: Vec::new(),
            dock_far_right: Vec::new(),
            dock_edge: Edge::Bottom,
            bar_edge: Edge::Top,
            dock_style: "islands".into(),
            dock_align: "center".into(),
            dock_apps: true,
            controls: list(&CONTROLS_AT_FIRST),
            three_click: "search".into(),
            four_click: "notifications".into(),
            swipes: SWIPES.map(|s| s.comes.into()),
            keys: Vec::new(),
            keep_awake: false,
            airplane: false,
            airplane_off: Vec::new(),
            settings_size: (880, 700),
            takeover: true,
            take_alt_tab: true,
            take_win_keys: true,
            take_banners: true,
            take_osd: true,
            desktop_menu: false,
        }
    }
}

/// Puts one Settings page's settings back to the defaults, by the page's id; "dock", "topbar" and "items" are the parts of
/// the Layout page. Pinned apps stay: they are the user's, not a setting. False when there is no such page. Pure.
pub fn reset_page(c: &mut Config, page: &str) -> bool {
    let d = Config::default();
    match page {
        "layout" => {
            for p in ["dock", "topbar", "items"] {
                reset_page(c, p);
            }
        }
        "look" | "appearance" => {
            c.accent = d.accent;
            c.background = d.background;
            c.foreground = d.foreground;
            c.icon_color = d.icon_color;
            c.font = d.font;
            c.mono_font = d.mono_font;
            c.text_size = d.text_size;
            c.clock_24h = d.clock_24h;
            c.corners = d.corners;
            c.reduce_motion = d.reduce_motion;
            c.glass = d.glass;
            c.wallpaper_colours = d.wallpaper_colours;
        }
        "dock" => {
            c.dock_auto_hide = d.dock_auto_hide;
            c.dock_hide_for_windows = d.dock_hide_for_windows;
            c.dock_hide_delay = d.dock_hide_delay;
            c.dock_instant = d.dock_instant;
            c.dock_reserve = d.dock_reserve;
            c.dock_size = d.dock_size;
            c.dock_magnify = d.dock_magnify;
            c.dock_previews = d.dock_previews;
            c.dock_preview_minimized = d.dock_preview_minimized;
            c.start_button = d.start_button;
            c.start_image = d.start_image;
            c.dock_all_monitors = d.dock_all_monitors;
            c.dock_windows = d.dock_windows;
            c.dock_hide_minimized = d.dock_hide_minimized;
            c.dock_separate_windows = d.dock_separate_windows;
            c.dock_two_rows = d.dock_two_rows;
            c.dock_shelf = d.dock_shelf;
            c.dock_shelf_keep = d.dock_shelf_keep;
            c.dock_attention = d.dock_attention;
            c.dock_style = d.dock_style;
            c.dock_align = d.dock_align;
            c.dock_apps = d.dock_apps;
            c.set_edge(true, d.dock_edge);
        }
        "topbar" => {
            c.bar_auto_hide = d.bar_auto_hide;
            c.bar_hide_for_windows = d.bar_hide_for_windows;
            c.bar_hide_delay = d.bar_hide_delay;
            c.bar_instant = d.bar_instant;
            c.bar_reserve = d.bar_reserve;
            c.bar_style = d.bar_style;
            c.bar_size = d.bar_size;
            c.show_app_name = d.show_app_name;
            c.bar_all_monitors = d.bar_all_monitors;
            c.set_edge(false, d.bar_edge);
        }
        "items" => {
            for z in 0..ZONE_COUNT {
                *c.zone_mut(z) = d.zone(z).clone();
            }
            c.tray = d.tray;
            c.tray_show = d.tray_show;
            c.tray_hide = d.tray_hide;
            c.tray_order = d.tray_order;
            c.item_sizes = d.item_sizes;
        }
        "control" => {
            c.controls = d.controls;
            c.reverse_levels = d.reverse_levels;
        }
        "island" => c.island = d.island,
        "day" | "extras" | "weather" | "calendar" => {
            c.weather_place = d.weather_place;
            c.weather_at = d.weather_at;
            c.fahrenheit = d.fahrenheit;
            c.calendars = d.calendars;
            c.remind = d.remind;
        }
        // The accounts stay, as pinned apps do.
        "limits" => c.limit_emails = d.limit_emails,
        "tools" | "search" | "clipboard" | "picker" => {
            c.search_everywhere = d.search_everywhere;
            c.search_web = d.search_web;
            c.search_position = d.search_position;
            c.search_pinned_size = d.search_pinned_size;
            c.clipboard_history = d.clipboard_history;
            c.clipboard_items = d.clipboard_items;
            c.clipboard_days = d.clipboard_days;
            c.picker_format = d.picker_format;
            c.picker_left = d.picker_left;
            c.picker_right = d.picker_right;
        }
        "shortcuts" => {
            c.keys = d.keys;
            c.three_click = d.three_click;
            c.four_click = d.four_click;
            c.swipes = d.swipes;
        }
        "notifications" => {
            c.dnd = d.dnd;
            c.osd_pos = d.osd_pos;
            c.note_pos = d.note_pos;
        }
        "system" | "general" => {
            c.takeover = d.takeover;
            c.take_alt_tab = d.take_alt_tab;
            c.take_win_keys = d.take_win_keys;
            c.take_banners = d.take_banners;
            c.take_osd = d.take_osd;
            c.desktop_menu = d.desktop_menu;
        }
        "about" | "updates" => c.updates = d.updates,
        _ => return false,
    }
    true
}

/// What `updates` can be.
pub const UPDATES: [&str; 3] = ["off", "tell", "install"];

/// Accent colours the Settings app offers.
pub const ACCENTS: [u32; 6] = [0x7c8cff, 0x5eead4, 0xa3e635, 0xfbbf24, 0xf472b6, 0xe4e4e7];

/// What the top bar looks like. How round it is follows the corners of the look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BarForm {
    /// Each part floats on its own.
    Islands,
    /// One bar, clear of the screen's edges.
    Floating,
    /// Each part grows out of the screen's edge.
    Hanging,
    /// One bar from edge to edge, the screen below it with corners of its own.
    Bar,
    /// Nothing behind the items but a faint shade.
    Clear,
}

pub const BAR_FORMS: [(&str, BarForm); 5] = [("islands", BarForm::Islands), ("floating", BarForm::Floating), ("hanging", BarForm::Hanging), ("bar", BarForm::Bar), ("clear", BarForm::Clear)];

impl BarForm {
    /// The bar is one piece, with the date and time on it (else a piece for each part, the island being one).
    pub fn whole(self) -> bool {
        matches!(self, BarForm::Floating | BarForm::Bar | BarForm::Clear)
    }
}

impl Config {
    /// Takes back one change (`before` to `after`) and nothing else: what was changed since, here or elsewhere, stays. Pure.
    pub fn take_back(&self, before: &Config, after: &Config) -> Config {
        // Without the shortcuts, the files have the same lines.
        let lines = |c: &Config| {
            let c = Config { keys: Vec::new(), ..c.clone() };
            c.to_toml().lines().map(str::to_string).collect::<Vec<_>>()
        };
        let (b, a, now) = (lines(before), lines(after), lines(self));
        let text: Vec<&str> = now.iter().zip(b.iter().zip(&a)).map(|(n, (b, a))| if b != a { b.as_str() } else { n.as_str() }).collect();
        let mut c = Config::parse(&text.join("\n"));
        c.keys = if before.keys != after.keys { before.keys.clone() } else { self.keys.clone() };
        // An item moved twice, once since: in one place still.
        for (id, _) in BAR_ITEMS {
            let mut seen = false;
            for z in 0..ZONE_COUNT {
                c.zone_mut(z).retain(|i| i != id || !std::mem::replace(&mut seen, true));
            }
        }
        c
    }

    /// How big an item is on the bar or the dock. Pure.
    pub fn item_size(&self, item: &str) -> Size {
        let all = sizes_of(item);
        let of = self.item_sizes.iter().filter_map(|e| e.split_once(':')).find(|e| e.0 == item).and_then(|e| SIZES.iter().find(|s| s.1 == e.1)).map(|s| s.0);
        of.filter(|s| all.contains(s)).or(all.first().copied()).unwrap_or(Size::Small)
    }

    /// Pure.
    pub fn set_item_size(&mut self, item: &str, size: Size) {
        self.item_sizes.retain(|e| e.split(':').next() != Some(item));
        let all = sizes_of(item);
        if all.contains(&size) && all.first() != Some(&size) {
            self.item_sizes.push(format!("{item}:{}", SIZES.iter().find(|s| s.0 == size).map(|s| s.1).unwrap_or("s")));
        }
    }

    /// How far the wheel or two fingers turn a volume or a brightness that were scrolled by `delta`: more is louder and
    /// brighter. Pure.
    pub fn turn(&self, delta: i32) -> i32 {
        if self.reverse_levels { -delta } else { delta }
    }

    /// Which accounts' limits are read.
    pub fn limits_choice(&self) -> crate::sys::limits::Choice {
        crate::sys::limits::Choice { folders: self.limit_folders.clone(), off: self.limits_off.clone() }
    }

    /// Whether the island may show this (see `ISLAND_SHOWS`).
    pub fn island_shows(&self, what: &str) -> bool {
        self.island.iter().any(|i| i == what)
    }

    /// Whether the dock keeps windows out of its strip now.
    pub fn dock_reserves(&self) -> bool {
        self.dock_reserve && !self.dock_auto_hide && !empty().0
    }

    /// Puts the dock (`dock`) or the top bar on an edge; the other one moves across when it was there. Pure.
    pub fn set_edge(&mut self, dock: bool, e: Edge) {
        let was = if dock { self.dock_edge } else { self.bar_edge };
        let other = if dock { &mut self.bar_edge } else { &mut self.dock_edge };
        if *other == e {
            *other = if was == e { e.opposite() } else { was };
        }
        if dock { self.dock_edge = e } else { self.bar_edge = e }
    }

    /// Whether the start button is beside the dock's apps: there is one, and it is not one of the items. Pure.
    pub fn start_by_apps(&self) -> bool {
        self.start_button != "none" && self.zone_of("start").is_none()
    }

    /// Whether these zones hold no items. A start button that is switched off is none. Pure.
    fn no_items(&self, mut zones: std::ops::Range<usize>) -> bool {
        zones.all(|z| self.zone(z).iter().all(|i| i == "start" && self.start_button == "none"))
    }

    /// Whether the top bar holds no items. Pure.
    pub fn bar_is_empty(&self) -> bool {
        self.no_items(0..3)
    }

    /// Whether the dock holds nothing but apps: no start button, no items. Pure.
    pub fn dock_is_apps(&self) -> bool {
        !self.start_by_apps() && self.no_items(3..ZONE_COUNT)
    }

    /// Whether the dock holds nothing at all: no start button, no apps, no items. Pure.
    pub fn dock_is_empty(&self) -> bool {
        !self.dock_apps && self.dock_is_apps()
    }

    pub fn dock_is_bar(&self) -> bool {
        self.dock_style == "bar"
    }

    /// Whether the top bar keeps windows out of its strip now.
    pub fn bar_reserves(&self) -> bool {
        self.bar_reserve && !self.bar_auto_hide && !empty().1
    }

    pub fn bar_form(&self) -> BarForm {
        BAR_FORMS.iter().find(|f| f.0 == self.bar_style).map_or(BarForm::Islands, |f| f.1)
    }

    /// How much larger or smaller the top bar and what is on it are drawn.
    pub fn bar_zoom(&self) -> f32 {
        match self.bar_size.as_str() {
            "small" => 0.9,
            "large" => 1.2,
            _ => 1.0,
        }
    }

    /// The dock tile size in DIPs.
    pub fn tile(&self) -> f32 {
        match self.dock_size.as_str() {
            "small" => 34.0,
            "large" => 48.0,
            _ => 40.0,
        }
    }

    pub fn to_toml(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        let q = |v: &str| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', ""));
        let l = |v: &[String]| format!("[{}]", v.iter().map(|s| q(s)).collect::<Vec<_>>().join(", "));
        let mut o = String::from("# Hull settings. Edit freely: Hull applies changes as soon as the file is saved.\n");
        o += "\n[look]\n";
        o += &format!("accent = \"#{:06x}\"\nbackground = \"#{:06x}\"\nforeground = \"#{:06x}\"\n", self.accent, self.background, self.foreground);
        o += &format!("icon_color = {}   # Hull's logo; \"\" = the accent\n", q(&self.icon_color.map(|c| format!("#{c:06x}")).unwrap_or_default()));
        o += &format!("font = {}        # \"\" = Segoe UI Variable\nmono_font = {}   # \"\" = JetBrains Mono\n", q(&self.font), q(&self.mono_font));
        o += &format!("corners = {}   # sharp, soft, round, windows (as Windows 11's own)\n", q(&self.corners));
        o += &format!("text_size = {}   # percent, 80..130\n", self.text_size);
        o += &format!("clock_24h = {}\nshow_app_name = {}\nreduce_motion = {}\n", b(self.clock_24h), b(self.show_app_name), b(self.reduce_motion));
        o += &format!("glass = {}   # 0..100: how see-through panels and bars are\nwallpaper_colours = {}   # true: background, text and accent come from the wallpaper\n", self.glass, b(self.wallpaper_colours));
        o += "\n[items]\n";
        o += &format!("sizes = {}   # items in another size than they come in: \"cpu:l\" (s, m, l)\n", l(&self.item_sizes));
        o += "\n[island]\n";
        o += &format!("shows = {}   # {}\n", l(&self.island), ISLAND_SHOWS.map(|i| i.0).join(", "));
        o += "\n[search]\n";
        o += &format!("position = {}   # where it opens: center (the middle of the screen), icon (at the icon that opens it)\n", q(&self.search_position));
        o += &format!("everywhere = {}   # files on every disk Windows keeps an index of\nweb = {}   # {}, off\n", b(self.search_everywhere), q(&self.search_web), ENGINES.map(|e| e.0).join(", "));
        o += &format!("pinned = {}   # apps before all others while nothing is typed: right-click one in the search\npinned_size = {}   # small, medium, large\n", l(&self.search_pinned), q(&self.search_pinned_size));
        o += "\n[weather]\n";
        o += &format!("place = {}   # a town; \"\" = no weather, and nobody is asked\nat = {}   # where that is, found by Hull\nfahrenheit = {}\n", q(&self.weather_place), q(&self.weather_at), b(self.fahrenheit));
        o += "\n[scroll]\n";
        o += &format!("reverse_levels = {}   # true: scrolling up turns volume and brightness down\n", b(self.reverse_levels));
        o += "\n[calendar]\n";
        o += &format!("calendars = {}   # .ics files or https addresses, only read\nremind = {}   # minutes before an event; 0: never\n", l(&self.calendars), self.remind);
        o += "\n[limits]\n";
        o += &format!("emails = {}   # true: whole addresses, not only how they begin\nfolders = {}   # more accounts: other folders of Codex or Claude Code\noff = {}   # accounts taken away\n", b(self.limit_emails), l(&self.limit_folders), l(&self.limits_off));
        o += "\n[dock]\n";
        o += &format!("auto_hide = {}\nhide_for_windows = {}   # with auto_hide, true: it stays out until a window lies where it is\n", b(self.dock_auto_hide), b(self.dock_hide_for_windows));
        o += &format!("hide_delay = {}   # ms the dock stays after the pointer leaves\ninstant = {}   # true: it comes and goes at once, with no slide and no hide_delay\n", self.dock_hide_delay, b(self.dock_instant));
        o += &format!("reserve = {}   # true: windows stop above the dock; false: it floats over them\n", b(self.dock_reserve));
        o += &format!("previews = {}   # a window's live picture above its tile, on hover\n", b(self.dock_previews));
        o += &format!("preview_minimized = {}   # true: minimized windows show their last picture too, here and in Alt+Tab\n", b(self.dock_preview_minimized));
        o += &format!("magnify = {}   # 0 off; up to 100: how much a tile grows under the pointer\n", self.dock_magnify);
        o += &format!("all_monitors = {}   # a dock on every screen\n", b(self.dock_all_monitors));
        o += &format!("windows = {}   # with a dock on every screen: all, here (only that screen's windows)\n", q(&self.dock_windows));
        o += &format!("hide_minimized = {}   # true: minimized windows are not on the dock\n", b(self.dock_hide_minimized));
        o += &format!("separate_windows = {}   # true: a tile for every window, not one for each app\n", b(self.dock_separate_windows));
        o += &format!("two_rows = {}   # true: processor, graphics card and memory above each other, tray icons in two rows (not with small tiles)\n", b(self.dock_two_rows));
        o += &format!("shelf = {}   # where dragged files wait: auto (there when needed), always, off\nshelf_keep = {}   # true: what is dragged out of it stays on it too\n", q(&self.dock_shelf), b(self.dock_shelf_keep));
        o += &format!("attention = {}   # a window that wants you lights its tile up\n", b(self.dock_attention));
        o += &format!("size = {}   # small, medium, large\nstart_button = {}   # windows, search, hull, image, none\nstart_image = {}\n", q(&self.dock_size), q(&self.start_button), q(&self.start_image));
        o += &format!("pinned = {}   # programs' paths, or Store apps' IDs\n", l(&self.dock_pinned));
        o += &format!("apps = {}   # pinned apps and open windows\nedge = {}   # bottom, top, left, right\n", b(self.dock_apps), q(self.dock_edge.name()));
        o += &format!("style = {}   # islands (its parts float), bar (one bar along the edge)\nalign = {}   # where the apps sit: start, center, end\n", q(&self.dock_style), q(&self.dock_align));
        let z = |v: &Vec<String>| l(&v.iter().map(|i| item_name(i).to_string()).collect::<Vec<_>>());
        o += &format!("left = {}   # the top bar's items, beside the dock's apps\nright = {}\n", z(&self.dock_left), z(&self.dock_right));
        o += &format!("far_left = {}   # and at the far ends of its edge\nfar_right = {}\n", z(&self.dock_far_left), z(&self.dock_far_right));
        o += "\n[topbar]\n";
        o += &format!("auto_hide = {}\nhide_for_windows = {}   # with auto_hide, true: it stays out until a window lies where it is\n", b(self.bar_auto_hide), b(self.bar_hide_for_windows));
        o += &format!("hide_delay = {}\ninstant = {}   # true: it comes and goes at once, with no slide and no hide_delay\n", self.bar_hide_delay, b(self.bar_instant));
        o += &format!("reserve = {}   # true: windows stop below the bar; false: it floats over them\n", b(self.bar_reserve));
        o += &format!("style = {}   # islands (each part floats), floating (one bar, clear of the edge), hanging (parts from the edge), bar (edge to edge), clear (no background)\nsize = {}   # small, medium, large\n", q(&self.bar_style), q(&self.bar_size));
        o += &format!("all_monitors = {}   # a top bar on every screen\nedge = {}   # top, bottom, left, right\n", b(self.bar_all_monitors), q(self.bar_edge.name()));
        o += &format!("# Items: {}\n", BAR_ITEMS.iter().map(|b| item_name(b.0)).collect::<Vec<_>>().join(", "));
        o += &format!("left = {}\ncenter = {}\nright = {}\n", z(&self.left), z(&self.center), z(&self.right));
        o += &format!("tray = {}   # windows (Windows' choice), all\n", q(&self.tray));
        o += &format!("tray_show = {}   # programs always on the bar, e.g. [\"discord.exe\"]\ntray_hide = {}   # programs always behind the arrow\ntray_order = {}   # the order they were dragged into\n", l(&self.tray_show), l(&self.tray_hide), l(&self.tray_order));
        o += "\n[popups]\n";
        o += &format!("osd = {}   # volume, brightness, confirmations: top (below the bar), bottom (above the dock)\n", q(&self.osd_pos));
        o += &format!("notifications = {}   # top (the middle, below the bar), top-right, bottom-right\n", q(&self.note_pos));
        o += &format!("dnd = {}   # do not disturb: notifications go quietly to the panel\n", b(self.dnd));
        o += "\n[desktop]\n";
        o += &format!("menu = {}   # true: a right click on the empty desktop opens Hull's own menu; Windows' is its last row\n", b(self.desktop_menu));
        o += "\n[clipboard]\n";
        o += &format!("history = {}   # Win+V lists what was copied\n", b(self.clipboard_history));
        o += &format!("max_entries = {}   # 10 to 1000; pinned ones do not count\nkeep_days = {}   # 0: always; pinned ones stay\n", self.clipboard_items, self.clipboard_days);
        o += "\n[picker]\n";
        o += &format!("format = {}   # how the colour picker writes a colour: hex, rgba, oklch, hsl\n", q(&self.picker_format));
        o += &format!("left_click = {}   # copy (in that format), values (shows every format), both\nright_click = {}   # values, copy, cancel\n", q(&self.picker_left), q(&self.picker_right));
        o += "\n[updates]\n";
        o += &format!("automatic = {}   # off, tell (ask GitHub once a day and say so), install (also put it in while nobody is at the PC)\n", q(&self.updates));
        o += "\n[control_centre]\n";
        o += &format!("# {}\n", CONTROLS.iter().map(|c| c.id).collect::<Vec<_>>().join(", "));
        o += "# A size after a colon: s, m, l, xl (\"wifi:m\"). \"|\" begins a new page.\n";
        o += &format!("controls = {}\n", l(&self.controls));
        o += "\n[trackpad]\n";
        o += &format!("# {}\n", GESTURES.iter().map(|g| g.0).collect::<Vec<_>>().join(", "));
        o += &format!("three_finger_click = {}\nfour_finger_click = {}\n", q(&self.three_click), q(&self.four_click));
        for (s, v) in SWIPES.iter().zip(&self.swipes) {
            o += &format!("{} = {}\n", s.toml, q(v));
        }
        o += "\n[keys]\n# Only what differs: command = [\"Win+Shift+C\", ...], [] for none. `hull keys` lists the commands.\n";
        for (id, k) in &self.keys {
            o += &format!("{id} = {}\n", l(k));
        }
        o += "\n[state]\n# Switches as they were left; the same when Hull starts again.\n";
        o += &format!("keep_awake = {}   # the PC and screen do not sleep\nairplane = {}\nairplane_off = {}   # what airplane mode turned off\n", b(self.keep_awake), b(self.airplane), l(&self.airplane_off));
        o += &format!("settings_width = {}\nsettings_height = {}\n", self.settings_size.0, self.settings_size.1);
        o += "\n# Hull replaces Windows' taskbar, tray, Start, Alt+Tab, Win keys, notifications and pop-ups.\n";
        o += &format!("[takeover]\nenabled = {}\n", b(self.takeover));
        o += "# Each part, with take-over on (Hull restarts to apply):\n";
        o += &format!("alt_tab = {}\nwin_keys = {}\nbanners = {}\nosd = {}\n", b(self.take_alt_tab), b(self.take_win_keys), b(self.take_banners), b(self.take_osd));
        o
    }

    /// Where an item is: 0 bar left, 1 bar centre, 2 bar right, 3 and 4 beside the dock's apps, 5 and 6 the dock's far ends;
    /// None when it is not shown.
    pub fn zone_of(&self, item: &str) -> Option<usize> {
        (0..ZONE_COUNT).find(|z| self.zone(*z).iter().any(|i| i == item))
    }

    /// The items of a zone (see `zone_of`).
    pub fn zone(&self, z: usize) -> &Vec<String> {
        match z {
            0 => &self.left,
            1 => &self.center,
            2 => &self.right,
            3 => &self.dock_left,
            4 => &self.dock_right,
            5 => &self.dock_far_left,
            _ => &self.dock_far_right,
        }
    }

    fn zone_mut(&mut self, z: usize) -> &mut Vec<String> {
        match z {
            0 => &mut self.left,
            1 => &mut self.center,
            2 => &mut self.right,
            3 => &mut self.dock_left,
            4 => &mut self.dock_right,
            5 => &mut self.dock_far_left,
            _ => &mut self.dock_far_right,
        }
    }

    /// Puts a program's tray icon in front of `before`'s (None: after the last one), among the programs `there` in the order
    /// they show. Programs that are not running keep their place among the others. Pure.
    pub fn place_tray(&mut self, exe: &str, there: &[String], before: Option<&str>) {
        let mut order = std::mem::take(&mut self.tray_order);
        order.retain(|e| e != exe);
        // Those that show and were never placed: each after the one it shows after.
        let mut at = 0;
        for e in there.iter().filter(|e| *e != exe) {
            match order.iter().position(|o| o == e) {
                Some(i) => at = i + 1,
                None => {
                    order.insert(at, e.clone());
                    at += 1;
                }
            }
        }
        let to = match before {
            Some(b) => order.iter().position(|o| o == b),
            None => there.iter().rev().find(|e| *e != exe).and_then(|l| order.iter().position(|o| o == l)).map(|i| i + 1),
        };
        order.insert(to.unwrap_or(order.len()), exe.to_string());
        self.tray_order = order;
    }

    /// Where a program comes in the order the tray was put in (last, when it was never placed). Pure.
    pub fn tray_place(&self, exe: &str) -> usize {
        self.tray_order.iter().position(|e| e == exe).unwrap_or(usize::MAX)
    }

    /// Moves an item to the end of a zone (None removes it). An item is in one place at a time.
    pub fn set_zone(&mut self, item: &str, zone: Option<usize>) {
        self.place_item(item, zone.map(|z| (z, usize::MAX)));
    }

    /// Moves an item to a zone at a position (clamped), or removes it (None).
    pub fn place_item(&mut self, item: &str, to: Option<(usize, usize)>) {
        for z in 0..ZONE_COUNT {
            self.zone_mut(z).retain(|i| i != item);
        }
        if let Some((z, at)) = to {
            let v = self.zone_mut(z.min(ZONE_COUNT - 1));
            let at = at.min(v.len());
            v.insert(at, item.to_string());
        }
    }

    /// Reads the subset of TOML described above. Pure.
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        let mut section = String::new();
        let hexv = |s: &str| u32::from_str_radix(s.trim().trim_start_matches('#'), 16).ok().filter(|_| s.trim().trim_start_matches('#').len() == 6);
        for line in text.lines() {
            let line = strip_comment(line).trim().to_string();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && !line.contains('=') {
                section = line[1..line.len() - 1].trim().to_string();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let s = unquote(v);
            let flag = || v == "true";
            let arr = || parse_list(v);
            let ms = |d: u32| v.parse::<u32>().unwrap_or(d).min(10_000);
            let zone = |v: Vec<String>| v.into_iter().map(|i| item_id(&i).to_string()).collect::<Vec<_>>();
            match (section.as_str(), k) {
                ("look", "accent") => c.accent = hexv(&s).unwrap_or(c.accent),
                ("look", "background") => c.background = hexv(&s).unwrap_or(c.background),
                ("look", "foreground") => c.foreground = hexv(&s).unwrap_or(c.foreground),
                ("look", "icon_color") => c.icon_color = hexv(&s),
                ("look", "font") => c.font = s,
                ("look", "mono_font") => c.mono_font = s,
                ("look", "corners") if super::looks::CORNERS.iter().any(|k| k.0 == s) => c.corners = s,
                ("keys", id) if super::commands::find(id).is_some() => {
                    c.keys.retain(|x| x.0 != id);
                    c.keys.push((id.to_string(), arr().iter().filter_map(|x| super::commands::parse_chord(x)).map(super::commands::chord_name).collect()));
                }
                ("look", "text_size") => c.text_size = v.parse().unwrap_or(100).clamp(80, 130),
                ("look", "clock_24h") => c.clock_24h = flag(),
                ("look", "show_app_name") => c.show_app_name = flag(),
                ("look", "reduce_motion") => c.reduce_motion = flag(),
                ("look", "glass") => c.glass = v.parse::<u32>().unwrap_or(0).min(100),
                ("look", "wallpaper_colours") => c.wallpaper_colours = flag(),
                ("items", "sizes") => {
                    c.item_sizes.clear();
                    for e in arr() {
                        let (id, size) = e.split_once(':').unwrap_or((&e, ""));
                        if let Some(s) = SIZES.iter().find(|s| s.1 == size) {
                            c.set_item_size(id, s.0);
                        }
                    }
                }
                ("island", "shows") => c.island = arr().into_iter().filter(|x| ISLAND_SHOWS.iter().any(|i| i.0 == x)).collect(),
                ("search", "position") if ["center", "icon"].contains(&s.as_str()) => c.search_position = s,
                ("search", "everywhere") => c.search_everywhere = flag(),
                ("search", "web") if s == "off" || ENGINES.iter().any(|e| e.0 == s) => c.search_web = s,
                ("search", "pinned") => c.search_pinned = arr(),
                ("search", "pinned_size") if ["small", "medium", "large"].contains(&s.as_str()) => c.search_pinned_size = s,
                ("weather", "place") => c.weather_place = s,
                ("weather", "at") => c.weather_at = s,
                ("weather", "fahrenheit") => c.fahrenheit = flag(),
                ("scroll", "reverse_levels") => c.reverse_levels = flag(),
                ("calendar", "calendars") => c.calendars = arr(),
                ("calendar", "remind") => c.remind = v.parse::<u32>().unwrap_or(10).min(1440),
                ("limits", "emails") => c.limit_emails = flag(),
                ("limits", "folders") => c.limit_folders = arr(),
                ("limits", "off") => c.limits_off = arr(),
                ("dock", "attention") => c.dock_attention = flag(),
                ("dock", "auto_hide") => c.dock_auto_hide = flag(),
                ("dock", "hide_for_windows") => c.dock_hide_for_windows = flag(),
                ("dock", "reserve") => c.dock_reserve = flag(),
                ("dock", "previews") => c.dock_previews = flag(),
                ("dock", "preview_minimized") => c.dock_preview_minimized = flag(),
                ("dock", "all_monitors") => c.dock_all_monitors = flag(),
                ("dock", "windows") if s == "all" || s == "here" => c.dock_windows = s,
                ("dock", "hide_minimized") => c.dock_hide_minimized = flag(),
                ("dock", "separate_windows") => c.dock_separate_windows = flag(),
                ("dock", "two_rows") => c.dock_two_rows = flag(),
                ("dock", "shelf") if ["auto", "always", "off"].contains(&s.as_str()) => c.dock_shelf = s,
                ("dock", "shelf_keep") => c.dock_shelf_keep = flag(),
                ("topbar", "all_monitors") => c.bar_all_monitors = flag(),
                ("dock", "magnify") => c.dock_magnify = v.parse::<u32>().unwrap_or(0).min(100),
                ("popups", "osd") if s == "top" || s == "bottom" => c.osd_pos = s,
                ("popups", "notifications") if ["top", "top-right", "bottom-right"].contains(&s.as_str()) => c.note_pos = s,
                ("topbar", "reserve") => c.bar_reserve = flag(),
                ("topbar", "style") if BAR_FORMS.iter().any(|f| f.0 == s) => c.bar_style = s,
                ("topbar", "size") if ["small", "medium", "large"].contains(&s.as_str()) => c.bar_size = s,
                ("dock", "hide_delay") => c.dock_hide_delay = ms(500),
                ("dock", "instant") => c.dock_instant = flag(),
                ("topbar", "instant") => c.bar_instant = flag(),
                ("dock", "size") => c.dock_size = s,
                ("dock", "start_button") => c.start_button = s,
                ("dock", "start_image") => c.start_image = s,
                ("topbar", "auto_hide") => c.bar_auto_hide = flag(),
                ("topbar", "hide_for_windows") => c.bar_hide_for_windows = flag(),
                ("topbar", "hide_delay") => c.bar_hide_delay = ms(500),
                ("topbar", "left") => c.left = zone(arr()),
                ("topbar", "center") => c.center = zone(arr()),
                ("topbar", "right") => c.right = zone(arr()),
                ("topbar", "tray") => c.tray = s,
                ("topbar", "tray_show") => c.tray_show = arr().into_iter().map(|x| x.to_lowercase()).collect(),
                ("topbar", "tray_order") => c.tray_order = arr().into_iter().map(|x| x.to_lowercase()).collect(),
                ("topbar", "tray_hide") => c.tray_hide = arr().into_iter().map(|x| x.to_lowercase()).collect(),
                ("takeover", "enabled") => c.takeover = flag(),
                ("takeover", "alt_tab") => c.take_alt_tab = flag(),
                ("takeover", "win_keys") => c.take_win_keys = flag(),
                ("takeover", "banners") => c.take_banners = flag(),
                ("takeover", "osd") => c.take_osd = flag(),
                ("dock", "pinned") => c.dock_pinned = arr(),
                ("popups", "dnd") => c.dnd = flag(),
                ("state", "keep_awake") => c.keep_awake = flag(),
                ("state", "airplane") => c.airplane = flag(),
                ("state", "airplane_off") => c.airplane_off = arr(),
                ("state", "settings_width") => c.settings_size.0 = v.parse().unwrap_or(880).clamp(600, 4000),
                ("state", "settings_height") => c.settings_size.1 = v.parse().unwrap_or(700).clamp(360, 4000),
                ("desktop", "menu") => c.desktop_menu = flag(),
                ("clipboard", "history") => c.clipboard_history = flag(),
                ("clipboard", "max_entries") => c.clipboard_items = v.parse().unwrap_or(c.clipboard_items).clamp(10, 1000),
                ("picker", "format") if super::picker::FORMATS.contains(&s.as_str()) => c.picker_format = s,
                ("picker", "left_click") if ["copy", "values", "both"].contains(&s.as_str()) => c.picker_left = s,
                ("picker", "right_click") if ["values", "copy", "cancel"].contains(&s.as_str()) => c.picker_right = s,
                ("clipboard", "keep_days") => c.clipboard_days = v.parse().unwrap_or(c.clipboard_days).min(3650),
                ("updates", "automatic") if UPDATES.contains(&s.as_str()) => c.updates = s,
                // As it was written when it was a switch.
                ("updates", "automatic") => c.updates = if flag() { "install" } else { "off" }.into(),
                ("dock", "left") => c.dock_left = zone(arr()),
                ("dock", "right") => c.dock_right = zone(arr()),
                ("dock", "far_left") => c.dock_far_left = zone(arr()),
                ("dock", "far_right") => c.dock_far_right = zone(arr()),
                ("dock", "edge") => c.dock_edge = Edge::parse(&s).unwrap_or(c.dock_edge),
                ("topbar", "edge") => c.bar_edge = Edge::parse(&s).unwrap_or(c.bar_edge),
                ("dock", "style") if s == "bar" || s == "islands" => c.dock_style = s,
                ("dock", "align") if ["start", "center", "end"].contains(&s.as_str()) => c.dock_align = s,
                ("dock", "apps") => c.dock_apps = flag(),
                ("control_centre", "controls") => {
                    c.controls = arr().into_iter().filter(|x| x == PAGE || control_entry(x).is_some()).collect();
                    tidy_pages(&mut c.controls);
                    // Every control there was before pages and sizes, untouched: the new ones come in on a second page.
                    if c.controls.iter().map(|s| s.as_str()).eq(["wifi", "bluetooth", "airplane", "dnd", "dark", "awake", "nightlight", "hullsettings", "power", "brightness", "volume", "media"]) {
                        c.controls = Config::default().controls;
                    }
                }
                ("trackpad", "three_finger_click") if GESTURES.iter().any(|g| g.0 == s) => c.three_click = s,
                ("trackpad", "four_finger_click") if GESTURES.iter().any(|g| g.0 == s) => c.four_click = s,
                ("trackpad", k) if GESTURES.iter().any(|g| g.0 == s) => {
                    if let Some(i) = SWIPES.iter().position(|w| w.toml == k) {
                        c.swipes[i] = s;
                    }
                }
                _ => {}
            }
        }
        // Both on one edge (written by hand): the bar goes across.
        if c.dock_edge == c.bar_edge {
            c.bar_edge = c.dock_edge.opposite();
        }
        c
    }
}

thread_local! {
    /// Nothing shows on the dock, on the top bar (kept by `ui::check_empty`, on the UI thread): that one is hidden.
    static EMPTY: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

/// (dock, top bar) with nothing on them now.
pub fn empty() -> (bool, bool) {
    EMPTY.with(|e| e.get())
}

/// Returns true when it changed.
pub fn set_empty(dock: bool, bar: bool) -> bool {
    EMPTY.with(|e| e.replace((dock, bar))) != (dock, bar)
}

/// `["a", "b"]` → a, b.
fn parse_list(v: &str) -> Vec<String> {
    let v = v.trim().trim_start_matches('[').trim_end_matches(']');
    let (mut out, mut item, mut quoted) = (Vec::new(), String::new(), false);
    for ch in v.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                item.push(ch);
            }
            // Inside quotes a comma is the item's own ("Win+,").
            ',' if !quoted => out.push(std::mem::take(&mut item)),
            _ => item.push(ch),
        }
    }
    out.push(item);
    out.iter().map(|s| unquote(s)).filter(|s| !s.is_empty()).collect()
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') { v[1..v.len() - 1].replace("\\\\", "\\") } else { v.to_string() }
}

pub fn path() -> PathBuf {
    crate::aside::settings_folder().join("hull.toml")
}

thread_local! {
    static CURRENT: RefCell<(Rc<Config>, Option<std::time::SystemTime>)> = RefCell::new((Rc::new(Config::default()), None));
}

/// The accent, readable from any thread (drawing reads it often).
static ACCENT: AtomicU32 = AtomicU32::new(0x7c8cff);
static ICON: AtomicU32 = AtomicU32::new(u32::MAX);
static REDUCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn accent() -> u32 {
    ACCENT.load(Ordering::Relaxed)
}

/// The logo colour from the settings (None: the accent).
pub fn icon_color() -> Option<u32> {
    let v = ICON.load(Ordering::Relaxed);
    (v != u32::MAX).then_some(v)
}

pub fn reduce_motion() -> bool {
    REDUCE.load(Ordering::Relaxed)
}

fn mtime() -> Option<std::time::SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

/// Reads the file (defaults when there is none).
pub fn read_file() -> Config {
    std::fs::read_to_string(path()).map(|t| Config::parse(&t)).unwrap_or_default()
}

/// What was read of the wallpaper, while the settings ask for its colours.
static WALLPAPER: std::sync::Mutex<Option<(crate::sys::wallpaper::Colours, crate::sys::wallpaper::Colours)>> = std::sync::Mutex::new(None);
static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The wallpaper was read (None: it is not needed, or it has no picture). On the UI thread.
pub fn set_wallpaper(w: Option<crate::sys::wallpaper::Wallpaper>) {
    let c = get();
    ASKED.store(c.wallpaper_colours, Ordering::Relaxed);
    if let Ok(mut now) = WALLPAPER.lock() {
        *now = w.as_ref().map(|w| (w.dark, w.light));
    }
    publish(&c);
}

/// Whether the wallpaper was asked for already.
pub fn has_wallpaper() -> bool {
    ASKED.load(Ordering::Relaxed)
}

/// Background, foreground and accent as they are drawn: the settings', or the wallpaper's when they are to come from there
/// (as light or dark as the apps are).
pub fn colours(c: &Config) -> (u32, u32, u32) {
    let from = WALLPAPER.lock().ok().and_then(|w| *w).filter(|_| c.wallpaper_colours);
    match from {
        Some((dark, light)) => {
            let w = if crate::sys::status::dark_mode() { dark } else { light };
            (w.background, w.foreground, w.accent)
        }
        None => (c.background, c.foreground, c.accent),
    }
}

fn publish(c: &Config) {
    ACCENT.store(colours(c).2, Ordering::Relaxed);
    REDUCE.store(c.reduce_motion, Ordering::Relaxed);
    ICON.store(c.icon_color.unwrap_or(u32::MAX), Ordering::Relaxed);
    crate::ui::draw::set_look(c);
}

/// Loads the file on the UI thread.
pub fn load() -> Config {
    let c = read_file();
    publish(&c);
    CURRENT.with(|cur| *cur.borrow_mut() = (Rc::new(c.clone()), mtime()));
    c
}

/// The settings now, shared: asked for many times in each drawing.
pub fn get() -> Rc<Config> {
    CURRENT.with(|c| c.borrow().0.clone())
}

/// Writes the file whole or not at all: beside the old one and onto the disk first, then in its place. If Hull or the PC ends
/// in the middle, or the disk is full, the old settings are still there.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    // A link (settings kept with others elsewhere) stays one.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // `hull set` may be saving at the same time.
    let new = path.with_extension(format!("{}.new", std::process::id()));
    let done = put_on_disk(&new, text).and_then(|_| {
        // Another program may have it open for a moment.
        for _ in 0..5 {
            if std::fs::rename(&new, path).is_ok() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Kept open by a program that lets it be written but not replaced.
        put_on_disk(path, text)
    });
    if new.exists() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

fn put_on_disk(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Changes the settings, writes the file, and returns the new settings.
pub fn update(f: impl FnOnce(&mut Config)) -> Config {
    let mut c = Config::clone(&get());
    f(&mut c);
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = write_whole(&p, &c.to_toml()) {
        crate::log!("settings: could not write {}: {e}", p.display());
    }
    publish(&c);
    CURRENT.with(|cur| *cur.borrow_mut() = (Rc::new(c.clone()), mtime()));
    c
}

/// Shows other settings for a while without writing the file (screenshot mode).
pub fn preview(c: &Config) {
    publish(c);
    CURRENT.with(|cur| cur.borrow_mut().0 = Rc::new(c.clone()));
    crate::ui::apply_config(c, false);
}

/// The file changed on disk (edited by hand or by an agent): the new settings, once.
pub fn changed_on_disk() -> Option<Config> {
    let now = mtime();
    let known = CURRENT.with(|c| c.borrow().1);
    if now.is_none() || now == known {
        return None;
    }
    let c = read_file();
    publish(&c);
    let differs = CURRENT.with(|cur| {
        let mut cur = cur.borrow_mut();
        let d = *cur.0 != c;
        *cur = (Rc::new(c.clone()), now);
        d
    });
    differs.then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_written_whole() {
        let dir = std::env::temp_dir().join(format!("hull-config-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hull.toml");
        let read = || std::fs::read_to_string(&file).unwrap();
        let alone = || std::fs::read_dir(&dir).unwrap().count() == 1;
        write_whole(&file, "first, and longer").unwrap();
        write_whole(&file, "second").unwrap();
        assert_eq!(read(), "second");
        assert!(alone(), "nothing is left beside it");

        // The new file can't be written: the old one is as it was.
        let new = file.with_extension(format!("{}.new", std::process::id()));
        std::fs::create_dir(&new).unwrap();
        assert!(write_whole(&file, "third").is_err());
        assert_eq!(read(), "second");
        std::fs::remove_dir(&new).unwrap();

        // Open elsewhere: still saved.
        let open = std::fs::File::open(&file).unwrap();
        write_whole(&file, "fourth").unwrap();
        drop(open);
        assert_eq!(read(), "fourth");
        assert!(alone());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A program that lets others write the file but not replace it.
    #[test]
    #[cfg(windows)]
    fn a_file_that_cannot_be_replaced_is_still_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("hull-config-held-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hull.toml");
        write_whole(&file, "old").unwrap();
        // FILE_SHARE_READ | FILE_SHARE_WRITE
        let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&file).unwrap();
        write_whole(&file, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        drop(held);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.accent = 0x5eead4;
        c.dock_auto_hide = true;
        c.start_image = r"C:\Users\me\logo.png".into();
        c.tray = "all".into();
        c.font = "Inter".into();
        c.icon_color = Some(0xf59e0b);
        c.tray_show = vec!["discord.exe".into()];
        c.tray_order = vec!["steam.exe".into(), "discord.exe".into()];
        (c.dock_instant, c.bar_instant) = (true, true);
        c.center = vec![];
        c.takeover = false;
        c.take_banners = false;
        c.updates = "tell".into();
        (c.clipboard_items, c.clipboard_days) = (500, 0);
        (c.picker_format, c.picker_left, c.picker_right) = ("oklch".into(), "both".into(), "cancel".into());
        c.dnd = true;
        c.dock_pinned = vec![r"C:\Windows\notepad.exe".into(), "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()];
        c.dock_right = vec!["clock".into(), "tray".into()];
        c.controls = vec!["volume".into(), "wifi:xl".into(), "|".into(), "mic".into()];
        c.dock_far_left = vec!["search".into()];
        c.set_edge(true, Edge::Left);
        c.dock_style = "bar".into();
        c.dock_align = "start".into();
        c.dock_apps = false;
        (c.dock_hide_minimized, c.dock_preview_minimized) = (true, true);
        (c.dock_separate_windows, c.dock_two_rows) = (true, true);
        c.three_click = "control".into();
        c.swipes[3] = "volume-down".into();
        c.corners = "round".into();
        c.keep_awake = true;
        c.desktop_menu = true;
        c.airplane = true;
        c.airplane_off = vec!["wifi".into()];
        c.settings_size = (1000, 800);
        c.keys = vec![("calendar".into(), vec!["Win+Shift+C".into()]), ("search".into(), vec![])];
        (c.glass, c.wallpaper_colours, c.dock_attention) = (45, true, false);
        c.set_item_size("cpu", Size::Large);
        c.set_item_size("clock", Size::Medium);
        c.island = vec!["media".into()];
        c.search_position = "icon".into();
        (c.search_everywhere, c.search_web) = (false, "off".into());
        c.search_pinned = vec!["Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(), r"{6D809377-6AF0-444B-8957-A3773F02200E}\Notes\notes.exe".into()];
        c.search_pinned_size = "large".into();
        (c.weather_place, c.weather_at, c.fahrenheit) = ("São Paulo".into(), "-23.5500,-46.6300".into(), true);
        c.reverse_levels = true;
        (c.calendars, c.remind) = (vec!["https://a.example/b.ics".into(), r"C:\x\y.ics".into()], 0);
        (c.limit_emails, c.limit_folders, c.limits_off) = (true, vec![r"C:\x\.codex-work".into()], vec!["codex".into()]);
        assert_eq!(Config::parse(&c.to_toml()), c);
    }

    #[test]
    fn tolerant() {
        let c = Config::parse("[dock]\nauto_hide = true # hide it\nunknown = 3\n[look]\naccent = \"#ff0000\"\nbackground = \"#12\"\nmaterial = \"mica\"\n[topbar]\nright = [\"bell\", \"status\"]\n[takeover]\nalt_tab = false\n");
        assert!(c.dock_auto_hide);
        assert_eq!(c.accent, 0xff0000);
        assert_eq!(c.background, 0x141417, "a short hex is ignored");
        assert_eq!(c.right, vec!["bell".to_string(), "status".to_string()]);
        assert!(c.takeover && !c.take_alt_tab, "a part off keeps the rest");
        assert!(!c.desktop_menu, "the desktop is Windows' own until somebody says otherwise");
    }

    #[test]
    fn scrolling_turns_levels_either_way() {
        let old = Config::parse("[popups]\nosd = \"top\"\n");
        assert!(!old.reverse_levels, "a file from before it has it off");
        assert_eq!((old.turn(120), old.turn(-7)), (120, -7));
        let c = Config::parse("[scroll]\nreverse_levels = true\n");
        assert_eq!((c.turn(120), c.turn(-7), c.turn(0)), (-120, 7, 0));
    }

    #[test]
    fn the_switch_for_updates_became_a_choice() {
        let of = |v: &str| Config::parse(&format!("[updates]\nautomatic = {v}\n")).updates;
        assert_eq!([of("true"), of("false"), of("\"tell\""), of("\"install\""), of("\"often\"")], ["install", "off", "tell", "install", "off"]);
        assert_eq!(Config::default().updates, "off", "Hull goes online only when somebody asks it to");
    }

    #[test]
    fn items_live_in_one_place() {
        let mut c = Config::default();
        c.place_item("clock", Some((4, 0)));
        c.place_item("bell", Some((4, usize::MAX)));
        assert_eq!(c.dock_right, vec!["clock", "bell"]);
        assert!(!c.right.contains(&"bell".to_string()), "moved, not copied");
        assert_eq!(c.zone_of("bell"), Some(4));
        c.place_item("bell", Some((2, 1)));
        assert_eq!(c.right[1], "bell");
        assert_eq!(c.zone_of("bell"), Some(2));
        c.place_item("clock", None);
        assert_eq!(c.zone_of("clock"), None);
        // The items' reset takes the bar's items back from the dock.
        c.place_item("status", Some((3, 0)));
        reset_page(&mut c, "topbar");
        assert_eq!(c.zone_of("status"), Some(3), "the top bar's reset leaves items be");
        reset_page(&mut c, "items");
        assert_eq!(c.zone_of("status"), Some(2));
        assert!(c.dock_left.is_empty());
        // Unknown controls are dropped when read.
        let p = Config::parse("[control_centre]\ncontrols = [\"wifi\", \"teleport\"]\n");
        assert_eq!(p.controls, vec!["wifi"]);
    }

    #[test]
    fn tray_icons_keep_the_place_they_were_given() {
        let mut c = Config::default();
        let shows = |c: &Config, v: &[&str]| {
            let mut v = list(v);
            v.sort_by_key(|e| c.tray_place(e));
            v
        };
        // Nothing placed yet: as they came. Epic goes between the two.
        c.place_tray("epic", &list(&["steam", "drive"]), Some("drive"));
        assert_eq!(shows(&c, &["steam", "drive", "epic"]), ["steam", "epic", "drive"]);
        // Epic quits and is started again, last in the tray: it is where it was.
        assert_eq!(shows(&c, &["drive", "steam"]), ["steam", "drive"]);
        assert_eq!(shows(&c, &["drive", "steam", "epic"]), ["steam", "epic", "drive"]);
        // The others change places while it is not running: it stays next to the one it was after.
        c.place_tray("drive", &list(&["steam", "drive"]), Some("steam"));
        assert_eq!(shows(&c, &["steam", "drive", "epic"]), ["drive", "steam", "epic"]);
        // At the end, after one that was never placed.
        c.place_tray("steam", &list(&["drive", "epic", "new"]), None);
        assert_eq!(shows(&c, &["new", "steam", "epic", "drive"]), ["drive", "epic", "new", "steam"]);
        assert_eq!(Config::parse(&c.to_toml()), c);
    }

    #[test]
    fn edges_never_meet() {
        let mut c = Config::default();
        c.set_edge(true, Edge::Top);
        assert_eq!((c.dock_edge, c.bar_edge), (Edge::Top, Edge::Bottom), "they change places");
        c.set_edge(false, Edge::Left);
        assert_eq!((c.dock_edge, c.bar_edge), (Edge::Top, Edge::Left));
        c.set_edge(true, Edge::Left);
        assert_eq!((c.dock_edge, c.bar_edge), (Edge::Left, Edge::Top));
        let p = Config::parse("[dock]\nedge = \"top\"\n");
        assert_eq!((p.dock_edge, p.bar_edge), (Edge::Top, Edge::Bottom));
    }

    #[test]
    fn controls_have_sizes_and_pages() {
        let (c, s) = control_entry("wifi:m").unwrap();
        assert_eq!((c.id, s), ("wifi", Size::Medium));
        assert_eq!(control_entry("airplane:xl").unwrap().1, Size::Small, "a size it cannot have: the one it comes in");
        assert_eq!(entry_of("wifi", Size::Small), "wifi");
        assert_eq!(entry_of("wifi", Size::Full), "wifi:xl");
        let mut v = list(&["|", "wifi", "|", "|", "mic", "|"]);
        tidy_pages(&mut v);
        assert_eq!(v, list(&["wifi", "|", "mic"]));
        for e in Config::default().controls {
            assert!(e == PAGE || control_entry(&e).is_some(), "{e}");
        }
    }

    #[test]
    fn items_have_sizes() {
        let mut c = Config::default();
        assert_eq!((c.item_size("cpu"), c.item_size("wifi"), c.item_size("event"), c.item_size("bell")), (Size::Medium, Size::Small, Size::Large, Size::Small));
        c.set_item_size("cpu", Size::Large);
        c.set_item_size("wifi", Size::Large);
        assert_eq!((c.item_size("cpu"), c.item_size("wifi")), (Size::Large, Size::Small), "not a size it has");
        c.set_item_size("cpu", Size::Medium);
        assert!(c.item_sizes.is_empty(), "as it comes: nothing to write down");
        assert_eq!((sizes_offered("battery"), c.item_size("battery")), (vec![Size::Small, Size::Medium], Size::Medium), "with its number, as in the button");
        c.set_item_size("battery", Size::Small);
        c.set_zone("battery", Some(4));
        let read = Config::parse(&c.to_toml());
        assert_eq!((read.zone_of("battery"), read.item_size("battery")), (Some(4), Size::Small));
        for (id, sizes) in ITEM_SIZES {
            assert!(BAR_ITEMS.iter().any(|b| b.0 == id) && sizes.len() > 1, "{id}");
        }
    }

    #[test]
    fn nothing_on_them() {
        let mut c = Config::default();
        assert!(!c.bar_is_empty() && !c.dock_is_empty());
        for i in BAR_ITEMS {
            c.place_item(i.0, None);
        }
        assert!(c.bar_is_empty() && !c.dock_is_empty());
        c.start_button = "none".into();
        c.dock_apps = false;
        assert!(c.dock_is_empty());
        c.place_item("clock", Some((6, 0)));
        assert!(!c.dock_is_empty());
    }

    #[test]
    fn a_page_reset_touches_only_that_page() {
        let mut c = Config::default();
        c.accent = 0x123456;
        c.dock_size = "large".into();
        c.dock_pinned = vec!["a.exe".into()];
        c.dnd = true;
        reset_page(&mut c, "dock");
        assert_eq!(c.dock_size, "medium");
        assert_eq!(c.dock_pinned, vec!["a.exe".to_string()], "pins stay");
        assert_eq!(c.accent, 0x123456, "another page's setting stays");
        assert!(c.dnd);
        for (p, ..) in crate::ui::settings::PAGES {
            assert!(reset_page(&mut c, p), "{p}");
        }
        assert!(!reset_page(&mut c, "nothing"));
        let mut d = Config::default();
        d.dock_pinned = vec!["a.exe".into()];
        assert_eq!(c, d, "every page reset: the defaults, pins kept");
    }

    #[test]
    fn one_change_is_taken_back() {
        let a = Config::default();
        let mut b = a.clone();
        b.accent = 0xb4340f;
        b.place_item("bell", Some((6, 0)));
        // Since then, elsewhere: a pin, do not disturb, a shortcut.
        let mut now = b.clone();
        now.dock_pinned.push(r"C:\Apps\a b.exe".into());
        now.dnd = true;
        now.keys = vec![("search".into(), vec![])];
        let c = now.take_back(&a, &b);
        assert_eq!(c.accent, a.accent);
        assert_eq!(c.zone_of("bell"), Some(2));
        assert!(c.dock_far_right.is_empty());
        assert!(c.dnd && c.dock_pinned == now.dock_pinned && c.keys == now.keys, "what came since stays");
        // A shortcut.
        let mut k = a.clone();
        k.keys = vec![("calendar".into(), vec!["Win+C".into()])];
        assert_eq!(k.take_back(&a, &k), a);
        // Moved, then moved again by something else: still in one place.
        let mut again = b.clone();
        again.place_item("bell", Some((3, 0)));
        let c = again.take_back(&a, &b);
        assert_eq!((0..ZONE_COUNT).filter(|z| c.zone(*z).iter().any(|i| i == "bell")).count(), 1);
    }

    #[test]
    fn zones() {
        let mut c = Config::default();
        c.set_zone("clock", Some(2));
        c.set_zone("bell", Some(0));
        assert_eq!(c.right, vec!["tray", "awake", "status", "clock"]);
        c.set_zone("clock", Some(2));
        assert_eq!(c.right, vec!["tray", "awake", "status", "clock"], "moving within a part keeps it once");
        assert_eq!(c.left, vec!["desktops", "app", "bell"]);
        assert_eq!(c.zone_of("bell"), Some(0));
        c.set_zone("bell", None);
        assert_eq!(c.zone_of("bell"), None);
    }
}
