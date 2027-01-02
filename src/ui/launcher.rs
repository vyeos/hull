//! The search palette (Start + search): one box over every app, the user's files and Hull's own commands. Opened by the dock's
//! search button, a tap of the Win key and Win+S. Type to search, Up/Down to choose, Enter to start, Esc to close. Empty box:
//! the apps pinned there, as tiles, and all apps.
//!
//! It comes as a pill that widens as it lands, and the list flows down out of it, row after row; what is chosen glides from row
//! to row, and rows that stay while something is typed move to their new places. None of it is waited for: the box has the
//! keyboard before its first frame, Enter starts what is chosen at any moment, and when it closes the window before it has the
//! keyboard back at once, while the panel folds up over it.
//!
//! A first character narrows it (`?` lists them): `>` commands, `=` a sum, `/` files, `@` open windows, `,` settings pages,
//! `;` the clipboard, `#` themes, `+` something to do or an appointment. A sum typed without `=` is worked out too.
//!
//! The text box is Hull's own (no EDIT control, see `line`): the arrows, Home and End move in it (with Shift they choose),
//! Ctrl+A, C, X and V do what they do everywhere, and so do a click, a drag and a double click.
//!
//! A right click (or Shift+F10) on an app or a file has the rest of what can be done with it. Files on the other disks are
//! asked of Windows' own index a moment after the typing stops, and come in below what was there. Nothing typed here leaves
//! the PC unless the web's own row is chosen.
//!
//! Apps are pinned from the same menu (`[search] pinned`). Their tiles are the beginning of the list and scroll with it, so the
//! panel is as high as without them, however many there are. A tile is dragged to another place among them.
//!
//! What was copied (`;`) is pasted as from Win+V: Enter with its formatting, Shift+Enter the text alone, Ctrl+C only copies.
//!
//! Where it opens is a setting (`[search] position`): in the middle of the screen, or at the icon that opens it.
//! Over an icon low on the screen it is upside down: the box beside the icon, and the rows upwards from it, the first one next to
//! the box, so that few of them are at the icon too.

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Cascade, Curve, Flow, Tween};
use super::draw::{self, R, Surface, Text, icon, round, theme};
use super::line::Line;
use super::commands::{self, Command};
use super::icons::{self, Icon};
use super::clipboard::{self, look};
use super::screens::Anchor;
use super::{App, calc, config, gdi, looks, with_app};
use crate::sys::apps::{self, Entry};
use crate::sys::find;
use crate::sys::clip_store;
use crate::util;

const W: f32 = 640.0;
const M: f32 = 28.0;
const INPUT_H: f32 = 56.0;
const ROW: f32 = 40.0;
const ROWS: usize = 8;
const FOOT: f32 = 40.0;
/// From the panel's sides to the rows, and the room between the rows and the keys under them.
const EDGE: f32 = 12.0;
const GAP: f32 = 6.0;
/// How wide the strip at the list's side is that takes the pointer for the bar.
const BAR_STRIP: f32 = 14.0;
/// From the sides of a pinned app's place to the tile itself; from its picture to its name; and how high the name is.
const TILE_IN: f32 = 3.0;
const TILE_GAP: f32 = 5.0;
const TILE_NAME: f32 = 18.0;
/// The pointer goes this far before a tile that is held goes with it.
const DRAGS: f32 = 5.0;
/// How far it slides into its place.
const SLIDE: f32 = 12.0;
const TIMER_CARET: usize = 1;
const TIMER_BACK: usize = 2;

/// The panel with all its rows, and the most its window holds: a hair more, for when it settles.
const MOST_H: f32 = INPUT_H + ROW * ROWS as f32 + GAP + FOOT;
const SETTLES: f32 = 14.0;
const WINDOW_H: f32 = MOST_H + M * 2.0 + SETTLES;

/// The first result's name after each search (read by the self-test).
pub static FIRST_RESULT: Mutex<String> = Mutex::new(String::new());

/// What the first character narrows the search to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    All,
    Commands,
    Calc,
    Files,
    Windows,
    Settings,
    Clipboard,
    Themes,
    Add,
    Help,
}

/// The prefixes: character, mode, name, what it finds, icon.
const PREFIXES: [(char, Mode, &str, &str, &str); 9] = [
    ('>', Mode::Commands, "Commands", "Anything Hull can do, with its shortcut", icon::SLIDERS),
    ('=', Mode::Calc, "Calculate", "12.5 * 4, 20% of 80, sqrt(2). Enter copies it", icon::PLUS),
    ('/', Mode::Files, "Files", "Only files, no apps", icon::FOLDER),
    ('@', Mode::Windows, "Open windows", "Go to a window", icon::WINDOW),
    (',', Mode::Settings, "Settings", "A page of Windows' settings, or of Hull's", icon::SETTINGS),
    (';', Mode::Clipboard, "Clipboard", "Paste a text or picture you copied", icon::CLIPBOARD),
    ('#', Mode::Themes, "Themes", "Change how Hull looks", icon::CONTRAST),
    ('+', Mode::Add, "Add", "Something to do, or: dentist tomorrow 15:00", icon::TODO),
    ('?', Mode::Help, "Help", "This list", icon::SEARCH),
];

/// The mode a query is in, and the text to look for. Pure.
fn split(q: &str) -> (Mode, &str) {
    let first = q.chars().next();
    match PREFIXES.iter().find(|p| Some(p.0) == first) {
        Some(p) => (p.1, q[p.0.len_utf8()..].trim()),
        None => (Mode::All, q.trim()),
    }
}

/// Windows' settings pages: name, address, other words people type.
const PAGES: [(&str, &str, &str); 46] = [
    ("Display", "ms-settings:display", "screen resolution scale brightness monitor"),
    ("Night light", "ms-settings:nightlight", "blue"),
    ("Sound", "ms-settings:sound", "volume audio output input microphone"),
    ("App volume and device preferences", "ms-settings:apps-volume", "mixer"),
    ("Notifications", "ms-settings:notifications", "focus banners"),
    ("Power & battery", "ms-settings:powersleep", "sleep energy screen off"),
    ("Storage", "ms-settings:storagesense", "disk space clean"),
    ("Multitasking", "ms-settings:multitasking", "snap desktops"),
    ("Projecting to this PC", "ms-settings:project", "miracast"),
    ("Clipboard", "ms-settings:clipboard", "history sync"),
    ("Remote Desktop", "ms-settings:remotedesktop", "rdp"),
    ("About this PC", "ms-settings:about", "system name version specs"),
    ("Bluetooth & devices", "ms-settings:bluetooth", "pair"),
    ("Printers & scanners", "ms-settings:printers", "print"),
    ("Mouse", "ms-settings:mousetouchpad", "pointer speed"),
    ("Touchpad", "ms-settings:devices-touchpad", "trackpad gestures"),
    ("Typing", "ms-settings:typing", "keyboard autocorrect"),
    ("USB", "ms-settings:usb", ""),
    ("Wi-Fi", "ms-settings:network-wifi", "wireless internet"),
    ("Ethernet", "ms-settings:network-ethernet", "cable internet"),
    ("VPN", "ms-settings:network-vpn", ""),
    ("Mobile hotspot", "ms-settings:network-mobilehotspot", "share tether"),
    ("Airplane mode", "ms-settings:network-airplanemode", ""),
    ("Proxy", "ms-settings:network-proxy", ""),
    ("Background", "ms-settings:personalization-background", "wallpaper"),
    ("Colours", "ms-settings:colors", "dark light accent colors"),
    ("Lock screen", "ms-settings:lockscreen", ""),
    ("Fonts", "ms-settings:fonts", ""),
    ("Taskbar", "ms-settings:taskbar", ""),
    ("Installed apps", "ms-settings:appsfeatures", "uninstall programs remove"),
    ("Default apps", "ms-settings:defaultapps", "browser file types"),
    ("Startup apps", "ms-settings:startupapps", "sign-in"),
    ("Optional features", "ms-settings:optionalfeatures", ""),
    ("Your info", "ms-settings:yourinfo", "account picture"),
    ("Sign-in options", "ms-settings:signinoptions", "password pin hello fingerprint"),
    ("Accounts", "ms-settings:emailandaccounts", "email"),
    ("Date & time", "ms-settings:dateandtime", "clock zone"),
    ("Language & region", "ms-settings:regionlanguage", "keyboard layout"),
    ("Game Mode", "ms-settings:gaming-gamemode", "xbox"),
    ("Accessibility", "ms-settings:easeofaccess", "ease"),
    ("Magnifier", "ms-settings:easeofaccess-magnifier", "zoom"),
    ("Location", "ms-settings:privacy-location", "privacy"),
    ("Camera privacy", "ms-settings:privacy-webcam", ""),
    ("Microphone privacy", "ms-settings:privacy-microphone", ""),
    ("Windows Update", "ms-settings:windowsupdate", "updates"),
    ("Troubleshoot", "ms-settings:troubleshoot", "fix"),
];

#[derive(Clone, Debug)]
enum Item {
    Entry(Entry),
    Cmd(&'static Command),
    /// A USB drive to let go of, and how the row says it.
    Eject(crate::sys::eject::Drive, String),
    /// A sum's result.
    Calc(String),
    /// Something that was copied, and the line of it that shows (what the search found is in it).
    Clip(clip_store::Entry, String),
    /// A settings page: its name, and Windows' address or Hull's page ("hull:dock").
    Page(String, String),
    /// An open window: its title, and what the shell has its picture under.
    Window(HWND, String, Option<String>),
    Theme(usize),
    Prefix(usize),
    /// The words, or an address, for the web browser.
    Web(String, String),
    Todo(String),
    Event(crate::sys::when::Said, String),
    /// Seconds, what for, and how the row says it.
    Timer(u64, String, String),
    /// A town whose weather to show from now on.
    Place(String, String),
}

impl Item {
    /// Tells it from the others in a list, before and after something is typed.
    fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        (std::mem::discriminant(self), self.name()).hash(&mut h);
        if let Item::Window(w, ..) = self {
            (w.0 as isize).hash(&mut h);
        }
        h.finish()
    }

    /// What an app is pinned by.
    fn pin(&self) -> &str {
        if let Item::Entry(e) = self { id_of(e) } else { "" }
    }

    fn name(&self) -> &str {
        match self {
            Item::Entry(e) => &e.name,
            Item::Cmd(c) => c.label,
            Item::Calc(s) | Item::Clip(_, s) | Item::Page(s, _) | Item::Window(_, s, _) | Item::Web(s, _) | Item::Todo(s) | Item::Timer(_, _, s) | Item::Place(_, s) | Item::Eject(_, s) => s,
            Item::Event(e, _) => &e.title,
            Item::Theme(i) => looks::LOOKS[*i].name,
            Item::Prefix(i) => PREFIXES[*i].2,
        }
    }
}

/// How the pinned apps lie (`[search] pinned_size`): how many in a line, how high a line is, and an app's picture on its tile.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Grid {
    cols: usize,
    h: f32,
    pic: f32,
}

/// Where the tile of a pinned app is on its way to its place: from its line's left end, and from the list's beginning.
struct Tile {
    pin: String,
    x: Tween,
    y: Tween,
}

/// A tile under a pressed mouse button: a click, until it is dragged.
#[derive(Clone, Copy)]
struct Held {
    tile: usize,
    /// Where it was pressed, and where in the tile that is.
    press: (f32, f32),
    grip: (f32, f32),
    dragged: bool,
    /// The place it would take now.
    to: usize,
}

