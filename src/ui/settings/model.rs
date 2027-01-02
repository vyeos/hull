//! What Settings shows: its pages, every row with its name, its longer explanation and the words it is found by, how each
//! setting is read, changed and put back, and the search across all of them.

use super::State;
use crate::ui::commands::{self, COMMANDS};
use crate::ui::config::{self, BAR_ITEMS, Config, EDGES};
use crate::ui::picker::FORMATS;
use crate::ui::draw::icon;
use crate::ui::looks::{CORNERS, LOOKS};
use crate::sys::limits::{self, Account, Link, Place, Tool};
use crate::util;

/// The pages: id (for `hull settings <page>` and the search palette), name, icon.
pub const PAGES: [(&str, &str, &str); 11] = [
    ("layout", "Layout", icon::DOCK),
    ("look", "Look", icon::CONTRAST),
    ("island", "Island", icon::ISLAND),
    ("control", "Control centre", icon::CONTROLS),
    ("notifications", "Notifications", icon::BELL),
    ("day", "Weather and calendar", icon::CLOUD_SUN),
    ("limits", "AI limits", icon::GAUGE),
    ("tools", "Search and tools", icon::SEARCH),
    ("shortcuts", "Shortcuts", icon::KEYBOARD),
    ("system", "System", icon::SETTINGS),
    ("about", "Updates and about", icon::INFO),
];
pub const P_LAYOUT: usize = 0;
pub const P_LOOK: usize = 1;
pub const P_ISLAND: usize = 2;
pub const P_CONTROL: usize = 3;
pub const P_NOTES: usize = 4;
pub const P_DAY: usize = 5;
pub const P_LIMITS: usize = 6;
pub const P_TOOLS: usize = 7;
pub const P_KEYS: usize = 8;
pub const P_SYSTEM: usize = 9;
pub const P_ABOUT: usize = 10;
/// Pages that begin a group in the list of them: what is seen, what helps through the day, how it works.
pub const GROUPS: [usize; 2] = [P_DAY, P_KEYS];

/// Other names for them, among them those they had before: (id, page, the dock's settings there or the top bar's).
pub const OLD_PAGES: [(&str, usize, Option<bool>); 12] = [
    ("appearance", P_LOOK, None),
    ("dock", P_LAYOUT, Some(true)),
    ("topbar", P_LAYOUT, Some(false)),
    ("items", P_LAYOUT, None),
    ("general", P_SYSTEM, None),
    ("extras", P_DAY, None),
    ("weather", P_DAY, None),
    ("calendar", P_DAY, None),
    ("search", P_TOOLS, None),
    ("clipboard", P_TOOLS, None),
    ("picker", P_TOOLS, None),
    ("updates", P_ABOUT, None),
];

/// What can be added to the bar and the dock, sorted for whoever looks through it: what is asked for most is first.
pub const ADDS: [(&str, &[&str]); 4] = [
    ("Your day", &["clock", "weather", "event", "timer", "todo", "media"]),
    ("This PC", &["cpu", "gpu", "memory", "network", "disk", "battery", "in-use", "limits"]),
    ("Switches", &["wifi", "bluetooth", "volume", "brightness", "dnd", "dark", "nightlight", "awake", "airplane", "mic", "mixer", "keyboard", "hotspot", "project", "cast", "screenshot", "record", "color-picker", "lock"]),
    ("Parts of Hull", &["search", "start", "status", "bell", "tray", "shelf", "desktops", "app", "island"]),
];

/// A page by its id, or by the one it had.
pub fn page_of(id: &str) -> Option<(usize, Option<bool>)> {
    PAGES.iter().position(|p| p.0 == id).map(|i| (i, None)).or_else(|| OLD_PAGES.iter().find(|p| p.0 == id).map(|p| (p.1, p.2)))
}

/// Where an item can be: nowhere, the bar or the dock; then where on it. The island belongs to the bar.
pub const HOSTS: [&str; 3] = ["Off", "Top bar", "Dock"];
const BAR_SPOTS: [&str; 3] = ["Left", "Centre", "Right"];
const DOCK_SPOTS: [&str; 4] = ["Far left", "Left", "Right", "Far right"];
/// The zones of `DOCK_SPOTS` (see `Config::zone_of`).
const DOCK_ZONES: [usize; 4] = [5, 3, 4, 6];
/// Where an item first goes on the top bar, and on the dock.
const FIRST_ZONE: [usize; 2] = [2, 4];

/// Which of `HOSTS` an item in zone `z` is on.
pub fn host_of(z: Option<usize>) -> usize {
    match z {
        None => 0,
        Some(0..=2) => 1,
        Some(_) => 2,
    }
}

/// The zone a host puts an item in.
pub fn host_zone(item: &str, host: usize) -> Option<usize> {
    match host {
        0 => None,
        1 if item == "island" => Some(1),
        h => Some(FIRST_ZONE[(h - 1).min(1)]),
    }
}

/// The second choice for an item in zone `z` (none when it is nowhere), and the zone each stands for.
pub fn spots_for(z: Option<usize>) -> (&'static [&'static str], &'static [usize]) {
    match z {
        Some(0..=2) => (&BAR_SPOTS, &[0, 1, 2]),
        Some(_) => (&DOCK_SPOTS, &DOCK_ZONES),
        None => (&[], &[]),
    }
}

/// The names of the sizes an item comes in.
pub fn size_names(c: &Config, id: &str) -> Vec<&'static str> {
    config::sizes_offered(id).into_iter().map(|s| config::size_word(c, id, s)).collect()
}

/// Whether an item is offered: a battery only on a PC that has one, the start button only where it is not switched off.
pub fn offered(c: &Config, id: &str) -> bool {
    match id {
        "battery" => crate::sys::status::battery().is_some(),
        "start" => c.start_button != "none",
        _ => true,
    }
}

pub fn item_label(id: &str) -> &'static str {
    BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.1).unwrap_or("")
}

pub const TRAY_OPTS: [&str; 3] = ["Windows' choice", "On the bar", "Behind arrow"];
/// After "Instant", which is a setting of its own in the file.
const DELAYS: [u32; 4] = [200, 500, 1000, 2000];
const SIZES: [u32; 4] = [90, 100, 110, 120];
const CLIP_ITEMS: [u32; 5] = [50, 100, 200, 500, 1000];
/// What Hull does about newer versions, as `config::UPDATES`. The card for a new user asks it too.
pub const UPDATES: [&str; 3] = ["Off", "Tell me", "Install while I'm away"];
/// Minutes before an appointment; 0: never.
const REMIND: [u32; 5] = [0, 5, 10, 15, 30];
/// What the island shows, each a switch: "island_" and its id among `config::ISLAND_SHOWS`.
const ISLAND: [&str; 7] = ["island_timer", "island_event", "island_in-use", "island_media", "island_codes", "island_shots", "island_agents"];
/// In days; 0: always.
const CLIP_DAYS: [u32; 5] = [1, 7, 30, 365, 0];

/// What a row is about, for its explanation, its mark and putting it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Setting(&'static str),
    /// An item of the bar or the dock.
    Item(&'static str),
    /// A command's shortcut.
    Key(usize),
}

