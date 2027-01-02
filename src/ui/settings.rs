//! Hull Settings: a window of its own (in the dock and Alt+Tab) for the look and behaviour, written to the settings file
//! (`config`) and applied at once. Opened from the control centre, the search palette ("Hull settings") and `hull settings`.
//!
//! Layout · Look · Control centre · Notifications · Shortcuts · System (`model`), drawn by `view`. The field at the top
//! searches every setting; what it finds can be changed right there. Layout has a picture of the screen (`picture`) whose
//! items are dragged into place. A changed setting has a mark that puts it back; Undo (Ctrl+Z) takes back the last change,
//! whatever it was. Everything can be reached with Tab and the arrows.

pub mod colour;
mod board;
mod model;
mod picture;
mod place;
mod tryout;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::anim::{Glow, Presence, Tween};
use super::commands::{self, COMMANDS};
use super::config::{self, ACCENTS, BAR_ITEMS, CONTROLS, Config, GESTURES};
use super::draw::{R, Surface, icon};
use super::looks::{self, BACKDROPS, LOOKS};
use super::menu::{self, Entry};
use super::{gdi, with_app};
use crate::util;
use board::Board;
use crate::sys::{limits, sign_in};
use model::{P_CONTROL, P_LAYOUT, P_LIMITS, What};
pub use model::{PAGES, UPDATES, page_of};
use picture::Picture;
pub use place::whole;
pub use tryout::try_out;

/// The space around the window for its shadow.
const M: f32 = 28.0;
const SIDE: f32 = 206.0;
const HEAD: f32 = 60.0;
const SMALLEST: (f32, f32) = (700.0, 420.0);
/// The wheel has rested.
const TIMER_HOVER: usize = 1;
/// How near an edge of the window resizes it.
const GRIP: f32 = 6.0;

/// Logo colours offered besides the accent: indigo, sky, teal, lime, amber, coral, rose, silver.
const ICON_COLOURS: [u32; 8] = [0x7c8cff, 0x38bdf8, 0x2dd4bf, 0x84cc16, 0xf59e0b, 0xfb7185, 0xe879f9, 0xc8c9d4];