pub struct Launcher {
    pub hwnd: HWND,
    pub open: bool,
    /// The box: its text, its caret and what is chosen in it.
    line: Line,
    /// Where the box's text is (as it was drawn), for the pointer; and whether the pointer is held down in it.
    field: R,
    dragging: bool,
    /// The bar that says where in the list it is: the strip at the list's side that takes the pointer for it, as it was
    /// drawn, and how long the whole list is. None while all of the list shows.
    bar: Option<(R, f32)>,
    /// The bar is held: how far into it, from its beginning.
    bar_held: Option<f32>,
    /// The pointer is over the strip: the bar is wider, to be taken.
    bar_hot: bool,
    /// What was found: first the pinned apps, of which there are `tiles`.
    results: Vec<Item>,
    tiles: Vec<Tile>,
    grid: Grid,
    held: Option<Held>,
    /// The list changed under a tile that was held: letting the button go is not a click on what is there now.
    spent: bool,
    sel: usize,
    /// The chosen command has been asked for once and wants to be again (`commands::asks_first`).
    asked: bool,
    /// How far the list is scrolled, in DIPs.
    scroll: Tween,
    /// How far it is open, and how tall the panel is now.
    t: Tween,
    tall: Tween,
    /// What is chosen, along the list and across it.
    flow: Flow,
    across: Flow,
    /// The rows arriving as it opens, and what each of the first ones still has to go since the last letter: from where it was,
    /// or from nothing.
    arrive: Cascade,
    going: Vec<(Tween, Tween)>,
    /// The sign of what is searched, and the name beside it, coming up.
    sign: Tween,
    caret_x: Tween,
    /// Where the caret was drawn, while nothing else moved: only that is drawn again when it blinks.
    caret_at: Option<R>,
    caret: bool,
    surf: Surface,
    rows: Vec<(R, usize)>,
    origin: (i32, i32),
    /// The step it slides from as it opens (DIPs): from above, or from its icon.
    slide: (f32, f32),
    /// The box is at the bottom, and the rows go up from it.
    up: bool,
    /// The window that was in front: what is picked from the clipboard is pasted there.
    pub before: HWND,
    /// Where the pointer was (`gdi::pointer`).
    pointer: (i32, i32),
    /// A row's menu is open: it goes when the palette does.
    menu: bool,
}

impl Launcher {
    pub fn create() -> Launcher {
        let class = gdi::register_class("HullLauncher", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST);
        Launcher {
            hwnd,
            open: false,
            line: Line::default(),
            field: R::default(),
            dragging: false,
            bar: None,
            bar_held: None,
            bar_hot: false,
            results: Vec::new(),
            tiles: Vec::new(),
            grid: Grid::of("medium"),
            held: None,
            spent: false,
            sel: 0,
            asked: false,
            scroll: Tween::new(0.0),
            t: Tween::new(0.0),
            tall: Tween::new(INPUT_H),
            flow: Flow::new(),
            across: Flow::new(),
            arrive: Cascade::over(),
            going: Vec::new(),
            sign: Tween::new(1.0),
            caret_x: Tween::new(0.0),
            caret_at: None,
            caret: true,
            surf: Surface::new(hwnd),
            rows: Vec::new(),
            origin: (0, 0),
            slide: (0.0, -SLIDE),
            up: false,
            pointer: (0, 0),
            before: HWND::default(),
            menu: false,
        }
    }

    /// How far the list goes, how much of it shows, and how far it can be scrolled.
    fn extent(&self) -> (f32, f32, f32) {
        let whole = self.grid.high(self.tiles.len()) + (self.results.len() - self.tiles.len()) as f32 * ROW;
        let shown = whole.clamp(ROW, ROW * ROWS as f32);
        (whole, shown, (whole - shown).max(0.0))
    }

    /// How far to scroll, from `top`, to see all of what is chosen.
    fn seen_from(&self, top: f32) -> f32 {
        let ((y, h), (_, shown, most)) = (self.grid.span(self.sel, self.tiles.len()), self.extent());
        top.min(y).max(y + h - shown).clamp(0.0, most)
    }

    /// A point of the window (DIPs), as one of the list: how far from its left side, and from its beginning.
    fn in_list(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x - M - EDGE, turned(self.up, y, 0.0) - M - INPUT_H + self.scroll.value())
    }

    /// Every tile goes to its place; while one is dragged, the others make room for it.
    fn settle(&mut self) {
        let (held, grid) = (self.held.filter(|h| h.dragged), self.grid);
        for (i, t) in self.tiles.iter_mut().enumerate() {
            if held.is_some_and(|h| h.tile == i) {
                continue;
            }
            let (x, y) = grid.at(held.map_or(i, |h| makes_room(i, h.tile, h.to)));
            for (tween, to) in [(&mut t.x, x), (&mut t.y, y)] {
                if tween.target() != to {
                    tween.to(to, 260, Curve::Settle);
                }
            }
        }
    }
}

/// Upside down (`up`), what is `h` high at `y` is as far from the panel's lower end as it is from its top else. Pure.
fn turned(up: bool, y: f32, h: f32) -> f32 {
    if up { M * 2.0 + SETTLES + MOST_H - y - h } else { y }
}

/// The bar that says where in a list it is: how far down its track it begins and how long it is, for a list `long` of
/// which `shown` shows, scrolled by `sc`. Never too short to be taken. Pure.
fn bar_of(long: f32, shown: f32, sc: f32) -> (f32, f32) {
    let len = (shown * shown / long.max(1.0)).max(24.0).min(shown);
    ((shown - len) * (sc / (long - shown).max(1.0)).clamp(0.0, 1.0), len)
}

/// How far the list is scrolled when its bar begins `at` down the track: what `bar_of` says, the other way round. Pure.
fn scrolled_to(long: f32, shown: f32, at: f32) -> f32 {
    let room = shown - bar_of(long, shown, 0.0).1;
    if room <= 0.0 { 0.0 } else { (at / room).clamp(0.0, 1.0) * (long - shown).max(0.0) }
}

/// All of it pure.
impl Grid {
    fn of(size: &str) -> Grid {
        match size {
            "small" => Grid { cols: 7, h: 60.0, pic: 24.0 },
            "large" => Grid { cols: 5, h: 100.0, pic: 48.0 },
            _ => Grid { cols: 6, h: 80.0, pic: 32.0 },
        }
    }

    /// How wide the place of a tile is.
    fn w(&self) -> f32 {
        (W - EDGE * 2.0) / self.cols as f32
    }

    /// How high `pins` tiles are together: whole rows, so the list under them keeps its steps.
    fn high(&self, pins: usize) -> f32 {
        (pins.div_ceil(self.cols) as f32 * self.h / ROW).ceil() * ROW
    }

    /// Where the place of tile `i` begins.
    fn at(&self, i: usize) -> (f32, f32) {
        ((i % self.cols) as f32 * self.w(), (i / self.cols) as f32 * self.h)
    }

    /// Where in the list result `i` is, with `pins` tiles before the rows, and how high.
    fn span(&self, i: usize, pins: usize) -> (f32, f32) {
        if i < pins { (self.at(i).1, self.h) } else { (self.high(pins) + (i - pins) as f32 * ROW, ROW) }
    }

    /// What is chosen after `i`, `by` lines on: tiles in lines, then rows, `n` in all. More than one line is a page, and goes by
    /// how high things are.
    fn step(&self, i: usize, by: isize, pins: usize, n: usize) -> usize {
        let lines = pins.div_ceil(self.cols);
        let col = if i < pins { i % self.cols } else { 0 };
        let (line, row) = if by.abs() == 1 {
            let at = if i < pins { i / self.cols } else { lines + i - pins };
            let to = at.saturating_add_signed(by).min((lines + n - pins).saturating_sub(1));
            (to, to.saturating_sub(lines))
        } else {
            let to = (self.span(i, pins).0 + by as f32 * ROW).max(0.0);
            let under = to - self.high(pins);
            if under < 0.0 { (((to / self.h) as usize).min(lines - 1), 0) } else { (lines, (under / ROW) as usize) }
        };
        if line < lines { (line * self.cols + col).min(pins - 1) } else { (pins + row).min(n.saturating_sub(1)) }
    }

    /// The place whose middle is nearest to that of a tile with its corner at (`x`, `y`), of `pins`.
    fn place(&self, (x, y): (f32, f32), pins: usize) -> usize {
        let near = |v: f32, size: f32, n: usize| ((v / size).round().max(0.0) as usize).min(n.saturating_sub(1));
        (near(y, self.h, pins.div_ceil(self.cols)) * self.cols + near(x, self.w(), self.cols)).min(pins.saturating_sub(1))
    }
}

/// Where tile `i` is while the one from `from` is held over the place `to`. Pure.
fn makes_room(i: usize, from: usize, to: usize) -> usize {
    match i {
        _ if from < i && i <= to => i - 1,
        _ if to <= i && i < from => i + 1,
        _ => i,
    }
}

/// What an app is pinned by: the name "All apps" has for it. Pure.
fn id_of(e: &Entry) -> &str {
    match &e.target {
        apps::Target::Packaged(s) | apps::Target::Path(s) | apps::Target::Shell(s) => s,
    }
}

fn pinned_at(pins: &[String], id: &str) -> Option<usize> {
    pins.iter().position(|p| p.eq_ignore_ascii_case(id))
}

pub fn toggle() {
    let Some(open) = with_app(|a| a.launcher.open) else { return };
    if open {
        close();
    } else {
        open_palette("");
    }
}

/// Opens it with something typed already (">" for the commands), or puts that into the box when it is open.
pub fn open_with(text: &str) {
    if with_app(|a| a.launcher.open).unwrap_or(false) {
        edit(|l| *l = Line::new(text));
    } else {
        open_palette(text);
    }
}

/// Where the panel's corner goes on the screen `s` (pixels), for a panel `w` wide and `h` high with all its rows, whose box
/// is `line` high, and whether its rows go up from the box: beside its icon (`at`), `gap` from the bar that has it, else in the
/// middle. The box is at the icon however few rows there are: at the bottom over a bar there, and level with an icon at a side,
/// with the rows to where there is room for all. Always whole on the screen. Pure.
fn place(at: Option<Anchor>, s: RECT, (w, h): (i32, i32), line: i32, gap: i32) -> (i32, i32, bool) {
    let Some(a) = at else {
        return ((s.left + s.right - w) / 2, (s.top + (s.bottom - s.top - h) / 2).max(s.top + gap), false);
    };
    let (x, y) = a.place(w, h, gap);
    if !a.edge.vertical() {
        return (x, y, a.edge == config::Edge::Bottom);
    }
    let (lo, hi) = (a.screen.top + gap, a.screen.bottom - gap);
    let level = ((a.item.top + a.item.bottom - line) / 2).max(lo);
    let over = (level + line).min(hi) - h;
    match () {
        _ if level + h <= hi => (x, level, false),
        _ if over >= lo => (x, over, true),
        _ => (x, (hi - h).max(lo), false),
    }
}

fn open_palette(text: &str) {
    super::autohide::wake();
    super::peek::close();
    let Some(hwnd) = with_app(|a| a.launcher.hwnd) else { return };
    let before = super::start::before();
    super::close_popups_except(hwnd);
    // On the screen it was opened from (a dock there, or the pointer, with docks on every screen), where the settings say. Its
    // icon is the search's own, else the start button.
    let s = super::screens::panel_screen();
    let icons: &[&str] = if config::get().search_position == "icon" { &["search", "start"] } else { &[] };
    let at = super::screens::icon_anchor(icons, &s);
    with_app(|a| {
        let l = &mut a.launcher;
        l.open = true;
        // One that is still folding up opens again from where it is.
        if l.t.value() <= 0.0 {
            l.tall.set(INPUT_H);
        }
        l.results.clear();
        l.tiles.clear();
        l.held = None;
        l.flow.forget();
        l.across.forget();
        l.before = before;
        l.pointer = gdi::pointer();
        l.line = Line::new(text);
        l.caret = true;
        // Its icon's bar can be on another screen than the one asked for.
        let s = at.map_or(s, |a| a.screen);
        l.surf.go_to(&s);
        let at = at.map(|a| a.clear(l.surf.scale));
        let (x, y, up) = place(at, s, (l.surf.px(W), l.surf.px(MOST_H)), l.surf.px(INPUT_H), l.surf.px(super::screens::GAP));
        l.up = up;
        l.origin = (x - l.surf.px(M), y - l.surf.px(if up { M + SETTLES } else { M }));
        l.slide = at.map_or((0.0, -SLIDE), |a| a.toward(SLIDE));
    });
    requery();
    with_app(|a| {
        let l = &mut a.launcher;
        l.t.to(1.0, 360, Curve::Settle);
        l.arrive = Cascade::begin(50);
        l.sign.set(1.0);
        l.caret_x.set(-1.0);
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_CARET, 530, None);
    }
    with_app(light_icons);
}