pub enum Kind {
    Toggle,
    Seg,
    /// 0 to 100, dragged.
    Slider,
    Colour,
    Font,
    /// A choice from a menu.
    Pick,
    Button(&'static str),
    /// Where an item is.
    Place,
    /// A program's tray icon.
    Tray(usize),
    /// A pinned app.
    Pin(usize),
    /// How much of an item shows.
    Size,
    /// Words that are typed, and what the empty field says.
    Text(&'static str),
    /// A calendar that is read.
    Calendar(usize),
}

pub struct Set {
    /// Its own name among the rows (a setting's, an item's or a button's).
    pub key: &'static str,
    pub title: String,
    /// The longer explanation, shown while the pointer is on its "i".
    pub info: String,
    /// Other words it is found by.
    pub words: &'static str,
    pub kind: Kind,
}

impl Set {
    /// What its explanation and its mark go by.
    pub fn what(&self) -> Option<What> {
        match self.kind {
            Kind::Place => Some(What::Item(self.key)),
            Kind::Tray(_) | Kind::Pin(_) | Kind::Size | Kind::Calendar(_) => None,
            // It is empty again once it is taken.
            Kind::Text(_) if self.key == "calendar_add" => None,
            _ => Some(What::Setting(self.key)),
        }
    }
}

pub enum Row {
    Head(&'static str),
    /// Where the rows below it are from (search): the page, and the dock's part of Layout or the top bar's.
    From(String, usize, Option<bool>),
    /// Something that needs attention, with a button that helps: its label and its key.
    Warn(&'static str, &'static str, &'static str),
    Note(&'static str),
    /// Every theme, a card each.
    Looks,
    /// The picture of the screen.
    Screen,
    /// What is not on the bar or the dock yet.
    Adder,
    /// The dock's settings or the top bar's.
    Tabs,
    /// The control centre's controls.
    Controls,
    Set(Set),
    /// A command and its shortcut.
    Key(usize),
    /// An account with an AI plan; a program that could say its limits, or is about to; an account that was taken away.
    Account(usize),
    Found(usize),
    Gone(usize),
}

/// Connected, but nothing was heard of it yet. Pure.
pub fn waits(p: &Place, accounts: &[Account]) -> bool {
    p.link == Link::Ours
        && match p.tool {
            Tool::Claude => !accounts.iter().any(|a| limits::is_claude(&a.id) && a.email.eq_ignore_ascii_case(&p.email)),
            Tool::Codex => !accounts.iter().any(|a| a.id == p.id()),
            Tool::Antigravity => !accounts.iter().any(|a| limits::is_antigravity(&a.id)),
        }
}

fn set(kind: Kind, key: &'static str, title: &str, info: impl Into<String>, words: &'static str) -> Row {
    Row::Set(Set { key, title: title.into(), info: info.into(), words, kind })
}
fn toggle(key: &'static str, title: &str, info: &str, words: &'static str) -> Row {
    set(Kind::Toggle, key, title, info, words)
}
fn seg(key: &'static str, title: &str, info: &str, words: &'static str) -> Row {
    set(Kind::Seg, key, title, info, words)
}

// -------------------------------------------------------------------------------------------------------------- settings

pub fn toggle_value(c: &Config, key: &str, sign_in: bool) -> bool {
    match key {
        "clock_24h" => c.clock_24h,
        "limit_emails" => c.limit_emails,
        "dock_auto_hide" => c.dock_auto_hide,
        "bar_auto_hide" => c.bar_auto_hide,
        "dock_hide_for_windows" => c.dock_hide_for_windows,
        "bar_hide_for_windows" => c.bar_hide_for_windows,
        "dock_reserve" => c.dock_reserve,
        "dock_previews" => c.dock_previews,
        "dock_preview_minimized" => c.dock_preview_minimized,
        "dock_apps" => c.dock_apps,
        "dock_hide_minimized" => c.dock_hide_minimized,
        "dock_separate_windows" => c.dock_separate_windows,
        "dock_two_rows" => c.dock_two_rows,
        "dock_shelf_keep" => c.dock_shelf_keep,
        "dock_all_monitors" => c.dock_all_monitors,
        "bar_all_monitors" => c.bar_all_monitors,
        "bar_reserve" => c.bar_reserve,
        "reduce_motion" => c.reduce_motion,
        "takeover" => c.takeover,
        "sign_in" => sign_in,
        "cli_path" => crate::cli::on_path(),
        "dnd" => c.dnd,
        "clipboard_history" => c.clipboard_history,
        "take_alt_tab" => c.take_alt_tab,
        "take_win_keys" => c.take_win_keys,
        "take_banners" => c.take_banners,
        "take_osd" => c.take_osd,
        "desktop_menu" => c.desktop_menu,
        "dock_attention" => c.dock_attention,
        "wallpaper_colours" => c.wallpaper_colours,
        "search_everywhere" => c.search_everywhere,
        "reverse_levels" => c.reverse_levels,
        k => k.strip_prefix("island_").is_some_and(|i| c.island_shows(i)),
    }
}

pub fn flip(c: &mut Config, key: &str) {
    let v = match key {
        "clock_24h" => &mut c.clock_24h,
        "limit_emails" => &mut c.limit_emails,
        "dock_auto_hide" => &mut c.dock_auto_hide,
        "bar_auto_hide" => &mut c.bar_auto_hide,
        "dock_hide_for_windows" => &mut c.dock_hide_for_windows,
        "bar_hide_for_windows" => &mut c.bar_hide_for_windows,
        "dock_reserve" => &mut c.dock_reserve,
        "dock_previews" => &mut c.dock_previews,
        "dock_preview_minimized" => &mut c.dock_preview_minimized,
        "dock_apps" => &mut c.dock_apps,
        "dock_hide_minimized" => &mut c.dock_hide_minimized,
        "dock_separate_windows" => &mut c.dock_separate_windows,
        "dock_two_rows" => &mut c.dock_two_rows,
        "dock_shelf_keep" => &mut c.dock_shelf_keep,
        "dock_all_monitors" => &mut c.dock_all_monitors,
        "bar_all_monitors" => &mut c.bar_all_monitors,
        "bar_reserve" => &mut c.bar_reserve,
        "reduce_motion" => &mut c.reduce_motion,
        "takeover" => &mut c.takeover,
        "dnd" => &mut c.dnd,
        "clipboard_history" => &mut c.clipboard_history,
        "take_alt_tab" => &mut c.take_alt_tab,
        "take_win_keys" => &mut c.take_win_keys,
        "take_banners" => &mut c.take_banners,
        "take_osd" => &mut c.take_osd,
        "desktop_menu" => &mut c.desktop_menu,
        "dock_attention" => &mut c.dock_attention,
        "wallpaper_colours" => &mut c.wallpaper_colours,
        "search_everywhere" => &mut c.search_everywhere,
        "reverse_levels" => &mut c.reverse_levels,
        k => {
            let Some(id) = k.strip_prefix("island_") else { return };
            // Always in the same order: a switch turned twice changes nothing.
            c.island = config::ISLAND_SHOWS.iter().map(|s| s.0).filter(|s| (*s == id) != c.island_shows(s)).map(String::from).collect();
            return;
        }
    };
    *v = !*v;
}

/// The switches that only a new start applies.
pub fn at_start(c: &Config) -> [bool; 5] {
    // With take-over off its parts do nothing.
    let t = c.takeover;
    [t, t && c.take_alt_tab, t && c.take_win_keys, t && c.take_banners, t && c.take_osd]
}

pub fn seg_options(key: &str) -> &'static [&'static str] {
    match key {
        "bar_style" => &["Islands", "Floating", "Hanging", "One bar", "Clear"],
        "dock_style" => &["Islands", "One bar"],
        "bar_edge" | "dock_edge" => &["Top", "Bottom", "Left", "Right"],
        "dock_align" => &["Start", "Centre", "End"],
        "corners" => &["Sharp", "Soft", "Round", "Windows 11"],
        "dock_windows" => &["All windows", "This screen's"],
        "osd_pos" => &["Below the bar", "Above the dock"],
        "note_pos" => &["Top middle", "Top right", "Bottom right"],
        "dock_delay" | "bar_delay" => &["Instant", "0.2 s", "0.5 s", "1 s", "2 s"],
        "dock_size" | "bar_size" | "search_pin_size" => &["Small", "Medium", "Large"],
        "dock_shelf" => &["When needed", "Always", "Off"],
        "start_button" => &["Windows", "Search", "Hull", "Picture", "None"],
        "tray" => &["Windows' choice", "All"],
        "text_size" => &["90%", "100%", "110%", "120%"],
        "clipboard_items" => &["50", "100", "200", "500", "1000"],
        "picker_format" => &["Hex", "RGBA", "OKLCH", "HSL"],
        "picker_left" => &["Copy", "Copy and show all", "Show all"],
        "picker_right" => &["Show all", "Copy", "Cancel"],
        "search_web" => &["Off", "Google", "DuckDuckGo", "Bing", "Brave", "Qwant"],
        "search_pos" => &["Centre", "Follow icon"],
        "fahrenheit" => &["°C", "°F"],
        "remind" => &["Never", "5 min", "10 min", "15 min", "30 min"],
        "clipboard_days" => &["1 day", "1 week", "1 month", "1 year", "Always"],
        "updates" => &UPDATES,
        _ => &[],
    }
}

fn nearest(v: u32, opts: &[u32]) -> usize {
    opts.iter().enumerate().min_by_key(|(_, o)| o.abs_diff(v)).map(|(i, _)| i).unwrap_or(0)
}

fn delay_value(instant: bool, ms: u32) -> usize {
    if instant { 0 } else { nearest(ms, &DELAYS) + 1 }
}

/// "Instant" leaves the wait as it was.
fn set_delay(instant: &mut bool, ms: &mut u32, i: usize) {
    *instant = i == 0;
    if i > 0 {
        *ms = DELAYS[(i - 1).min(3)];
    }
}

const NOTE_POS: [&str; 3] = ["top", "top-right", "bottom-right"];
const ALIGN: [&str; 3] = ["start", "center", "end"];
const SEARCH_POS: [&str; 2] = ["center", "icon"];
const SHELF: [&str; 3] = ["auto", "always", "off"];
const PICK_LEFT: [&str; 3] = ["copy", "both", "values"];
const PICK_RIGHT: [&str; 3] = ["values", "copy", "cancel"];
const DOCK_SIZE: [&str; 3] = ["small", "medium", "large"];
const START: [&str; 5] = ["windows", "search", "hull", "image", "none"];

pub fn seg_value(c: &Config, key: &str) -> usize {
    let of = |v: &str, all: &[&str], d: usize| all.iter().position(|a| *a == v).unwrap_or(d);
    match key {
        "bar_style" => config::BAR_FORMS.iter().position(|f| f.1 == c.bar_form()).unwrap_or(0),
        "bar_size" => of(&c.bar_size, &DOCK_SIZE, 1),
        "dock_style" => c.dock_is_bar() as usize,
        "bar_edge" => EDGES.iter().position(|e| e.0 == c.bar_edge).unwrap_or(0),
        "dock_edge" => EDGES.iter().position(|e| e.0 == c.dock_edge).unwrap_or(0),
        "dock_align" => of(&c.dock_align, &ALIGN, 1),
        "corners" => CORNERS.iter().position(|x| x.0 == c.corners).unwrap_or(1),
        "dock_windows" => (c.dock_windows == "here") as usize,
        "osd_pos" => (c.osd_pos == "bottom") as usize,
        "note_pos" => of(&c.note_pos, &NOTE_POS, 0),
        "dock_delay" => delay_value(c.dock_instant, c.dock_hide_delay),
        "bar_delay" => delay_value(c.bar_instant, c.bar_hide_delay),
        "dock_size" => of(&c.dock_size, &DOCK_SIZE, 1),
        "dock_shelf" => of(&c.dock_shelf, &SHELF, 0),
        "picker_format" => of(&c.picker_format, &FORMATS, 0),
        "picker_left" => of(&c.picker_left, &PICK_LEFT, 0),
        "picker_right" => of(&c.picker_right, &PICK_RIGHT, 0),
        "start_button" => of(&c.start_button, &START, 0),
        "tray" => (c.tray == "all") as usize,
        "text_size" => nearest(c.text_size, &SIZES),
        "search_web" => config::ENGINES.iter().position(|e| e.0 == c.search_web).map(|i| i + 1).unwrap_or(0),
        "search_pos" => of(&c.search_position, &SEARCH_POS, 0),
        "search_pin_size" => of(&c.search_pinned_size, &DOCK_SIZE, 1),
        "fahrenheit" => c.fahrenheit as usize,
        "updates" => of(&c.updates, &config::UPDATES, 0),
        "remind" => nearest(c.remind, &REMIND),
        "clipboard_items" => nearest(c.clipboard_items, &CLIP_ITEMS),
        // "Always" is not near to a day.
        "clipboard_days" if c.clipboard_days == 0 => 4,
        "clipboard_days" => nearest(c.clipboard_days, &CLIP_DAYS[..4]),
        _ => 0,
    }
}

pub fn set_seg(c: &mut Config, key: &str, i: usize) {
    match key {
        "bar_style" => c.bar_style = config::BAR_FORMS[i.min(4)].0.into(),
        "bar_size" => c.bar_size = DOCK_SIZE[i.min(2)].into(),
        "dock_style" => c.dock_style = if i == 1 { "bar" } else { "islands" }.into(),
        "bar_edge" => c.set_edge(false, EDGES[i.min(3)].0),
        "dock_edge" => c.set_edge(true, EDGES[i.min(3)].0),
        "dock_align" => c.dock_align = ALIGN[i.min(2)].into(),
        "corners" => c.corners = CORNERS[i.min(CORNERS.len() - 1)].0.into(),
        "dock_windows" => c.dock_windows = if i == 1 { "here" } else { "all" }.into(),
        "osd_pos" => c.osd_pos = if i == 1 { "bottom" } else { "top" }.into(),
        "note_pos" => c.note_pos = NOTE_POS[i.min(2)].into(),
        "dock_delay" => set_delay(&mut c.dock_instant, &mut c.dock_hide_delay, i),
        "bar_delay" => set_delay(&mut c.bar_instant, &mut c.bar_hide_delay, i),
        "dock_size" => c.dock_size = DOCK_SIZE[i.min(2)].into(),
        "dock_shelf" => c.dock_shelf = SHELF[i.min(2)].into(),
        "picker_format" => c.picker_format = FORMATS[i.min(3)].into(),
        "picker_left" => c.picker_left = PICK_LEFT[i.min(2)].into(),
        "picker_right" => c.picker_right = PICK_RIGHT[i.min(2)].into(),
        "start_button" => c.start_button = START[i.min(4)].into(),
        "tray" => c.tray = if i == 1 { "all" } else { "windows" }.into(),
        "text_size" => c.text_size = SIZES[i.min(3)],
        "search_web" => c.search_web = if i == 0 { "off" } else { config::ENGINES[(i - 1).min(config::ENGINES.len() - 1)].0 }.into(),
        "search_pos" => c.search_position = SEARCH_POS[i.min(1)].into(),
        "search_pin_size" => c.search_pinned_size = DOCK_SIZE[i.min(2)].into(),
        "fahrenheit" => c.fahrenheit = i == 1,
        "updates" => c.updates = config::UPDATES[i.min(2)].into(),
        "remind" => c.remind = REMIND[i.min(4)],
        "clipboard_items" => c.clipboard_items = CLIP_ITEMS[i.min(4)],
        "clipboard_days" => c.clipboard_days = CLIP_DAYS[i.min(4)],
        _ => {}
    }
}

/// A colour setting (the logo's is the accent when it has none of its own).
pub fn colour_value(c: &Config, key: &str) -> u32 {
    match key {
        "accent" => c.accent,
        "background" => c.background,
        "foreground" => c.foreground,
        _ => c.icon_color.unwrap_or(c.accent),
    }
}

pub fn set_colour(c: &mut Config, key: &str, v: u32) {
    match key {
        "accent" => c.accent = v,
        "background" => c.background = v,
        "foreground" => c.foreground = v,
        _ => c.icon_color = Some(v),
    }
}

pub fn field_value(c: &Config, key: &str) -> String {
    match key {
        "accent" | "background" | "foreground" | "icon_color" => format!("#{:06x}", colour_value(c, key)),
        "font" => c.font.clone(),
        "mono_font" => c.mono_font.clone(),
        "weather_place" => c.weather_place.clone(),
        _ => String::new(),
    }
}

/// Applies a typed value; false when it is not valid (a colour needs six hex digits).
pub fn set_field(c: &mut Config, key: &str, v: &str) -> bool {
    let v = v.trim();
    match key {
        "font" => c.font = v.to_string(),
        "mono_font" => c.mono_font = v.to_string(),
        "icon_color" if v.is_empty() => c.icon_color = None,
        "accent" | "background" | "foreground" | "icon_color" => {
            let h = v.trim_start_matches('#');
            let Some(n) = (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten() else { return false };
            set_colour(c, key, n);
        }
        _ => return false,
    }
    true
}

pub fn slider_value(c: &Config, key: &str) -> u32 {
    match key {
        "dock_magnify" => c.dock_magnify,
        "glass" => c.glass,
        _ => 0,
    }
}

pub fn set_slider(c: &mut Config, key: &str, v: u32) {
    match key {
        "dock_magnify" => c.dock_magnify = v,
        "glass" => c.glass = v,
        _ => {}
    }
}

/// Where what a gesture does is kept.
pub fn pick_mut<'a>(c: &'a mut Config, key: &str) -> &'a mut String {
    match config::SWIPES.iter().position(|s| s.key == key) {
        Some(i) => &mut c.swipes[i],
        None if key == "three_click" => &mut c.three_click,
        None => &mut c.four_click,
    }
}

pub fn pick_value(c: &Config, key: &str) -> String {
    pick_mut(&mut c.clone(), key).clone()
}

/// Puts one thing back as it came. Pure.
pub fn reset(c: &mut Config, what: What) {
    let d = Config::default();
    let key = match what {
        What::Item(i) => return c.set_zone(i, d.zone_of(i)),
        What::Key(i) => return c.keys.retain(|k| k.0 != COMMANDS[i].id),
        What::Setting(k) => k,
    };
    match key {
        "accent" => c.accent = d.accent,
        "background" => c.background = d.background,
        "foreground" => c.foreground = d.foreground,
        "icon_color" => c.icon_color = d.icon_color,
        "font" => c.font = d.font,
        "mono_font" => c.mono_font = d.mono_font,
        "dock_edge" => c.set_edge(true, d.dock_edge),
        "bar_edge" => c.set_edge(false, d.bar_edge),
        "dock_magnify" => c.dock_magnify = d.dock_magnify,
        "glass" => c.glass = d.glass,
        "weather_place" => (c.weather_place, c.weather_at) = (d.weather_place, d.weather_at),
        "remind" => c.remind = d.remind,
        k if k == "three_click" || k == "four_click" || config::SWIPES.iter().any(|s| s.key == k) => *pick_mut(c, k) = pick_value(&d, k),
        "dock_delay" => (c.dock_instant, c.dock_hide_delay) = (d.dock_instant, d.dock_hide_delay),
        "bar_delay" => (c.bar_instant, c.bar_hide_delay) = (d.bar_instant, d.bar_hide_delay),
        "text_size" => c.text_size = d.text_size,
        "clipboard_items" => c.clipboard_items = d.clipboard_items,
        "clipboard_days" => c.clipboard_days = d.clipboard_days,
        k if !seg_options(k).is_empty() => set_seg(c, k, seg_value(&d, k)),
        // The two that are not in the file are never "changed".
        "sign_in" | "cli_path" => {}
        k if toggle_value(c, k, false) != toggle_value(&d, k, false) => flip(c, k),
        _ => {}
    }
}

/// Whether it differs from how it came. Pure.
pub fn changed(c: &Config, what: What) -> bool {
    match what {
        What::Item(i) => c.zone_of(i) != Config::default().zone_of(i),
        What::Key(i) => c.keys.iter().any(|k| k.0 == COMMANDS[i].id),
        What::Setting(_) => {
            let mut x = c.clone();
            reset(&mut x, what);
            x != *c
        }
    }
}

/// Whether anything on a page differs from how it came (pinned apps do not count). Pure.
pub fn page_changed(c: &Config, page: usize) -> bool {
    let mut x = c.clone();
    config::reset_page(&mut x, PAGES[page].0);
    x != *c
}

// ------------------------------------------------------------------------------------------------------------------ rows

fn font_info(fonts: &[String], name: &str, default: &str) -> String {
    if name.is_empty() {
        format!("{default}, until you choose another.")
    } else if fonts.is_empty() || fonts.iter().any(|f| f.eq_ignore_ascii_case(name)) {
        "Any font that is installed.".into()
    } else {
        format!("{name} is not installed, so {default} is used instead.")
    }
}

/// A calendar as its row calls it: a file's name, or whose address it is. The address itself is a secret. Pure.
fn calendar_name(p: &str) -> String {
    match p.split_once("://") {
        Some((_, rest)) => format!("From {}", rest.split('/').next().unwrap_or(rest)),
        None => util::file_name(p).to_string(),
    }
}

/// The dock's settings on the Layout page. A row that does nothing with the current choices is left out (how long an
/// auto-hidden dock waits shows only with auto-hide).
fn dock_rows(c: &Config, st: &State, pins: &[String]) -> Vec<Row> {
    let mut v = vec![
        seg("dock_edge", "Where it sits", "The side of the screen the dock is on. The top bar moves across when it was there.", "edge position placement side"),
        toggle("dock_auto_hide", "Hide until I touch the edge", "The dock slides away when the pointer leaves it. Push the pointer against its edge of the screen to bring it back.", "auto-hide autohide always show behaviour delay"),
    ];
    if c.dock_auto_hide {
        v.push(toggle("dock_hide_for_windows", "Only while a window is in its way", "The dock stays out as long as no window lies where it is. It hides when one is moved or opened there, or fills the screen, and comes back when that one is gone. The edge of the screen still brings it back.", "smart intelligent dodge windows overlap cover auto-hide autohide maximised full screen"));
        v.push(seg("dock_delay", "Hide after", "How long the dock stays once the pointer has left it. Instant: it comes and goes at once, with no slide and no wait.", "instant instantly at once animation speed fast delay auto-hide show"));
    } else {
        v.push(toggle("dock_reserve", "Keep windows off it", "Windows stop at the dock. Off: it floats over them.", "take up space reserve float maximised"));
    }
    v.push(seg("dock_style", "Shape", "Islands: its parts float on their own. One bar: a single bar along the whole edge.", "style islands bar"));
    v.push(seg("dock_align", "Apps sit at", "Where the apps are along the dock. Items can go to its far ends.", "align centre middle"));
    v.push(toggle("dock_all_monitors", "On every screen", "A dock on each screen, not only the main one.", "monitor display multiple"));
    if c.dock_all_monitors {
        v.push(seg("dock_windows", "Windows shown", "On each screen's dock: every window, or only those on that screen.", "monitor display"));
    }
    v.push(Row::Head("Apps"));
    v.push(toggle("dock_apps", "Show apps", "Pinned apps and open windows. Off: only the start button and the items.", "tiles taskbar"));
    if c.dock_apps {
        v.push(toggle("dock_separate_windows", "A tile for every window", "An app with several windows has a tile for each, side by side. Off: one tile for each app.", "ungroup group combine never combine separate taskbar buttons individual"));
        v.push(toggle("dock_hide_minimized", "Hide minimized windows", "The dock shows only windows that are not minimized. Alt+Tab, Task View and a click on a pinned app bring the others back.", "minimised minimize taskbar windows shown"));
    }
    v.push(seg("dock_size", "Tile size", "How big the tiles are.", "icons small large"));
    v.push(toggle("dock_two_rows", "Two rows of small items", "On the dock, tray icons are smaller and in two rows, and of the processor, the graphics card and the memory, two next to each other are one above the other. Small tiles have no room for it.", "two rows stack stacked compact tray icons cpu processor gpu graphics card memory ram narrow save space"));
    v.push(set(Kind::Slider, "dock_magnify", "Grow under the pointer", "Tiles grow as the pointer passes and push their neighbours aside. Off at the far left.", "magnification magnify zoom"));
    v.push(toggle("dock_attention", "Light up apps that want me", "An app that flashes for your attention has its tile lit until you look at it.", "flash attention blink notification orange highlight"));
    v.push(toggle("dock_previews", "Window previews", "Rest on an app's tile to see its window live beside the dock. Drag one to move its window, to another screen too.", "hover thumbnail peek"));
    v.push(toggle("dock_preview_minimized", "Preview minimized windows", "Minimized windows show their last picture too, in the dock's previews and in Alt+Tab.", "minimised minimize thumbnail peek switcher alt+tab"));
    v.push(Row::Head("Shelf"));
    // Placed as an item, it is always there.
    let placed = c.zone_of("shelf").is_some();
    if !placed {
        v.push(seg("dock_shelf", "Hold dragged files", "A place beside the apps to drop files, pictures and folders on, and to drag them out of again, together or one by one. When needed: it shows while something is dragged to the dock and while it holds anything.", "shelf drop zone drag and drop stash tray temporary files images videos"));
    }
    v.push(set(Kind::Place, "shelf", "Move the shelf to", "Among the other items, on the top bar or at an end of the dock, where it always shows. Off: it stays beside the apps.", "shelf item add button place move"));
    if placed || c.dock_shelf != "off" {
        v.push(toggle("dock_shelf_keep", "Keep what I drag out", "What you drag out of the shelf stays on it too, to drop in more places. Off: it leaves the shelf.", "shelf drop zone files copy stay"));
    }
    v.push(Row::Head("Pinned apps"));
    v.push(set(Kind::Button("Add"), "taskbar_pins", "From Windows' taskbar", "Pins the apps that are pinned to Windows' own taskbar, in its order. Those already on the dock stay where they are.", "import taskbar pinned bring over windows copy"));
    if c.dock_pinned.is_empty() {
        v.push(Row::Note("Nothing is pinned. Right-click an app on the dock and choose Pin to dock."));
    }
    for (i, p) in c.dock_pinned.iter().enumerate() {
        let name = pins.get(i).cloned().unwrap_or_else(|| crate::ui::pins::fallback_name(p));
        v.push(set(Kind::Pin(i), "", &name, "", "pinned app unpin"));
    }
    v.push(Row::Head("Start button"));
    v.push(seg("start_button", "Start button", "What the first tile shows. It opens the search palette. Hull's logo and a picture fill the whole tile.", "logo windows picture image"));
    if c.start_button != "none" {
        v.push(set(Kind::Place, "start", "Move the start button to", "Among the other items, on the top bar or at an end of the dock. Off: it stays beside the apps.", "start button item add place move left centre right corner logo"));
    }
    if c.start_button == "image" {
        let name = if c.start_image.is_empty() { "PNG, JPEG, ICO or BMP.".to_string() } else { util::file_name(&c.start_image).to_string() };
        v.push(set(Kind::Button("Choose…"), "choose_image", "Its picture", name, "image logo start"));
    }
    if c.zone_of("tray").is_some_and(|z| z > 2) {
        v.extend(tray_rows(st));
    }
    v
}

fn bar_rows(c: &Config, st: &State) -> Vec<Row> {
    let mut v = vec![
        seg("bar_edge", "Where it sits", "The side of the screen the top bar is on. The dock moves across when it was there. The island needs the top.", "edge position placement side"),
        toggle("bar_auto_hide", "Hide until I touch the edge", "The bar slides away when the pointer leaves it. Push the pointer against its edge of the screen to bring it back.", "auto-hide autohide always show behaviour delay"),
    ];
    if c.bar_auto_hide {
        v.push(toggle("bar_hide_for_windows", "Only while a window is in its way", "The bar stays out as long as no window lies where it is. It hides when one is moved or opened there, or fills the screen, and comes back when that one is gone. The edge of the screen still brings it back.", "smart intelligent dodge windows overlap cover auto-hide autohide maximised full screen"));
        v.push(seg("bar_delay", "Hide after", "How long the bar stays once the pointer has left it. Instant: it comes and goes at once, with no slide and no wait.", "instant instantly at once animation speed fast delay auto-hide show"));
    } else {
        v.push(toggle("bar_reserve", "Keep windows off it", "Windows stop at the bar. Off: it floats over them.", "take up space reserve float maximised"));
    }
    v.push(seg("bar_style", "Shape", "Islands: each part floats on its own. Floating: one bar with a gap around it. Hanging: each part grows out of the screen's edge. One bar: from edge to edge. Clear: no background. How round it is follows Corners, on the Look page.", "style islands bar floating hanging notch clear transparent look"));
    v.push(seg("bar_size", "Size", "How high the bar is, and how large everything on it.", "height thick small large text icons"));
    v.push(toggle("bar_all_monitors", "On every screen", "A bar on each screen. The island and the pop-ups stay on the main one.", "monitor display multiple"));
    if c.zone_of("tray").is_some_and(|z| z <= 2) {
        v.extend(tray_rows(st));
    }
    v
}

fn tray_rows(st: &State) -> Vec<Row> {
    let mut v = vec![Row::Head("Tray icons"), seg("tray", "Icons shown", "Which tray icons are out; the rest are behind the arrow.", "tray notification area hidden overflow")];
    for (i, p) in st.tray_programs.iter().enumerate() {
        v.push(set(Kind::Tray(i), "", &pretty_program(p), "", "tray icon program"));
    }
    v
}

/// A page's rows. `dock`: the dock's settings on the Layout page, else the top bar's.
pub fn rows(page: usize, dock: bool, c: &Config, st: &State, pins: &[String]) -> Vec<Row> {
    match page {
        P_LAYOUT => {
            let mut v = Vec::new();
            if config::empty() == (true, true) {
                v.push(Row::Warn("The dock and the top bar are both empty, so both are hidden.", "Show apps", "show_apps"));
            }
            v.push(Row::Screen);
            if let Some(id) = st.selected.filter(|i| c.zone_of(i).is_some()) {
                v.push(set(Kind::Place, id, item_label(id), "Drag it in the picture to change its order.", ""));
                if config::sizes_of(id).len() > 1 {
                    v.push(set(Kind::Size, id, if id == "clock" { "How it shows" } else { "Its size" }, "", ""));
                }
            }
            v.push(Row::Adder);
            v.push(Row::Tabs);
            v.extend(if dock { dock_rows(c, st, pins) } else { bar_rows(c, st) });
            v
        }
        P_LOOK => {
            let mut v = vec![
            Row::Looks,
            Row::Head("Colours"),
            set(Kind::Colour, "accent", "Accent", "Used only for what is on, selected or where you are.", "colour color highlight hex"),
            set(Kind::Colour, "background", "Background", "Panels and bars. Greys and borders are mixed from it and the text.", "colour color dark light backdrop hex"),
            set(Kind::Colour, "foreground", "Text and icons", "Every label and icon in Hull.", "colour color foreground hex"),
            set(Kind::Colour, "icon_color", "Hull's logo", "The logo in the dock, Alt+Tab and the search palette. The program file keeps the colour it came with.", "colour color icon app start hex"),
            toggle("wallpaper_colours", "Colours from my wallpaper", "The accent, the background and the text are taken from the picture on your desktop, and change with it.", "colour color dynamic adaptive desktop background picture"),
            set(Kind::Slider, "glass", "Glass", "How see-through panels and bars are: what is behind them shows, frosted when Windows can blur it. Off at the far left.", "transparent transparency blur acrylic mica see-through opacity"),
            Row::Head("Text"),
            set(Kind::Font, "font", "Font", font_info(&st.fonts, &c.font, crate::ui::draw::own_font(false)), "typeface family"),
            set(Kind::Font, "mono_font", "Font for numbers and keys", font_info(&st.fonts, &c.mono_font, crate::ui::draw::own_font(true)), "typeface monospace"),
            seg("text_size", "Text size", "Every label in Hull.", "bigger smaller scale zoom"),
            toggle("clock_24h", "24-hour clock", "14:30 rather than 2:30 PM.", "time am pm"),
            Row::Head("Shape and motion"),
            seg("corners", "Corners", "The shape of everything Hull draws. Sharp: squares. Soft: rounded rectangles. Round: pills and circles. Windows 11: the corners Windows itself has.", "radius round square sharp windows native"),
            toggle("reduce_motion", "Reduce motion", "Nothing slides or grows; things fade. Also on when Windows' animation effects are off.", "animation animations"),
            ];
            // Glass without Windows' blur: what is missing, right under it.
            if c.glass > 0 && !crate::sys::status::transparency() {
                if let Some(i) = v.iter().position(|r| matches!(r, Row::Set(s) if s.key == "glass")) {
                    v.insert(i + 1, set(Kind::Button("Open Windows settings"), "transparency", "To blur what is behind too", "Turn on \u{201c}Transparency effects\u{201d} there. Windows makes the blur, and only while that is on and it is not saving energy. Until then panels are see-through without it.", "glass blur frosted acrylic"));
                }
            }
            v
        }
        P_CONTROL => vec![
            Row::Note("This is your control centre. Click a control to change its size or hide it, and drag it to move it."),
            Row::Controls,
            set(Kind::Button("Open"), "edit_controls", "Arrange it in place", "Opens the control centre itself to do the same there. Drag a control out onto the bar or the dock to keep it there too.", "controls edit resize move quick settings"),
            set(Kind::Place, "status", "Its button", "Where the button that opens the control centre is.", "control centre quick settings"),
            toggle("reverse_levels", "Reverse scrolling for volume and brightness", "Scrolling up over a volume or a brightness turns it down, on the bar, on the dock, over the pop-up and in the control centre. Lists and pages scroll as they did.", "scroll wheel mouse trackpad touchpad natural invert inverted direction sound louder quieter"),
        ],
        P_ISLAND => {
            let mut v = vec![Row::Note("The island is for what goes on right now: a running timer, a code to copy, what uses your microphone. Each shows while it lasts and leaves when it is over. The island has the date and time too, unless a Clock is on the dock or the bar: then there is just that one.")];
            v.push(set(Kind::Place, "island", "The island", "A pill of its own on the top bar, or an item on the dock. Off: none of this shows. At a side of the screen only pictures fit.", "island dynamic clock date time pill"));
            v.push(Row::Head("What it shows"));
            v.extend(config::ISLAND_SHOWS.iter().zip(ISLAND).map(|(s, key)| toggle(key, s.1, s.2, "island dynamic live activity")));
            v
        }
        P_NOTES => vec![
            toggle("dnd", "Do not disturb", "Notifications arrive quietly: no banner and no card. They still wait in the panel, and their app has a dot on the dock.", "quiet silence focus mute"),
            seg("note_pos", "Notifications appear", "Always clear of the bar and the island, so the time and what is on the bar stay in view.", "position corner banner toast"),
            seg("osd_pos", "Volume and brightness appear", "The small pop-up that also says what Hull has just done.", "osd position pill popup pop-up"),
        ],
        P_DAY => {
            let mut v = vec![
                Row::Head("Weather"),
                set(Kind::Text("A town"), "weather_place", "Place", "Type a town and press Enter. While its weather shows somewhere, Hull asks open-meteo.com for it every half hour: it is told the place, and nothing about you. Empty: nobody is asked.", "weather town city location forecast temperature"),
                seg("fahrenheit", "Degrees", "", "weather celsius fahrenheit temperature units"),
                set(Kind::Place, "weather", "Show it on", "It can be in the control centre too: Control centre › Arrange.", "weather item add button place"),
                Row::Head("Calendar"),
                seg("remind", "Remind me before", "A notification this long before an appointment begins.", "calendar event appointment notification alert"),
                set(Kind::Place, "event", "Show the next event on", "What is next this week. The island shows today's and tomorrow's by itself.", "calendar event appointment item add button place"),
                set(Kind::Text(".ics address or file"), "calendar_add", "Add a calendar", "The secret address in iCal format that Google Calendar, Outlook or iCloud gives you, or a file. Hull only reads it, every half hour.", "calendar google outlook icloud ical ics subscribe"),
            ];
            for (i, p) in c.calendars.iter().enumerate() {
                v.push(set(Kind::Calendar(i), "", &calendar_name(p), "", "calendar ics remove"));
            }
            v.push(Row::Head("Timer and to-do list"));
            v.push(Row::Note("Type “timer 10 min” or “+ call Ana tomorrow 15:00” in the search to start one or add something."));
            v.push(set(Kind::Place, "timer", "Show the timer on", "The island shows one that runs by itself.", "timer countdown alarm item add button place"));
            v.push(set(Kind::Place, "todo", "Show the to-do list on", "How much is left to do; a click opens the list.", "to-do todo tasks reminders item add button place"));
            v
        }
        P_LIMITS => {
            let mut v = vec![Row::Head("Your accounts")];
            v.extend((0..st.accounts.len()).map(Row::Account));
            let (waiting, others): (Vec<usize>, Vec<usize>) = (0..st.places.len()).filter(|i| st.places[*i].link != Link::Ours || waits(&st.places[*i], &st.accounts)).partition(|i| st.places[*i].link == Link::Ours);
            v.extend(waiting.into_iter().map(Row::Found));
            if v.len() == 1 {
                v.push(Row::Note("None yet. Add one below, and how much of its plan is used shows here, on the bar and in the control centre."));
            }
            v.push(toggle("limit_emails", "Show whole email addresses", "Off: only how they begin, enough to tell your accounts apart. The eye in the AI limits panel is the same switch.", "ai limits email address privacy hide mask account"));
            v.push(Row::Head("Add an account"));
            v.extend(others.into_iter().map(Row::Found));
            v.extend((0..c.limits_off.len()).filter(|i| c.limits_off[*i] != limits::CODEX).map(Row::Gone));
            v.push(set(Kind::Button("Choose folder"), "limit_folder", "One in another folder", "Claude Code and Codex keep a second account apart in a folder of its own (CLAUDE_CONFIG_DIR, CODEX_HOME). Those beside the first one are found by themselves; choose any other here. If you change accounts by signing in again, nothing is needed: Hull keeps each one's limits.", "ai limits claude codex second account folder add"));
            v.push(set(Kind::Button("Make a file"), "limit_own", "Anything else", "Hull shows whatever is in the files of its limits folder. This makes one with an example in it, for you or a script to fill in.", "ai limits custom budget tokens json file add"));
            v.push(Row::Head("Where they show"));
            v.push(set(Kind::Place, "limits", "Show them on", "They can be in the control centre too: Control centre in this window.", "ai limits item add button place"));
            v
        }
        P_TOOLS => {
            let mut v = vec![
                Row::Head("Search"),
                toggle("search_everywhere", "Files on every disk", "Beside your own folders, everything Windows keeps an index of. More places are added in Windows' own settings, under Searching Windows.", "search find files drives index"),
                seg("search_web", "Search the web with", "The last row of a search opens your browser with it. Nothing is sent before you choose it.", "search engine google duckduckgo bing brave qwant internet"),
                seg("search_pos", "Opens", "Where the search opens. Centre: in the middle of the screen. Follow icon: beside the search icon, or the start button when there is none, wherever you put it.", "search position place where centre center middle icon start button menu dock bar"),
                seg("search_pin_size", "Pinned app size", "How big the apps pinned to the search are. To pin one, right-click it in the search.", "search pinned pin apps tiles icons size small large"),
                Row::Head("Clipboard"),
                toggle("clipboard_history", "Clipboard history", "Win+V lists the texts and pictures you copied. They are saved on this PC, encrypted for your Windows account, so they are still there after a restart. What password managers mark private is skipped. Off: nothing new is kept.", "copy paste save"),
            ];
            if c.clipboard_history {
                v.push(seg("clipboard_items", "Keep at most", "How many copies are kept; the oldest go first. Pinned ones stay and do not count.", "clipboard history entries limit number copies"));
                v.push(seg("clipboard_days", "Keep for", "Copies you have not used for this long are deleted. Pinned ones stay.", "clipboard history time days limit delete expire"));
            }
            let (kept, pinned) = st.copies;
            if kept > 0 {
                let label = if st.ask_delete { "Really delete?" } else { "Delete all" };
                let info = format!("{kept} on this PC, {pinned} of them pinned. This deletes every one, pinned ones too, and cannot be undone.");
                v.push(set(Kind::Button(label), "delete_copies", "Saved copies", info, "clipboard history clear delete remove forget"));
            }
            v.push(Row::Head("Colour picker"));
            v.push(seg("picker_format", "Preferred format", "How a colour is written beside the pointer while you pick, and how a click copies it. Win+Shift+C starts picking.", "color picker dropper eyedropper hex rgb rgba oklch hsl copy"));
            v.push(seg("picker_left", "Left click", "On the colour you want. Copy: it is on the clipboard in the preferred format, and nothing opens. Show all: a small window with every format. Enter and Space do the same. With Shift held, the colour is kept and you go on picking; the next click is for all of them.", "color picker dropper click copy window format"));
            v.push(seg("picker_right", "Right click", "On the colour you want. Show all: a small window with every format, to copy any of them. Esc always cancels.", "color picker dropper click window format"));
            v
        }
        P_KEYS => {
            let mut v = vec![
                Row::Head("Trackpad"),
                set(Kind::Pick, "three_click", "Three-finger tap", "A press or a tap. Windows' own actions for these fingers are set aside while Hull runs.", "trackpad touchpad gesture tap click"),
                set(Kind::Pick, "four_click", "Four-finger tap", "A press or a tap.", "trackpad touchpad gesture tap click"),
            ];
            v.extend(config::SWIPES.iter().map(|s| {
                let info = match s.key {
                    "three_left" => "A swipe. Switching windows goes on as the fingers do; lifting them picks the window.",
                    "three_down" => "A swipe. After one up that opened Task View, it closes that first.",
                    "four_left" => "A swipe. With Nothing for all four ways, swipes of four fingers are Windows' again.",
                    _ => "A swipe.",
                };
                set(Kind::Pick, s.key, s.label, info, "trackpad touchpad gesture swipe slide")
            }));
            let mut group = "";
            for (i, cmd) in COMMANDS.iter().enumerate() {
                if cmd.group != group {
                    group = cmd.group;
                    v.push(Row::Head(group));
                    if i == 0 {
                        if c.takeover && !c.take_win_keys {
                            v.push(Row::Warn("The Windows key is left to Windows, so shortcuts with Win do nothing.", "Give it to Hull", "win_keys_on"));
                        }
                        v.push(Row::Note("Click a shortcut and press the new keys. Esc leaves it as it was, Backspace removes it."));
                    }
                }
                v.push(Row::Key(i));
            }
            v
        }
        P_SYSTEM => {
            let mut v = vec![toggle(
                "takeover",
                "Use Hull as the shell",
                "Hull replaces the taskbar, tray, Start and what is listed below. Explorer keeps running hidden: Store apps need it on Windows Home.",
                "take over takeover explorer taskbar replace",
            )];
            if c.takeover {
                v.push(Row::Head("What Hull replaces"));
                v.push(toggle("take_alt_tab", "Alt+Tab", "Hull's window switcher, with live previews, and Alt+` for the windows of one app.", "switcher windows"));
                v.push(toggle("take_win_keys", "Windows key shortcuts", "Win alone opens search, and the shortcuts with Win are Hull's.", "keyboard start"));
                v.push(toggle("take_banners", "Notification banners", "Windows' banners are kept off the screen; Hull shows them.", "toast"));
                v.push(toggle("take_osd", "Volume and brightness pop-ups", "Hull's small pop-up instead of Windows', for the keys too.", "osd"));
            }
            v.push(Row::Head("Desktop"));
            v.push(toggle("desktop_menu", "Hull's menu on the desktop", "A right click on an empty part of the desktop opens a short menu of Hull's own: new folder, paste, display settings, personalise and Hull settings. Its last row opens Windows' full menu, and so does Shift with the click. Files and folders keep Windows' menu.", "right click context menu wallpaper background"));
            v.push(Row::Head("Hull itself"));
            v.push(toggle("sign_in", "Start when I sign in", "Windows starts Hull as soon as you sign in. Task Manager's list of startup apps does not show it.", "startup boot login autostart"));
            v.push(toggle("cli_path", "The hull command in terminals", "Adds Hull's folder to your PATH, so a new terminal (or an agent) can run hull. Start with: hull help.", "command line cli path"));
            v.push(set(Kind::Button("Restart"), "restart", "Restart Hull", "Starts Hull again with these settings.", "relaunch"));
            v.push(set(Kind::Button("Quit"), "quit", "Quit Hull", "Windows' taskbar, Start and the rest come back. Start Hull again from the Start menu.", "exit stop close leave"));
            v
        }
        _ => {
            let mut v = vec![Row::Head("Updates")];
            if crate::ui::update::can() {
                v.push(seg("updates", "Automatic updates", "Tell me: once a day Hull asks GitHub for a newer version, and shows you when there is one. Install: it also puts it in while you are away from the PC. Off: Hull goes online only when you press the button below.", "update automatically upgrade new version download notify"));
                let (title, info, label) = crate::ui::update::row();
                v.push(set(Kind::Button(label), "update", &title, info, "check for updates upgrade new version download"));
            } else {
                v.push(Row::Note("Hull updates itself only where its installer put it. This copy was not installed."));
            }
            v.push(Row::Head("Getting to know Hull"));
            v.push(set(Kind::Button("Show"), "welcome", "The welcome", "The card a new user sees: the keys to know, what is easy to miss, the themes.", "tour tips help intro guide first start"));
            v.push(Row::Head("Settings file"));
            v.push(set(Kind::Button("Open"), "open_config", "hull.toml", "Every setting here lives in this one plain file. Edit it by hand or ask an agent to; Hull applies a saved change at once.", "toml settings file config"));
            v.push(set(Kind::Button("Show"), "open_folder", "Its folder", "Where Hull keeps its files.", "settings folder files"));
            v
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- search

/// Every word of `q` is somewhere in `text`. Pure.
fn has(text: &str, q: &str) -> bool {
    let t = text.to_lowercase();
    q.split_whitespace().all(|w| t.contains(w))
}

/// Every setting, item, shortcut and theme that `q` finds, under the page it is on. Names and their other words come
/// first; the explanations are looked through only when those find nothing.
pub fn find(q: &str, c: &Config, st: &State, pins: &[String]) -> Vec<Row> {
    let q = q.to_lowercase();
    let v = find_in(&q, false, c, st, pins);
    if v.is_empty() { find_in(&q, true, c, st, pins) } else { v }
}

fn find_in(q: &str, deep: bool, c: &Config, st: &State, pins: &[String]) -> Vec<Row> {
    let places = BAR_ITEMS.iter().filter(|b| !matches!(b.0, "status" | "island" | "weather" | "event" | "timer" | "todo" | "limits" | "shelf" | "start") && (offered(c, b.0) || c.zone_of(b.0).is_some())).map(|(id, label)| set(Kind::Place, id, label, "Where it is: on the top bar, on the dock, or on neither.", "item add button")).collect::<Vec<_>>();
    let mut sources: Vec<(String, usize, Option<bool>, Vec<Row>)> =
        vec![("Layout, dock".into(), P_LAYOUT, Some(true), dock_rows(c, st, pins)), ("Layout, top bar".into(), P_LAYOUT, Some(false), bar_rows(c, st)), ("Layout, items".into(), P_LAYOUT, None, places)];
    for (p, (_, name, _)) in PAGES.iter().enumerate().skip(1) {
        sources.push((name.to_string(), p, None, rows(p, true, c, st, pins)));
    }
    let mut out = Vec::new();
    for (name, page, dock, list) in sources {
        let mut head = "";
        let mut found = Vec::new();
        for r in list {
            let hit = match &r {
                Row::Head(h) => {
                    head = h;
                    false
                }
                Row::Looks => has(&format!("theme themes look {}", LOOKS.iter().map(|l| l.name).collect::<Vec<_>>().join(" ")), q),
                Row::Account(_) | Row::Found(_) | Row::Gone(_) => has("ai limits plan accounts claude codex antigravity openai anthropic google gemini usage add remove", q),
                Row::Controls => has("controls control centre quick settings add remove", q),
                Row::Set(s) => has(&format!("{} {head} {name} {} {}", s.title, s.words, if deep { s.info.as_str() } else { "" }), q),
                Row::Key(i) => {
                    let cmd = &COMMANDS[*i];
                    let keys = commands::keys_of(c, cmd).into_iter().map(commands::chord_name).collect::<Vec<_>>().join(" ");
                    has(&format!("{} {name} {keys}", cmd.label), q)
                }
                _ => false,
            };
            if hit {
                found.push(r);
            }
        }
        if !found.is_empty() {
            out.push(Row::From(name, page, dock));
            out.extend(found);
        }
    }
    out
}

/// "discord.exe" → "Discord".
pub fn pretty_program(p: &str) -> String {
    let stem = p.trim_end_matches(".exe");
    let mut ch = stem.chars();
    ch.next().map(|f| f.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: [&str; 85] = [
        "reverse_levels", "desktop_menu", "limit_emails", "dock_attention", "wallpaper_colours", "glass", "search_everywhere", "search_web", "search_pos", "search_pin_size", "fahrenheit", "remind", "island_timer", "island_event", "island_in-use", "island_media", "island_codes", "island_shots", "island_agents",
        "accent", "background", "foreground", "icon_color", "font", "mono_font", "text_size", "clock_24h", "corners", "reduce_motion", "dock_edge", "dock_auto_hide", "dock_hide_for_windows", "dock_delay", "dock_reserve", "dock_style", "dock_align",
        "dock_all_monitors", "dock_windows", "dock_apps", "dock_separate_windows", "dock_two_rows", "dock_hide_minimized", "dock_shelf", "dock_shelf_keep", "dock_size", "dock_magnify", "dock_previews", "dock_preview_minimized", "start_button", "tray", "bar_edge", "bar_auto_hide", "bar_hide_for_windows", "bar_delay", "bar_reserve", "bar_style", "bar_size", "bar_all_monitors", "dnd", "note_pos",
        "osd_pos", "three_click", "four_click", "three_left", "three_right", "three_up", "three_down", "four_left", "four_right", "four_up", "four_down", "takeover", "take_alt_tab", "take_win_keys", "take_banners", "take_osd", "clipboard_history", "clipboard_items", "clipboard_days", "picker_format", "picker_left", "picker_right", "updates", "sign_in", "cli_path",
    ];

    /// Every setting as it is not when it comes.
    fn other() -> Config {
        let mut c = Config::default();
        for k in SETTINGS {
            let n = seg_options(k).len();
            if n > 0 {
                let i = (seg_value(&c, k) + 1) % n;
                set_seg(&mut c, k, i);
            } else {
                flip(&mut c, k);
            }
        }
        for k in ["accent", "background", "foreground", "icon_color"] {
            set_colour(&mut c, k, 0x123456);
        }
        (c.font, c.mono_font) = ("Inter".into(), "Iosevka".into());
        (c.three_click, c.four_click) = ("play".into(), "desktop".into());
        c.swipes = c.swipes.map(|_| "play".into());
        (c.dock_magnify, c.glass) = (40, 35);
        c
    }

    #[test]
    fn each_setting_goes_back_on_its_own() {
        let d = Config::default();
        let mut c = other();
        for k in SETTINGS {
            assert!(!changed(&d, What::Setting(k)), "{k} as it comes");
            if matches!(k, "sign_in" | "cli_path") {
                continue; // Not in the file.
            }
            // One edge can take the other one's bar back with it.
            assert!(changed(&c, What::Setting(k)) || k == "bar_edge", "{k} changed");
            reset(&mut c, What::Setting(k));
            assert!(!changed(&c, What::Setting(k)), "{k} put back");
        }
        assert_eq!(c, d, "nothing is left over");
    }

    #[test]
    fn qwant_can_be_chosen_to_search_the_web() {
        let mut c = Config::default();
        let i = seg_options("search_web").iter().position(|o| *o == "Qwant").expect("Qwant in the settings");
        set_seg(&mut c, "search_web", i);
        assert_eq!(c.search_web, "qwant");
        assert_eq!(seg_value(&c, "search_web"), i);
        assert_eq!(Config::parse(&c.to_toml()).search_web, "qwant", "kept in the file");
        let to = config::ENGINES.iter().find(|e| e.0 == c.search_web).map(|e| e.2);
        assert_eq!(to, Some("https://www.qwant.com/?q="));
    }

    #[test]
    fn instant_is_one_of_the_delays() {
        for k in ["dock_delay", "bar_delay"] {
            let mut c = Config::default();
            for i in 0..seg_options(k).len() {
                set_seg(&mut c, k, i);
                assert_eq!(seg_value(&c, k), i, "{k}");
                assert_eq!(c.dock_instant || c.bar_instant, i == 0, "{k} {i}");
            }
            set_seg(&mut c, k, 0);
            assert!(changed(&c, What::Setting(k)));
            reset(&mut c, What::Setting(k));
            assert_eq!(c, Config::default());
        }
    }

    #[test]
    fn items_and_shortcuts_go_back_too() {
        let mut c = Config::default();
        c.set_zone("bell", Some(6));
        c.set_zone("wifi", Some(4));
        c.keys = vec![(COMMANDS[0].id.into(), vec![])];
        for w in [What::Item("bell"), What::Item("wifi"), What::Key(0)] {
            assert!(changed(&c, w));
            reset(&mut c, w);
        }
        assert_eq!(c, Config::default());
    }

    #[test]
    fn a_restart_is_asked_for_only_when_it_matters() {
        let a = Config::default();
        let mut b = a.clone();
        flip(&mut b, "take_osd");
        assert_ne!(at_start(&a), at_start(&b));
        (b.takeover, b.take_alt_tab) = (false, false);
        let mut off = b.clone();
        flip(&mut off, "take_banners");
        assert_eq!(at_start(&b), at_start(&off), "a part with take-over off");
    }

    #[test]
    fn old_names_still_open() {
        assert_eq!(page_of("look"), Some((P_LOOK, None)));
        assert_eq!(page_of("topbar"), Some((P_LAYOUT, Some(false))));
        assert_eq!(page_of("general"), Some((P_SYSTEM, None)));
        assert_eq!(page_of("extras"), Some((P_DAY, None)));
        assert_eq!(page_of("nowhere"), None);
        for (id, ..) in OLD_PAGES {
            assert!(config::reset_page(&mut other(), id), "{id}");
        }
    }

    #[test]
    fn every_page_is_where_its_number_says() {
        for (p, id) in [(P_LAYOUT, "layout"), (P_LOOK, "look"), (P_ISLAND, "island"), (P_CONTROL, "control"), (P_NOTES, "notifications"), (P_DAY, "day"), (P_LIMITS, "limits"), (P_TOOLS, "tools"), (P_KEYS, "shortcuts"), (P_SYSTEM, "system"), (P_ABOUT, "about")] {
            assert_eq!(PAGES[p].0, id);
        }
        // Another name for a page is not the name of one.
        assert!(OLD_PAGES.iter().all(|o| PAGES.iter().all(|p| p.0 != o.0)));
    }

    #[test]
    fn every_item_can_be_added_from_one_place() {
        for (id, _) in BAR_ITEMS {
            assert_eq!(ADDS.iter().flat_map(|g| g.1).filter(|i| **i == id).count(), 1, "{id}");
        }
        assert_eq!(ADDS.iter().map(|g| g.1.len()).sum::<usize>(), BAR_ITEMS.len());
    }

    #[test]
    fn one_that_said_nothing_yet_waits() {
        let p = |tool, usual, email: &str, link| Place { tool, folder: "x".into(), usual, email: email.into(), link };
        let a = |id: &str, email: &str| Account { id: id.into(), email: email.into(), ..Default::default() };
        let claude = p(Tool::Claude, true, "ana@b.example", Link::Ours);
        assert!(waits(&claude, &[a("codex", ""), a("claude-0123abcd.json", "bea@b.example"), a("budget.json", "ana@b.example")]));
        assert!(!waits(&claude, &[a("claude-0123abcd.json", "Ana@b.example")]));
        assert!(!waits(&p(Tool::Codex, true, "", Link::Ours), &[a("codex", "")]) && waits(&p(Tool::Codex, false, "", Link::Ours), &[a("codex", "")]));
        assert!(!waits(&p(Tool::Claude, true, "", Link::Can), &[]), "not connected");
        let agy = p(Tool::Antigravity, true, "", Link::Ours);
        assert!(waits(&agy, &[a("codex", ""), a("claude.json", "")]) && !waits(&agy, &[a("antigravity-0123abcd.json", "ana@b.example")]));
    }

    #[test]
    fn the_search_finds_reversed_scrolling() {
        let _held = crate::ui::draw::tests::LOOK.lock();
        // Text is measured, and each test has a thread of its own.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let st = crate::ui::settings::Settings::create();
        for q in ["reverse scrolling", "wheel volume", "brightness natural scroll", "trackpad invert"] {
            assert!(find(q, &Config::default(), &st.s, &[]).iter().any(|r| matches!(r, Row::Set(s) if s.key == "reverse_levels")), "{q}");
        }
    }

    #[test]
    fn the_desktop_menu_is_found() {
        let (c, st) = (Config::default(), crate::ui::settings::Settings::create());
        for q in ["right click menu", "desktop menu", "context"] {
            let v = find(q, &c, &st.s, &[]);
            assert!(v.iter().any(|r| matches!(r, Row::Set(s) if s.key == "desktop_menu")), "{q}");
        }
        let mut c = other();
        assert!(c.desktop_menu && config::reset_page(&mut c, "system") && !c.desktop_menu);
    }

    #[test]
    fn words_in_any_order() {
        assert!(has("Hide after dock auto-hide", "dock hide"));
        assert!(!has("Hide after dock", "hide bar"));
        assert!(has("anything", ""));
    }
}