/// The colours offered for a setting. The logo's first one (None) follows the accent.
fn presets(key: &str) -> Vec<Option<u32>> {
    match key {
        // The plain ones, then the themes' own.
        "accent" => {
            let mut v: Vec<u32> = ACCENTS.to_vec();
            for l in &LOOKS {
                if !v.contains(&l.accent) {
                    v.push(l.accent);
                }
            }
            v.into_iter().map(Some).collect()
        }
        "icon_color" => std::iter::once(None).chain(ICON_COLOURS.map(Some)).collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ctl {
    Section(usize),
    Close,
    /// The search field, and its ×.
    Search,
    SearchClear,
    Undo,
    ResetPage,
    Restart,
    /// The newer Hull at the foot of the pages' names.
    Update,
    /// A heading among the results: its page, and the dock's part of Layout or the top bar's.
    Go(usize, Option<bool>),
    /// The "i" that explains a row while the pointer is on it; putting the row back as it came.
    Info(What),
    Reset(What),
    Toggle(&'static str),
    Seg(&'static str, usize),
    Slider(&'static str),
    /// Where an item is: off, the bar or the dock; then where on it.
    Host(&'static str, usize),
    Spot(&'static str, usize),
    Tray(usize, usize),
    Look(usize),
    /// A colour's picker, and what is in it.
    Colour(&'static str),
    Sv(&'static str),
    Hue(&'static str),
    Preset(&'static str, usize),
    Backdrop(usize),
    Field(&'static str),
    /// A font's list: what opens it, a line of what it shows, and the rest of it.
    Fonts(&'static str),
    FontPick(usize),
    FontList,
    Pick(&'static str),
    Key(usize),
    Button(&'static str),
    Unpin(usize),
    /// An item in one of its sizes; a calendar, taken away.
    ItemSize(&'static str, usize),
    Uncalendar(usize),
    /// The picture of the screen: the dock (true) or the top bar, an item, the start button, the apps.
    Strip(bool),
    Item(&'static str),
    Start,
    Apps,
    /// The dock's settings (true) or the top bar's.
    Part(bool),
    Add(&'static str),
    More,
    /// A control of the control centre, taken away or added; one in the picture of it, to change or to move.
    Control(usize),
    Slot(usize),
    /// An account's limits, taken away; a program's first or second button (see `model::Row::Found`); one that is back.
    Forget(usize),
    Found(usize, bool),
    Back(usize),
}

/// An item being dragged: from the picture or from what can be added.
struct Drag {
    item: &'static str,
    /// It is a control of the control centre.
    control: bool,
    from: (f32, f32),
    at: (f32, f32),
    /// Moved far enough to be a drag rather than a click.
    on: bool,
    added: bool,
}

/// The list of fonts, open over the page.
struct FontList {
    key: &'static str,
    /// The line the keys are on.
    sel: usize,
    scroll: f32,
    /// The line the keys are on is scrolled to at the next drawing.
    follow: bool,
}

/// The window being resized: which edges, and where the pointer, the window and its size were.
#[derive(Clone, Copy)]
struct Sizing {
    edges: (i32, i32),
    from: (i32, i32),
    origin: (i32, i32),
    size: (f32, f32),
}

pub struct State {
    pres: Presence,
    page: usize,
    /// Which of the two the Layout page shows the settings of.
    dock: bool,
    /// The item chosen in the picture.
    selected: Option<&'static str>,
    /// Everything that can be added is listed, not only what fits on two lines.
    more: bool,
    /// F1: the explanation of the row that has the keyboard shows.
    help: bool,
    list: Option<FontList>,
    /// The colour whose picker is open, and where its marks are.
    picking: Option<&'static str>,
    hsv: colour::Hsv,
    query: String,
    hits: Vec<(R, Ctl)>,
    /// What Tab goes through, in order; the page's own also when they are scrolled away.
    stops: Vec<(R, Ctl)>,
    view: R,
    hover: Option<Ctl>,
    pressed: Option<Ctl>,
    focus: Option<Ctl>,
    knobs: HashMap<&'static str, Tween>,
    origin: (i32, i32),
    size: (f32, f32),
    sizing: Option<Sizing>,
    /// The place it was given (see `place`); `origin` and `size` stay its own, and `outer` its own size in pixels.
    given: Option<RECT>,
    outer: (i32, i32),
    /// How large what is drawn is, without the margin.
    drawn: (f32, f32),
    sign_in: bool,
    scroll: f32,
    /// Where the page is on its way there, and whether it glides (a wheel's notch) or goes at once.
    glide: Tween,
    glides: bool,
    /// The light on the page's name under the pointer.
    glow: Glow,
    content_h: f32,
    /// A heading to scroll to at the next drawing.
    jump: Option<&'static str>,
    /// The text field being typed into, and what it holds; all of it is selected.
    editing: Option<(&'static str, String)>,
    whole: bool,
    /// The key that opened a field also sends a character: not for the field.
    swallow: bool,
    /// Programs with tray icons, read when the window opens.
    tray_programs: Vec<String>,
    /// Saved clipboard entries, and how many of them are pinned; whether deleting them all was asked for once.
    copies: (usize, usize),
    ask_delete: bool,
    fonts: Vec<String>,
    /// The command whose new shortcut is awaited, and what was said about the last one.
    recording: Option<&'static str>,
    key_note: Option<(&'static str, String)>,
    drag: Option<Drag>,
    /// The settings before a slider or a colour began to be dragged.
    before: Option<Config>,
    pic: Option<Picture>,
    /// The control centre's pages, and where else a control can be dropped.
    boards: Vec<Board>,
    /// The accounts whose limits are known, and where there could be more.
    accounts: Vec<limits::Account>,
    places: Vec<limits::Place>,
    /// What this Hull started with, of the settings only a new start applies.
    started: [bool; 5],
    /// Being pictured: the pointer does nothing.
    still: bool,
}

impl State {
    /// How far down the page goes.
    fn furthest(&self) -> f32 {
        (self.content_h - self.view.h + 28.0).max(0.0)
    }
}

pub struct Settings {
    pub hwnd: HWND,
    surf: Surface,
    s: State,
}

thread_local! {
    /// The changes made here, newest last: the settings before and after each.
    static CHANGES: RefCell<Vec<(Config, Config)>> = const { RefCell::new(Vec::new()) };
}

impl Settings {
    /// The control centre is pictured here now.
    pub fn shows_controls(&self) -> bool {
        self.s.pres.open && self.s.page == P_CONTROL
    }

    pub fn shows_limits(&self) -> bool {
        self.s.pres.open && self.s.page == P_LIMITS
    }

    pub fn create() -> Settings {
        let class = gdi::register_class("HullSettings", Some(proc_));
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            // A frame to resize it by, never drawn: Windows snaps and maximizes only what has one.
            CreateWindowExW(WS_EX_LAYERED | WS_EX_APPWINDOW, class, w!("Hull Settings"), WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME, 0, 0, 10, 10, None, None, Some(hinst.into()), None)
                .unwrap_or_default()
        };
        crate::ui::set_app_icon(hwnd);
        Settings {
            hwnd,
            surf: Surface::new(hwnd),
            s: State {
                pres: Presence::new(),
                page: 0,
                dock: true,
                selected: None,
                more: false,
                help: false,
                list: None,
                picking: None,
                hsv: (0.0, 0.0, 0.0),
                query: String::new(),
                hits: Vec::new(),
                stops: Vec::new(),
                view: R::default(),
                hover: None,
                pressed: None,
                focus: None,
                knobs: HashMap::new(),
                origin: (0, 0),
                size: SMALLEST,
                sizing: None,
                given: None,
                outer: (0, 0),
                drawn: SMALLEST,
                sign_in: false,
                scroll: 0.0,
                glide: Tween::new(0.0),
                glides: false,
                glow: Glow::new(),
                content_h: 0.0,
                jump: None,
                editing: None,
                whole: false,
                swallow: false,
                tray_programs: Vec::new(),
                copies: (0, 0),
                ask_delete: false,
                fonts: Vec::new(),
                recording: None,
                key_note: None,
                drag: None,
                before: None,
                pic: None,
                boards: Vec::new(),
                accounts: Vec::new(),
                places: Vec::new(),
                started: model::at_start(&config::get()),
                still: false,
            },
        }
    }
}

/// Changes the window's state and draws it again.
fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    with_app(|a| {
        gdi::invalidate(a.settings.hwnd);
        f(&mut a.settings.s)
    })
}

/// The room for the window on the screen it is on, in DIPs.
fn room(st: &Settings) -> (f32, f32) {
    let s = gdi::monitor_of(st.hwnd);
    let k = gdi::dpi(st.hwnd) as f32 / 96.0;
    ((s.right - s.left) as f32 / k - M * 2.0, (s.bottom - s.top) as f32 / k - M * 2.0 - 40.0)
}

fn fit(size: (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let one = |v: f32, least: f32, most: f32| v.min(most).max(least.min(most)).round();
    (one(size.0, SMALLEST.0, room.0), one(size.1, SMALLEST.1, room.1))
}

/// Something the Settings window shows changed elsewhere (a pin from the dock): drawn again.
pub fn refresh() {
    with_app(|a| gdi::invalidate(a.settings.hwnd));
}

/// Opens it on a page (by its id, or one it had before).
pub fn open_at(page: &str) {
    if let Some((i, dock)) = page_of(page) {
        go(i, dock);
    }
    open();
}

/// Opens Layout with an item chosen in the picture.
pub fn open_item(id: &str) {
    let item = BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.0);
    let on_dock = config::get().zone_of(id).map(|z| z > 2);
    go(P_LAYOUT, on_dock);
    with(|s| s.selected = item);
    open();
}

pub fn open() {
    let Some(hwnd) = with_app(|a| a.settings.hwnd) else { return };
    super::close_popups_except(hwnd);
    super::welcome::make_way(true);
    ask_sign_in();
    let programs = super::topbar::tray_programs();
    let new = with_app(|a| {
        let saved = config::get().settings_size;
        // Closed on another screen, it opens on the main one again, and not in the other's scaling.
        if !a.settings.s.pres.open {
            a.settings.surf.go_to(&gdi::screen());
        }
        let size = fit((saved.0 as f32, saved.1 as f32), room(&a.settings));
        let st = &mut a.settings;
        st.s.tray_programs = programs;
        st.s.ask_delete = false;
        let new = !st.s.pres.open;
        if new {
            let s = gdi::screen();
            st.surf.set_zoom(1.0);
            (st.s.size, st.s.given) = (size, None);
            st.s.origin = ((s.right + s.left - st.surf.px(size.0 + M * 2.0)) / 2, (s.bottom + s.top - st.surf.px(size.1 + M * 2.0)) / 2);
            st.s.pres.show(true);
            st.s.focus = None;
            CHANGES.with(|c| c.borrow_mut().clear());
        }
        let origin = st.s.origin;
        view::render(a);
        new.then_some(origin)
    })
    .flatten();
    if with_app(|a| a.settings.shows_controls()) == Some(true) {
        super::quick::ask_again();
    }
    if with_app(|a| a.settings.shows_limits()) == Some(true) {
        super::extras::ask_limits();
    }
    // Minimized it was not shown where it was drawn.
    let small = unsafe { IsIconic(hwnd) }.as_bool();
    unsafe {
        // One that is open stays in the place it was given.
        let _ = ShowWindow(hwnd, if new.is_some() { SW_SHOWNORMAL } else if small { SW_RESTORE } else { SW_SHOW });
    }
    // Closed while it was maximized or minimized, Windows has just put it where it was before that.
    if let Some(origin) = new {
        with_app(|a| {
            let s = &mut a.settings.s;
            if small || s.given.is_some() || s.origin != origin {
                (s.given, s.origin) = (None, origin);
                view::render(a);
            }
        });
    }
    crate::sys::tasks::activate(hwnd);
}

/// Shows a page from its top.
fn go(page: usize, dock: Option<bool>) {
    commit_field();
    let programs = (page == P_LAYOUT).then(super::topbar::tray_programs);
    with(|s| {
        s.page = page.min(PAGES.len() - 1);
        if let Some(d) = dock {
            s.dock = d;
        }
        if let Some(p) = programs {
            s.tray_programs = p;
        }
        s.scroll = 0.0;
        // Not measured yet: no limit until it is drawn.
        s.content_h = 1e6;
        (s.help, s.picking, s.selected, s.more) = (false, None, None, false);
        s.query.clear();
    });
    if page == P_CONTROL {
        super::quick::ask_again();
    } else if page == P_LIMITS {
        super::extras::ask_limits();
    }
}

/// Shows a part of the window as it is when used (screenshots): a page and how far down it is, the search, a picker…
pub fn shot(what: &str, at: f32) {
    with(|s| (s.still, s.hover) = (true, None));
    match what.split_once(':') {
        Some(("find", q)) => {
            with(|s| (s.query, s.scroll, s.content_h) = (q.into(), at, 1e6));
        }
        Some(("item", id)) => {
            let item = BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.0);
            go(P_LAYOUT, None);
            with(|s| s.selected = item);
        }
        Some(("drag", id)) => {
            let item = BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.0).unwrap_or("bell");
            with(|s| {
                let Some(p) = &s.pic else { return };
                let to = (p.bar.r.right() - 60.0, p.bar.r.cy() + 6.0);
                s.drag = Some(Drag { item, control: false, from: to, at: to, on: true, added: false });
            });
        }
        // The control centre's picture: a control under the pointer, or moved to the start of the last page.
        Some((how @ ("over" | "move"), id)) => {
            let i = CONTROLS.iter().position(|c| c.id == id).unwrap_or(0);
            with(|s| {
                if how == "over" {
                    s.hover = Some(Ctl::Slot(i));
                    return;
                }
                let Some(f) = s.boards.iter().rev().find(|b| matches!(b.on, board::On::Page { .. })).map(|b| b.frame) else { return };
                let to = (f.x + 30.0, f.y + 40.0);
                s.drag = Some(Drag { item: CONTROLS[i].id, control: true, from: to, at: to, on: true, added: false });
            });
        }
        Some(("pick", key)) => {
            let k = ["accent", "background", "icon_color"].into_iter().find(|k| *k == key).unwrap_or("accent");
            act(Ctl::Colour(k));
            with(|s| s.scroll = at);
        }
        Some(("font", typed)) => {
            with_app(view::render);
            act(Ctl::Fonts("font"));
            if !typed.is_empty() {
                edit(|v| v.push_str(typed));
            }
            let _ = at;
        }
        Some(("focus", _)) => {
            with(|s| s.focus = Some(Ctl::Toggle("dock_auto_hide")));
        }
        Some(("more", _)) => {
            go(P_LAYOUT, None);
            with(|s| s.more = true);
        }
        Some(("info", id)) => {
            // Only while pictures are taken: a few names.
            let id: &'static str = Box::leak(id.to_string().into_boxed_str());
            with(|s| s.hover = Some(Ctl::Info(What::Setting(id))));
        }
        Some(("size", small)) => {
            with(|s| s.size = if small == "small" { SMALLEST } else { (1100.0, 760.0) });
        }
        _ => {
            if let Some((p, dock)) = page_of(what) {
                go(p, dock);
                with(|s| (s.drag, s.focus) = (None, None));
            }
            with(|s| s.scroll = at);
        }
    }
}

pub fn close() {
    super::welcome::make_way(false);
    commit_field();
    stop_recording();
    with_app(|a| {
        if a.settings.s.pres.open {
            a.settings.s.pres.hide(true);
            (a.settings.s.drag, a.settings.s.picking) = (None, None);
            a.settings.s.query.clear();
            gdi::invalidate(a.settings.hwnd);
        }
    });
}

// ------------------------------------------------------------------------------------------------------- start at sign-in

/// Asks whether Hull starts at sign-in, off the UI thread, and shows it.
fn ask_sign_in() {
    super::spawn("hull-sign-in", || {
        let on = sign_in::enabled();
        super::ui_call(move || {
            with(|s| s.sign_in = on);
        });
    });
}

fn set_sign_in(on: bool) {
    // Shown at once, and put right by what came of it.
    with(|s| s.sign_in = on);
    super::spawn("hull-sign-in", move || {
        if let Err(e) = sign_in::set(on) {
            super::ui_call(move || super::island::hint(icon::WARN, e));
        }
        ask_sign_in();
    });
}

// --------------------------------------------------------------------------------------------------------------- changes

/// Changes the settings, applies them, and remembers the change for Undo.
pub fn apply(f: impl FnOnce(&mut Config)) {
    apply_from(Config::clone(&config::get()), f);
}

/// The same, for a change that began when the settings were `before` (a slider was dragged meanwhile).
fn apply_from(before: Config, f: impl FnOnce(&mut Config)) {
    let c = config::update(f);
    if c != before {
        CHANGES.with(|v| {
            let mut v = v.borrow_mut();
            if v.len() == 50 {
                v.remove(0);
            }
            v.push((before, c.clone()));
        });
    }
    super::apply_config(&c, false);
}

fn can_undo() -> bool {
    CHANGES.with(|c| !c.borrow().is_empty())
}

fn undo() {
    let Some((before, after)) = CHANGES.with(|c| c.borrow_mut().pop()) else { return };
    let c = config::update(|c| *c = c.take_back(&before, &after));
    super::apply_config(&c, false);
    with(|s| {
        if let Some(k) = s.picking {
            s.hsv = colour::follow(s.hsv, model::colour_value(&c, k));
        }
    });
}

fn act(c: Ctl) {
    if !matches!(c, Ctl::Field(_) | Ctl::FontPick(_) | Ctl::FontList | Ctl::Search) {
        commit_field();
    }
    if !matches!(c, Ctl::Key(_)) {
        stop_recording();
    }
    // Anything else takes the question back.
    let asked = with(|s| std::mem::take(&mut s.ask_delete)).unwrap_or(false);
    match c {
        Ctl::Section(i) => go(i, None),
        Ctl::Go(i, dock) => go(i, dock),
        Ctl::Close => close(),
        Ctl::Search => edit_start("search", with(|s| s.query.clone()).unwrap_or_default()),
        Ctl::SearchClear => {
            with(|s| (s.query, s.scroll, s.editing) = (String::new(), 0.0, None));
        }
        Ctl::Undo => undo(),
        Ctl::Restart => restart(&["settings"]),
        Ctl::ResetPage => {
            let page = with(|s| s.page).unwrap_or(0);
            apply(|c| {
                config::reset_page(c, PAGES[page].0);
            });
        }
        Ctl::Reset(What::Key(i)) => {
            // Its shortcuts come back to it from whatever has them now.
            let cmd = &COMMANDS[i];
            let chords: Vec<u32> = cmd.keys.iter().filter_map(|k| commands::parse_chord(k)).collect();
            apply(|c| {
                commands::set_keys(c, cmd.id, chords);
            });
        }
        Ctl::Reset(w) => {
            apply(|c| model::reset(c, w));
            if let What::Setting(k) = w {
                let now = model::colour_value(&config::get(), k);
                with(|s| {
                    if s.picking == Some(k) {
                        s.hsv = colour::follow(s.hsv, now);
                    }
                });
            }
        }
        // Handled as they are dragged.
        Ctl::Slider(_) | Ctl::Sv(_) | Ctl::Hue(_) => {}
        Ctl::Info(_) | Ctl::FontList => {}
        Ctl::Toggle("cli_path") => {
            let on = !crate::cli::on_path();
            if let Err(e) = crate::cli::set_on_path(on) {
                super::island::hint(icon::WARN, e);
            }
            refresh();
        }
        Ctl::Toggle("sign_in") => {
            set_sign_in(!with(|s| s.sign_in).unwrap_or(false));
        }
        Ctl::Toggle(key) => apply(|c| model::flip(c, key)),
        Ctl::Seg(key, i) => {
            if model::seg_value(&config::get(), key) != i {
                apply(|c| model::set_seg(c, key, i));
            }
            // Picture asks for one when none is chosen yet.
            if key == "start_button" && i == 3 && config::get().start_image.is_empty() {
                choose_image();
            }
        }
        Ctl::Host(item, h) => {
            // Already on that one: where it is there stays.
            if model::host_of(config::get().zone_of(item)) != h {
                apply(|c| c.set_zone(item, model::host_zone(item, h)));
            }
        }
        Ctl::Spot(item, i) => {
            let now = config::get().zone_of(item);
            let to = model::spots_for(now).1.get(i).copied();
            if to.is_some() && to != now {
                apply(|c| c.set_zone(item, to));
            }
        }
        Ctl::Tray(i, j) => {
            let Some(p) = with(|s| s.tray_programs.get(i).cloned()).flatten() else { return };
            apply(|c| {
                c.tray_show.retain(|x| *x != p);
                c.tray_hide.retain(|x| *x != p);
                match j {
                    1 => c.tray_show.push(p),
                    2 => c.tray_hide.push(p),
                    _ => {}
                }
            });
        }
        Ctl::Look(i) => apply(|c| looks::apply(c, &LOOKS[i])),
        Ctl::Colour(key) => {
            let now = colour::to_hsv(model::colour_value(&config::get(), key));
            with(|s| {
                s.picking = if s.picking == Some(key) { None } else { Some(key) };
                s.hsv = now;
            });
        }
        Ctl::Preset(key, i) => {
            let Some(v) = presets(key).get(i).copied() else { return };
            apply(|c| match v {
                Some(v) => model::set_colour(c, key, v),
                None => c.icon_color = None,
            });
            let now = colour::to_hsv(model::colour_value(&config::get(), key));
            with(|s| s.hsv = now);
        }
        Ctl::Backdrop(i) => {
            apply(|c| (c.background, c.foreground) = (BACKDROPS[i].1, BACKDROPS[i].2));
            let c = config::get();
            with(|s| {
                if let Some(k) = s.picking {
                    s.hsv = colour::to_hsv(model::colour_value(&c, k));
                }
            });
        }
        Ctl::Field(key) => {
            let already = with(|s| {
                s.whole = false;
                s.editing.as_ref().is_some_and(|e| e.0 == key)
            })
            .unwrap_or(false);
            if !already {
                commit_field();
                edit_start(key, model::field_value(&config::get(), key));
            }
        }
        Ctl::Fonts(key) => {
            let now = model::field_value(&config::get(), key);
            edit_start("fonts", String::new());
            with(|s| {
                // Opens at the one in use.
                let sel = fonts_for(&s.fonts, "").iter().position(|f| f.is_some_and(|i| s.fonts[i].eq_ignore_ascii_case(&now))).unwrap_or(0);
                s.list = Some(FontList { key, sel, scroll: 0.0, follow: true });
            });
        }
        Ctl::FontPick(n) => {
            let found = with(|s| {
                let l = s.list.take()?;
                let typed = s.editing.take().map(|e| e.1).unwrap_or_default();
                let f = *fonts_for(&s.fonts, &typed).get(n)?;
                Some((l.key, f.map(|i| s.fonts[i].clone()).unwrap_or_default()))
            })
            .flatten();
            if let Some((key, f)) = found.filter(|(k, f)| model::field_value(&config::get(), k) != *f) {
                apply(|c| {
                    model::set_field(c, key, &f);
                });
            }
        }
        Ctl::Pick(key) => pick_menu(key),
        Ctl::Key(i) => {
            let id = COMMANDS[i].id;
            let again = with(|s| {
                let again = s.recording == Some(id);
                s.recording = (!again).then_some(id);
                s.key_note = None;
                again
            })
            .unwrap_or(true);
            crate::sys::keys::record(!again);
        }
        Ctl::Unpin(i) => apply(|c| {
            if i < c.dock_pinned.len() {
                c.dock_pinned.remove(i);
            }
        }),
        Ctl::ItemSize(id, i) => {
            if let Some(s) = config::sizes_offered(id).get(i).copied() {
                apply(|c| c.set_item_size(id, s));
            }
        }
        Ctl::Uncalendar(i) => apply(|c| {
            if i < c.calendars.len() {
                c.calendars.remove(i);
            }
        }),
        Ctl::Strip(dock) => {
            with(|s| (s.dock, s.selected) = (dock, None));
        }
        Ctl::Part(dock) => {
            with(|s| {
                if s.dock != dock {
                    (s.dock, s.selected) = (dock, None);
                }
            });
        }
        Ctl::Item(id) => {
            let on_dock = config::get().zone_of(id).is_some_and(|z| z > 2);
            with(|s| {
                s.selected = if s.selected == Some(id) { None } else { Some(id) };
                s.dock = on_dock;
            });
        }
        Ctl::Start => {
            with(|s| (s.dock, s.selected, s.jump) = (true, None, Some("Start button")));
        }
        Ctl::Apps => {
            with(|s| (s.dock, s.selected, s.jump) = (true, None, Some("Apps")));
        }
        Ctl::Add(id) => {
            let dock = with(|s| s.dock).unwrap_or(true);
            apply(|c| c.set_zone(id, model::host_zone(id, if dock { 2 } else { 1 })));
            with(|s| (s.selected, s.dock) = (Some(id), dock));
        }
        Ctl::More => {
            with(|s| s.more = !s.more);
        }
        Ctl::Control(i) => {
            let id = CONTROLS[i].id;
            apply(|c| {
                if c.controls.iter().any(|e| config::entry_id(e) == id) {
                    c.controls.retain(|e| config::entry_id(e) != id);
                } else {
                    c.controls.push(id.into());
                }
                config::tidy_pages(&mut c.controls);
            });
        }
        Ctl::Slot(i) => control_menu(i),
        Ctl::Button("show_apps") => apply(|c| c.dock_apps = true),
        Ctl::Button("win_keys_on") => apply(|c| c.take_win_keys = true),
        Ctl::Button("choose_image") => choose_image(),
        Ctl::Button("taskbar_pins") => taskbar_pins(),
        Ctl::Button("restart") => restart(&["settings"]),
        Ctl::Button("quit") => super::quit(),
        Ctl::Button("welcome") => super::welcome::show(),
        Ctl::Update | Ctl::Button("update") => super::update::press(),
        Ctl::Button("delete_copies") if asked => super::clipboard::delete_all(),
        Ctl::Button("delete_copies") => {
            with(|s| s.ask_delete = true);
        }
        Ctl::Button(k @ ("open_config" | "open_folder")) => {
            if !config::path().exists() {
                config::update(|_| {});
            }
            if k == "open_config" {
                let _ = std::process::Command::new("notepad.exe").arg(config::path()).spawn();
            } else if let Some(dir) = config::path().parent() {
                let _ = crate::sys::apps::shell_execute(&dir.to_string_lossy(), None);
            }
        }
        Ctl::Button("transparency") => super::opening::uri("ms-settings:colors"),
        Ctl::Forget(i) => {
            if let Some(a) = with(|s| s.accounts.get(i).cloned()).flatten() {
                forget(a);
            }
        }
        Ctl::Found(i, first) => {
            if let Some(p) = with(|s| s.places.get(i).cloned()).flatten() {
                found(p, first);
            }
        }
        Ctl::Back(i) => {
            config::update(|c| {
                if i < c.limits_off.len() {
                    c.limits_off.remove(i);
                }
            });
            super::extras::ask_limits();
        }
        Ctl::Button("limit_folder") => choose_folder(),
        Ctl::Button("limit_own") => match limits::make_own() {
            Ok(p) => {
                super::opening::program("notepad.exe".into(), format!("\"{}\"", p.display()));
                super::extras::ask_limits();
            }
            Err(e) => super::island::hint(icon::WARN, format!("The file could not be made ({e})")),
        },
        Ctl::Button("edit_controls") => super::quick::edit_controls(),
        Ctl::Button(_) => {}
    }
}

/// A control's sizes, and hiding it, from a menu under it.
fn control_menu(i: usize) {
    let Some((x, y)) = below(Ctl::Slot(i)) else { return };
    let k = &CONTROLS[i];
    let c = config::get();
    let Some((_, now)) = c.controls.iter().find(|e| config::entry_id(e) == k.id).and_then(|e| config::control_entry(e)) else { return };
    let mut e = Vec::new();
    if k.sizes.len() > 1 {
        e = super::quick::size_entries(k, now);
        e.push(Entry::Sep);
    }
    e.push(Entry::item(1, icon::MINUS, "Hide"));
    let pick = move |id: u32| if id == 1 { act(Ctl::Control(i)) } else { apply(|c| super::quick::resize(c, CONTROLS[i].id, id)) };
    menu::open((k.label.into(), String::new(), Some(menu::Mark::Icon(super::topbar::icon_of(k.id)))), e, menu::At::Point(x, y), pick, || {});
}

/// The screen's point just under something on the page.
fn below(what: Ctl) -> Option<(i32, i32)> {
    with_app(|a| {
        let st = &a.settings;
        let r = st.s.hits.iter().find(|h| h.1 == what).map(|h| h.0)?;
        let (at, cut) = (st.corner(), st.s.cut());
        Some((at.0 + st.surf.px(r.x - cut), at.1 + st.surf.px(r.bottom() + 4.0 - cut)))
    })
    .flatten()
}

/// What a gesture opens, from a menu under its button.
fn pick_menu(key: &'static str) {
    let Some((x, y)) = below(Ctl::Pick(key)) else { return };
    let now = model::pick_value(&config::get(), key);
    let e = GESTURES.iter().enumerate().map(|(i, g)| Entry::choice(i as u32 + 1, commands::find(g.0).map(|c| c.icon).unwrap_or(icon::CLOSE), g.1, g.0 == now)).collect();
    let swipe = config::SWIPES.iter().find(|s| s.key == key);
    let title = swipe.map(|s| s.label).unwrap_or(if key == "three_click" { "Three-finger tap" } else { "Four-finger tap" });
    let pick = move |id: u32| {
        let v = GESTURES[(id as usize).saturating_sub(1).min(GESTURES.len() - 1)].0.to_string();
        apply(|c| *model::pick_mut(c, key) = v);
    };
    menu::open((title.into(), if swipe.is_some() { "A swipe" } else { "A press or a tap" }.into(), None), e, menu::At::Point(x, y), pick, || {});
}

// --------------------------------------------------------------------------------------------------------------- dragging

/// The pointer at `x`, `y` (DIPs) on a slider or in a colour's picker: its value, shown at once and saved when the button
/// comes up.
fn slide(ctl: Ctl, x: f32, y: f32, save: bool) {
    let Some(r) = with(|s| s.hits.iter().chain(&s.stops).find(|h| h.1 == ctl).map(|h| h.0)).flatten() else { return };
    let (u, v) = (((x - r.x) / r.w).clamp(0.0, 1.0), ((y - r.y) / r.h).clamp(0.0, 1.0));
    let mut c = Config::clone(&config::get());
    match ctl {
        // Snapped to fives, so it is easy to land on a value again.
        Ctl::Slider(key) => model::set_slider(&mut c, key, ((u * 20.0).round() * 5.0) as u32),
        Ctl::Sv(key) | Ctl::Hue(key) => {
            let hsv = with(|s| {
                s.hsv = if matches!(ctl, Ctl::Sv(_)) { (s.hsv.0, u, 1.0 - v) } else { ((u * 360.0).min(359.9), s.hsv.1, s.hsv.2) };
                s.hsv
            })
            .unwrap_or_default();
            model::set_colour(&mut c, key, colour::from_hsv(hsv));
        }
        _ => return,
    }
    if save {
        let before = with(|s| s.before.take()).flatten().unwrap_or_else(|| Config::clone(&config::get()));
        apply_from(before, |now| *now = c);
    } else if c != *config::get() {
        with(|s| {
            if s.before.is_none() {
                s.before = Some(Config::clone(&config::get()));
            }
        });
        config::preview(&c);
    }
}

/// Lets the dragged item go: into the nearest place on the dock or the top bar; taken away when it came from there and is
/// let go elsewhere in the picture.
fn let_go(d: Drag) {
    if d.control {
        if let Some(to) = with(|s| board::drop_at(&s.boards, d.at.0, d.at.1)).flatten() {
            apply(|c| board::place(c, d.item, to));
        }
        return;
    }
    let Some((gap, inside)) = with(|s| s.pic.as_ref().map(|p| (p.drop_at(d.at.0, d.at.1), p.frame.contains(d.at.0, d.at.1)))).flatten() else { return };
    match gap {
        Some(g) => {
            apply(|c| picture::place(c, d.item, g));
            with(|s| (s.selected, s.dock) = (Some(d.item), g.zone > 2));
        }
        None if inside && !d.added => apply(|c| c.place_item(d.item, None)),
        None => {}
    }
}

/// The edges Hull resizes the window by. In a place it was given they are Windows' (see `frame_part`).
fn grip(s: &State, x: f32, y: f32) -> (i32, i32) {
    if s.given.is_some() { (0, 0) } else { edges(s, x, y) }
}

/// Which edges of the window `(x, y)` (DIPs) is on: -1 left or top, 1 right or bottom, 0 neither.
fn edges(s: &State, x: f32, y: f32) -> (i32, i32) {
    let w = R::new(M, M, s.drawn.0, s.drawn.1);
    if !w.inset(-GRIP).contains(x, y) {
        return (0, 0);
    }
    let one = |v: f32, lo: f32, hi: f32, near: f32| if v < lo + near { -1 } else if v > hi - near { 1 } else { 0 };
    let on = (one(x, w.x, w.right(), 4.0), one(y, w.y, w.bottom(), 4.0));
    // Near a corner it is both.
    if on != (0, 0) { (one(x, w.x, w.right(), 14.0), one(y, w.y, w.bottom(), 14.0)) } else { on }
}

fn pointer() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// The window follows the edge that is dragged.
fn resize_to(z: Sizing) {
    let at = pointer();
    with_app(|a| {
        let most = room(&a.settings);
        let st = &mut a.settings;
        let k = st.surf.scale;
        let (dx, dy) = ((at.0 - z.from.0) as f32 / k, (at.1 - z.from.1) as f32 / k);
        let size = fit((z.size.0 + dx * z.edges.0 as f32, z.size.1 + dy * z.edges.1 as f32), most);
        // The other edge stays where it is.
        let keep = |edge: i32, from: i32, was: f32, now: f32| if edge < 0 { from + st.surf.px(was) - st.surf.px(now) } else { from };
        st.s.origin = (keep(z.edges.0, z.origin.0, z.size.0, size.0), keep(z.edges.1, z.origin.1, z.size.1, size.1));
        st.s.size = size;
        gdi::invalidate(st.hwnd);
    });
}

// ---------------------------------------------------------------------------------------------------------------- typing

/// What Ctrl+C (the character 0x03) or Ctrl+X (0x18) takes from a field holding `value`: the text for the clipboard, and
/// whether it leaves the field. `whole`: all of it is selected, the only selection these fields have.
fn taken(ch: u32, value: &str, whole: bool) -> Option<(&str, bool)> {
    let cut = ch == 0x18;
    (!value.is_empty() && (whole || !cut)).then_some((value, cut))
}

/// Starts typing into a field, all of it selected.
fn edit_start(key: &'static str, v: String) {
    with(|s| {
        s.whole = !v.is_empty();
        s.editing = Some((key, v));
    });
}

fn editing() -> Option<&'static str> {
    with_app(|a| a.settings.s.editing.as_ref().map(|e| e.0)).flatten()
}

/// Changes what is typed. What is searched for is looked up as it is typed.
fn edit(f: impl FnOnce(&mut String)) {
    with(|s| {
        let whole = std::mem::take(&mut s.whole);
        if let Some((key, v)) = s.editing.as_mut() {
            if whole {
                v.clear();
            }
            f(v);
            if *key == "search" {
                (s.query, s.scroll) = (v.trim_start().to_string(), 0.0);
            }
            if let Some(l) = &mut s.list {
                (l.sel, l.scroll) = (0, 0.0);
            }
        }
    });
}

/// Applies the field being typed into (a colour that is none is dropped) and stops editing.
fn commit_field() {
    let Some((key, v)) = with_app(|a| {
        a.settings.s.list = None;
        a.settings.s.editing.take()
    })
    .flatten() else { return };
    refresh();
    let now = config::get();
    match key {
        // Looked up first: only a place that is found is kept.
        "weather_place" => {
            if v.trim() != now.weather_place {
                super::extras::set_place(&v);
            }
            return;
        }
        "calendar_add" => {
            let v = v.trim().trim_matches('"').replace("webcal://", "https://");
            let known = v.starts_with("https://") || std::path::Path::new(&v).is_file();
            if !known {
                if !v.is_empty() {
                    super::island::hint(icon::WARN, "That is neither an https address nor a file");
                }
            } else if !now.calendars.contains(&v) {
                apply(|c| c.calendars.push(v));
            }
            return;
        }
        _ => {}
    }
    let mut c = Config::clone(&now);
    // The search keeps what it found.
    if key != "search" && model::set_field(&mut c, key, &v) && model::field_value(&now, key) != model::field_value(&c, key) {
        let at = model::colour_value(&c, key);
        apply(|cfg| *cfg = c);
        with(|s| {
            if s.picking == Some(key) {
                s.hsv = colour::follow(s.hsv, at);
            }
        });
    }
}

/// The installed fonts (by index) that what is typed finds, those that begin with it first. With nothing typed, all of
/// them, after the one Hull comes with (None).
fn fonts_for(fonts: &[String], typed: &str) -> Vec<Option<usize>> {
    let q = typed.trim().to_lowercase();
    if q.is_empty() {
        return std::iter::once(None).chain((0..fonts.len()).map(Some)).collect();
    }
    let (begins, rest): (Vec<_>, Vec<_>) = fonts.iter().enumerate().filter(|f| f.1.to_lowercase().contains(&q)).partition(|f| f.1.to_lowercase().starts_with(&q));
    begins.into_iter().chain(rest).map(|f| Some(f.0)).collect()
}

/// The keys go to another line of the list of fonts.
fn font_step(d: i32) {
    with(|s| {
        let typed = s.editing.as_ref().map(|e| e.1.as_str()).unwrap_or("");
        let n = fonts_for(&s.fonts, typed).len() as i32;
        if let Some(l) = s.list.as_mut().filter(|_| n > 0) {
            (l.sel, l.follow) = ((l.sel as i32 + d).clamp(0, n - 1) as usize, true);
        }
    });
}

/// Enter in a field.
fn enter() {
    match editing() {
        Some("search") => {
            commit_field();
            first_stop();
        }
        Some("fonts") => {
            let n = with(|s| s.list.as_ref().map(|l| l.sel)).flatten().unwrap_or(0);
            act(Ctl::FontPick(n));
        }
        _ => commit_field(),
    }
}

/// Changes something about the settings of Claude Code or Antigravity away from the window, and says how it went.
fn with_theirs(done: &'static str, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    super::spawn("hull-limits-change", move || {
        let r = f();
        super::ui_call(move || {
            match r {
                Ok(()) => super::island::hint(icon::CHECK, done),
                Err(e) => super::island::hint(icon::WARN, e),
            }
            super::extras::limits_changed();
        });
    });
}

/// Takes an account away. The files of other programs stay: they are only not read any more.
fn forget(a: limits::Account) {
    if limits::is_claude(&a.id) || limits::is_antigravity(&a.id) {
        let c = config::get().limits_choice();
        return with_theirs("Removed", move || limits::forget_written(&a, &c));
    }
    forget_place(&a.id);
}

/// A chosen folder, Codex in its usual one, or a file.
fn forget_place(id: &str) {
    config::update(|c| {
        let n = c.limit_folders.len();
        c.limit_folders.retain(|f| f != id);
        if c.limit_folders.len() == n && !c.limits_off.iter().any(|o| o == id) {
            c.limits_off.push(id.into());
        }
    });
    super::extras::ask_limits();
}

/// The buttons of a program that was found: connect or add it, or let go of one that said nothing yet; and for one with a
/// status line of its own, copy Hull's and open the file it goes into.
fn found(p: limits::Place, first: bool) {
    use limits::{Link, Tool};
    match (p.tool, p.link) {
        (Tool::Claude | Tool::Antigravity, Link::Can) => {
            let done = if p.tool == Tool::Claude { "Connected. Ask Claude Code something in a terminal" } else { "Connected. Ask agy something in a terminal" };
            with_theirs(done, move || {
                crate::cli::refresh_launcher();
                limits::connect(&p.folder, p.tool)
            })
        }
        (Tool::Claude | Tool::Antigravity, Link::Ours) => with_theirs("Disconnected", move || limits::disconnect(&p.folder, p.tool)),
        (Tool::Claude | Tool::Antigravity, _) if first => {
            let hwnd = with_app(|a| a.settings.hwnd).unwrap_or_default();
            let ok = crate::sys::clip::write(hwnd, &limits::status_line(p.tool));
            super::island::hint(icon::CLIPBOARD, if ok { "Copied. Put it where statusLine is now" } else { "Another program holds the clipboard" });
        }
        (Tool::Claude | Tool::Antigravity, _) => super::opening::program("notepad.exe".into(), format!("\"{}\"", limits::settings_file(&p.folder).display())),
        (Tool::Codex, Link::Ours) => forget_place(&p.id()),
        (Tool::Codex, _) => {
            let id = p.id();
            config::update(|c| {
                c.limits_off.retain(|o| *o != id);
                if !p.usual && !c.limit_folders.contains(&id) {
                    c.limit_folders.push(id);
                }
            });
            super::extras::ask_limits();
        }
    }
}

/// A dialog for the folder of one more account.
fn choose_folder() {
    let Some(path) = dialog(w!("Folder of Claude Code or Codex"), true) else { return };
    let p = std::path::PathBuf::from(&path);
    if limits::tool_of(&p).is_none() {
        return super::island::hint(icon::WARN, "Neither Claude Code nor Codex has used that folder");
    }
    config::update(|c| {
        c.limits_off.retain(|o| *o != path);
        if !c.limit_folders.contains(&path) {
            c.limit_folders.push(path);
        }
    });
    super::extras::ask_limits();
}

/// Pins what Windows' own taskbar has pinned and the dock has not, after what is there, and says how many. Read away from
/// the window: the shortcuts are asked of the shell. One step for Undo.
fn taskbar_pins() {
    super::spawn("hull-taskbar-pins", || {
        let found = crate::sys::taskpins::read(&crate::sys::apps::list_apps());
        super::ui_call(move || {
            let new = super::pins::not_yet(&config::get().dock_pinned, found);
            let n = new.len();
            if n > 0 {
                apply(|c| c.dock_pinned.extend(new));
            }
            super::island::hint(icon::CHECK, super::pins::said_of_added(n));
        });
    });
}

/// A file dialog for the start-button picture.
fn choose_image() {
    let Some(path) = dialog(w!("Start button image"), false) else { return };
    apply(|c| {
        c.start_image = path;
        c.start_button = "image".into();
    });
}

/// Windows' own dialog for a picture, or for a folder.
fn dialog(title: windows::core::PCWSTR, folder: bool) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_FORCESHOWHIDDEN, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    let owner = with_app(|a| a.settings.hwnd).unwrap_or_default();
    unsafe {
        let d = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folder {
            // The folders in question begin with a dot, and are hidden on some PCs.
            let _ = d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_FORCESHOWHIDDEN);
        } else {
            let filters = [COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: w!("*.png;*.jpg;*.jpeg;*.ico;*.bmp;*.gif") }];
            let _ = d.SetFileTypes(&filters);
        }
        let _ = d.SetTitle(title);
        d.Show(Some(owner)).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = util::pwstr_to_string(p);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        Some(s)
    }
}

/// Stops waiting for a shortcut.
fn stop_recording() {
    crate::sys::keys::record(false);
    with_app(|a| {
        if a.settings.s.recording.take().is_some() {
            gdi::invalidate(a.settings.hwnd);
        }
        a.settings.s.key_note = None;
    });
}

/// The keys pressed while a shortcut was awaited (from the keyboard layer, or this window when that is off).
pub fn recorded(chord: u32) {
    let Some(id) = with_app(|a| a.settings.s.recording).flatten() else { return };
    let note = |id: &'static str, t: String| {
        with(|s| s.key_note = Some((id, t)));
    };
    // Esc leaves it as it was, Backspace takes it away.
    if chord == 0x1B {
        return stop_recording();
    }
    let chords = if chord == 0x08 || chord == 0x2E {
        Vec::new()
    } else if let Some(why) = commands::refuse(chord) {
        // Said where it listens, and it listens on.
        return note(id, why.into());
    } else {
        vec![chord]
    };
    stop_recording();
    let mut lost = Vec::new();
    apply(|c| lost = commands::set_keys(c, id, chords));
    if let Some(l) = lost.first() {
        note(l, format!("{} went to {}", commands::chord_name(chord), commands::find(id).map(|c| c.label).unwrap_or("")));
    }
}

/// Starts a new Hull with the saved settings once this one has stopped, then stops this one. `args`: what it starts with
/// ("settings" to open this window again).
pub fn restart(args: &[&str]) {
    let exe = std::env::current_exe().unwrap_or_default();
    let pid = std::process::id().to_string();
    if std::process::Command::new(exe).args(if args.is_empty() { &["--shell"] } else { args }).args(["--wait-pid", &pid]).spawn().is_ok() {
        let tb = with_app(|a| a.taskbar.hwnd).unwrap_or_default();
        unsafe {
            let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

// -------------------------------------------------------------------------------------------------------------- keyboard

/// The choice beside `c` in its group (`d`: -1 or 1).
fn beside(c: Ctl, d: i32) -> Option<Ctl> {
    let to = |i: usize| i.checked_add_signed(d as isize);
    Some(match c {
        Ctl::Seg(k, i) => Ctl::Seg(k, to(i)?),
        Ctl::Host(k, i) => Ctl::Host(k, to(i)?),
        Ctl::Spot(k, i) => Ctl::Spot(k, to(i)?),
        Ctl::ItemSize(k, i) => Ctl::ItemSize(k, to(i)?),
        Ctl::Tray(k, i) => Ctl::Tray(k, to(i)?),
        Ctl::Part(_) => Ctl::Part(d < 0),
        _ => return None,
    })
}

/// The stop nearest to `from` above (-1) or below (1) it. Pure.
fn nearest_row(stops: &[(R, Ctl)], from: R, d: f32) -> Option<Ctl> {
    let gap = |r: &R| (r.cy() - from.cy()) * d;
    stops
        .iter()
        .filter(|(r, _)| gap(r) > from.h.min(r.h) / 2.0)
        // The nearest row first; in it, the nearest across.
        .min_by(|a, b| (gap(&a.0) * 3.0 + (a.0.cx() - from.cx()).abs()).total_cmp(&(gap(&b.0) * 3.0 + (b.0.cx() - from.cx()).abs())))
        .map(|s| s.1)
}

/// Gives a control the keyboard, and scrolls to it.
fn focus(c: Ctl) {
    with(|s| {
        (s.focus, s.help) = (Some(c), false);
        let Some((r, _)) = s.stops.iter().find(|x| x.1 == c) else { return };
        if r.x >= s.view.x && !matches!(c, Ctl::Close | Ctl::Undo | Ctl::ResetPage | Ctl::Restart | Ctl::Update) {
            // From where the page was when the control was drawn.
            if r.y < s.view.y + 30.0 {
                s.scroll = s.glide.value() - (s.view.y + 30.0 - r.y);
            } else if r.bottom() > s.view.bottom() - 24.0 {
                s.scroll = s.glide.value() + r.bottom() - s.view.bottom() + 24.0;
            }
        }
    });
}

/// The first control of the page.
fn first_stop() {
    // Drawn with what was found, so its controls are known.
    with_app(view::render);
    if let Some(c) = with(|s| s.stops.iter().find(|x| x.0.y >= s.view.y - 1.0 && x.0.x > s.view.x).map(|x| x.1)).flatten() {
        focus(c);
    }
}

/// A key while nothing is typed into. True when it was for this window.
fn key(vk: u32) -> bool {
    let held = |k: i32| unsafe { GetKeyState(k) } < 0;
    let (ctrl, shift) = (held(0x11), held(0x10));
    let (stops, now) = with(|s| (s.stops.clone(), s.focus)).unwrap_or_default();
    let i = now.and_then(|f| stops.iter().position(|s| s.1 == f));
    match vk {
        // Ctrl+F, Ctrl+Z, Ctrl+Tab (the next page), Ctrl+1 to 9.
        0x46 if ctrl => act(Ctl::Search),
        0x5A if ctrl => undo(),
        0x09 if ctrl => {
            let p = with(|s| s.page).unwrap_or(0);
            let n = PAGES.len();
            go(if shift { (p + n - 1) % n } else { (p + 1) % n }, None);
        }
        0x31..=0x39 if ctrl => go((vk - 0x31) as usize, None),
        0x1B => {
            if with(|s| s.drag.take().is_some()).unwrap_or(false) {
                return true;
            }
            if with(|s| !s.query.is_empty()).unwrap_or(false) { act(Ctl::SearchClear) } else { close() }
        }
        0x09 if !stops.is_empty() => {
            let n = stops.len();
            let to = match i {
                Some(i) if shift => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
                None => 0,
            };
            focus(stops[to].1);
        }
        0x26 | 0x28 => match i {
            Some(i) => {
                // The sidebar and the page each keep to themselves; Tab and the left and right arrows go between them.
                let from = stops[i].0;
                let edge = with(|s| s.view.x).unwrap_or(0.0);
                let side: Vec<_> = stops.iter().filter(|s| (s.0.x < edge) == (from.x < edge)).copied().collect();
                if let Some(c) = nearest_row(&side, from, if vk == 0x26 { -1.0 } else { 1.0 }) {
                    focus(c);
                }
            }
            None => first_stop(),
        },
        0x25 | 0x27 => {
            let d = if vk == 0x25 { -1 } else { 1 };
            let Some(f) = now else { return false };
            match f {
                Ctl::Slider(k) => {
                    let v = model::slider_value(&config::get(), k).saturating_add_signed(d * 5).min(100);
                    apply(|c| model::set_slider(c, k, v));
                }
                // Moves it along, and on into the next part.
                Ctl::Item(id) if ctrl => {
                    apply(|c| move_along(c, id, d));
                }
                Ctl::Slot(i) if ctrl => apply(|c| board::step(c, CONTROLS[i].id, d)),
                _ => match beside(f, d) {
                    // Only a choice there is.
                    Some(to) if with(|s| s.hits.iter().any(|h| h.1 == to)).unwrap_or(false) => {
                        act(to);
                        focus(to);
                    }
                    Some(_) => {}
                    None => {
                        if let Some(i) = i {
                            let n = stops.len() as i32;
                            focus(stops[(i as i32 + d).rem_euclid(n) as usize].1);
                        }
                    }
                },
            }
        }
        0x0D | 0x20 => {
            let Some(f) = now else { return false };
            with(|s| s.swallow = true);
            act(f);
        }
        // Delete puts the setting back; an item in the picture is taken away.
        0x2E => match now {
            Some(Ctl::Item(id)) => apply(|c| c.place_item(id, None)),
            Some(Ctl::Slot(i)) => act(Ctl::Control(i)),
            Some(Ctl::Unpin(i)) => act(Ctl::Unpin(i)),
            Some(Ctl::Uncalendar(i)) => act(Ctl::Uncalendar(i)),
            Some(Ctl::Button(_)) | None => return false,
            Some(c) => match what_of(c) {
                Some(w) => act(Ctl::Reset(w)),
                None => return false,
            },
        },
        // F1: what the "i" says, without the pointer.
        0x70 => {
            with(|s| s.help = !s.help);
        }
        _ => return false,
    }
    true
}

/// The row a control is on.
fn what_of(c: Ctl) -> Option<What> {
    Some(match c {
        Ctl::Toggle(k) | Ctl::Seg(k, _) | Ctl::Slider(k) | Ctl::Colour(k) | Ctl::Field(k) | Ctl::Fonts(k) | Ctl::Pick(k) | Ctl::Button(k) => What::Setting(k),
        Ctl::Host(k, _) | Ctl::Spot(k, _) => What::Item(k),
        Ctl::Key(i) => What::Key(i),
        _ => return None,
    })
}

/// An item one place along: over its neighbour, or into the part beside (of the bar, or of the dock). Pure.
fn move_along(c: &mut Config, id: &str, d: i32) {
    let Some(z) = c.zone_of(id) else { return };
    let i = c.zone(z).iter().position(|x| x == id).unwrap_or(0);
    let order: &[usize] = if z < 3 { &[0, 1, 2] } else { &[5, 3, 4, 6] };
    if d < 0 && i > 0 {
        c.place_item(id, Some((z, i - 1)));
    } else if d > 0 && i + 1 < c.zone(z).len() {
        c.place_item(id, Some((z, i + 1)));
    } else if let Some(to) = order.iter().position(|x| *x == z).and_then(|p| p.checked_add_signed(d as isize)).and_then(|p| order.get(p)) {
        c.place_item(id, Some((*to, if d < 0 { usize::MAX } else { 0 })));
    }
}

// ---------------------------------------------------------------------------------------------------------------- window

fn hit_at(x: f32, y: f32) -> Option<Ctl> {
    with_app(|a| a.settings.s.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, c)| *c)).flatten()
}

fn dip(lparam: LPARAM) -> (f32, f32) {
    let (x, y) = util::lparam_point(lparam);
    with_app(|a| a.settings.spot(x, y)).unwrap_or_default()
}

fn press(hwnd: HWND, x: f32, y: f32) {
    unsafe {
        SetCapture(hwnd);
    }
    let sizing = with(|s| {
        let e = grip(s, x, y);
        s.focus = None;
        if e != (0, 0) {
            s.sizing = Some(Sizing { edges: e, from: pointer(), origin: s.origin, size: s.size });
        }
        e != (0, 0)
    })
    .unwrap_or(false);
    if sizing {
        return;
    }
    let h = hit_at(x, y);
    // What opened the list of fonts closes it too.
    let open = with(|s| s.list.as_ref().map(|l| l.key)).flatten();
    let closes = matches!(h, Some(Ctl::Fonts(k)) if open == Some(k));
    with(|s| s.pressed = h.filter(|_| !closes));
    if !matches!(h, Some(Ctl::Field(_) | Ctl::FontPick(_) | Ctl::FontList | Ctl::Search | Ctl::SearchClear)) {
        commit_field();
    }
    match h {
        Some(c @ (Ctl::Slider(_) | Ctl::Sv(_) | Ctl::Hue(_))) => slide(c, x, y, false),
        Some(Ctl::Item(item) | Ctl::Add(item)) => {
            let added = matches!(h, Some(Ctl::Add(_)));
            with(|s| s.drag = Some(Drag { item, control: false, from: (x, y), at: (x, y), on: false, added }));
        }
        Some(Ctl::Slot(i) | Ctl::Control(i)) => {
            with(|s| s.drag = Some(Drag { item: CONTROLS[i].id, control: true, from: (x, y), at: (x, y), on: false, added: false }));
        }
        _ => {}
    }
}

fn release(x: f32, y: f32) {
    let (sizing, pressed, drag, size) = with(|s| (s.sizing.take(), s.pressed.take(), s.drag.take(), s.size)).unwrap_or((None, None, None, SMALLEST));
    if let Some(c @ (Ctl::Slider(_) | Ctl::Sv(_) | Ctl::Hue(_))) = pressed {
        slide(c, x, y, true);
    }
    // After that: it ends whatever is still dragged (`WM_CAPTURECHANGED`).
    unsafe {
        let _ = ReleaseCapture();
    }
    if sizing.is_some() {
        config::update(|c| c.settings_size = (size.0 as u32, size.1 as u32));
        return;
    }
    if let Some(d) = drag.filter(|d| d.on) {
        return let_go(d);
    }
    if let Some(c) = pressed.filter(|c| hit_at(x, y) == Some(*c)) {
        act(c);
    }
}

fn moved(x: f32, y: f32) {
    // A picture is being taken: the real pointer is not part of it.
    if with_app(|a| a.settings.s.still).unwrap_or(false) {
        return;
    }
    enum Do {
        Size(Sizing),
        Slide(Ctl),
        Draw,
        Nothing,
    }
    let h = hit_at(x, y);
    let what = with_app(|a| {
        let s = &mut a.settings.s;
        if let Some(z) = s.sizing {
            return Do::Size(z);
        }
        if let Some(c @ (Ctl::Slider(_) | Ctl::Sv(_) | Ctl::Hue(_))) = s.pressed {
            return Do::Slide(c);
        }
        if let Some(d) = &mut s.drag {
            d.at = (x, y);
            d.on |= (x - d.from.0).hypot(y - d.from.1) > 4.0;
            if d.on {
                s.hover = None;
                return Do::Draw;
            }
        }
        if s.hover != h {
            s.hover = h;
            if let (Some(Ctl::FontPick(n)), Some(l)) = (h, &mut s.list) {
                l.sel = n;
            }
            return Do::Draw;
        }
        Do::Nothing
    });
    match what {
        Some(Do::Size(z)) => resize_to(z),
        Some(Do::Slide(c)) => slide(c, x, y, false),
        Some(Do::Draw) => refresh(),
        _ => {}
    }
}

/// The pointer's shape over the window's edges.
fn edge_cursor() -> Option<windows::core::PCWSTR> {
    let at = pointer();
    with_app(|a| {
        let st = &a.settings;
        let c = st.corner();
        let (x, y) = st.spot(at.0 - c.0, at.1 - c.1);
        match st.s.sizing.map(|z| z.edges).unwrap_or_else(|| grip(&st.s, x, y)) {
            (0, 0) => None,
            (_, 0) => Some(IDC_SIZEWE),
            (0, _) => Some(IDC_SIZENS),
            (a, b) if a == b => Some(IDC_SIZENWSE),
            _ => Some(IDC_SIZENESW),
        }
    })
    .flatten()
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(view::render);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // The header strip (outside any control, and away from the edge) moves the window.
            let mut pt = POINT { x: util::loword(lparam.0 as usize) as i16 as i32, y: util::hiword(lparam.0 as usize) as i16 as i32 };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            }
            let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
            let part = with_app(|a| {
                let (x, y) = a.settings.spot(pt.x, pt.y);
                let s = &a.settings.s;
                // In a place it was given Windows resizes it, with the window beside it.
                if s.given.is_some() && !zoomed {
                    if let Some(part) = place::frame_part(edges(s, x, y)) {
                        return part;
                    }
                }
                let head = R::new(M, M, s.drawn.0, HEAD - 8.0);
                let moves = head.contains(x, y) && grip(s, x, y) == (0, 0) && !s.hits.iter().any(|(r, _)| r.contains(x, y));
                if moves { HTCAPTION } else { HTCLIENT }
            });
            LRESULT(part.unwrap_or(HTCLIENT) as isize)
        }
        WM_SETCURSOR => match edge_cursor() {
            Some(c) => {
                unsafe {
                    SetCursor(LoadCursorW(None, c).ok());
                }
                LRESULT(1)
            }
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        },
        WM_MOVE | WM_SIZE => {
            place::placed(hwnd, msg == WM_SIZE);
            LRESULT(0)
        }
        // Dragged: the snap layouts, as for any other window. The end of it once Windows is done with it.
        WM_ENTERSIZEMOVE => {
            super::window_dragged(hwnd, false);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            place::placed(hwnd, false);
            let h = hwnd.0 as isize;
            super::ui_call(move || super::window_dragged(HWND(h as *mut _), true));
            LRESULT(0)
        }
        WM_NCLBUTTONDOWN if wparam.0 == HTCAPTION as usize && with_app(|a| a.settings.s.given.is_some()) == Some(true) => {
            let (x, y) = util::lparam_point(lparam);
            match place::take_away(hwnd, POINT { x, y }) {
                // On with the drag, from where the pointer is now.
                Some((x, y)) => unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize)) },
                None => LRESULT(0),
            }
        }
        WM_GETMINMAXINFO => {
            place::limits(hwnd, unsafe { &mut *(lparam.0 as *mut MINMAXINFO) });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            place::scaled(hwnd, unsafe { *(lparam.0 as *const RECT) });
            LRESULT(0)
        }
        // The dock or the bar took or gave back its strip: maximized, the window goes along.
        WM_SETTINGCHANGE => {
            if wparam.0 == SPI_SETWORKAREA.0 as usize {
                place::placed(hwnd, false);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // It has a frame only for Windows to resize it by: none is seen, nor drawn.
        WM_NCCALCSIZE | WM_NCPAINT => LRESULT(0),
        WM_NCACTIVATE => LRESULT(1),
        WM_MOUSEWHEEL => {
            let mut delta = util::hiword(wparam.0) as i16 as i32;
            let notch = delta % 120 == 0;
            // A trackpad sends more of these than the window is drawn: all that wait are one step, or the page would go on
            // moving after the fingers.
            let mut m = MSG::default();
            while unsafe { PeekMessageW(&mut m, Some(hwnd), WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_REMOVE) }.as_bool() {
                delta += util::hiword(m.wParam.0) as i16 as i32;
            }
            let d = delta as f32 / 120.0 * 56.0;
            with(|s| {
                match &mut s.list {
                    Some(l) => l.scroll -= d,
                    None => {
                        s.scroll = (s.scroll - d).clamp(0.0, s.furthest());
                        s.glides = notch;
                    }
                }
                // Nothing lights up as it passes under the pointer.
                s.hover = None;
            });
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_HOVER, 120, None);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_HOVER => {
            // The page rests: what is under the pointer is another line now.
            if with_app(|a| a.settings.s.glide.done()).unwrap_or(true) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                }
                let p = pointer();
                if let Some((x, y)) = with_app(|a| a.settings.spot(p.0 - a.settings.corner().0, p.1 - a.settings.corner().1)) {
                    moved(x, y);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = dip(lparam);
            press(hwnd, x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = dip(lparam);
            release(x, y);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = dip(lparam);
            moved(x, y);
            LRESULT(0)
        }
        // Something else took the pointer: nothing is dragged any more.
        WM_CAPTURECHANGED => {
            let left = with(|s| {
                (s.drag, s.sizing, s.pressed) = (None, None, None);
                s.before.take()
            })
            .flatten();
            // A slider let go that way keeps where it was dragged to.
            if let Some(b) = left {
                apply_from(b, |_| {});
            }
            LRESULT(0)
        }
        // Waiting for a shortcut, with no keyboard layer to hear it (Windows keeps its keys): what this window hears.
        WM_KEYDOWN | WM_SYSKEYDOWN if with_app(|a| a.settings.s.recording.is_some()).unwrap_or(false) => {
            let vk = wparam.0 as u32;
            if !crate::sys::keys::running() && !matches!(vk, 0x10..=0x12 | 0x5B | 0x5C) {
                let held = |k: i32, m: u32| if unsafe { GetKeyState(k) } < 0 { m } else { 0 };
                recorded(vk | held(0x11, commands::CTRL) | held(0x12, commands::ALT) | held(0x10, commands::SHIFT) | held(0x5B, commands::WINKEY));
            }
            LRESULT(0)
        }
        WM_KEYDOWN if editing().is_some() => {
            match wparam.0 as u32 {
                // Out of the field: to the first result, or the next control.
                0x28 if editing() == Some("search") => enter(),
                // Through the list of fonts: one line, or eight.
                vk @ (0x26 | 0x28 | 0x21 | 0x22) if editing() == Some("fonts") => font_step(match vk {
                    0x26 => -1,
                    0x28 => 1,
                    0x21 => -8,
                    _ => 8,
                }),
                0x09 => {
                    let search = editing() == Some("search");
                    commit_field();
                    if search { first_stop() } else { key(0x09); }
                }
                0x2E => edit(|_| {}),
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            with(|s| s.swallow = false);
            if key(wparam.0 as u32) { LRESULT(0) } else { unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) } }
        }
        WM_CHAR => {
            let ch = wparam.0 as u32;
            if with(|s| std::mem::take(&mut s.swallow)).unwrap_or(false) {
                return LRESULT(0);
            }
            if editing().is_none() {
                // Typing on a page searches.
                if ch > 0x20 && ch != 0x7F {
                    edit_start("search", String::new());
                } else {
                    return LRESULT(0);
                }
            }
            match ch {
                0x08 => edit(|v| {
                    v.pop();
                }),
                // Ctrl+A.
                0x01 => {
                    with(|s| s.whole = true);
                }
                0x09 => {}
                0x0D => enter(),
                0x1B => {
                    if editing() == Some("search") {
                        act(Ctl::SearchClear);
                    }
                    with(|s| (s.editing, s.list) = (None, None));
                }
                // Ctrl+C and Ctrl+X.
                0x03 | 0x18 => {
                    if let Some((v, whole)) = with(|s| s.editing.as_ref().map(|e| (e.1.clone(), s.whole))).flatten()
                        && let Some((text, cut)) = taken(ch, &v, whole)
                        && crate::sys::clip::write(hwnd, text)
                        && cut
                    {
                        edit(|_| {});
                    }
                }
                0x16 => {
                    // Ctrl+V: the clipboard's first line.
                    if let Some(t) = crate::sys::apps::clipboard_text() {
                        edit(|v| v.push_str(t.lines().next().unwrap_or("").trim()));
                    }
                }
                ch if ch >= 0x20 => {
                    if let Some(c) = char::from_u32(ch) {
                        edit(|v| {
                            if v.chars().count() < 48 {
                                v.push(c)
                            }
                        });
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            commit_field();
            stop_recording();
            LRESULT(0)
        }
        WM_CLOSE => {
            close();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Draws it now (`selftest speed`).
pub fn draw_now() {
    with_app(view::render);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_gives_its_value_to_the_clipboard() {
        const COPY: u32 = 0x03;
        const CUT: u32 = 0x18;
        assert_eq!(taken(COPY, "#7c8cff", true), Some(("#7c8cff", false)));
        assert_eq!(taken(COPY, "#7c8cff", false), Some(("#7c8cff", false)), "no part of it can be chosen: all of it");
        assert_eq!(taken(CUT, "#7c8cff", true), Some(("#7c8cff", true)));
        assert_eq!(taken(CUT, "#7c8cff", false), None, "only what is selected is cut");
        assert_eq!(taken(COPY, "", true), None, "the clipboard is left alone");
    }

    #[test]
    fn items_move_along_with_the_keys() {
        let mut c = Config::default();
        c.right = vec!["tray".into(), "bell".into()];
        c.center = vec!["island".into()];
        move_along(&mut c, "bell", -1);
        assert_eq!(c.right, ["bell", "tray"]);
        move_along(&mut c, "bell", -1);
        assert_eq!(c.center, ["island", "bell"], "on into the part beside");
        move_along(&mut c, "tray", 1);
        assert_eq!(c.right, ["tray"], "the last place of the last part");
        c.place_item("clock", Some((5, 0)));
        move_along(&mut c, "clock", 1);
        assert_eq!(c.zone_of("clock"), Some(3));
    }

    #[test]
    fn up_and_down_go_by_rows() {
        let at = |x: f32, y: f32| R::new(x, y, 40.0, 20.0);
        let stops = [(at(0.0, 0.0), Ctl::Close), (at(300.0, 0.0), Ctl::Undo), (at(300.0, 44.0), Ctl::More), (at(0.0, 88.0), Ctl::Restart)];
        assert_eq!(nearest_row(&stops, stops[1].0, 1.0), Some(Ctl::More));
        assert_eq!(nearest_row(&stops, stops[2].0, -1.0), Some(Ctl::Undo), "the one above it, not the first of the row");
        assert_eq!(nearest_row(&stops, stops[3].0, 1.0), None);
    }

    #[test]
    fn fonts_that_begin_with_it_come_first() {
        let f: Vec<String> = ["Arial", "Segoe UI", "Cascadia Mono", "Monaco"].map(String::from).to_vec();
        assert_eq!(fonts_for(&f, "mon"), [Some(3), Some(2)]);
        assert_eq!(fonts_for(&f, ""), [None, Some(0), Some(1), Some(2), Some(3)], "Hull's own first");
        assert!(fonts_for(&f, "xyz").is_empty());
    }

    #[test]
    fn the_window_fits_the_screen() {
        assert_eq!(fit((880.0, 700.0), (1800.0, 1000.0)), (880.0, 700.0));
        assert_eq!(fit((100.0, 100.0), (1800.0, 1000.0)), SMALLEST);
        assert_eq!(fit((4000.0, 4000.0), (600.0, 400.0)), (600.0, 400.0), "a screen smaller than the smallest");
    }
}