/// The search's icons, on the dock and on the bar, are lit while it is open.
fn light_icons(a: &mut App) {
    gdi::invalidate(a.taskbar.hwnd);
    gdi::invalidate(a.topbar.hwnd);
}

/// Closes it, and a row's menu with it.
pub fn close() {
    let Some(Some((hwnd, before, menu))) = with_app(|a| {
        let l = &mut a.launcher;
        if !l.open {
            return None;
        }
        l.open = false;
        unsafe {
            let _ = KillTimer(Some(l.hwnd), TIMER_CARET);
            if std::mem::take(&mut l.dragging) | l.held.take().is_some() | l.bar_held.take().is_some() {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
        }
        l.settle();
        l.t.to(0.0, 150, Curve::Out);
        l.tall.to(INPUT_H, 150, Curve::Out);
        gdi::invalidate(l.hwnd);
        light_icons(a);
        Some((a.launcher.hwnd, a.launcher.before, std::mem::take(&mut a.launcher.menu)))
    }) else {
        return;
    };
    if menu {
        super::menu::close();
    }
    // The next key is for the window that was there before, not for a panel on its way out.
    let front = || unsafe { GetForegroundWindow() } == hwnd;
    if front() {
        if unsafe { IsWindowVisible(before).as_bool() && !IsIconic(before).as_bool() } {
            crate::sys::tasks::activate(before);
        }
        if front() {
            // Nobody takes it: Windows finds one when this window goes.
            with_app(|a| {
                a.launcher.t.set(0.0);
                gdi::hide(hwnd);
                a.launcher.surf.rest();
            });
        }
    }
}

/// There are new apps or files to find (`first`: there were none before). A list somebody is looking at stays as it is, or
/// Enter would open what just moved there; the next letter finds the new ones.
pub fn index_changed(first: bool) {
    if first || !with_app(|a| a.launcher.open).unwrap_or(true) {
        requery();
    }
}

/// Runs the search for the box's text.
pub fn requery() {
    let Some(q) = with_app(|a| a.launcher.line.text.clone()) else { return };
    let (mode, rest) = split(&q);
    let mut results = find(mode, rest);
    let (mut pins, grid) = (0, Grid::of(&config::get().search_pinned_size));
    if mode == Mode::All && rest.is_empty() {
        // Those that are not installed now keep their place in the settings.
        let c = config::get();
        let v: Vec<Item> = c.search_pinned.iter().filter_map(|p| results.iter().find(|i| matches!(i, Item::Entry(e) if e.is_app) && i.pin().eq_ignore_ascii_case(p))).cloned().collect();
        pins = v.len();
        results.splice(0..0, v);
    }
    if let Ok(mut f) = FIRST_RESULT.lock() {
        *f = results.first().map(|i| i.name().to_string()).unwrap_or_default();
    }
    // Of what was copied, the last thing first, wherever the pinned ones put it: `;` and Enter paste it.
    let at = |i: &Item| if let Item::Clip(e, _) = i { e.at } else { 0 };
    let sel = if rest.is_empty() { (0..results.len()).rev().max_by_key(|i| at(&results[*i])).unwrap_or(0) } else { 0 };
    if matches!(mode, Mode::All | Mode::Files) && rest.chars().count() > 1 && config::get().search_everywhere {
        ask_everywhere(q.clone(), rest.to_string());
    }
    with_app(|a| {
        let l = &mut a.launcher;
        l.going = if pins + l.tiles.len() > 0 { fresh(&l.results, &results[..results.len().min(pins + ROWS)]) } else { moves(&l.results, &results, &l.going, l.scroll.target() < 1.0) };
        // Another list altogether: the light does not wander from a tile over its rows.
        if (pins > 0) == l.tiles.is_empty() {
            l.flow.forget();
            l.across.forget();
        }
        l.grid = grid;
        // A tile that was there goes to its new place from where it is.
        let mut were = std::mem::take(&mut l.tiles);
        l.tiles = (0..pins)
            .map(|i| {
                let (pin, (x, y)) = (results[i].pin(), grid.at(i));
                let was = were.iter().position(|t| t.pin == pin).map(|j| were.swap_remove(j));
                was.unwrap_or_else(|| Tile { pin: pin.to_string(), x: Tween::new(x), y: Tween::new(y) })
            })
            .collect();
        l.spent |= l.held.take().is_some();
        l.settle();
        l.results = results;
        l.sel = sel;
        l.asked = false;
        l.scroll.set(l.seen_from(0.0));
        gdi::invalidate(l.hwnd);
    });
}

/// The same where there are tiles: what was not there comes up in its place.
fn fresh(old: &[Item], new: &[Item]) -> Vec<(Tween, Tween)> {
    if old.is_empty() {
        return Vec::new();
    }
    let was: Vec<u64> = old.iter().map(Item::key).collect();
    new.iter().map(|i| (Tween::new(0.0), if was.contains(&i.key()) { Tween::new(1.0) } else { coming() })).collect()
}

/// Up from nearly nothing.
fn coming() -> Tween {
    let mut seen = Tween::new(0.3);
    seen.to(1.0, 130, Curve::Out);
    seen
}

/// What the first rows have to go after the list changed: one that was there comes from its old place, another one up from
/// nearly nothing. `top`: the list was not scrolled.
fn moves(old: &[Item], new: &[Item], going: &[(Tween, Tween)], top: bool) -> Vec<(Tween, Tween)> {
    if old.is_empty() || !top {
        return Vec::new();
    }
    let was: Vec<u64> = old.iter().take(ROWS + 1).map(Item::key).collect();
    new.iter()
        .take(ROWS)
        .enumerate()
        .map(|(i, item)| {
            let k = item.key();
            // The same place first: two rows can have one name.
            let from = if was.get(i) == Some(&k) { Some(i) } else { was.iter().position(|w| *w == k) };
            match from {
                Some(j) => {
                    let (mut off, seen) = going.get(j).copied().unwrap_or((Tween::new(0.0), Tween::new(1.0)));
                    if j != i {
                        off.shift(off.value() + (j as f32 - i as f32) * ROW);
                        off.to(0.0, 260, Curve::Settle);
                    }
                    (off, seen)
                }
                None => (Tween::new(0.0), coming()),
            }
        })
        .collect()
}

/// Files on every disk Windows keeps an index of, for what is in the box (`query`): asked once the typing has paused, on a
/// thread that takes the latest question and ends when there is none.
fn ask_everywhere(query: String, words: String) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WANT: Mutex<Option<(String, String)>> = Mutex::new(None);
    static RUNS: AtomicBool = AtomicBool::new(false);
    if super::shots::active() || super::film::on() {
        return;
    }
    let Ok(mut w) = WANT.lock() else { return };
    *w = Some((query, words));
    drop(w);
    if RUNS.swap(true, Ordering::SeqCst) {
        return;
    }
    super::spawn("hull-search", || {
        let take = || WANT.lock().ok().and_then(|mut w| w.take());
        loop {
            std::thread::sleep(std::time::Duration::from_millis(140));
            let Some((query, words)) = take() else {
                RUNS.store(false, Ordering::SeqCst);
                // One that came in between.
                if WANT.lock().map(|w| w.is_none()).unwrap_or(true) || RUNS.swap(true, Ordering::SeqCst) {
                    return;
                }
                continue;
            };
            let found = crate::util::with_mta(|| crate::sys::winsearch::search(&words, 20));
            if !found.is_empty() {
                super::ui_call(move || add_found(&query, found));
            }
        }
    });
}

/// They come in below what is there, so nothing moves under the pointer or the Enter key; not into the answer to another
/// question.
fn add_found(query: &str, found: Vec<Entry>) {
    with_app(|a| {
        let l = &mut a.launcher;
        if !l.open || l.line.text != query {
            return;
        }
        let at = l.results.iter().position(|i| matches!(i, Item::Web(..))).unwrap_or(l.results.len());
        let new: Vec<Item> = found.into_iter().filter(|e| !l.results.iter().any(|i| matches!(i, Item::Entry(x) if x.target == e.target))).map(Item::Entry).collect();
        if l.sel >= at && at < l.results.len() {
            l.sel += new.len();
        }
        l.results.splice(at..at, new);
        gdi::invalidate(l.hwnd);
    });
}

/// Whether what was typed is the address of a page: "github.com/vyeos", "https://…". Pure.
fn is_address(q: &str) -> bool {
    if q.contains(char::is_whitespace) {
        return false;
    }
    if q.starts_with("https://") || q.starts_with("http://") {
        return q.len() > 9;
    }
    let host = q.split(['/', '?', '#']).next().unwrap_or("");
    let Some((name, end)) = host.rsplit_once('.') else { return false };
    // Endings that are as likely a file's are not here.
    const ENDS: [&str; 26] = ["com", "org", "net", "edu", "gov", "io", "dev", "app", "ai", "co", "uk", "de", "fr", "es", "it", "nl", "eu", "in", "jp", "ca", "au", "br", "ch", "me", "tv", "gg"];
    !name.is_empty() && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') && ENDS.contains(&end.to_lowercase().as_str())
}

/// The row that takes the words to the web, as the settings have it (none: off).
fn web_row(q: &str) -> Option<Item> {
    let c = config::get();
    let e = config::ENGINES.iter().find(|e| e.0 == c.search_web)?;
    if is_address(q) {
        let to = if q.contains("://") { q.to_string() } else { format!("https://{q}") };
        return Some(Item::Web(format!("Open {q}"), to));
    }
    Some(Item::Web(q.to_string(), format!("{}{}", e.2, crate::sys::web::escape(q))))
}

/// What a sentence with a first word of its own asks for: a timer, or a town's weather. Pure.
fn asked(q: &str) -> Option<Item> {
    use crate::sys::when;
    if let Some((secs, what)) = when::timer(q) {
        let said = when::length_said(secs);
        let row = if what.is_empty() { format!("Timer: {said}") } else { format!("Timer: {said}, {what}") };
        return Some(Item::Timer(secs, what, row));
    }
    let (first, town) = q.split_once(' ')?;
    let town = town.trim();
    (first.eq_ignore_ascii_case("weather") && town.chars().count() > 1).then(|| Item::Place(town.to_string(), format!("Show the weather in {town}")))
}

/// What is to be done or where to be, as typed behind the `+`.
fn to_add(q: &str) -> Vec<Item> {
    use crate::sys::when;
    let now = super::extras::now();
    let mut v = Vec::new();
    if let Some(s) = when::said(q, now) {
        let day = super::extras::day_said(s.day, now.div_euclid(when::DAY));
        let at = match s.time {
            Some(t) => format!("{day} at {}", crate::sys::ics::time_said(t, config::get().clock_24h)),
            None => day,
        };
        v.push(Item::Event(s, at));
    }
    if !q.is_empty() {
        v.push(Item::Todo(q.to_string()));
    }
    v
}

/// How well a name (or the other words for it) answers a query; everything does when there is none.
fn match_of(name: &str, words: &str, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(0);
    }
    apps::score(name, q).or_else(|| words.split(' ').filter(|w| !w.is_empty()).filter_map(|w| apps::score(w, q)).max().map(|s| s.saturating_sub(40)))
}

/// What a page of Hull's settings is also looked for as.
fn old_names(page: &str) -> &'static str {
    match page {
        "layout" => "dock topbar items taskbar",
        "look" => "appearance theme colours fonts corners",
        "shortcuts" => "keys keyboard trackpad",
        "island" => "clock timer agents codes screenshots",
        "day" => "weather calendar timer todo appointments extras",
        "limits" => "claude codex antigravity openai anthropic google gemini plan usage accounts",
        "tools" => "clipboard picker web files",
        "system" => "general startup shell taskbar",
        "about" => "version upgrade hull.toml",
        _ => "",
    }
}

fn ranked(mut v: Vec<(u32, Item)>, by_score: bool) -> Vec<Item> {
    if by_score {
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name().len().cmp(&b.1.name().len())));
    }
    v.into_iter().map(|(_, i)| i).collect()
}

/// The USB drives, when that is what is being asked for ("eje", "eject king", "usb").
fn to_eject(q: &str) -> Vec<Item> {
    let (word, rest) = q.split_once(' ').unwrap_or((q, ""));
    if word.len() < 3 || !["eject", "usb"].iter().any(|w| w.starts_with(word)) {
        return Vec::new();
    }
    let all = crate::sys::eject::drives().into_iter().map(|d| (d.label(), d));
    all.filter(|(l, _)| l.to_lowercase().contains(rest.trim())).map(|(l, d)| Item::Eject(d, format!("Eject {l}"))).collect()
}

fn find(mode: Mode, q: &str) -> Vec<Item> {
    let ql = q.to_lowercase();
    let pages = |ql: &str| -> Vec<(u32, Item)> {
        let mut v: Vec<(u32, Item)> = super::settings::PAGES.iter().filter_map(|(id, name, _)| match_of(&format!("Hull {name}"), &format!("{name} {}", old_names(id)), ql).map(|s| (s + 5, Item::Page(format!("Hull: {name}"), format!("hull:{id}"))))).collect();
        v.extend(PAGES.iter().filter_map(|(name, uri, words)| match_of(name, words, ql).map(|s| (s, Item::Page(name.to_string(), uri.to_string())))));
        v
    };
    let commands = |ql: &str| -> Vec<(u32, Item)> { commands::COMMANDS.iter().filter(|c| commands::usable(c)).filter_map(|c| match_of(c.label, &format!("{} {} {}", c.id, c.group, commands::words(c.id)), ql).map(|s| (s, Item::Cmd(c)))).collect() };
    match mode {
        Mode::All => {
            let sum = calc::is_sum(q).then(|| calc::eval(q)).flatten().map(|v| Item::Calc(calc::show(v)));
            let mut out: Vec<Item> = sum.into_iter().collect();
            out.extend(asked(q));
            let drives = to_eject(&ql);
            let any = !drives.is_empty();
            out.extend(drives);
            out.extend(
                with_app(|a| {
                    let entries = find::search(&a.index, &a.files, q, if q.is_empty() { 400 } else { 24 });
                    if ql.is_empty() {
                        // All apps, A to Z.
                        let mut all: Vec<Item> = entries.into_iter().map(|(_, e)| Item::Entry(e)).collect();
                        all.sort_by_cached_key(|i| i.name().to_lowercase());
                        return all;
                    }
                    // Commands and settings pages rank between apps (+150) and files (+0) of the same match quality.
                    let mut scored: Vec<(u32, Item)> = entries.into_iter().map(|(s, e)| (s, Item::Entry(e))).collect();
                    // With the drives in the list themselves.
                    scored.extend(commands(&ql).into_iter().filter(|(_, i)| !(any && matches!(i, Item::Cmd(c) if c.id == "eject"))).map(|(s, i)| (s + 100, i)));
                    scored.extend(pages(&ql).into_iter().map(|(s, i)| (s + 50, i)));
                    let mut v = ranked(scored, true);
                    v.truncate(24);
                    v
                })
                .unwrap_or_default(),
            );
            if !q.is_empty() {
                let web = web_row(q);
                // An address is meant as one.
                if is_address(q) { out.splice(0..0, web); } else { out.extend(web); }
            }
            out
        }
        Mode::Add => to_add(q),
        Mode::Commands => ranked(commands(&ql), !ql.is_empty()),
        Mode::Settings => ranked(pages(&ql), !ql.is_empty()),
        Mode::Calc => calc::eval(q).map(|v| Item::Calc(calc::show(v))).into_iter().collect(),
        Mode::Files => with_app(|a| find::files_only(&a.files, q, 60)).unwrap_or_default().into_iter().map(Item::Entry).collect(),
        Mode::Windows => {
            let v = crate::sys::tasks::list()
                .into_iter()
                .filter_map(|t| {
                    let app = t.exe.as_deref().map(util::file_name).unwrap_or("").trim_end_matches(".exe").to_string();
                    match_of(&t.title, &app, &ql).map(|s| (s, Item::Window(t.hwnd, t.title, t.exe.map(|e| crate::sys::tasks::picture_source(t.hwnd, &e)))))
                })
                .collect();
            ranked(v, !ql.is_empty())
        }
        Mode::Clipboard => {
            let ql = look::lower(q);
            clipboard::find(q).into_iter().map(|e| { let line = look::line(&e, &ql); Item::Clip(e, line) }).collect()
        }
        Mode::Themes => ranked((0..looks::LOOKS.len()).filter_map(|i| match_of(looks::LOOKS[i].name, looks::LOOKS[i].about, &ql).map(|s| (s, Item::Theme(i)))).collect(), !ql.is_empty()),
        Mode::Help => (0..PREFIXES.len() - 1).map(Item::Prefix).collect(),
    }
}

fn folder_of(e: &Entry) -> String {
    match &e.target {
        apps::Target::Path(p) => std::path::Path::new(p).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The file to ask the shell for a picture of: the shortcut for apps that have one, else the target path.
fn picture_source(e: &Entry) -> Option<String> {
    match &e.target {
        apps::Target::Path(p) => Some(p.clone()),
        // Store apps: their entry in the Apps folder (the shell resolves the package's logo).
        apps::Target::Packaged(aumid) => Some(format!("shell:AppsFolder\\{aumid}")),
        apps::Target::Shell(name) => Some(e.link.as_ref().map(|(program, _)| program.clone()).unwrap_or_else(|| format!("shell:AppsFolder\\{name}"))),
    }
}

/// A right click, the menu key or Shift+F10: the rest of what can be done with an app or a file. `at`: where on the screen.
fn menu_for(i: usize, at: (i32, i32)) {
    use super::menu::{self, At, Entry as Row, Mark};
    let Some(Item::Entry(e)) = with_app(|a| a.launcher.results.get(i).cloned()).flatten() else { return };
    // Programs can be started with more rights; a Store app has no program of its own to name.
    let program: Option<(String, String)> = match (&e.link, &e.target) {
        (_, apps::Target::Packaged(_)) => None,
        (Some(l), _) => Some(l.clone()),
        (None, apps::Target::Path(p)) => Some((p.clone(), String::new())),
        _ => None,
    };
    let runs = program.as_ref().is_some_and(|(p, _)| [".exe", ".bat", ".cmd", ".msi", ".com"].iter().any(|x| p.to_lowercase().ends_with(x)));
    // What the dock keeps: a Store app's ID, or the program; of an app that has neither (a game's shortcut from Steam, a
    // console), the name "All apps" has for it (see `pins::is_program`).
    let pin = match (&e.target, &program) {
        (apps::Target::Packaged(id), _) => Some(id.clone()),
        (_, Some((p, _))) if p.to_lowercase().ends_with(".exe") => Some(p.clone()),
        _ if e.is_app => Some(id_of(&e).to_string()),
        _ => None,
    };
    let pinned = pin.as_ref().is_some_and(|p| config::get().dock_pinned.iter().any(|x| x.eq_ignore_ascii_case(p)));
    let here = e.is_app && pinned_at(&config::get().search_pinned, id_of(&e)).is_some();
    let path = program.map(|p| (p.0, p.1));
    let mut v = vec![Row::item(1, icon::PLUS, "Open")];
    if runs {
        v.push(Row::item(2, icon::SHIELD, "Run as administrator"));
    }
    if pin.is_some() {
        v.push(Row::item(3, if pinned { icon::UNPIN } else { icon::PIN }, if pinned { "Unpin from dock" } else { "Pin to dock" }));
    }
    if e.is_app {
        v.push(Row::item(7, if here { icon::UNPIN } else { icon::PIN }, if here { "Unpin from search" } else { "Pin to search" }));
    }
    if path.is_some() {
        v.push(Row::item(4, icon::FOLDER, "Show in folder"));
        v.push(Row::item(5, icon::CLIPBOARD, "Copy its path"));
    }
    if e.is_app {
        v.push(Row::Sep);
        v.push(Row::item(6, icon::TRASH, "Uninstall"));
    }
    let head = (e.name.clone(), if e.is_app { "App".to_string() } else { folder_of(&e) }, Some(Mark::Icon(if e.is_app { icon::WINDOW } else { icon::FOLDER })));
    // The menu is the palette's: it goes with it (`close`), until it has closed by itself (as it has before a pick is told).
    let mine = |on: bool| {
        with_app(|a| a.launcher.menu = on);
    };
    menu::open(head, v, At::Point(at.0, at.1), move |pick| {
        if !matches!(pick, 3 | 7) {
            close();
        }
        match (pick, path) {
            (1, _) => super::opening::entry(e),
            (2, Some((p, args))) => super::opening::start(&e.name.clone(), super::opening::Want::of(&apps::Target::Path(p.clone())), move || apps::run_as(&p, &args, true)),
            (3, _) => {
                if let Some(k) = pin {
                    config::update(|c| if pinned { c.dock_pinned.retain(|x| !x.eq_ignore_ascii_case(&k)) } else { c.dock_pinned.push(k) });
                    super::taskbar::pins_changed();
                    super::settings::refresh();
                }
            }
            (4, Some((p, _))) => super::pins::show_in_folder(&p),
            (5, Some((p, _))) => {
                let h = with_app(|a| a.launcher.hwnd).unwrap_or_default();
                if crate::sys::clip::write(h, &p) {
                    super::island::hint(icon::CLIPBOARD, "Path copied");
                }
            }
            (6, _) => uninstall(e, at),
            (7, _) => pin_here(id_of(&e).to_string(), !here),
            _ => {}
        }
    }, move || unsafe {
        mine(false);
        // The palette has the keyboard again, unless something else was clicked.
        let h = with_app(|a| a.launcher.hwnd).unwrap_or_default();
        let _ = SetTimer(Some(h), TIMER_BACK, 60, None);
    });
    // After `open`, which closes the menu that was there (and so takes the mark down).
    mine(true);
}

/// Pins an app to the search, or takes it from there. The palette stays, to show it: at the new tile, or where it was.
fn pin_here(id: String, on: bool) {
    config::update(|c| {
        c.search_pinned.retain(|p| !p.eq_ignore_ascii_case(&id));
        if on {
            c.search_pinned.push(id.clone());
        }
    });
    let was = with_app(|a| (a.launcher.tiles.len(), a.launcher.sel, a.launcher.scroll.target()));
    requery();
    let tiled = with_app(|a| {
        let (l, (tiles, sel, top)) = (&mut a.launcher, was.unwrap_or_default());
        let now = l.tiles.len();
        if now + tiles == 0 {
            return false;
        }
        l.sel = match () {
            _ if on => now.saturating_sub(1),
            _ if sel < tiles => sel.min(now.saturating_sub(1)),
            _ => sel + now - tiles,
        };
        // The rows stay under the pointer.
        let top = if on || sel < tiles { 0.0 } else { top + l.grid.high(now) - l.grid.high(tiles) };
        l.scroll.set(l.seen_from(top));
        gdi::invalidate(l.hwnd);
        true
    });
    // Something is typed: there are no tiles to see it at.
    if tiled != Some(true) {
        super::island::hint(icon::PIN, if on { "Pinned to search" } else { "Unpinned from search" });
    }
}

/// The tile that was held is let go where it is, and stays there.
fn drop_tile(h: Held) {
    let ids = with_app(|a| (a.launcher.tiles[h.tile].pin.clone(), a.launcher.tiles[h.to].pin.clone(), a.launcher.scroll.target()));
    let Some((id, there, top)) = ids else { return };
    config::update(|c| move_pin(&mut c.search_pinned, &id, &there));
    requery();
    with_app(|a| {
        let l = &mut a.launcher;
        l.sel = h.to;
        l.scroll.set(l.seen_from(top));
    });
}

/// The pin `id` takes the place of `there`, and those between make room. Pure.
fn move_pin(pins: &mut Vec<String>, id: &str, there: &str) {
    if let (Some(from), Some(to)) = (pinned_at(pins, id), pinned_at(pins, there)) {
        let p = pins.remove(from);
        pins.insert(to, p);
    }
}

/// The pointer moved to (`x`, `y`) (DIPs) with a tile held.
fn drag_tile(l: &mut Launcher, x: f32, y: f32) {
    let Some(mut h) = l.held else { return };
    h.dragged |= (x - h.press.0).hypot(y - h.press.1) > DRAGS;
    if h.dragged {
        let (px, py) = l.in_list((x, y));
        // Not further than there are tiles.
        let (g, pins) = (l.grid, l.tiles.len());
        let at = ((px - h.grip.0).clamp(0.0, g.at(g.cols - 1).0), (py - h.grip.1).clamp(0.0, g.at(pins - 1).1));
        h.to = g.place(at, pins);
        l.sel = h.tile;
        l.tiles[h.tile].x.set(at.0);
        l.tiles[h.tile].y.set(at.1);
        // The light is under it.
        l.flow.put(at.1 + TILE_IN, g.h - TILE_IN * 2.0);
        l.across.put(at.0 + TILE_IN, g.w() - TILE_IN * 2.0);
    }
    l.held = Some(h);
    l.settle();
    gdi::invalidate(l.hwnd);
}

/// Asks once more, then starts the app's own uninstaller. One that has none Hull is sure of (all Store apps): Windows' list.
fn uninstall(e: Entry, at: (i32, i32)) {
    use super::menu::{self, At, Entry as Row, Mark};
    super::spawn("hull-uninstall", move || {
        let found = crate::sys::uninstall::of(&e);
        super::ui_call(move || {
            let Some(i) = found else { return super::opening::uri("ms-settings:appsfeatures") };
            let rows = vec![Row::item(1, icon::TRASH, "Uninstall it"), Row::item(2, icon::CLOSE, "Keep it")];
            menu::open((format!("Uninstall {}?", i.name), "Its own uninstaller opens".into(), Some(Mark::Icon(icon::TRASH))), rows, At::Point(at.0, at.1), move |pick| {
                if pick == 1 {
                    super::opening::start("the uninstaller", Default::default(), move || crate::sys::uninstall::run(&i));
                }
            }, || {});
        });
    });
}

/// Ctrl+C: the copied thing that is chosen goes on the clipboard again, and is not pasted.
fn copy_selected() {
    if let Some(Some(Item::Clip(e, _))) = with_app(|a| a.launcher.results.get(a.launcher.sel).cloned()) {
        close();
        clipboard::copy(&e);
    }
}

/// The middle of the second row, in the window's pixels (the self test).
pub fn second_row(a: &App) -> Option<(i32, i32)> {
    let l = &a.launcher;
    l.rows.get(1).map(|(r, _)| (l.surf.px(r.x + r.w / 2.0), l.surf.px(r.y + r.h / 2.0)))
}

/// Screenshot mode: the first `n` apps there are, pinned.
pub fn shot_pins(n: usize) -> Vec<String> {
    with_app(|a| a.index.iter().filter(|e| e.is_app).take(n).map(|e| id_of(e).to_string()).collect()).unwrap_or_default()
}

/// Screenshot mode: the first tile held over the place `to`.
pub fn shot_hold(to: usize) {
    with_app(|a| {
        let l = &mut a.launcher;
        let (x, y) = l.grid.at(to);
        l.held = Some(Held { tile: 0, press: (0.0, 0.0), grip: (0.0, 0.0), dragged: true, to });
        drag_tile(l, x + M + EDGE + 14.0, turned(l.up, y + M + INPUT_H - l.scroll.value() + 9.0, 0.0));
    });
}

/// Screenshot mode: Enter on a command that asks first (never on another).
pub fn shot_enter() {
    if with_app(|a| matches!(a.launcher.results.get(a.launcher.sel), Some(Item::Cmd(c)) if commands::asks_first(c.id, HWND::default()).is_some() && !a.launcher.asked)) == Some(true) {
        start_selected(false);
    }
}

/// Starts, opens or pastes what is chosen. `shift`: the other way to, where there is one.
fn start_selected(shift: bool) {
    // A second Enter, or a double click: it is on its way out.
    if !with_app(|a| a.launcher.open).unwrap_or(false) {
        return;
    }
    let Some((item, before)) = with_app(|a| (a.launcher.results.get(a.launcher.sel).cloned(), a.launcher.before)) else { return };
    if let Some(Item::Prefix(i)) = item {
        // Help: the prefix goes into the box.
        edit(|l| *l = Line::new(&PREFIXES[i].0.to_string()));
        return;
    }
    // One that ends everything open: its row asks, and Enter again does it.
    if let Some(Item::Cmd(c)) = &item
        && commands::asks_first(c.id, before).is_some()
    {
        let sure = with_app(|a| {
            gdi::invalidate(a.launcher.hwnd);
            std::mem::replace(&mut a.launcher.asked, true)
        });
        if sure != Some(true) {
            return;
        }
        commands::agreed(c.id, before);
    }
    close();
    match item {
        Some(Item::Entry(e)) => super::opening::entry(e),
        Some(Item::Cmd(c)) => {
            // As from the window that was in front: snapping and closing act on it.
            if matches!(c.group, "Windows" | "Capture") && !before.is_invalid() {
                crate::sys::tasks::activate(before);
                commands::run_on(c.id, before);
            } else {
                commands::run(c.id);
            }
        }
        Some(Item::Eject(d, _)) => commands::eject(d),
        Some(Item::Calc(v)) => {
            let h = with_app(|a| a.launcher.hwnd).unwrap_or_default();
            if crate::sys::clip::write(h, &v) {
                super::island::hint(icon::CLIPBOARD, format!("{v} copied"));
            }
        }
        Some(Item::Clip(e, _)) => clipboard::paste_into(before, &e, shift),
        Some(Item::Page(_, uri)) => match uri.strip_prefix("hull:") {
            Some(page) => super::settings::open_at(page),
            None => super::opening::uri(uri),
        },
        Some(Item::Window(h, ..)) => crate::sys::tasks::activate(h),
        Some(Item::Theme(i)) => super::settings::apply(|c| looks::apply(c, &looks::LOOKS[i])),
        Some(Item::Web(_, to)) => super::opening::uri(to),
        Some(Item::Todo(t)) => {
            super::extras::todo_add(&t);
            super::island::hint(icon::TODO, "Added to your list");
        }
        Some(Item::Event(s, at)) => {
            super::extras::event_add(&s);
            super::island::hint(icon::CALENDAR, format!("{}: {at}", s.title));
        }
        Some(Item::Timer(secs, what, _)) => super::extras::timer_start(secs, &what),
        Some(Item::Place(town, _)) => super::extras::set_place(&town),
        Some(Item::Prefix(_)) | None => {}
    }
}

/// The menu of the row that is chosen, beside it.
fn menu_of_selected() {
    let at = with_app(|a| {
        let l = &a.launcher;
        let r = l.rows.iter().find(|r| r.1 == l.sel)?.0;
        Some((l.sel, (l.origin.0 + l.surf.px(r.x + 60.0), l.origin.1 + l.surf.px(r.bottom() - 6.0))))
    })
    .flatten();
    if let Some((i, at)) = at {
        menu_for(i, at);
    }
}

/// Chooses what is `delta` lines further down on the screen.
fn move_sel(delta: isize) {
    choose(|l| l.grid.step(l.sel, if l.up { -delta } else { delta }, l.tiles.len(), l.results.len()));
}

/// Left and Right among the tiles. False: a row is chosen, and they are the box's.
fn move_beside(delta: isize) -> bool {
    let on = with_app(|a| a.launcher.sel < a.launcher.tiles.len()).unwrap_or(false);
    if on {
        choose(|l| l.sel.saturating_add_signed(delta).min(l.tiles.len() - 1));
    }
    on
}

fn choose(which: impl FnOnce(&Launcher) -> usize) {
    with_app(|a| {
        let l = &mut a.launcher;
        if l.results.is_empty() || l.held.is_some_and(|h| h.dragged) {
            return;
        }
        l.sel = which(l);
        l.asked = false;
        let to = l.seen_from(l.scroll.target());
        if to != l.scroll.target() {
            l.scroll.to(to, 170, Curve::Out);
        }
        gdi::invalidate(l.hwnd);
    });
}

fn edit(f: impl FnOnce(&mut Line)) {
    with_app(|a| {
        let l = &mut a.launcher;
        let was = split(&l.line.text).0;
        f(&mut l.line);
        l.caret = true;
        if split(&l.line.text).0 != was {
            l.sign.set(0.0);
            l.sign.to(1.0, 280, Curve::Settle);
        }
    });
    requery();
}

/// A key for the box's text: an arrow, Home, End, Delete, or Ctrl with A, C, X or V (see `line`).
fn text_key(hwnd: HWND, vk: u32) {
    let Some(mut line) = with_app(|a| a.launcher.line.clone()) else { return };
    let was = line.text.clone();
    // Not inside `with_app`: the clipboard may tell another of Hull's windows something.
    line.key(hwnd, vk);
    if line.text != was {
        return edit(|l| *l = line);
    }
    with_app(|a| {
        a.launcher.line = line;
        a.launcher.caret = true;
        gdi::invalidate(hwnd);
    });
}

/// How the box's text is written.
fn box_text() -> Text {
    Text::new(16.0, theme::text())
}

/// The pointer in the box: a click puts the caret there (`how` 0), a drag chooses up to there (1), a double click the word (2).
/// `x`, `y`: in the window's pixels. False: it is not in the box (a drag is in it wherever the pointer goes).
fn box_pointer(hwnd: HWND, x: i32, y: i32, how: u8) -> bool {
    with_app(|a| {
        let l = &mut a.launcher;
        let (dx, dy) = l.surf.dip(x, y);
        let f = l.field;
        // Not in one that is on its way out, and not in the words to the side of an empty box.
        if !l.open || how != 1 && !(f.contains(dx, dy) && !l.line.text.is_empty()) {
            return false;
        }
        match how {
            0 => l.line.click(dx - f.x, f.w, &box_text()),
            1 => l.line.drag(dx - f.x, f.w, &box_text()),
            _ => l.line.word(dx - f.x, f.w, &box_text()),
        }
        l.caret = true;
        gdi::invalidate(hwnd);
        true
    })
    .unwrap_or(false)
}

/// Kept for the message loop: the palette has no child controls to steal keys from any more.
pub fn pre_translate(_: &MSG) -> bool {
    false
}

fn render(a: &mut App) {
    paint(a, None);
}

/// Draws it, or only `part` of it.
fn paint(a: &mut App, part: Option<R>) {
    let indexing = a.index.is_empty();
    let l = &mut a.launcher;
    if !l.open && l.t.done() {
        if l.surf.w > 0 {
            gdi::hide(l.hwnd);
            // Its picture goes; the next open draws a new one.
            l.surf.rest();
            l.going.clear();
        }
        return;
    }
    let n = l.results.len();
    let (long, shown, _) = l.extent();
    let whole = INPUT_H + shown + GAP + FOOT;
    if l.open && (l.tall.target() - whole).abs() > 0.5 {
        l.tall.to(whole, if l.tall.value() <= INPUT_H { 400 } else { 280 }, Curve::Settle);
    }
    // Whole pixels, or its lower edge would shimmer.
    let px = l.surf.scale;
    let sharp = |v: f32| (v * px).round() / px;
    let (k, h) = (l.t.value(), sharp(l.tall.value()));
    // It widens as it lands, and what is in it goes along with its left side.
    let side = sharp(W * 0.11 * (1.0 - k));
    // All of it is worked out from the top down.
    let up = l.up;
    let turned = move |y: f32, h: f32| turned(up, y, h);
    let panel = R::new(M + side, turned(M, h), W - side * 2.0, h);
    // A pill as long as it is only the box.
    let pill = (1.0 - (h - INPUT_H) / 90.0).clamp(0.0, 1.0);
    let corner = round::PANEL + (INPUT_H / 2.0 - round::PANEL) * pill;
    // The list and the keys under it are there as far as the panel has come down.
    let under = ((h - INPUT_H - 6.0) / FOOT).clamp(0.0, 1.0);
    let sc = l.scroll.value();
    // The tiles, and the first row that shows.
    let (pins, grid) = (l.tiles.len(), l.grid);
    let high = grid.high(pins);
    let first = pins + ((sc - high) / ROW).floor().max(0.0) as usize;
    let dragged = l.held.filter(|h| h.dragged).map(|h| h.tile);
    if n == 0 {
        l.flow.forget();
        l.across.forget();
    } else if dragged.is_none() {
        let (y, h) = grid.span(l.sel, pins);
        if l.sel < pins {
            l.flow.go(y + TILE_IN, h - TILE_IN * 2.0);
            l.across.go(grid.at(l.sel).0 + TILE_IN, grid.w() - TILE_IN * 2.0);
        } else {
            l.flow.go(y, h);
            l.across.go(0.0, W - EDGE * 2.0);
        }
    }
    let across = l.across.seen();
    let tiles: Vec<(Item, f32, f32)> = if sc < high { l.tiles.iter().zip(&l.results).map(|(t, i)| (i.clone(), t.x.value(), t.y.value())).collect() } else { Vec::new() };
    let (light, arrive, going, sign) = (l.flow.seen(), l.arrive, l.going.clone(), l.sign.value());
    let (line, query) = (l.line.clone(), l.line.text.clone());
    let mode = split(&query).0;
    let cfg = config::get();
    let caret = l.caret;
    let caret_x = &mut l.caret_x;
    let mut caret_at = R::default();
    let mut field = R::default();
    let (sel, asked, before) = (l.sel, l.asked, l.before);
    let results: Vec<Item> = l.results.iter().skip(first).take(ROWS + 1).cloned().collect();
    let list_h = (h - INPUT_H - GAP - FOOT).clamp(0.0, ROW * ROWS as f32);
    // The rows begin here, before they are turned.
    let begin = M + INPUT_H;
    let list = R::new(panel.x, turned(begin, list_h), panel.w, list_h);
    // How far down it goes once the panel has come down.
    let lowest = begin + (l.tall.target() - INPUT_H - GAP - FOOT).clamp(0.0, ROW * ROWS as f32);
    // What is looked for in what was copied, to mark it there.
    let copied = if mode == Mode::Clipboard { look::lower(split(&query).1) } else { String::new() };
    let rich = matches!(l.results.get(sel), Some(Item::Clip(e, _)) if e.body.is_rich());
    let entry = matches!(l.results.get(sel), Some(Item::Entry(_)));
    let mut rows = Vec::new();
    let bar = (long > shown && list.h > 0.0).then(|| (R::new(panel.right() - BAR_STRIP, list.y, BAR_STRIP, list.h), long));
    let bar_hot = l.bar_hot || l.bar_held.is_some();
    let picture_ = |c: &mut draw::Canvas| {
        c.panel(panel.x, panel.y, panel.w, panel.h, corner);
        // The box: its sign and its text stand over those of the rows.
        let top = turned(M, INPUT_H);
        let cy = top + INPUT_H / 2.0;
        // The sign of what it searches: a prefix changes it.
        let pre = PREFIXES.iter().find(|p| p.1 == mode);
        let grown = 0.5 + 0.5 * sign;
        c.icon(pre.map(|p| p.4).unwrap_or(icon::SEARCH), panel.x + EDGE + 21.0, cy, 18.0 * grown, if pre.is_some() { theme::accent() } else { theme::muted() }, 1.8);
        let t = box_text();
        let tx = panel.x + EDGE + 46.0;
        // What the prefix is called stands at the end of the line.
        let chip = Text::new(11.5, theme::accent()).w(600).center();
        let cw = pre.map_or(0.0, |p| draw::measure(p.2, &chip) + 20.0);
        let room = panel.right() - EDGE - 10.0 - cw - 12.0 - tx;
        field = R::new(tx, top, room, INPUT_H);
        if query.is_empty() {
            // The caret stands before the placeholder, not on its first letter.
            c.text("Search apps, files and commands", tx + 5.0, top, panel.w - 175.0, INPUT_H, &t.color(theme::dim()));
        } else {
            // The words, and what is chosen of them; the caret is drawn here, where it runs.
            line.draw_with(c, field, &t, false, 20.0);
        }
        // The caret runs along with what is typed, and to where it is put.
        let to = if query.is_empty() { 0.0 } else { line.caret_x(room, &t) + 1.0 };
        if caret_x.target() < 0.0 {
            caret_x.set(to);
        } else if (caret_x.target() - to).abs() > 0.1 {
            caret_x.to(to, 90, Curve::Out);
        }
        let cx = tx + caret_x.value();
        caret_at = R::new(cx - 1.0, cy - 11.0, 4.0, 22.0);
        if caret && line.chosen().is_none() {
            c.rrect(cx, cy - 10.0, 2.0, 20.0, 1.0, theme::accent());
        }
        if let Some(p) = pre {
            let x = panel.right() - EDGE - 10.0 - cw;
            c.with_transform(0.7 + 0.3 * sign, x + cw / 2.0, cy, 0.0, 0.0, |c| {
                c.veiled(sign, |c| {
                    c.rrect(x, cy - 11.0, cw, 22.0, round::CHIP, theme::tint());
                    c.text(p.2, x, cy - 11.0, cw, 22.0, &chip);
                })
            });
            if query.chars().count() == 1 && mode != Mode::Help {
                let off = draw::measure(&query, &t) + 8.0;
                c.text(p.3, tx + off, top, room - off, INPUT_H, &Text::new(14.0, theme::dim()));
            }
        }

        if under <= 0.0 {
            return;
        }
        // Results, scrolled by pixels and clipped to the list.
        let mut y = begin - sc + grid.span(first, pins).0;
        if results.is_empty() {
            let msg = match mode {
                Mode::Calc => "Type a sum",
                Mode::Add => "Type what there is to do, with a day or a time if it has one",
                Mode::Clipboard if !cfg.clipboard_history => "Clipboard history is off (Settings › Search and tools)",
                Mode::Clipboard if query.trim().chars().count() > 1 => "Nothing found",
                Mode::Clipboard => "Nothing copied yet",
                _ if indexing => "Indexing apps and files…",
                _ => "No results",
            };
            c.veiled(under, |c| c.text(msg, panel.x, turned(begin, ROW), panel.w, ROW, &Text::new(13.0, theme::muted()).center()));
        }
        // Which row on the screen something is at, as they arrive one after the other.
        let nth = |y: f32| ((y - begin) / ROW).max(0.0) as usize;
        let (before_it, after_it) = (sc, long - list.h - sc);
        let (over, below) = if up { (after_it, before_it) } else { (before_it, after_it) };
        c.scrolled(list, over, below, |c| {
            if n > 0 {
                // Thinner while it is stretched, as a drop is.
                let ((at, len), (x, wide)) = (light, across);
                let thin = ((len - grid.span(sel, pins).1) * 0.05).clamp(0.0, 5.0);
                let seen = arrive.of(nth(begin - sc + grid.span(sel, pins).0));
                let wide = wide.min(panel.w - EDGE * 2.0 - x);
                c.rrect(panel.x + EDGE + x + thin, turned(begin - sc + at, len), wide - thin * 2.0, len, round::ROW, theme::fill_sel().alpha(seen));
            }
            // The one that is dragged lies over the others.
            for i in (0..tiles.len()).filter(|i| dragged != Some(*i)).chain(dragged) {
                let (item, x, y) = &tiles[i];
                let y = begin - sc + y;
                let here = arrive.of(nth(y) + i % grid.cols / 2);
                let seen = here * going.get(i).map_or(1.0, |g| g.1.value());
                let place = R::new(panel.x + EDGE + x, turned(y, grid.h), grid.w(), grid.h);
                let middle = y + grid.h / 2.0;
                if middle > begin && middle < lowest {
                    rows.push((place, i));
                }
                let r = R::new(place.x, turned(y + 18.0 * (1.0 - here), grid.h), place.w, place.h);
                c.veiled(seen, |c| {
                    let pic = grid.pic;
                    let b = R::new(r.cx() - pic / 2.0, r.y + ((r.h - pic - TILE_GAP - TILE_NAME) / 2.0).ceil(), pic, pic);
                    match tile_picture(item, pic) {
                        Icon::Ready(p) => c.picture(&p, b.x, b.y, pic, 1.0),
                        Icon::Coming => c.rrect(b.x, b.y, b.w, b.h, round::CHIP, theme::fill()),
                        Icon::None => c.letter_tile(item.name(), b, round::CHIP),
                    }
                    c.text(item.name(), r.x + 8.0, b.bottom() + TILE_GAP, r.w - 16.0, TILE_NAME, &Text::new(12.0, theme::text()).w(if i == sel { 500 } else { 400 }).center());
                });
            }
            for (i, item) in results.iter().enumerate() {
                let idx = first + i;
                let (off, seen) = going.get(idx).map_or((0.0, 1.0), |g| (g.0.value(), g.1.value()));
                let here = arrive.of(nth(y));
                // Where it is going to be: that is what a click means.
                let place = R::new(panel.x + EDGE, turned(y, ROW), panel.w - EDGE * 2.0, ROW);
                let r = R::new(place.x, turned(y + off + 18.0 * (1.0 - here) + 5.0 * (1.0 - seen), ROW), place.w, ROW);
                let on = idx == sel;
                let middle = y + ROW / 2.0;
                y += ROW;
                if middle > begin && middle < lowest {
                    rows.push((place, idx));
                }
                c.veiled(here * seen, |c| {
                let ib = R::new(r.x + 8.0, r.cy() - 13.0, 26.0, 26.0);
                let (kind, sub) = match item {
                    Item::Entry(e) => {
                        picture(c, ib, picture_of(item), &e.name);
                        (if e.is_app { "App" } else { "File" }, if e.is_app { String::new() } else { folder_of(e) })
                    }
                    Item::Cmd(cmd) if on && asked => {
                        glyph(c, ib, cmd.icon);
                        ("Command", commands::asks_first(cmd.id, before).unwrap_or_default().replacen("Again", "Press Enter again", 1))
                    }
                    Item::Cmd(cmd) => {
                        glyph(c, ib, cmd.icon);
                        ("Command", if mode == Mode::Commands { cmd.group.to_string() } else { String::new() })
                    }
                    Item::Eject(..) => {
                        glyph(c, ib, icon::USB);
                        ("Eject", "So that it can be unplugged".into())
                    }
                    Item::Calc(_) => {
                        glyph(c, ib, icon::PLUS);
                        ("Copy", split(&query).1.to_string())
                    }
                    Item::Clip(e, _) => {
                        clipboard::tile(c, ib, e);
                        (if e.pinned { "Pinned" } else { "Paste" }, String::new())
                    }
                    Item::Page(..) => {
                        glyph(c, ib, icon::SETTINGS);
                        ("Settings", String::new())
                    }
                    Item::Window(_, title, _) => {
                        picture(c, ib, picture_of(item), title);
                        ("Window", String::new())
                    }
                    Item::Theme(t) => {
                        let l = &looks::LOOKS[*t];
                        let (bg, _, ac) = looks::colours(l);
                        super::picker::swatch(c, ib, round::CHIP, bg);
                        c.circle(ib.cx(), ib.cy(), 5.0, draw::hex(ac, 1.0));
                        ("Theme", l.about.to_string())
                    }
                    Item::Web(_, to) => {
                        glyph(c, ib, icon::GLOBE);
                        let on = config::ENGINES.iter().find(|e| to.starts_with(e.2)).map(|e| format!("Search with {}", e.1));
                        ("Web", on.unwrap_or_default())
                    }
                    Item::Todo(_) => {
                        glyph(c, ib, icon::TODO);
                        ("Add", "To your to-do list".into())
                    }
                    Item::Event(_, at) => {
                        glyph(c, ib, icon::CALENDAR);
                        ("Add", at.clone())
                    }
                    Item::Timer(..) => {
                        glyph(c, ib, icon::TIMER);
                        ("Start", String::new())
                    }
                    Item::Place(..) => {
                        glyph(c, ib, icon::CLOUD_SUN);
                        ("Weather", "The town's name goes to open-meteo.com".into())
                    }
                    Item::Prefix(p) => {
                        glyph(c, ib, PREFIXES[*p].4);
                        ("", PREFIXES[*p].3.to_string())
                    }
                };
                let nt = Text::new(13.5, theme::text()).w(if on { 500 } else { 400 });
                let nx = ib.right() + 12.0;
                let name = item.name();
                let wide = if matches!(item, Item::Clip(..) | Item::Window(..)) { 0.78 } else { 0.55 };
                let name_w = draw::measure(name, &nt).min(r.w * wide);
                let marks = if let Item::Clip(e, _) = item { e.body.text().map(|_| look::found(name, &copied)).unwrap_or_default() } else { Vec::new() };
                c.text_marked(name, nx, r.y, name_w + 2.0, r.h, &nt, &marks);
                // A command shows its shortcut, a prefix its character.
                let keys = match item {
                    Item::Cmd(cmd) => commands::keys_of(&cfg, cmd).first().map(|k| commands::chord_parts(*k)).unwrap_or_default(),
                    Item::Prefix(p) => vec![PREFIXES[*p].0.to_string()],
                    _ => Vec::new(),
                };
                if !sub.is_empty() {
                    c.text(&sub, nx + name_w + 10.0, r.y, r.right() - 110.0 - (nx + name_w + 10.0), r.h, &Text::new(12.0, theme::muted()));
                }
                if !keys.is_empty() {
                    let mut kx = r.right() - 10.0;
                    for k in keys.iter().rev() {
                        kx -= key_width(k);
                        c.kbd(k, kx, r.cy());
                        kx -= 4.0;
                    }
                } else if on {
                    c.kbd("↵", r.right() - 10.0 - key_width("↵"), r.cy());
                } else {
                    c.text(kind, r.right() - 90.0, r.y, 80.0, r.h, &Text::new(11.5, theme::muted()).right());
                }
                });
            }
        });
        // Where in the list: a thin bar, only while there is more than fits.
        if long > shown {
            let (at, th) = bar_of(long, list.h, sc);
            // Wider and clearer under the pointer and while it is held: it can be dragged.
            let (wide, strong) = if bar_hot { (6.0, 3.6) } else { (3.0, 2.0) };
            c.rrect(panel.right() - 6.0 - wide / 2.0, turned(begin + at, th) + 2.0, wide, th - 4.0, wide / 2.0, theme::fill_hover().alpha(strong * under * k.clamp(0.0, 1.0)));
        }

        // Footer: the keys.
        let fy = turned(M + h - FOOT, FOOT);
        let keys: &[(&str, &str)] = match mode {
            Mode::Clipboard if rich => &[("↵", "Paste"), ("Shift ↵", "Paste as plain text"), ("Ctrl C", "Copy"), ("Esc", "Close")],
            Mode::Clipboard if n > 0 => &[("↑↓", "Move"), ("↵", "Paste"), ("Ctrl C", "Copy"), ("Esc", "Close")],
            Mode::Add => &[("↵", "Add"), ("Esc", "Close")],
            _ if entry => &[("↑↓", "Move"), ("↵", "Open"), ("Shift F10", "More"), ("Esc", "Close"), ("?", "Prefixes")],
            _ => &[("↑↓", "Move"), ("↵", "Open"), ("Esc", "Close"), ("?", "Prefixes")],
        };
        c.push_clip(R::new(panel.x, turned(begin, h - INPUT_H), panel.w, h - INPUT_H));
        c.veiled(under, |c| keys_row(c, panel.x + EDGE + 8.0, fy, keys));
        c.pop_clip();
    };
    if let Some(p) = part {
        l.surf.patch(p, picture_);
        return;
    }
    l.surf.draw(W + M * 2.0, WINDOW_H, picture_);
    if l.open {
        l.rows = rows;
        l.field = field;
        l.bar = bar;
    }
    // It drops the last bit into its place.
    let (dx, dy) = (l.surf.px(l.slide.0 * (1.0 - k)), l.surf.px(l.slide.1 * (1.0 - k)));
    l.surf.present(l.origin.0 + dx, l.origin.1 + dy, (k * 1.5).clamp(0.0, 1.0));
    l.going.retain(|_| going.iter().any(|g| !g.0.done() || !g.1.done()));
    let moving = [&l.t, &l.tall, &l.scroll, &l.sign, &l.caret_x].iter().any(|t| !t.done()) || l.flow.moving() || l.across.moving() || l.tiles.iter().any(|t| !t.x.done() || !t.y.done()) || l.arrive.moving() || !l.going.is_empty();
    l.caret_at = (!moving).then_some(caret_at);
    if moving {
        anim::frame(l.hwnd);
    }
}

fn key_width(k: &str) -> f32 {
    (draw::measure(k, &Text::new(11.0, theme::muted()).mono()) + 10.0).max(20.0)
}

/// What the keys do, in the last line of a panel (here and in the clipboard history), `FOOT` high from `y` on.
pub(super) fn keys_row(c: &mut draw::Canvas, mut x: f32, y: f32, keys: &[(&str, &str)]) {
    let t = Text::new(11.5, theme::muted());
    for (k, label) in keys {
        x += c.kbd(k, x, y + FOOT / 2.0) + 7.0;
        let w = draw::measure(label, &t);
        c.text(label, x, y, w + 2.0, FOOT, &t);
        x += w + 16.0;
    }
}

/// The shell's picture of a row (None: rows of its kind have none).
fn picture_of(item: &Item) -> Icon {
    match item {
        Item::Entry(e) => picture_source(e).map_or(Icon::None, |s| icons::get(&s, 48)),
        Item::Window(_, _, Some(source)) => icons::get(source, 48),
        _ => Icon::None,
    }
}

/// A tile's picture, larger than a row's.
fn tile_picture(item: &Item, pic: f32) -> Icon {
    let Item::Entry(e) = item else { return Icon::None };
    picture_source(e).map_or(Icon::None, |s| icons::get(&s, pic as i32 * 2))
}

/// A row's picture in `b`: plain while it is on its way, the first letter of its name when there is none.
fn picture(c: &mut draw::Canvas, b: R, p: Icon, name: &str) {
    match p {
        Icon::Ready(p) => c.picture(&p, b.x + 1.0, b.y + 1.0, 24.0, 1.0),
        Icon::Coming => c.rrect(b.x, b.y, b.w, b.h, round::CHIP, theme::fill()),
        Icon::None => c.letter_tile(name, b, round::CHIP),
    }
}

/// Asks for the pictures of the rows that show when it opens, and of the next few.
pub fn fetch_pictures(a: &App) {
    let (tiles, rows) = a.launcher.results.split_at(a.launcher.tiles.len());
    for item in tiles {
        tile_picture(item, a.launcher.grid.pic);
    }
    for item in rows.iter().take(ROWS * 3) {
        picture_of(item);
    }
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.launcher.open || !a.launcher.t.done() {
        return;
    }
    a.launcher.open = true;
    a.launcher.t.set(1.0);
    a.launcher.tall.set(MOST_H);
    render(a);
    a.launcher.open = false;
    a.launcher.t.set(0.0);
    a.launcher.surf.rest();
}

/// A small tile with an icon, for what has no picture of its own.
fn glyph(c: &mut draw::Canvas, b: R, ic: &'static str) {
    c.rrect(b.x, b.y, b.w, b.h, round::CHIP, theme::fill());
    c.icon(ic, b.cx(), b.cy(), 15.0, theme::text_2(), 1.7);
}

/// Draws it at once (`selftest frames`).
pub fn draw_now() {
    with_app(render);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_narrow_the_search() {
        assert_eq!(split("> dark"), (Mode::Commands, "dark"));
        assert_eq!(split("=2+2"), (Mode::Calc, "2+2"));
        assert_eq!(split("note > pad"), (Mode::All, "note > pad"));
        assert_eq!(split(""), (Mode::All, ""));
        // Other words find a page too, below its own name.
        assert!(match_of("Background", "wallpaper", "wallp").is_some());
        assert!(match_of("Background", "wallpaper", "zzz").is_none());
        assert_eq!(split("+ milk"), (Mode::Add, "milk"));
        let mut seen = std::collections::HashSet::new();
        assert!(PREFIXES.iter().all(|p| seen.insert(p.0)));
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn the_bar_and_the_list_go_together() {
        // A list of 1000 of which 320 shows: the bar is a third of its track, at its beginning, and at its end once all is
        // scrolled.
        let (long, shown) = (1000.0, 320.0);
        assert_eq!(bar_of(long, shown, 0.0), (0.0, 102.4));
        let (at, len) = bar_of(long, shown, long - shown);
        assert!((at + len - shown).abs() < 0.01);
        // Dragged to a place, the list is scrolled to where the bar would be drawn there; past an end it stays at the end.
        for sc in [0.0, 100.0, 340.0, 680.0] {
            assert!((scrolled_to(long, shown, bar_of(long, shown, sc).0) - sc).abs() < 0.01, "{sc}");
        }
        assert_eq!(scrolled_to(long, shown, -50.0), 0.0);
        assert_eq!(scrolled_to(long, shown, 900.0), long - shown);
        // A very long list: the bar is still long enough to take.
        assert_eq!(bar_of(40_000.0, shown, 0.0).1, 24.0);
        assert!((scrolled_to(40_000.0, shown, shown - 24.0) - (40_000.0 - shown)).abs() < 0.01);
    }

    #[test]
    fn addresses_are_told_from_files() {
        for yes in ["github.com", "github.com/vyeos/hull", "https://localhost:3000", "news.bbc.co.uk?x=1"] {
            assert!(is_address(yes), "{yes}");
        }
        for no in ["notes.txt", "main.rs", "photo.png", "github com", ".com", "v1.4.0", "hello"] {
            assert!(!is_address(no), "{no}");
        }
    }

    #[test]
    fn pinned_apps_begin_the_list() {
        let g = Grid::of("medium");
        // Eight tiles are two lines, each as high as two rows; the panel is no higher for them.
        assert_eq!([0, 1, 6, 7, 18].map(|n| g.high(n)), [0.0, 80.0, 80.0, 160.0, 240.0]);
        assert_eq!([0, 7, 8, 10].map(|i| g.span(i, 8)), [(0.0, 80.0), (80.0, 80.0), (160.0, 40.0), (240.0, 40.0)]);
        // Down a line, to the last tile of a shorter one, on into the rows, and back to the last line.
        let down = |i| g.step(i, 1, 8, 30);
        assert_eq!([0, 1, 5, 6, 7, 8, 29].map(down), [6, 7, 7, 8, 8, 9, 29]);
        assert_eq!([0, 7, 8, 9].map(|i| g.step(i, -1, 8, 30)), [0, 1, 6, 8]);
        // A page is as much as shows.
        let page = ROWS as isize;
        assert_eq!([0, 6, 8, 29].map(|i| g.step(i, page, 8, 30)), [12, 14, 16, 29]);
        assert_eq!([12, 8, 3].map(|i| g.step(i, -page, 8, 30)), [0, 0, 3]);
        // Without any, and with nothing else.
        assert_eq!([g.step(3, 1, 0, 30), g.step(0, -1, 0, 30), g.step(3, page, 0, 5)], [4, 0, 4]);
        assert_eq!([g.step(2, 1, 4, 4), g.step(2, -1, 4, 4), g.step(1, 1, 7, 7)], [2, 2, 6]);
    }

    #[test]
    fn pinned_apps_in_every_size() {
        for size in ["small", "medium", "large"] {
            let g = Grid::of(size);
            assert!(g.h >= g.pic + TILE_GAP + TILE_NAME + TILE_IN * 2.0, "{size}: its picture and name fit");
            for pins in 1..=20 {
                // The rows begin under the last tile, a whole number of rows from the top.
                let (last, high) = (g.at(pins - 1).1 + g.h, g.high(pins));
                assert!(high >= last && high < last + ROW && high % ROW == 0.0, "{size} {pins}");
                // Down from the first goes through every line and on; a page never stays, and never leaves the list.
                assert_eq!(g.step(pins - 1, 1, pins, pins + 9), pins, "{size} {pins}");
                assert_eq!(g.step(pins, -1, pins, pins + 9), (pins - 1) / g.cols * g.cols, "{size} {pins}");
                assert!((0..pins + 9).all(|i| g.step(i, 8, pins, pins + 9) < pins + 9 && (i == 0 || g.step(i, -8, pins, pins + 9) <= i)), "{size} {pins}");
                assert!((0..pins).all(|i| g.place(g.at(i), pins) == i), "{size} {pins}");
            }
        }
        // Smaller ones are more in a line.
        assert_eq!(["small", "medium", "large"].map(|s| Grid::of(s).high(7)), [80.0, 160.0, 200.0]);
    }

    #[test]
    fn a_tile_is_dragged_to_another_place() {
        let g = Grid::of("medium");
        assert_eq!(g.place((0.0, 0.0), 8), 0);
        assert_eq!(g.place((g.w() * 1.4, 30.0), 8), 1);
        assert_eq!(g.place((g.w() * 1.6, 50.0), 8), 7, "there are only two in that line");
        assert_eq!(g.place((-50.0, 900.0), 8), 6);
        assert_eq!([0, 1, 2, 3, 4].map(|i| makes_room(i, 1, 3)), [0, 1, 1, 2, 4]);
        assert_eq!([0, 1, 2, 3, 4].map(|i| makes_room(i, 3, 1)), [0, 2, 3, 3, 4]);
        // One that is not installed stays where it is in the settings.
        let moved = |a, b| {
            let mut v = ["a", "gone", "b", "c"].map(String::from).to_vec();
            move_pin(&mut v, a, b);
            v.join(" ")
        };
        assert_eq!([moved("a", "c"), moved("C", "a"), moved("b", "b"), moved("x", "a")], ["gone b c a", "c a gone b", "a gone b c", "a gone b c"]);
    }

    #[test]
    fn sentences_that_ask_for_something() {
        assert!(matches!(asked("timer 10 tea"), Some(Item::Timer(600, w, _)) if w == "tea"));
        assert!(matches!(asked("weather New York"), Some(Item::Place(t, _)) if t == "New York"));
        assert!(asked("weather").is_none() && asked("whether to go").is_none());
    }

    #[test]
    fn it_opens_in_the_middle_or_at_its_icon() {
        use config::Edge;
        let s = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let (size, line, gap) = ((640, 422), 56, 10);
        let to = |at, s| place(at, s, size, line, gap);
        assert_eq!(to(None, s), (640, 329, false));
        // A second screen above the first, and one too low for it.
        assert_eq!(to(None, RECT { top: -1080, bottom: 0, ..s }), (640, -751, false));
        assert_eq!(to(None, RECT { bottom: 400, ..s }).1, 10);
        let icon = |x, y, edge, line| Anchor { item: RECT { left: x, top: y, right: x + 40, bottom: y + 40 }, edge, line, screen: s, host: None };
        let at = |a| to(Some(a), s);
        // Over a dock at the bottom, its rows upwards, and under a bar at the top: in the middle of the icon, whole on the screen.
        assert_eq!(at(icon(940, 1030, Edge::Bottom, 1020)), (640, 588, true));
        assert_eq!(at(icon(4, 1030, Edge::Bottom, 1020)), (10, 588, true));
        assert_eq!(at(icon(1870, 4, Edge::Top, 48)), (1270, 58, false));
        // At a side the box is level with the icon, with the rows to where they all fit.
        assert_eq!(at(icon(4, 400, Edge::Left, 60)), (70, 392, false));
        assert_eq!(at(icon(1876, 4, Edge::Right, 1860)), (1210, 10, false));
        assert_eq!(at(icon(4, 700, Edge::Left, 60)), (70, 326, true));
        assert_eq!(at(icon(4, 1030, Edge::Left, 60)), (70, 648, true));
        // On a low screen they fit neither way.
        assert_eq!(at(Anchor { screen: RECT { bottom: 500, ..s }, ..icon(4, 230, Edge::Left, 60) }), (70, 68, false));
        assert_eq!(MOST_H, 422.0);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ctrl = || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift = || unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    // On its way out it takes nothing any more.
    if matches!(msg, WM_KEYDOWN | WM_CHAR | WM_SYSKEYDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEACTIVATE) && !with_app(|a| a.launcher.open).unwrap_or(true) {
        return if msg == WM_MOUSEACTIVATE { LRESULT(MA_NOACTIVATE as isize) } else { LRESULT(0) };
    }
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wparam.0 as u16 {
                0x26 => move_sel(-1),
                0x28 => move_sel(1),
                0x21 => move_sel(-(ROWS as isize)),
                0x22 => move_sel(ROWS as isize),
                0x0D => start_selected(shift()),
                0x5D => menu_of_selected(),
                0x1B => close(),
                // What was copied is chosen, and nothing in the box is: Ctrl+C is for it.
                0x43 if ctrl() && with_app(|a| a.launcher.line.chosen().is_none()).unwrap_or(true) => copy_selected(),
                0x25 if !ctrl() && !shift() && move_beside(-1) => {}
                0x27 if !ctrl() && !shift() && move_beside(1) => {}
                vk @ (0x25 | 0x27 | 0x24 | 0x23 | 0x2E) => text_key(hwnd, vk as u32),
                vk @ (0x41 | 0x43 | 0x58 | 0x56) if ctrl() => text_key(hwnd, vk as u32),
                _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let ch = wparam.0 as u32;
            // Backspace, Ctrl+Backspace (the word before), and letters: with AltGr too, which is Ctrl and Alt.
            let alt = unsafe { GetKeyState(0x12) } < 0;
            if matches!(ch, 0x08 | 0x7F) || ch >= 0x20 && (!ctrl() || alt) {
                edit(|l| l.typed(ch));
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = util::lparam_point(lparam);
            let in_box = box_pointer(hwnd, x, y, if msg == WM_LBUTTONDBLCLK { 2 } else { 0 });
            let takes = with_app(|a| {
                let l = &mut a.launcher;
                l.dragging = in_box && msg == WM_LBUTTONDOWN;
                l.spent = false;
                let at = l.surf.dip(x, y);
                // The bar, or the strip it runs in: held where it is taken, or it comes to the pointer with its middle.
                if let Some((track, long)) = l.bar.filter(|b| l.open && !in_box && b.0.contains(at.0, at.1)) {
                    let down = if l.up { track.bottom() - at.1 } else { at.1 - track.y };
                    let (begins, len) = bar_of(long, track.h, l.scroll.value());
                    let grip = if (begins..begins + len).contains(&down) { down - begins } else { len / 2.0 };
                    l.scroll.to(scrolled_to(long, track.h, down - grip), 110, Curve::Out);
                    l.bar_held = Some(grip);
                    l.held = None;
                    gdi::invalidate(hwnd);
                    return true;
                }
                let ((px, py), tiles) = (l.in_list(at), l.tiles.len());
                l.held = l.rows.iter().find(|r| r.1 < tiles && r.0.contains(at.0, at.1)).filter(|_| l.open && !in_box).map(|r| {
                    let (cx, cy) = l.grid.at(r.1);
                    Held { tile: r.1, press: at, grip: (px - cx, py - cy), dragged: false, to: r.1 }
                });
                l.dragging || l.held.is_some()
            });
            if takes == Some(true) {
                unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        // (Also told when this window takes it while it has it.)
        WM_CAPTURECHANGED if lparam.0 != hwnd.0 as isize => {
            // Taken away (another window came): the choosing ends where it is, and a tile goes back.
            with_app(|a| {
                let l = &mut a.launcher;
                l.dragging = false;
                if l.bar_held.take().is_some() {
                    gdi::invalidate(hwnd);
                }
                if l.held.take().is_some() {
                    l.settle();
                    gdi::invalidate(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            // The text's own pointer over the box.
            let at = gdi::pointer();
            let w = gdi::window_rect(hwnd);
            let over = with_app(|a| {
                let (dx, dy) = a.launcher.surf.dip(at.0 - w.left, at.1 - w.top);
                a.launcher.field.contains(dx, dy)
            });
            if over == Some(true) {
                unsafe {
                    SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        0x02A3 => {
            // WM_MOUSELEAVE: the bar is thin again.
            if with_app(|a| std::mem::take(&mut a.launcher.bar_hot)) == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            if with_app(|a| a.launcher.dragging) == Some(true) {
                box_pointer(hwnd, x, y, 1);
                return LRESULT(0);
            }
            let holds = with_app(|a| {
                let l = &mut a.launcher;
                let (dx, dy) = l.surf.dip(x, y);
                // The bar goes with the pointer, and the list with the bar.
                if let (Some(grip), Some((track, long))) = (l.bar_held, l.bar) {
                    let down = if l.up { track.bottom() - dy } else { dy - track.y };
                    l.scroll.set(scrolled_to(long, track.h, down - grip));
                    gdi::invalidate(hwnd);
                    return true;
                }
                let hot = l.open && l.bar.is_some_and(|b| b.0.contains(dx, dy));
                if std::mem::replace(&mut l.bar_hot, hot) != hot {
                    gdi::invalidate(hwnd);
                    if hot {
                        use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
                        let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        unsafe {
                            let _ = TrackMouseEvent(&mut t);
                        }
                    }
                }
                drag_tile(l, dx, dy);
                l.held.is_some()
            });
            if holds == Some(true) {
                return LRESULT(0);
            }
            let at = gdi::pointer();
            with_app(|a| {
                if std::mem::replace(&mut a.launcher.pointer, at) == at {
                    return;
                }
                let (dx, dy) = a.launcher.surf.dip(x, y);
                if let Some((_, i)) = a.launcher.rows.iter().find(|(r, _)| r.contains(dx, dy)) {
                    if a.launcher.sel != *i {
                        a.launcher.asked &= a.launcher.sel == *i;
                        a.launcher.sel = *i;
                        gdi::invalidate(hwnd);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            // The end of choosing in the box.
            if with_app(|a| std::mem::take(&mut a.launcher.dragging)) == Some(true) {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                return LRESULT(0);
            }
            if with_app(|a| a.launcher.bar_held.take().is_some()) == Some(true) {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                gdi::invalidate(hwnd);
                return LRESULT(0);
            }
            if with_app(|a| std::mem::take(&mut a.launcher.spent)) == Some(true) {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                return LRESULT(0);
            }
            if let Some(h) = with_app(|a| a.launcher.held.take()).flatten() {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                if h.dragged {
                    drop_tile(h);
                    return LRESULT(0);
                }
            }
            // The one that is clicked, also when the pointer lay there before the list came.
            let on_row = with_app(|a| {
                let l = &mut a.launcher;
                let (dx, dy) = l.surf.dip(x, y);
                let Some(&(_, i)) = l.rows.iter().find(|(r, _)| r.contains(dx, dy)) else { return false };
                l.asked &= l.sel == i;
                l.sel = i;
                true
            })
            .unwrap_or(false);
            if on_row {
                start_selected(shift());
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let i = with_app(|a| {
                let (dx, dy) = a.launcher.surf.dip(x, y);
                a.launcher.rows.iter().find(|(r, _)| r.contains(dx, dy)).map(|r| r.1)
            })
            .flatten();
            if let Some(i) = i {
                let w = gdi::window_rect(hwnd);
                menu_for(i, (w.left + x, w.top + y));
            }
            LRESULT(0)
        }
        // The menu key, and Shift+F10 (which comes as a system key).
        WM_CONTEXTMENU => LRESULT(0),
        WM_SYSKEYDOWN if wparam.0 as u16 == 0x79 && shift() => {
            menu_of_selected();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_BACK => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_BACK);
            }
            let (open, menu, mh) = with_app(|a| (a.launcher.open, a.menu.open, a.menu.hwnd)).unwrap_or_default();
            let fg = unsafe { GetForegroundWindow() };
            if open && !menu && fg != hwnd {
                if fg.is_invalid() || fg == mh { crate::sys::tasks::activate(hwnd) } else { close() }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // About one row per notch (a touchpad sends smaller steps), eased; the selection stays where it is.
            let delta = util::hiword(wparam.0) as i16 as f32;
            with_app(|a| {
                let l = &mut a.launcher;
                let max = l.extent().2;
                let delta = if l.up { -delta } else { delta };
                let to = (l.scroll.target() - delta / 120.0 * ROW).clamp(0.0, max);
                l.scroll.to(to, 180, Curve::Out);
                gdi::invalidate(hwnd);
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_CARET => {
            // Of a panel at rest only the caret is drawn.
            with_app(|a| {
                a.launcher.caret = !a.launcher.caret;
                match a.launcher.caret_at {
                    Some(at) => paint(a, Some(at)),
                    None => gdi::invalidate(hwnd),
                }
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Not for a menu opened from here.
            let to = HWND(lparam.0 as *mut _);
            if util::loword(wparam.0) as u32 == WA_INACTIVE && !super::start::passing() && with_app(|a| a.menu.hwnd != to).unwrap_or(true) {
                close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            super::request_quit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
