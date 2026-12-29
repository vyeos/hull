//! The control centre: what it knows and does (`quick_view` draws it). Switches, sliders, now playing and more on a grid of
//! pages the user arranges; a page of its own each for Wi-Fi, Bluetooth, sound, screens and keyboard layouts. Opened from
//! the status item, Win+A, or a control put on the bar.
//!
//! The slow reads (WinRT, WMI, Wi-Fi, sound) run on workers; the panel shows the last known state until the new one
//! arrives. Airplane and Do not disturb are Hull's own: Airplane switches both radios off (and back to how they were), Do
//! not disturb holds notifications back from the island and the dock's corner cards (they still collect in the panel, and
//! count on the dock's badges). It is kept in the settings file (`[popups] dnd`), so it lasts across restarts.
//!
//! A Wi-Fi password typed here goes to Windows and is forgotten at once: never logged, never written by Hull.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};

use windows::Devices::Radios::RadioKind;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Presence, Tween};
use super::draw::{self, R, Surface, icon};
use super::focus::{self, Go};
use super::menu::{self, Entry, Mark};
use super::quick_view::{self as view, M, Placed, View, W, radio_on};
use super::{App, Mail, config, gdi, post_mail, spawn, ui_call, with_app};
use crate::sys::{self, bt, extra, media::Now, mixer, monitors, status::RadioOn, wifi};
use crate::util;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub brightness: Option<u8>,
    pub wifi: Option<RadioOn>,
    pub bluetooth: Option<RadioOn>,
    pub network: Option<sys::status::Network>,
    pub battery: Option<sys::status::Battery>,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// A control's own press, by its id.
    Toggle(&'static str),
    /// A control's page, and back from it.
    Open(Detail),
    Back,
    PowerMode(sys::power::Mode),
    Bright,
    Volume,
    MediaPrev,
    MediaToggle,
    MediaNext,
    Settings,
    Power,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    /// A page of the grid.
    Page(usize),
    /// Editing the controls: start, finish, back to the defaults, a new page.
    Edit,
    Done,
    ResetControls,
    AddPage,
    /// While editing: the control at this place among the settings' entries (to move it), its badge (to take it away), and
    /// a control to add (index into `config::CONTROLS`).
    Slot(usize),
    Remove(usize),
    Add(usize),
    /// Wi-Fi: a network (opens what can be done with it), join, leave, forget; show the password; look again.
    Net(usize),
    NetJoin(usize),
    NetLeave(usize),
    NetForget(usize),
    Reveal,
    Rescan,
    Location,
    /// Bluetooth: a device, connect or disconnect it, forget it; look for new ones, pair one; whether the numbers match.
    Dev(usize),
    DevConnect(usize),
    DevForget(usize),
    Look,
    Pair(usize),
    Pin(bool),
    /// Sound: a program's volume and mute, an output.
    AppVol(usize),
    AppMute(usize),
    Output(usize),
    Proj(usize),
    Layout(usize),
    /// Windows' own settings for a page.
    WindowsSettings(Detail),
    /// How bright one of several screens is, and how far what plays has got: sliders.
    Screen(usize),
    Seek,
    /// A timer of this many seconds; hold it or go on, a minute more, put it away.
    Timer(u32),
    TimerHold,
    TimerMore,
    TimerStop,
    /// The to-do list: tick one off, take one away, take away what is done, write a new one.
    Todo(usize),
    TodoDrop(usize),
    TodoClear,
    TodoAdd,
    /// The place whose weather is shown.
    Place,
    /// Whole addresses, or only how they begin.
    LimitsEmails,
    LimitsAnew,
    /// How controls are edited: only something to rest on.
    Hint,
}

/// Whether it is a slider: held and moved, not pressed.
fn slides(a: Act) -> bool {
    matches!(a, Act::Volume | Act::Bright | Act::AppVol(_) | Act::Screen(_) | Act::Seek)
}

/// A control with more to it than a switch: its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Wifi,
    Bluetooth,
    Sound,
    Project,
    Keyboard,
    Screens,
    Load,
    Weather,
    Timer,
    Todo,
    Limits,
}

impl Detail {
    /// The page of a control.
    pub fn of(id: &str) -> Option<Detail> {
        Some(match id {
            "wifi" => Detail::Wifi,
            "bluetooth" => Detail::Bluetooth,
            "volume" | "mixer" | "mic" => Detail::Sound,
            "project" => Detail::Project,
            "keyboard" => Detail::Keyboard,
            "brightness" => Detail::Screens,
            "cpu" | "memory" | "disk" | "network" => Detail::Load,
            "weather" => Detail::Weather,
            "timer" => Detail::Timer,
            "todo" => Detail::Todo,
            "limits" => Detail::Limits,
            _ => return None,
        })
    }
    pub fn title(self) -> &'static str {
        match self {
            Detail::Wifi => "Wi-Fi",
            Detail::Bluetooth => "Bluetooth",
            Detail::Sound => "Sound",
            Detail::Project => "Project",
            Detail::Keyboard => "Keyboard layout",
            Detail::Screens => "Brightness",
            Detail::Load => "This PC",
            Detail::Weather => "Weather",
            Detail::Timer => "Timer",
            Detail::Todo => "To-do list",
            Detail::Limits => "AI plan limits",
        }
    }
    /// The way to Windows' own page.
    pub fn more(self) -> &'static str {
        match self {
            Detail::Wifi => "Wi-Fi settings",
            Detail::Bluetooth => "Bluetooth settings",
            Detail::Sound => "Sound settings",
            Detail::Project => "Display settings",
            Detail::Keyboard => "Language settings",
            Detail::Screens => "Display settings",
            Detail::Load => "Task Manager",
            // Who the weather is from has to be said with it.
            Detail::Weather => "Weather data by Open-Meteo.com",
            Detail::Timer => "Clock app",
            Detail::Todo => "Calendar",
            Detail::Limits => "Add or remove accounts",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Detail::Wifi => "wifi",
            Detail::Bluetooth => "bluetooth",
            Detail::Sound => "volume",
            Detail::Project => "project",
            Detail::Keyboard => "keyboard",
            Detail::Screens => "brightness",
            Detail::Load => "cpu",
            Detail::Weather => "weather",
            Detail::Timer => "timer",
            Detail::Todo => "todo",
            Detail::Limits => "limits",
        }
    }
}

/// Windows' settings page for a control ("" = it has none).
pub fn settings_uri(id: &str) -> &'static str {
    match id {
        "wifi" | "status" => "ms-settings:network-wifi",
        "bluetooth" => "ms-settings:bluetooth",
        "airplane" => "ms-settings:network-airplanemode",
        "dnd" | "bell" => "ms-settings:notifications",
        "dark" => "ms-settings:colors",
        "awake" | "power" | "lock" => "ms-settings:powersleep",
        "nightlight" => "ms-settings:nightlight",
        "brightness" | "project" => "ms-settings:display",
        "volume" | "mic" => "ms-settings:sound",
        "mixer" => "ms-settings:apps-volume",
        "cast" => "ms-settings-connectabledevices:devicediscovery",
        "keyboard" => "ms-settings:regionlanguage",
        "hotspot" => "ms-settings:network-mobilehotspot",
        "battery" => "ms-settings:batterysaver",
        "accessibility" => "ms-settings:easeofaccess",
        "clock" | "island" => "ms-settings:dateandtime",
        "tray" => "ms-settings:taskbar",
        "desktops" => "ms-settings:multitasking",
        "in-use" => "ms-settings:privacy-microphone",
        "disk" => "ms-settings:storagesense",
        "network" => "ms-settings:network-status",
        _ => "",
    }
}

/// The controls that are switches (the others open something).
const SWITCHES: [&str; 8] = ["wifi", "bluetooth", "airplane", "dnd", "dark", "awake", "mic", "hotspot"];

const TIMER_ARMED: usize = 1;
const TIMER_DRAG: usize = 2;
const TIMER_FOCUS: usize = 3;

pub struct Quick {
    pub hwnd: HWND,
    pub snapshot: Option<Snapshot>,
    pub media: Option<Now>,
    /// The thumbnail of what is playing, and the title it belongs to.
    art: Option<(String, std::sync::Arc<sys::image::Image>)>,
    art_asked: String,
    power: Option<sys::power::Mode>,
    power_x: Tween,
    pub pres: Presence,
    pub focus: bool,
    pub airplane: bool,
    /// The microphone (None: there is none), the hotspot (None: it cannot be shared now), the layout typed with ("EN").
    pub mic_muted: Option<bool>,
    pub hotspot: Option<bool>,
    pub layout: String,
    /// How the radios were before Airplane mode switched them off.
    surf: Surface,
    hits: Vec<(R, Act)>,
    hover: Option<Act>,
    pressed: Option<Act>,
    drag: Option<Act>,
    power_open: bool,
    /// A power action pressed once, waiting for the second press (and until when).
    armed: Option<(Act, std::time::Instant)>,
    toggles: [Tween; SWITCHES.len()],
    origin: (i32, i32),
    anchor: super::screens::Anchor,
    /// The panel's height, which eases between pages.
    h: Tween,
    /// The panel of hidden controls beside it while they are edited: how far it is out, its list, and where it is (DIPs in the
    /// window; None: not there). The control centre itself is `off` from its usual place in the window then.
    side_t: Tween,
    side_scroll: Tween,
    side_max: f32,
    side: Option<R>,
    off: (f32, f32),
    /// The item of the bar or the dock whose page is open by itself, with no control centre to go back to.
    pub alone: Option<&'static str>,
    page: usize,
    page_x: Tween,
    swipe: Swipe,
    detail: Option<Detail>,
    detail_t: Tween,
    scroll: Tween,
    /// Choosing and arranging the controls.
    pub editing: bool,
    nets: Option<Result<Vec<wifi::Net>, wifi::Why>>,
    sel: Option<String>,
    /// The network being joined, and the device being worked on.
    busy: Option<String>,
    busy_dev: Option<String>,
    /// Looking for networks now.
    scanning: bool,
    /// A saved network whose password did not work: it is asked for again.
    retype: Option<String>,
    settle: Settle,
    error: Option<(String, String)>,
    password: String,
    reveal: bool,
    devices: Option<Vec<bt::Device>>,
    found: Vec<bt::Device>,
    looking: bool,
    pin: Option<(String, bool)>,
    sound: mixer::Sound,
    projection: Option<extra::Projection>,
    screens: u32,
    layouts: Vec<extra::Layout>,
    layout_now: Option<extra::Layout>,
    /// The window that was in front when the panel opened: layouts change there.
    before: HWND,
    /// The control the keyboard is on (None until Tab or an arrow is pressed), and whether a page still to be drawn gives it
    /// its first or last.
    key: Option<Act>,
    going: Option<Go>,
    /// How far the page's list can be scrolled.
    scroll_max: f32,
    /// The screens whose brightness can be changed.
    lights: Vec<monitors::Screen>,
}

impl Quick {
    pub fn create() -> Quick {
        let class = gdi::register_class("HullQuick", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST);
        Quick {
            hwnd,
            snapshot: None,
            media: None,
            art: None,
            art_asked: String::new(),
            power: None,
            power_x: Tween::new(1.0),
            pres: Presence::new(),
            focus: super::config::get().dnd,
            airplane: false,
            surf: Surface::new(hwnd),
            hits: Vec::new(),
            hover: None,
            pressed: None,
            drag: None,
            power_open: false,
            armed: None,
            toggles: [Tween::new(0.0); SWITCHES.len()],
            origin: (0, 0),
            anchor: Default::default(),
            h: Tween::new(0.0),
            side_t: Tween::new(0.0),
            side_scroll: Tween::new(0.0),
            side_max: 0.0,
            side: None,
            off: (0.0, 0.0),
            alone: None,
            page: 0,
            page_x: Tween::new(0.0),
            swipe: Swipe::default(),
            detail: None,
            detail_t: Tween::new(1.0),
            scroll: Tween::new(0.0),
            editing: false,
            mic_muted: None,
            hotspot: None,
            layout: String::new(),
            nets: None,
            sel: None,
            busy: None,
            busy_dev: None,
            scanning: false,
            retype: None,
            settle: Settle::default(),
            error: None,
            password: String::new(),
            reveal: false,
            devices: None,
            found: Vec::new(),
            looking: false,
            pin: None,
            sound: Default::default(),
            projection: None,
            screens: 1,
            layouts: Vec::new(),
            layout_now: None,
            before: HWND::default(),
            key: None,
            going: None,
            scroll_max: 0.0,
            lights: Vec::new(),
        }
    }

    /// Whether the page that is open is this item's (it is followed then, wherever the item is).
    pub fn shows_page(&self, id: &str) -> bool {
        self.pres.open && self.detail.is_some() && self.detail == Detail::of(id)
    }
}

/// Reads everything again on a worker and mails the result.
pub fn refresh_async() {
    // Windows tells of the brightness by itself once it is known; asking takes WMI tens of milliseconds.
    let known = sys::brightness::followed() && with_app(|a| a.taskbar.brightness.is_some()).unwrap_or(false);
    spawn("hull-status", move || {
        let snap = Snapshot {
            brightness: if known { None } else { sys::brightness::get() },
            wifi: Some(sys::status::wifi()),
            bluetooth: Some(sys::status::bluetooth()),
            network: sys::status::network(),
            battery: sys::status::battery(),
            dark: sys::status::dark_mode(),
        };
        post_mail(Mail::Quick(snap));
        post_mail(Mail::Power(sys::power::get()));
        let mic = mixer::mic_muted();
        ui_call(move || set_mic(mic));
    });
    refresh_media();
}

fn set_mic(mic: Option<bool>) {
    with_app(|a| {
        if a.quick.mic_muted != mic {
            a.quick.mic_muted = mic;
            redraw(a);
        }
    });
}

/// The panel and everything that may show a control.
pub fn redraw(a: &App) {
    gdi::invalidate(a.quick.hwnd);
    gdi::invalidate(a.topbar.hwnd);
    gdi::invalidate(a.taskbar.hwnd);
    if a.settings.shows_controls() {
        gdi::invalidate(a.settings.hwnd);
    }
}

/// Hull started, or a screen came or went: they are asked now only for an item on the bar or the dock; the control centre asks
/// when it opens.
pub fn screens_changed() {
    with_app(|a| {
        a.quick.lights.clear();
        // It may have been the one that left.
        if MAIN_SCREEN.lock().is_ok_and(|mut m| m.take().is_some()) {
            a.taskbar.brightness = None;
        }
    });
    if config::get().zone_of("brightness").is_some() {
        refresh_screens();
    }
}

/// Whether a control shows somewhere: in the control centre, or on the bar or the dock.
fn used(c: &config::Config, id: &str) -> bool {
    c.zone_of(id).is_some() || c.controls.iter().any(|e| config::entry_id(e) == id)
}

/// What only the open panel needs: networks, devices, sound, screens, layouts, the hotspot. Each on its own worker, so a
/// slow one holds none of the others up.
fn refresh_more() {
    let c = config::get();
    refresh_nets(false);
    refresh_devices();
    refresh_sound();
    if used(&c, "brightness") {
        refresh_screens();
    }
    let before = with_app(|a| a.quick.before).unwrap_or_default().0 as isize;
    spawn("hull-extra", move || {
        let (projection, screens) = (extra::projection(), extra::screens());
        let layouts = extra::layouts();
        let now = extra::layout_of(HWND(before as *mut _));
        ui_call(move || {
            with_app(|a| {
                let q = &mut a.quick;
                (q.projection, q.screens, q.layouts) = (projection, screens, layouts);
                q.layout = now.short.clone();
                q.layout_now = Some(now);
                redraw(a);
            });
        });
    });
    if used(&c, "hotspot") {
        spawn("hull-hotspot", || {
            let h = extra::hotspot();
            ui_call(move || {
                with_app(|a| {
                    a.quick.hotspot = h;
                    redraw(a);
                });
            });
        });
    }
}

/// The external screen the brightness slider, its keys and its wheel stand for, when this PC has no screen of its own.
static MAIN_SCREEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Turns of the wheel or presses of a key that wait for it.
static TURNS: AtomicI32 = AtomicI32::new(0);

/// Which screens there are to dim, and how bright each is (when the panel opens, at the start and when screens come or go).
pub fn refresh_screens() {
    static RUNS: AtomicBool = AtomicBool::new(false);
    if super::shots::active() || super::film::on() || RUNS.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("hull-screens", || {
        let own = sys::brightness::get();
        let mut v: Vec<monitors::Screen> = own.and_then(monitors::built_in).into_iter().collect();
        v.extend(monitors::list());
        RUNS.store(false, Ordering::SeqCst);
        let main = if own.is_some() { None } else { v.iter().find(|s| s.main).or(v.first()).cloned() };
        if let Ok(mut m) = MAIN_SCREEN.lock() {
            *m = main.as_ref().map(|s| s.id.clone());
        }
        ui_call(move || {
            with_app(|a| {
                // Not while one of them is being changed.
                if matches!(a.quick.drag, Some(Act::Bright | Act::Screen(_))) {
                    return;
                }
                if let Some(s) = main {
                    a.taskbar.brightness = Some(s.percent);
                    if let Some(x) = a.quick.snapshot.as_mut() {
                        x.brightness = Some(s.percent);
                    }
                }
                a.quick.lights = v;
                redraw(a);
            });
            let turns = TURNS.swap(0, Ordering::SeqCst).clamp(-20, 20);
            if with_app(|a| a.taskbar.brightness.is_some()).unwrap_or(false) {
                for _ in 0..turns.abs() {
                    nudge("brightness", turns > 0);
                }
            }
        });
    });
}

/// What was just changed here, until Windows' lists say the same (they are a few seconds behind): networks and devices
/// forgotten are left out, a device paired is there.
#[derive(Default)]
struct Settle {
    nets: Vec<(String, std::time::Instant)>,
    gone: Vec<(String, std::time::Instant)>,
    paired: Vec<(bt::Device, std::time::Instant)>,
}

const SETTLE_SECS: u64 = 15;

impl Settle {
    fn nets(&mut self, v: &mut [wifi::Net]) {
        self.nets.retain(|n| n.1.elapsed().as_secs() < SETTLE_SECS);
        for n in v.iter_mut().filter(|n| self.nets.iter().any(|g| g.0 == n.ssid)) {
            n.profile = None;
            n.connected = false;
        }
    }

    fn devices(&mut self, v: &mut Vec<bt::Device>) {
        self.gone.retain(|n| n.1.elapsed().as_secs() < SETTLE_SECS);
        self.paired.retain(|n| n.1.elapsed().as_secs() < SETTLE_SECS);
        v.retain(|d| !self.gone.iter().any(|g| g.0 == d.id));
        for (d, _) in &self.paired {
            if !v.iter().any(|x| x.id == d.id || x.name == d.name) {
                v.push(d.clone());
            }
        }
        bt::tidy(v);
    }
}

/// The networks again; `scan`: look for new ones first (they come in over a few seconds).
fn refresh_nets(scan: bool) {
    if super::shots::active() {
        return;
    }
    if scan {
        let already = with_app(|a| {
            gdi::invalidate(a.quick.hwnd);
            std::mem::replace(&mut a.quick.scanning, true)
        });
        if already != Some(false) {
            return;
        }
    }
    spawn("hull-nets", move || {
        let put = || {
            let n = wifi::list();
            ui_call(move || {
                let mut n = n;
                with_app(|a| {
                    let q = &mut a.quick;
                    if let Ok(now) = &mut n {
                        q.settle.nets(now);
                        if let Some(Ok(before)) = q.nets.as_ref().filter(|_| q.pres.open) {
                            wifi::keep_order(before, now);
                        }
                    }
                    let n = Some(n);
                    if q.nets != n {
                        q.nets = n;
                        redraw(a);
                    }
                });
            });
        };
        put();
        if scan {
            wifi::scan();
            put();
            ui_call(|| {
                with_app(|a| {
                    a.quick.scanning = false;
                    gdi::invalidate(a.quick.hwnd);
                });
            });
        }
    });
}

fn refresh_devices() {
    if super::shots::active() {
        return;
    }
    spawn("hull-bt", || {
        let mut d = bt::paired();
        ui_call(move || {
            with_app(|a| {
                let q = &mut a.quick;
                q.settle.devices(&mut d);
                q.found.retain(|f| !d.iter().any(|x| x.id == f.id || x.twins.contains(&f.id)));
                let d = Some(d);
                if q.devices != d {
                    q.devices = d;
                    redraw(a);
                }
            });
        });
    });
}

fn refresh_sound() {
    spawn("hull-sound", || {
        let snd = mixer::read();
        ui_call(move || {
            with_app(|a| {
                let q = &mut a.quick;
                // Not while one of its sliders is held.
                if !matches!(q.drag, Some(Act::AppVol(_))) && q.sound != snd {
                    q.sound = snd;
                    gdi::invalidate(q.hwnd);
                }
            });
        });
    });
}

/// What is playing changed: keep it, and fetch its thumbnail when the title is new.
pub fn on_media(m: Option<Now>) {
    let mut refit = false;
    let ask = with_app(|a| {
        let (top, dock) = (a.topbar.hwnd, a.taskbar.hwnd);
        let q = &mut a.quick;
        let title = m.as_ref().map(|m| m.title.clone()).unwrap_or_default();
        let ask = !title.is_empty() && q.art_asked != title;
        if ask {
            q.art_asked = title.clone();
        }
        // Asked every two seconds: drawn again only when what plays changed.
        let same = match (&q.media, &m) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        // How far it has got shows in the panel alone.
        if q.media != m && !matches!(q.drag, Some(Act::Seek)) {
            q.media = m;
            gdi::invalidate(q.hwnd);
        }
        if !same {
            gdi::invalidate(top);
            gdi::invalidate(dock);
            refit = true;
        }
        ask.then_some(title)
    })
    .flatten();
    if refit {
        super::island::refit();
    }
    if let Some(title) = ask {
        spawn("hull-media-art", move || post_mail(Mail::MediaArt(title, sys::media::thumbnail(160))));
    }
}

pub fn on_art(title: String, img: Option<std::sync::Arc<sys::image::Image>>) {
    with_app(|a| {
        a.quick.art = img.map(|i| (title, i));
        gdi::invalidate(a.quick.hwnd);
    });
}

pub fn on_power(m: Option<sys::power::Mode>) {
    with_app(|a| {
        let q = &mut a.quick;
        if q.power != m {
            if q.power.is_none() {
                q.power_x.set(seg(m));
            } else {
                q.power_x.to(seg(m), 220, Curve::InOut);
            }
            q.power = m;
            gdi::invalidate(q.hwnd);
        }
    });
}

fn seg(m: Option<sys::power::Mode>) -> f32 {
    match m {
        Some(sys::power::Mode::Efficiency) => 0.0,
        Some(sys::power::Mode::Performance) => 2.0,
        _ => 1.0,
    }
}

pub fn refresh_media() {
    if super::shots::active() {
        return;
    }
    spawn("hull-media", || post_mail(Mail::Media(sys::media::now())));
}

/// Whether Windows tells of what plays (0: not asked yet, 1: it does, 2: it does not).
static FOLLOWS: AtomicU8 = AtomicU8::new(0);

/// Once a second: what plays is followed for the bar and the island as Windows tells of it, and only where it does not is it
/// asked for every other second.
pub fn follow_media(second: u32) {
    let c = config::get();
    if super::shots::active() || !(used(&c, "media") || c.island_shows("media")) {
        return;
    }
    match FOLLOWS.load(Ordering::Relaxed) {
        0 => {
            FOLLOWS.store(1, Ordering::Relaxed);
            spawn("hull-media-follow", || {
                if !sys::media::follow(media_heard) {
                    FOLLOWS.store(2, Ordering::Relaxed);
                }
                media_heard();
            });
        }
        2 if second % 2 == 0 && (c.zone_of("media").is_some() || c.island_shows("media")) => refresh_media(),
        _ => {}
    }
}

/// Something about what plays changed. Programs tell of the title, the artist and the picture one after the other: it is read
/// once they are through.
fn media_heard() {
    static SOON: AtomicBool = AtomicBool::new(false);
    if SOON.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("hull-media", || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        SOON.store(false, Ordering::SeqCst);
        post_mail(Mail::Media(sys::media::now()));
    });
}

/// Once a second: while open, follow what is playing and the programs with sound; and on the bar, the microphone and the
/// keyboard layout, which change without telling anyone.
pub fn tick() {
    let Some((open, detail)) = with_app(|a| (a.quick.pres.open, a.quick.detail)) else { return };
    let c = config::get();
    if open {
        refresh_media();
        if detail == Some(Detail::Sound) || used(&c, "mixer") {
            refresh_sound();
        }
        // What connects and leaves by itself (a controller turned off, a network out of reach) shows within 2 s.
        if util::uptime() as u64 % 2 == 0 {
            refresh_nets(false);
            refresh_devices();
        }
    }
    let shown = |id: &str| c.zone_of(id).is_some();
    if shown("mic") {
        set_mic(mixer::mic_muted());
    }
    if shown("keyboard") && !open {
        let l = extra::layout_of(unsafe { GetForegroundWindow() }).short;
        with_app(|a| {
            if a.quick.layout != l {
                a.quick.layout = l;
                redraw(a);
            }
        });
    }
}

/// Win+A: opens with no motion (a key opens it).
pub fn toggle() {
    toggle_with(false);
}

/// A click on the status cluster: opens with motion.
pub fn toggle_animated() {
    toggle_with(true);
}

fn toggle_with(animate: bool) {
    // An item's own page is not the control centre: that takes its place.
    let Some(open) = with_app(|a| a.quick.pres.open && a.quick.alone.is_none()) else { return };
    if open {
        close(animate);
        return;
    }
    open_at(animate, &["status", "wifi", "volume"], None);
}

/// Opens it at what was just clicked, else at the first of `items` that is on the bar or the dock. `alone`: only the page of
/// this item.
fn open_at(animate: bool, items: &[&str], alone: Option<(&'static str, Detail)>) {
    super::autohide::wake();
    let hwnd = with_app(|a| a.quick.hwnd).unwrap_or_default();
    let before = unsafe { GetForegroundWindow() };
    super::close_popups_except(hwnd);
    let at = super::screens::panel_anchor(items);
    with_app(|a| {
        let q = &mut a.quick;
        // Opened again at another item, the window in front is the panel itself.
        if before != hwnd {
            q.before = before;
        }
        q.alone = alone.map(|x| x.0);
        q.editing = false;
        q.side_t.set(0.0);
        (q.key, q.going) = (None, None);
        q.power_open = false;
        q.armed = None;
        q.detail = alone.map(|x| x.1);
        q.detail_t.set(1.0);
        q.page = 0;
        q.page_x.set(0.0);
        q.sel = None;
        q.error = None;
        q.scroll.set(0.0);
        // The first height is the one it opens with.
        q.h.set(0.0);
        q.pres.show(animate);
        q.anchor = at;
        render(a);
    });
    refresh_async();
    refresh_more();
    draw::show(hwnd, true, true);
    sys::tasks::activate(hwnd);
    with_app(|a| redraw(a));
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.quick.pres.open || !a.quick.pres.gone() {
        return;
    }
    a.quick.h.set(0.0);
    a.quick.pres.show(false);
    render(a);
    a.quick.pres.hide(false);
    render(a);
}

/// A control on the bar or the dock with a page of its own: that page opens there by itself, or closes when it shows.
pub fn toggle_detail(id: &str) {
    let (Some(d), Some(k)) = (Detail::of(id), config::control(id)) else { return };
    let Some((open, now)) = with_app(|a| (a.quick.pres.open, a.quick.alone)) else { return };
    if open && now == Some(k.id) {
        close(true);
        return;
    }
    open_at(true, &[id, "status"], Some((k.id, d)));
    ask_for(Some(d));
}

fn show_detail(d: Option<Detail>, animate: bool) {
    with_app(|a| {
        let q = &mut a.quick;
        if q.detail == d {
            return;
        }
        q.detail = d;
        q.editing = false;
        q.sel = None;
        q.error = None;
        q.password.clear();
        q.scroll.set(0.0);
        q.hover = None;
        if animate {
            q.detail_t.set(0.0);
            q.detail_t.to(1.0, 200, Curve::Out);
        } else {
            q.detail_t.set(1.0);
        }
        gdi::invalidate(q.hwnd);
    });
    ask_for(d);
}

/// What a page needs to know when it opens.
fn ask_for(d: Option<Detail>) {
    if d == Some(Detail::Wifi) {
        refresh_nets(true);
    } else if d == Some(Detail::Limits) {
        super::extras::ask_limits();
    }
}

pub fn close(animate: bool) {
    if with_app(|a| a.quick.pres.open).unwrap_or(false) {
        super::tips::close();
    }
    with_app(|a| {
        if !a.quick.pres.open {
            return;
        }
        a.quick.pres.hide(animate);
        (a.quick.drag, a.quick.key) = (None, None);
        a.quick.password.clear();
        a.quick.reveal = false;
        redraw(a);
    });
}

thread_local! {
    static AIRPLANE_AT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// The radios were read: one that is on ends airplane mode (turned on in Windows' settings, or while Hull was stopped). Not
/// right after the switch was pressed, when they are still going off.
pub fn check_airplane() {
    let settling = AIRPLANE_AT.with(|t| t.get()).is_some_and(|t| t.elapsed().as_secs() < 15);
    if !settling && with_app(|a| a.quick.snapshot.as_ref().is_some_and(|s| radio_on(s.wifi) || radio_on(s.bluetooth))).unwrap_or(false) {
        leave_airplane();
    }
}

/// A radio is on again: airplane mode is over.
fn leave_airplane() {
    if with_app(|a| std::mem::take(&mut a.quick.airplane)).unwrap_or(false) {
        config::update(|c| c.airplane = false);
        with_app(|a| redraw(a));
    }
}

/// The switches as the settings have them (when Hull starts, or the file changed).
pub fn apply_state(c: &config::Config) {
    let awake = with_app(|a| {
        a.quick.airplane = c.airplane;
        redraw(a);
        (std::mem::replace(&mut a.keep_awake, c.keep_awake) != c.keep_awake).then_some(c.keep_awake)
    })
    .flatten();
    if let Some(on) = awake {
        sys::power::keep_awake(on);
    }
}

/// A control pressed from elsewhere (the bar, the search palette, a key, the command line), as if pressed here.
pub fn run(what: &str) {
    let id = if what == "focus" { "dnd" } else { what };
    if let Some(c) = config::control(id) {
        act(Act::Toggle(c.id));
    }
}

/// Whether a switch is on now (None: it is not a switch, or not known).
pub fn state(a: &App, id: &str) -> Option<bool> {
    let s = a.quick.snapshot.as_ref();
    match id {
        "wifi" => s.map(|s| radio_on(s.wifi)),
        "bluetooth" => s.map(|s| radio_on(s.bluetooth)),
        "airplane" => Some(a.quick.airplane),
        "dnd" => Some(a.quick.focus),
        "dark" => s.map(|s| s.dark),
        "awake" => Some(a.keep_awake),
        "mic" => a.quick.mic_muted,
        "hotspot" => a.quick.hotspot,
        _ => None,
    }
}

/// The wheel over the bar's volume or brightness: up or down by 5, with the pop-up showing it.
pub fn nudge(what: &str, up: bool) {
    let step = if up { 0.05 } else { -0.05 };
    if what == "volume" {
        let cur = with_app(|a| a.taskbar.volume.map(|v| v.level)).flatten().or_else(|| sys::audio::get().map(|v| v.level)).unwrap_or(0.5);
        let v = ((cur + step) * 20.0).round().clamp(0.0, 20.0) / 20.0;
        let _ = sys::audio::set_level(v);
        if v > 0.0 {
            let _ = sys::audio::set_muted(false);
        }
        with_app(|a| {
            a.taskbar.volume = Some(sys::audio::Volume { level: v, muted: false });
            gdi::invalidate(a.topbar.hwnd);
        });
        super::island::level(super::island::Level::Volume, Some(v));
    } else {
        let Some(cur) = with_app(|a| a.taskbar.brightness).flatten() else {
            // An external screen, not asked yet: once it has said how bright it is.
            TURNS.fetch_add(if up { 1 } else { -1 }, Ordering::SeqCst);
            return refresh_screens();
        };
        let cur = cur as f32 / 100.0;
        let v = ((cur + step) * 20.0).round().clamp(0.0, 20.0) / 20.0;
        let b = (v * 100.0).round() as u8;
        with_app(|a| {
            a.taskbar.brightness = Some(b);
            if let Some(s) = a.quick.snapshot.as_mut() {
                s.brightness = Some(b);
            }
        });
        set_brightness(None, b);
        super::island::level(super::island::Level::Brightness, Some(v));
    }
}

/// Opens the control centre to choose and arrange its controls (from Settings).
pub fn edit_controls() {
    if !with_app(|a| a.quick.pres.open).unwrap_or(false) {
        toggle_with(true);
    }
    with_app(|a| {
        a.quick.editing = true;
        a.quick.scroll.set(0.0);
        a.quick.side_scroll.set(0.0);
        a.quick.detail = None;
        a.quick.power_open = false;
        gdi::invalidate(a.quick.hwnd);
    });
}

/// Sets a screen's brightness on a worker (None: the main one), keeping only the latest value for each while one is being set:
/// Windows and monitors take a while.
fn set_brightness(screen: Option<String>, v: u8) {
    static PENDING: std::sync::Mutex<Vec<(Option<String>, u8)>> = std::sync::Mutex::new(Vec::new());
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if let Ok(mut p) = PENDING.lock() {
        p.retain(|x| x.0 != screen);
        p.push((screen, v));
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("hull-brightness-set", || loop {
        while let Some((screen, v)) = PENDING.lock().ok().and_then(|mut p| (!p.is_empty()).then(|| p.remove(0))) {
            let to = screen.or_else(|| MAIN_SCREEN.lock().ok().and_then(|m| m.clone()));
            let r = match &to {
                Some(id) => monitors::set(id, v),
                None => sys::brightness::set(v),
            };
            if let Err(e) = r {
                post_mail(Mail::Log(format!("brightness: {e}")));
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
        // One that came in between.
        if PENDING.lock().map(|p| p.is_empty()).unwrap_or(true) || RUNNING.swap(true, Ordering::SeqCst) {
            break;
        }
    });
}

fn set_radio(kind: RadioKind, on: bool) {
    spawn("hull-radio", move || {
        if let Err(e) = sys::status::set_radio(kind, on) {
            post_mail(Mail::Log(format!("radio: {e}")));
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        refresh_async();
    });
}

/// Optimistic: the snapshot changes now, the worker's read confirms it.
fn set_snapshot_radio(a: &mut App, kind: RadioKind, on: bool) {
    if let Some(s) = a.quick.snapshot.as_mut() {
        let v = Some(if on { RadioOn::On } else { RadioOn::Off });
        if kind == RadioKind::WiFi {
            s.wifi = v;
        } else {
            s.bluetooth = v;
        }
    }
}

pub fn act(which: Act) {
    let hwnd = with_app(|x| x.quick.hwnd).unwrap_or_default();
    match which {
        Act::Toggle("wifi" | "bluetooth") => {
            let is_wifi = which == Act::Toggle("wifi");
            let kind = if is_wifi { RadioKind::WiFi } else { RadioKind::Bluetooth };
            let on = with_app(|x| {
                let s = x.quick.snapshot.as_ref();
                let cur = if is_wifi { s.and_then(|s| s.wifi) } else { s.and_then(|s| s.bluetooth) };
                let on = !radio_on(cur);
                set_snapshot_radio(x, kind, on);
                on
            })
            .unwrap_or(true);
            if on {
                leave_airplane();
            }
            set_radio(kind, on);
            if is_wifi && on {
                refresh_nets(true);
            }
            let name = if is_wifi { "Wi-Fi" } else { "Bluetooth" };
            super::island::hint(if is_wifi { if on { icon::WIFI } else { icon::WIFI_OFF } } else { icon::BLUETOOTH }, format!("{name} {}", if on { "on" } else { "off" }));
        }
        Act::Toggle("airplane") => {
            let on = with_app(|x| {
                let q = &mut x.quick;
                q.airplane = !q.airplane;
                let s = q.snapshot.clone().unwrap_or_default();
                let on = [("wifi", radio_on(s.wifi)), ("bluetooth", radio_on(s.bluetooth))];
                (q.airplane, on.iter().filter(|r| r.1).map(|r| r.0.to_string()).collect::<Vec<_>>())
            });
            let Some((on, radios)) = on else { return };
            AIRPLANE_AT.with(|t| t.set(Some(std::time::Instant::now())));
            // Remembered, so it is the same after Hull starts again.
            let c = super::config::update(|c| {
                c.airplane = on;
                if on {
                    c.airplane_off = radios;
                }
            });
            let was = |r: &str| c.airplane_off.iter().any(|x| x == r);
            let (wifi, bt) = (was("wifi"), was("bluetooth"));
            with_app(|x| {
                set_snapshot_radio(x, RadioKind::WiFi, !on && wifi);
                set_snapshot_radio(x, RadioKind::Bluetooth, !on && bt);
            });
            if on {
                set_radio(RadioKind::WiFi, false);
                set_radio(RadioKind::Bluetooth, false);
            } else {
                if wifi {
                    set_radio(RadioKind::WiFi, true);
                }
                if bt {
                    set_radio(RadioKind::Bluetooth, true);
                }
            }
            super::island::hint(icon::PLANE, if on { "Airplane mode on" } else { "Airplane mode off" });
        }
        Act::Toggle("dnd") => {
            let on = !super::config::get().dnd;
            super::config::update(|c| c.dnd = on);
            with_app(|x| {
                x.quick.focus = on;
                gdi::invalidate(x.topbar.hwnd);
                gdi::invalidate(x.quick.hwnd);
            });
            super::settings::refresh();
            super::island::hint(if on { icon::DND_F } else { icon::DND }, if on { "Do not disturb on" } else { "Do not disturb off" });
        }
        Act::Toggle("dark") => {
            let dark = with_app(|x| {
                let s = x.quick.snapshot.get_or_insert_with(Snapshot::default);
                s.dark = !s.dark;
                s.dark
            })
            .unwrap_or(false);
            spawn("hull-dark", move || {
                sys::status::set_dark_mode(dark);
                refresh_async();
            });
            super::island::hint(icon::CONTRAST, if dark { "Dark mode on" } else { "Dark mode off" });
        }
        Act::Toggle("nightlight") => {
            close(false);
            super::opening::uri("ms-settings:nightlight");
        }
        Act::Toggle("awake") => {
            let on = with_app(|x| {
                x.keep_awake = !x.keep_awake;
                redraw(x);
                x.keep_awake
            })
            .unwrap_or(false);
            sys::power::keep_awake(on);
            super::config::update(|c| c.keep_awake = on);
            super::island::hint(icon::CUP, if on { "Keeping awake" } else { "Sleep as usual" });
        }
        Act::Toggle("hullsettings") => {
            close(false);
            super::settings::open();
        }
        Act::Toggle("mic") => {
            let m = !with_app(|x| x.quick.mic_muted).flatten().unwrap_or(false);
            if mixer::set_mic_muted(m) {
                set_mic(Some(m));
                super::island::hint(if m { icon::MIC_OFF } else { icon::MIC }, if m { "Microphone muted" } else { "Microphone on" });
            } else {
                super::island::hint(icon::MIC_OFF, "No microphone");
            }
        }
        Act::Toggle("hotspot") => {
            let on = !with_app(|x| x.quick.hotspot).flatten().unwrap_or(false);
            with_app(|x| x.quick.hotspot = Some(on));
            spawn("hull-hotspot-set", move || {
                let r = extra::set_hotspot(on);
                let h = extra::hotspot();
                ui_call(move || {
                    with_app(|a| {
                        a.quick.hotspot = h;
                        redraw(a);
                    });
                    match r {
                        Ok(()) => super::island::hint(icon::HOTSPOT, if on { "Hotspot on" } else { "Hotspot off" }),
                        Err(e) => super::island::hint(icon::HOTSPOT, e),
                    }
                });
            });
        }
        Act::Toggle(id @ ("screenshot" | "record")) => {
            close(false);
            let shot = id == "screenshot";
            // The panel leaves the screen first.
            spawn("hull-capture", move || {
                std::thread::sleep(std::time::Duration::from_millis(160));
                if shot {
                    let _ = sys::apps::open_uri("ms-screenclip:");
                } else {
                    // Snipping Tool's own key for recording (Win+Shift+R).
                    sys::tasks::chord(&[0x5B, 0x10, 0x52]);
                }
            });
        }
        Act::Toggle("color-picker") => super::picker::toggle(),
        Act::Toggle("lock") => {
            close(false);
            unsafe {
                let _ = windows::Win32::System::Shutdown::LockWorkStation();
            }
        }
        Act::Toggle(id @ ("cast" | "battery" | "accessibility")) => {
            close(false);
            super::opening::uri(settings_uri(id));
        }
        Act::Toggle("event") => {
            close(false);
            super::calendar::toggle();
        }
        Act::Toggle(id) => {
            // The rest are pages (or the sliders, which a press opens).
            if with_app(|a| a.quick.pres.open).unwrap_or(false) {
                show_detail(Detail::of(id), true);
            } else {
                toggle_detail(id);
            }
        }
        Act::Open(d) => show_detail(Some(d), true),
        Act::Back => show_detail(None, true),
        Act::WindowsSettings(d) => {
            close(false);
            match d {
                Detail::Load => super::opening::program("taskmgr.exe".into(), String::new()),
                Detail::Weather => super::opening::uri("https://open-meteo.com/"),
                Detail::Timer => super::opening::uri("ms-clock:"),
                Detail::Todo => super::calendar::toggle(),
                Detail::Limits => super::settings::open_at("limits"),
                d => super::opening::uri(settings_uri(d.id())),
            }
        }
        Act::Timer(secs) => super::extras::timer_start(secs as u64, ""),
        Act::TimerHold => super::extras::timer_hold(),
        Act::TimerMore => super::extras::timer_add(60),
        Act::TimerStop => super::extras::timer_stop(),
        Act::Todo(i) => super::extras::todo_tick(i),
        Act::TodoDrop(i) => super::extras::todo_drop(i),
        Act::TodoClear => super::extras::todo_clear_done(),
        Act::TodoAdd => {
            close(false);
            super::launcher::open_with("+ ");
        }
        Act::Place => {
            close(false);
            super::settings::open_at("day");
        }
        Act::Location => {
            close(false);
            super::opening::uri("ms-settings:privacy-location");
        }
        Act::Page(p) => go_page(p as i32, true),
        Act::Rescan => refresh_nets(true),
        Act::Reveal => {
            with_app(|x| x.quick.reveal = !x.quick.reveal);
        }
        Act::Net(i) => {
            if with_app(|x| x.quick.detail).flatten().is_none() {
                show_detail(Some(Detail::Wifi), true);
            }
            with_app(|x| {
                let q = &mut x.quick;
                let name = q.nets.iter().flatten().flatten().nth(i).map(|n| n.ssid.clone());
                open_row(q, name);
            });
        }
        Act::NetJoin(i) => join(i),
        Act::NetLeave(i) | Act::NetForget(i) => {
            let Some(n) = with_app(|x| x.quick.nets.iter().flatten().flatten().nth(i).cloned()).flatten() else { return };
            let forget = matches!(which, Act::NetForget(_));
            // Gone from the list at once; back if Windows refuses.
            with_app(|x| {
                let q = &mut x.quick;
                q.error = None;
                if forget {
                    q.sel = None;
                    q.settle.nets.push((n.ssid.clone(), std::time::Instant::now()));
                }
                for y in q.nets.iter_mut().flatten().flatten().filter(|y| y.ssid == n.ssid) {
                    y.connected = false;
                    if forget {
                        y.profile = None;
                    }
                }
            });
            spawn("hull-net-leave", move || {
                let r = if forget { wifi::forget(n.profile.as_deref().unwrap_or(&n.ssid)) } else { wifi::disconnect() };
                std::thread::sleep(std::time::Duration::from_millis(400));
                ui_call(move || {
                    with_app(|a| {
                        let q = &mut a.quick;
                        if let Err(e) = r {
                            q.settle.nets.retain(|g| g.0 != n.ssid);
                            q.sel = Some(n.ssid.clone());
                            q.error = Some((n.ssid.clone(), e));
                        }
                        gdi::invalidate(q.hwnd);
                    });
                    refresh_nets(false);
                    refresh_async();
                });
            });
        }
        Act::Dev(i) => {
            if with_app(|x| x.quick.detail).flatten().is_none() {
                show_detail(Some(Detail::Bluetooth), true);
            }
            with_app(|x| {
                let q = &mut x.quick;
                let id = q.devices.iter().flatten().nth(i).map(|d| d.id.clone());
                open_row(q, id);
            });
        }
        Act::DevConnect(i) | Act::DevForget(i) => {
            let d = with_app(|x| {
                let q = &mut x.quick;
                let d = q.devices.iter().flatten().nth(i).cloned()?;
                if q.busy_dev.is_some() {
                    return None;
                }
                q.busy_dev = Some(d.id.clone());
                q.error = None;
                Some(d)
            })
            .flatten();
            let Some(d) = d else { return };
            let forget = matches!(which, Act::DevForget(_));
            spawn("hull-bt-do", move || {
                let r = if forget { bt::forget(&d) } else { bt::connect(&d, !d.connected) };
                if forget && r.is_ok() {
                    let ids: Vec<String> = std::iter::once(d.id.clone()).chain(d.twins.clone()).collect();
                    ui_call(move || {
                        with_app(|a| {
                            let q = &mut a.quick;
                            q.sel = None;
                            q.settle.paired.retain(|p| !ids.contains(&p.0.id));
                            if let Some(v) = &mut q.devices {
                                v.retain(|x| !ids.contains(&x.id));
                            }
                            q.settle.gone.extend(ids.into_iter().map(|i| (i, std::time::Instant::now())));
                        });
                    });
                }
                done(d.id, r);
            });
        }
        Act::Look => {
            if with_app(|x| std::mem::replace(&mut x.quick.looking, true)) != Some(false) {
                return;
            }
            with_app(|x| x.quick.found.clear());
            spawn("hull-bt-look", || {
                bt::look(25, |d| {
                    ui_call(move || {
                        with_app(|a| {
                            let q = &mut a.quick;
                            if !q.found.iter().any(|f| f.id == d.id || f.name == d.name) {
                                q.found.push(d);
                                gdi::invalidate(q.hwnd);
                            }
                        });
                    });
                });
                ui_call(|| {
                    with_app(|a| {
                        a.quick.looking = false;
                        gdi::invalidate(a.quick.hwnd);
                    });
                });
            });
        }
        Act::Pair(i) => {
            let d = with_app(|x| {
                let q = &mut x.quick;
                let d = q.found.get(i).cloned()?;
                if q.busy_dev.is_some() {
                    return None;
                }
                q.busy_dev = Some(d.id.clone());
                q.error = None;
                Some(d)
            })
            .flatten();
            let Some(d) = d else { return };
            spawn("hull-bt-pair", move || {
                let r = bt::pair(&d.id, |pin, typed| {
                    ui_call(move || {
                        with_app(|a| {
                            a.quick.pin = Some((pin, typed));
                            a.quick.scroll.set(0.0);
                            gdi::invalidate(a.quick.hwnd);
                        });
                    });
                });
                let ok = r.is_ok();
                let mut new = d.clone();
                new.paired = true;
                ui_call(move || {
                    with_app(|a| {
                        let q = &mut a.quick;
                        q.pin = None;
                        if ok {
                            // Among the devices at once, and not in the way of having been forgotten before.
                            q.settle.gone.retain(|g| g.0 != new.id);
                            q.found.retain(|f| f.id != new.id);
                            if let Some(v) = &mut q.devices {
                                v.push(new.clone());
                                bt::tidy(v);
                            }
                            q.settle.paired.push((new, std::time::Instant::now()));
                        }
                    });
                });
                done(d.id, r);
            });
        }
        Act::Pin(yes) => {
            with_app(|x| x.quick.pin = None);
            bt::answer(yes);
        }
        Act::AppMute(i) => {
            let a = with_app(|x| {
                let a = x.quick.sound.apps.get_mut(i)?;
                a.muted = !a.muted;
                Some(a.clone())
            })
            .flatten();
            if let Some(a) = a {
                spawn("hull-app-mute", move || mixer::mute_app(&a.path, a.muted));
            }
        }
        Act::Output(i) => {
            let id = with_app(|x| {
                let o = &mut x.quick.sound.outputs;
                let id = o.get(i)?.id.clone();
                o.iter_mut().for_each(|o| o.current = o.id == id);
                Some(id)
            })
            .flatten();
            let Some(id) = id else { return };
            spawn("hull-output", move || {
                let r = mixer::set_output(&id);
                ui_call(move || {
                    // The volume shown and followed is the new output's.
                    super::follow_volume();
                    refresh_sound();
                    if let Err(e) = r {
                        super::island::hint(icon::SPEAKER, e);
                    }
                });
            });
        }
        Act::Proj(i) => {
            let p = extra::PROJECTIONS[i].0;
            close(false);
            spawn("hull-project", move || {
                if let Err(e) = extra::project(p) {
                    ui_call(move || super::island::hint(icon::PROJECT, e));
                }
            });
        }
        Act::Layout(i) => {
            let Some((l, w)) = with_app(|x| x.quick.layouts.get(i).cloned().map(|l| (l, x.quick.before))).flatten() else { return };
            extra::set_layout(w, l.hkl);
            with_app(|x| {
                x.quick.layout = l.short.clone();
                x.quick.layout_now = Some(l);
                redraw(x);
            });
        }
        Act::PowerMode(m) => {
            on_power(Some(m));
            spawn("hull-power-mode", move || {
                if !sys::power::set(m) {
                    post_mail(Mail::Log("power mode: not changed".into()));
                }
                post_mail(Mail::Power(sys::power::get()));
            });
            let label = match m {
                sys::power::Mode::Efficiency => "Best power efficiency",
                sys::power::Mode::Balanced => "Balanced",
                sys::power::Mode::Performance => "Best performance",
            };
            super::island::hint(match m {
                sys::power::Mode::Efficiency => icon::LEAF,
                sys::power::Mode::Balanced => icon::BALANCE,
                sys::power::Mode::Performance => icon::BOLT,
            }, label);
        }
        Act::Settings => {
            close(false);
            super::opening::uri("ms-settings:");
        }
        Act::MediaPrev | Act::MediaToggle | Act::MediaNext => {
            let cmd = match which {
                Act::MediaPrev => sys::media::Cmd::Prev,
                Act::MediaNext => sys::media::Cmd::Next,
                _ => sys::media::Cmd::Toggle,
            };
            if which == Act::MediaToggle {
                with_app(|x| {
                    if let Some(m) = x.quick.media.as_mut() {
                        m.playing = !m.playing;
                    }
                });
            }
            spawn("hull-media-cmd", move || {
                sys::media::send(cmd);
                std::thread::sleep(std::time::Duration::from_millis(300));
                post_mail(Mail::Media(sys::media::now()));
            });
        }
        Act::Power => {
            with_app(|x| {
                x.quick.power_open = !x.quick.power_open;
                x.quick.armed = None;
            });
        }
        Act::Sleep => {
            close(false);
            unsafe {
                let _ = windows::Win32::System::Power::SetSuspendState(0, 0, 0);
            }
        }
        Act::SignOut | Act::Restart | Act::ShutDown => {
            // Press once to arm ("Restart?"), again within 4 s to do it.
            let go = with_app(|x| {
                let now = std::time::Instant::now();
                let ok = matches!(x.quick.armed, Some((w, t)) if w == which && now < t);
                x.quick.armed = if ok { None } else { Some((which, now + std::time::Duration::from_secs(4))) };
                ok
            })
            .unwrap_or(false);
            if go {
                close(false);
                power(which);
            } else {
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_ARMED, 4100, None);
                }
            }
        }
        Act::Edit => with_app(|x| {
            x.quick.editing = true;
            x.quick.scroll.set(0.0);
            x.quick.side_scroll.set(0.0);
            x.quick.power_open = false;
        })
        .unwrap_or(()),
        Act::Done => {
            config::update(|c| config::tidy_pages(&mut c.controls));
            with_app(|x| x.quick.editing = false);
            go_page(with_app(|x| x.quick.page).unwrap_or(0) as i32, false);
        }
        Act::ResetControls => {
            config::update(|c| c.controls = config::Config::default().controls);
            go_page(0, true);
            super::settings::refresh();
        }
        Act::AddPage => {
            let c = config::update(|c| {
                if c.controls.last().is_some_and(|l| l != config::PAGE) {
                    c.controls.push(config::PAGE.into());
                }
            });
            go_page(view::pages(&c.controls) as i32 - 1, true);
        }
        Act::Remove(i) => {
            config::update(|c| {
                if i < c.controls.len() {
                    c.controls.remove(i);
                }
            });
            super::settings::refresh();
        }
        Act::Add(k) => {
            // Onto the page that shows, at its end.
            if let Some(k) = config::CONTROLS.get(k) {
                let page = with_app(|x| x.quick.page).unwrap_or(0);
                config::update(|c| {
                    if !c.controls.iter().any(|x| config::entry_id(x) == k.id) {
                        let end = view::page_range(&c.controls, page).1;
                        c.controls.insert(end, k.id.to_string());
                    }
                });
                super::settings::refresh();
            }
        }
        Act::LimitsAnew => super::extras::refresh_limits(),
        Act::LimitsEmails => {
            config::update(|c| c.limit_emails = !c.limit_emails);
            super::settings::refresh();
        }
        Act::Hint | Act::Slot(_) | Act::Bright | Act::Volume | Act::AppVol(_) | Act::Screen(_) | Act::Seek => {}
    }
    gdi::invalidate(hwnd);
}

/// Work on a device ended.
fn done(id: String, r: Result<(), String>) {
    ui_call(move || {
        with_app(|a| {
            let q = &mut a.quick;
            q.busy_dev = None;
            q.error = r.err().map(|e| (id, e));
            gdi::invalidate(q.hwnd);
        });
        refresh_devices();
    });
}

/// Opens a row of a list, or closes the one that is open.
fn open_row(q: &mut Quick, id: Option<String>) {
    q.sel = if q.sel == id { None } else { id };
    q.error = None;
    q.password.clear();
    q.reveal = false;
}

/// Joins the nth network, with the password typed when it needs one.
fn join(i: usize) {
    let job = with_app(|x| {
        let q = &mut x.quick;
        let n = q.nets.iter().flatten().flatten().nth(i).cloned()?;
        if q.busy.is_some() {
            return None;
        }
        q.busy = Some(n.ssid.clone());
        q.error = None;
        let key = view::wants_password(&n, q.retype.as_deref()).then(|| std::mem::take(&mut q.password));
        q.settle.nets.retain(|g| g.0 != n.ssid);
        q.reveal = false;
        gdi::invalidate(q.hwnd);
        Some((n, key))
    })
    .flatten();
    let Some((n, key)) = job else { return };
    spawn("hull-net-join", move || {
        let r = wifi::connect(&n, key.as_deref());
        drop(key);
        crate::log!("wi-fi: join: {}", if r.is_ok() { "connected" } else { "failed" });
        ui_call(move || {
            let ok = r.is_ok();
            with_app(|a| {
                let q = &mut a.quick;
                q.busy = None;
                q.retype = None;
                if ok {
                    q.sel = None;
                    for y in q.nets.iter_mut().flatten().flatten() {
                        y.connected = y.ssid == n.ssid;
                    }
                } else if n.secured && n.simple && n.profile.is_some() {
                    // Saved, but it did not work: perhaps the password changed.
                    q.retype = Some(n.ssid.clone());
                }
                q.error = r.err().map(|e| (n.ssid.clone(), e));
                gdi::invalidate(q.hwnd);
            });
            refresh_nets(false);
            refresh_async();
        });
    });
}

/// Two fingers (or a wheel) pushing the pages: the page follows them, and past a part of its width the next one comes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swipe {
    /// How far this push went (pages), and when it was last heard of.
    off: f32,
    last: f64,
    dir: i32,
    /// It turned a page: the rest of it, which goes on fading after the fingers lift, does nothing more.
    done: bool,
    /// The strongest of it since then, and the weakest after that: growing again is a new push.
    peak: i32,
    low: i32,
}

/// What a step of a push does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    Nothing,
    /// The page moves with the fingers, this far (a part of a page).
    Follow(f32),
    /// The next page (1) or the one before (-1).
    Turn(i32),
}

impl Swipe {
    /// One step of `d` (a notch of a wheel is 120) at `now` seconds; `first` and `last`: no page before or after. Pure.
    pub fn push(&mut self, d: i32, now: f64, first: bool, last: bool) -> Push {
        let (quiet, mag, dir) = (now - self.last, d.abs(), d.signum());
        self.last = now;
        if d == 0 {
            return Push::Nothing;
        }
        if mag >= 120 && mag % 120 == 0 {
            // A wheel's notch is a page, no faster than it can be followed.
            if self.done && quiet < 0.14 {
                return Push::Nothing;
            }
            *self = Swipe { last: now, dir, done: true, ..Default::default() };
            return Push::Turn(dir);
        }
        let again = self.done && ((dir != self.dir && mag >= 4) || ((self.low as f32) < self.peak as f32 * 0.6 && mag as f32 > self.low as f32 * 1.8 + 8.0));
        if quiet > 0.18 || again {
            *self = Swipe { last: now, dir, ..Default::default() };
        }
        if self.done {
            if mag > self.peak {
                (self.peak, self.low) = (mag, mag);
            }
            self.low = self.low.min(mag);
            return Push::Nothing;
        }
        self.off += d as f32 / 420.0;
        let wall = (first && self.off < 0.0) || (last && self.off > 0.0);
        if !wall && self.off.abs() >= 0.28 {
            self.done = true;
            (self.peak, self.low) = (mag, mag);
            self.dir = self.off.signum() as i32;
            return Push::Turn(self.dir);
        }
        // Nothing beyond the ends: it gives a little and comes back.
        Push::Follow(if wall { self.off.clamp(-0.6, 0.6) * 0.14 } else { self.off })
    }

    /// Whether it is pushing the pages now (a slider that comes under the pointer meanwhile is left alone).
    fn busy(&self, now: f64) -> bool {
        now - self.last < 0.18 && (self.done || self.off != 0.0)
    }
}

const TIMER_SWIPE: usize = 77;

/// Where a slider stands (0 to 1).
fn level_of(which: Act) -> f32 {
    with_app(|a| match which {
        Act::AppVol(i) => a.quick.sound.apps.get(i).map(|x| x.level).unwrap_or(0.0),
        Act::Volume => a.taskbar.volume.map(|v| v.level).unwrap_or(0.0),
        Act::Screen(i) => a.quick.lights.get(i).map(|s| s.percent as f32 / 100.0).unwrap_or(0.0),
        Act::Seek => a.quick.media.as_ref().and_then(|m| m.at).map(|(p, l)| (p / l) as f32).unwrap_or(0.0),
        _ => a.taskbar.brightness.map(|b| b as f32 / 100.0).unwrap_or(0.0),
    })
    .unwrap_or(0.0)
}

fn slide_to(which: Act, v: f32) {
    let r = rect_of(which).unwrap_or_default();
    drag_to(which, r.x + r.w * v.clamp(0.0, 1.0));
    if which == Act::Seek {
        seek();
    }
}

/// The player goes to where the slider was let go.
fn seek() {
    let Some((at, _)) = with_app(|a| a.quick.media.as_ref().and_then(|m| m.at)).flatten() else { return };
    spawn("hull-seek", move || {
        sys::media::send(sys::media::Cmd::Seek(at));
    });
}

/// Where a control was drawn last.
fn rect_of(which: Act) -> Option<R> {
    with_app(|a| a.quick.hits.iter().find(|(_, h)| *h == which).map(|(r, _)| *r)).flatten()
}

/// Tab, an arrow, Home or End: to another control, along a slider, or to another page.
fn go(to: Go) {
    let Some((hits, key, detail, page)) = with_app(|a| (a.quick.hits.clone(), key_of(&a.quick), a.quick.detail, a.quick.page)) else { return };
    let side = match to {
        Go::Left => -1,
        Go::Right => 1,
        _ => 0,
    };
    if let Some(which) = key.filter(|k| side != 0 && slides(*k)) {
        return slide_to(which, ((level_of(which) + side as f32 * 0.05) * 20.0).round() / 20.0);
    }
    // Left and right turn the page until the keyboard is on a control; after that, where the line ends.
    let next = if key.is_none() && side != 0 && detail.is_none() { None } else { focus::step(&hits, key, to) };
    let Some(mut next) = next else {
        if side != 0 && detail.is_none() {
            go_page(page as i32 + side, false);
            with_app(|a| {
                if key.is_some() && a.quick.page != page {
                    (a.quick.key, a.quick.going) = (None, Some(if side > 0 { Go::First } else { Go::Last }));
                }
            });
        }
        return;
    };
    // A page's list moves on when the end of what shows of it is reached.
    let at = |k: Act| hits.iter().find(|h| h.1 == k).map(|h| h.0);
    let mut by = 0.0;
    if let (Some((top, bottom)), Some(r)) = (detail.and_then(|d| at(Act::WindowsSettings(d))).map(view::list_span), at(next)) {
        let (max, now) = with_app(|a| (a.quick.scroll_max, a.quick.scroll.target())).unwrap_or_default();
        let inside = |r: R| r.bottom() > top && r.y < bottom;
        let was = key.and_then(at).is_some_and(inside);
        if was || inside(r) {
            if matches!(to, Go::Down | Go::Next) && now < max && r.bottom() >= bottom - 1.0 {
                by = 44.0f32.min(max - now);
            } else if matches!(to, Go::Up | Go::Prev) && now > 0.0 && r.y <= top + 1.0 {
                by = -44.0f32.min(now);
            }
        }
        // Past the last that shows, but not the last there is: it stays there meanwhile.
        if by != 0.0 && !inside(r) {
            next = key.unwrap_or(next);
        }
    }
    with_app(|a| {
        let q = &mut a.quick;
        q.key = Some(next);
        if by != 0.0 {
            q.scroll.set(q.scroll.target() + by);
        }
        gdi::invalidate(q.hwnd);
    });
    super::tips::hover(tip(next));
}

/// The control the keyboard is on, when it is still there.
fn key_of(q: &Quick) -> Option<Act> {
    q.key.filter(|k| q.hits.iter().any(|h| h.1 == *k))
}

/// Enter or Space on a control.
fn press_key(key: Act) {
    let before = with_app(|a| a.quick.detail).flatten();
    super::tips::close();
    act(key);
    with_app(|a| {
        let q = &mut a.quick;
        // Into a control's page: to its first control. Back: to the one it was opened from.
        if q.pres.open && q.detail != before {
            (q.key, q.going) = (before.map(Act::Open), Some(Go::First));
            // What a key opens does not move.
            q.detail_t.set(1.0);
            gdi::invalidate(q.hwnd);
        }
    });
}

/// What resting on a button that has only a picture says.
fn tip(on: Act) -> Option<super::tips::Tip> {
    let r = rect_of(on)?;
    let (text, command) = match on {
        Act::Edit => ("Edit controls", "edit-controls"),
        Act::Settings => ("Windows settings", "windows-settings"),
        Act::Power => ("Power", ""),
        // Its name is beside it everywhere but at the foot.
        Act::Toggle("lock") if r.w < 33.0 => ("Lock screen", "lock"),
        Act::Open(Detail::Sound) if r.w < 41.0 => ("App volumes and output", "mixer"),
        Act::Back => ("Back", ""),
        Act::Rescan => ("Look again", ""),
        Act::LimitsAnew => ("Refresh", ""),
        Act::LimitsEmails if config::get().limit_emails => ("Hide the addresses", ""),
        Act::LimitsEmails => ("Show the addresses", ""),
        Act::Reveal => ("Show the password", ""),
        Act::MediaPrev => ("Previous track", "previous"),
        Act::MediaToggle => ("Play or pause", "play"),
        Act::MediaNext => ("Next track", "next"),
        Act::AddPage => ("Add a page", ""),
        Act::Hint => ("Drag a control to move it, onto the bar or the dock too.\nHeld at a side, it goes to the next page.\nRight-click one for its sizes.", ""),
        Act::Remove(_) => ("Remove", ""),
        _ => return None,
    };
    let at = with_app(|a| {
        let (o, s) = (a.quick.origin, a.quick.surf.scale);
        gdi::rect(o.0 + (r.x * s) as i32, o.1 + (r.y * s) as i32, o.0 + (r.right() * s) as i32, o.1 + (r.bottom() * s) as i32)
    })?;
    Some(super::tips::Tip { text: text.into(), command, at: super::tips::above(at) })
}

/// The wheel or two fingers over the panel: a slider, a page's list, or the pages.
fn on_wheel(hwnd: HWND, sideways: bool, delta: i32, x: i32, y: i32) {
    let hit = hit_at(x, y).map(|h| h.0);
    let now = util::uptime();
    let Some((busy, detail)) = with_app(|a| (a.quick.swipe.busy(now), a.quick.detail.is_some())) else { return };
    let notch = delta % 120 == 0;
    if let Some(which) = hit.filter(|h| !sideways && !busy && slides(*h)) {
        // 5 a notch; two fingers move it as finely as they move.
        let cur = level_of(which);
        let mut next = cur + delta as f32 / 120.0 * 0.05;
        if notch {
            next = (next * 20.0).round() / 20.0;
        } else if which == Act::Bright {
            // Brightness has whole steps: what is less than one waits.
            next = cur + BRIGHT_REST.with(|r| {
                let sum = r.get() + next - cur;
                let whole = (sum * 100.0).trunc() / 100.0;
                r.set(sum - whole);
                whole
            });
            if next == cur {
                return;
            }
        }
        slide_to(which, next);
        return;
    }
    // A list: the hidden controls', a page's, or the controls themselves where the screen has no room for all of them.
    let took = with_app(|a| {
        let q = &mut a.quick;
        let (px, py) = q.surf.dip(x, y);
        let over = q.side.is_some_and(|s| s.contains(px, py));
        if !(over || detail || !sideways && q.scroll_max > 0.0) {
            return false;
        }
        if !sideways {
            let (t, max) = if over { (&mut q.side_scroll, q.side_max) } else { (&mut q.scroll, q.scroll_max) };
            let to = (t.target() - delta as f32 / 120.0 * 60.0).clamp(0.0, max);
            // Fingers are followed as they go; a wheel's jump is smoothed.
            if notch { t.to(to, 160, Curve::Out) } else { t.set(to) }
            gdi::invalidate(hwnd);
        }
        true
    });
    if took == Some(true) {
        return;
    }
    let pages = view::pages(&config::get().controls);
    let turn = with_app(|a| {
        let q = &mut a.quick;
        let d = if sideways { delta } else { -delta };
        match q.swipe.push(d, now, q.page == 0, q.page + 1 >= pages) {
            Push::Nothing => None,
            Push::Turn(d) => Some(q.page as i32 + d),
            Push::Follow(off) => {
                // Not while the last turn is still arriving.
                if q.page_x.done() && pages > 1 && !anim::reduced() {
                    q.page_x.set(q.page as f32 + off);
                    q.hover = None;
                    gdi::invalidate(hwnd);
                }
                None
            }
        }
    })
    .flatten();
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_SWIPE, 150, None);
    }
    if let Some(p) = turn {
        go_page(p, true);
    }
}

thread_local! {
    static BRIGHT_REST: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// The fingers stopped before a page turned: it goes back to its place.
fn swipe_over(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_SWIPE);
    }
    with_app(|a| {
        let q = &mut a.quick;
        if !q.swipe.done {
            q.swipe = Swipe::default();
            if q.page_x.done() && q.page_x.value() != q.page as f32 {
                q.page_x.to(q.page as f32, 220, Curve::Out);
                gdi::invalidate(hwnd);
            }
        }
    });
}

/// Goes to a page of the grid (kept within them).
fn go_page(p: i32, animate: bool) {
    let n = view::pages(&config::get().controls) as i32;
    with_app(|a| {
        let q = &mut a.quick;
        let p = p.clamp(0, n - 1) as usize;
        if p == q.page && q.page_x.done() && q.page_x.value() == p as f32 {
            return;
        }
        q.page = p;
        q.scroll.set(0.0);
        q.hover = None;
        // One the fingers are moving already only has to arrive.
        let curve = if q.page_x.done() && q.page_x.value().fract() != 0.0 { Curve::Out } else { Curve::InOut };
        if animate { q.page_x.to(p as f32, if anim::reduced() { 1 } else { 240 }, curve) } else { q.page_x.set(p as f32) }
        gdi::invalidate(q.hwnd);
    });
}

fn power(which: Act) {
    use windows::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, SHTDN_REASON_MAJOR_OTHER};
    match which {
        Act::SignOut => unsafe {
            let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER);
        },
        // shutdown.exe holds the shutdown privilege itself, so Hull needs none.
        Act::Restart => {
            let _ = std::process::Command::new("shutdown.exe").args(["/r", "/t", "0"]).spawn();
        }
        _ => {
            let _ = std::process::Command::new("shutdown.exe").args(["/s", "/t", "0"]).spawn();
        }
    }
}

/// A slider was dragged to `x` (DIPs in the panel).
fn drag_to(which: Act, x: f32) {
    let v = with_app(|a| {
        let r = a.quick.hits.iter().find(|(_, h)| *h == which).map(|(r, _)| *r)?;
        Some(((x - r.x) / r.w).clamp(0.0, 1.0))
    })
    .flatten();
    if let Some(v) = v {
        set_level(which, v);
    }
}

/// A slider goes to `v` (0 to 1): the control centre's, and those on the bar and the dock.
pub fn set_level(which: Act, v: f32) {
    match which {
        Act::Volume => {
            let _ = sys::audio::set_level(v);
            if v > 0.0 {
                let _ = sys::audio::set_muted(false);
            }
            with_app(|a| {
                a.taskbar.volume = Some(sys::audio::Volume { level: v, muted: false });
                redraw(a);
            });
        }
        Act::AppVol(i) => {
            let path = with_app(|a| {
                let p = a.quick.sound.apps.get_mut(i)?;
                p.level = v;
                p.muted &= v == 0.0;
                Some(p.path.clone())
            })
            .flatten();
            if let Some(path) = path {
                set_app_volume(path, v);
            }
        }
        Act::Bright => {
            let b = (v * 100.0).round() as u8;
            with_app(|a| {
                a.taskbar.brightness = Some(b);
                if let Some(s) = a.quick.snapshot.as_mut() {
                    s.brightness = Some(b);
                }
                redraw(a);
            });
            with_app(|a| {
                let main = MAIN_SCREEN.lock().ok().and_then(|m| m.clone());
                if let Some(s) = a.quick.lights.iter_mut().find(|s| match &main {
                    Some(id) => s.id == *id,
                    None => s.way == monitors::Way::BuiltIn,
                }) {
                    s.percent = b;
                }
            });
            set_brightness(None, b);
        }
        Act::Screen(i) => {
            let b = (v * 100.0).round() as u8;
            let main = MAIN_SCREEN.lock().ok().and_then(|m| m.clone());
            let of = with_app(|a| {
                let s = a.quick.lights.get_mut(i)?;
                s.percent = b;
                let own = s.way == monitors::Way::BuiltIn;
                let id = s.id.clone();
                if own || main.as_ref() == Some(&id) {
                    a.taskbar.brightness = Some(b);
                    if let Some(x) = a.quick.snapshot.as_mut() {
                        x.brightness = Some(b);
                    }
                }
                Some(if own { None } else { Some(id) })
            })
            .flatten();
            if let Some(id) = of {
                set_brightness(id, b);
            }
        }
        // Moved here at once; the player is told when it is let go.
        Act::Seek => {
            with_app(|a| {
                if let Some((p, l)) = a.quick.media.as_mut().and_then(|m| m.at.as_mut()) {
                    *p = *l * v as f64;
                }
            });
        }
        _ => {}
    }
    with_app(|a| gdi::invalidate(a.quick.hwnd));
}

/// Sets a program's volume on a worker, keeping only the latest value while one is being set.
fn set_app_volume(path: String, v: f32) {
    static PENDING: std::sync::Mutex<Option<(String, f32)>> = std::sync::Mutex::new(None);
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if let Ok(mut p) = PENDING.lock() {
        *p = Some((path, v));
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("hull-app-volume", || loop {
        while let Some((path, v)) = PENDING.lock().ok().and_then(|mut p| p.take()) {
            mixer::set_app(&path, v);
        }
        RUNNING.store(false, Ordering::SeqCst);
        // One that came in between: where the slider was let go.
        if PENDING.lock().map(|p| p.is_none()).unwrap_or(true) || RUNNING.swap(true, Ordering::SeqCst) {
            break;
        }
    });
}

// Where each control of the page was drawn last (DIPs in the panel), and where the page ends, for drops.
thread_local! {
    static PLACED: std::cell::RefCell<(Vec<Placed>, usize)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
    /// Something dragged is held where the controls scroll.
    static SCROLLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Since when something dragged has been held at the panel's left (-1) or right (1) side, to turn the page.
    static TURN: std::cell::Cell<Option<(i32, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

/// A control (or an item of the bar) dragged to the screen point `pt`: the place among the settings' entries it would
/// take, when it is over the open control centre. Held at a side, the page turns.
pub fn drop_index(pt: (i32, i32)) -> Option<usize> {
    let (hwnd, origin, scale, open, h, off) = with_app(|a| (a.quick.hwnd, a.quick.origin, a.quick.surf.scale, a.quick.pres.open && a.quick.detail.is_none(), a.quick.h.value(), a.quick.off))?;
    if !open {
        return None;
    }
    let (x, y) = ((pt.0 - origin.0) as f32 / scale - off.0, (pt.1 - origin.1) as f32 / scale - off.1);
    let inside = x >= M && x <= M + W && y >= M && y <= M + h;
    // Held near the top or the bottom, the controls scroll there, when they do.
    let by = if !inside { 0.0 } else if y < M + 64.0 { -1.0 } else if y > M + h - 48.0 { 1.0 } else { 0.0 };
    let scrolled = by != 0.0
        && with_app(|a| {
            let q = &mut a.quick;
            let to = (q.scroll.target() + by * 14.0).clamp(0.0, q.scroll_max);
            let moves = to != q.scroll.target();
            if moves {
                q.scroll.set(to);
                gdi::invalidate(hwnd);
            }
            moves
        })
        .unwrap_or(false);
    let side = if y < M || y > M + h {
        0
    } else if (x - M).abs() < 16.0 {
        -1
    } else if (x - (M + W)).abs() < 16.0 {
        1
    } else {
        0
    };
    let held = TURN.with(|t| {
        let was = t.get();
        match was {
            Some((s, since)) if s == side && side != 0 => {
                let go = since.elapsed().as_millis() > 450;
                if go {
                    t.set(Some((side, std::time::Instant::now())));
                }
                go
            }
            _ => {
                t.set((side != 0).then(|| (side, std::time::Instant::now())));
                false
            }
        }
    });
    if side != 0 || scrolled {
        SCROLLS.with(|s| s.set(scrolled));
        // Asks again while the pointer rests there.
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_DRAG, 120, None);
        }
    }
    if held {
        go_page(with_app(|a| a.quick.page).unwrap_or(0) as i32 + side, true);
    }
    if !inside {
        return None;
    }
    Some(PLACED.with(|p| {
        let p = p.borrow();
        view::place_for(&p.0, p.1, x, y)
    }))
}

/// Whether a screen point is over the hidden controls (they are there only while the control centre is edited).
pub fn over_hidden(pt: (i32, i32)) -> bool {
    with_app(|a| {
        let q = &a.quick;
        let (x, y) = q.surf.dip(pt.0 - q.origin.0, pt.1 - q.origin.1);
        q.pres.open && q.editing && q.side.is_some_and(|s| s.contains(x, y))
    })
    .unwrap_or(false)
}

/// Which of `SWITCHES` are on.
fn switched(a: &App) -> [bool; SWITCHES.len()] {
    let q = &a.quick;
    let (wifi, bluetooth, dark) = q.snapshot.as_ref().map(|s| (radio_on(s.wifi), radio_on(s.bluetooth), s.dark)).unwrap_or_default();
    SWITCHES.map(|id| match id {
        "wifi" => wifi,
        "bluetooth" => bluetooth,
        "airplane" => q.airplane,
        "dnd" => q.focus,
        "dark" => dark,
        "awake" => a.keep_awake,
        "mic" => q.mic_muted == Some(true),
        _ => q.hotspot == Some(true),
    })
}

/// Everything the panel shows, as it is now.
fn view_of(a: &App) -> View {
    let q = &a.quick;
    let s = q.snapshot.clone().unwrap_or_default();
    let sound = q.sound.clone();
    let pics = sound.apps.iter().map(|x| if x.path.is_empty() { super::icons::Icon::None } else { super::icons::get(&x.picture, 32) }).collect();
    View {
        snap: s.clone(),
        vol: a.taskbar.volume,
        bright: s.brightness.or(a.taskbar.brightness),
        media: q.media.clone(),
        art: q.art.as_ref().filter(|(t, _)| q.media.as_ref().is_some_and(|m| &m.title == t)).map(|(_, i)| i.clone()),
        power: q.power,
        power_x: q.power_x.value(),
        power_open: q.power_open,
        armed: q.armed.map(|(w, _)| w),
        hover: q.hover,
        pressed: q.pressed,
        on: SWITCHES.iter().copied().zip(q.toggles.iter().map(|t| t.value())).collect(),
        controls: config::get().controls.clone(),
        page: q.page,
        editing: q.editing,
        dragging: None,
        target: None,
        nets: q.nets.clone(),
        sel: q.sel.clone(),
        busy: q.busy.clone(),
        busy_dev: q.busy_dev.clone(),
        scanning: q.scanning,
        retype: q.retype.clone(),
        error: q.error.clone(),
        password: q.password.clone(),
        reveal: q.reveal,
        devices: q.devices.clone(),
        found: q.found.clone(),
        looking: q.looking,
        pin: q.pin.clone(),
        sound,
        pics,
        mic: q.mic_muted,
        projection: q.projection,
        screens: q.screens,
        layouts: q.layouts.clone(),
        layout: q.layout_now.clone(),
        hotspot: q.hotspot,
        scroll: 0.0,
        room: f32::MAX,
        alone: q.alone.is_some(),
        side_scroll: 0.0,
        hiding: super::itemdrag::target() == super::itemdrag::Target::Hide,
        lights: q.lights.clone(),
        tells: super::extras::ITEMS.iter().map(|i| (*i, a.extras.tell(i, config::get().clock_24h))).collect(),
        load: a.extras.load.clone(),
        graphs: a.extras.graphs.clone(),
        weather: a.extras.weather.clone(),
        timer: a.extras.timer.is_some(),
        todos: a.extras.plans.todos.clone(),
        events: {
            let now = super::extras::now();
            a.extras.events(now - 5, now + 7 * sys::when::DAY).into_iter().take(4).collect()
        },
        limits: a.extras.limits.clone(),
        limit_emails: config::get().limit_emails,
        limits_busy: a.extras.limits_busy,
        limit_waits: a.extras.places.iter().any(|p| p.tool == sys::limits::Tool::Claude && p.link == sys::limits::Link::Ours),
    }
}

/// The same for the picture of it in Settings: every control, nothing lit but what is on.
pub fn picture_view(a: &App) -> View {
    let on = SWITCHES.iter().copied().zip(switched(a).map(|on| if on { 1.0 } else { 0.0 })).collect();
    View { on, editing: true, hover: None, pressed: None, armed: None, ..view_of(a) }
}

/// What the controls show is asked again (Settings shows them).
pub fn ask_again() {
    if !super::shots::active() {
        refresh_async();
        refresh_more();
    }
}

fn render(a: &mut App) {
    let q = &mut a.quick;
    let hwnd = q.hwnd;
    if q.pres.gone() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if q.surf.w > 0 {
            q.surf.rest();
        }
        q.editing = false;
        q.detail = None;
        (q.alone, q.side) = (None, None);
        q.side_t.set(0.0);
        q.found.clear();
        return;
    }
    if !q.pres.open {
        // Closing: whatever was pressed here is let go.
        super::itemdrag::cancel();
    }
    let states = switched(a);
    let q = &mut a.quick;
    let out = if q.editing && q.detail.is_none() { 1.0 } else { 0.0 };
    if q.detail.is_some() || anim::reduced() {
        q.side_t.set(out);
    } else if q.side_t.target() != out {
        q.side_t.to(out, if out > 0.5 { 200 } else { 120 }, Curve::Out);
    }
    let mut moving = q.pres.moving() || !q.side_t.done() || !q.side_scroll.done() || !q.power_x.done() || !q.page_x.done() || !q.detail_t.done() || !q.scroll.done();
    for (t, on) in q.toggles.iter_mut().zip(states) {
        let target = if on { 1.0 } else { 0.0 };
        if (t.target() - target).abs() > f32::EPSILON {
            t.to(target, 180, Curve::Out);
        }
        moving |= !t.done();
    }
    if let Some((_, until)) = q.armed {
        if std::time::Instant::now() >= until {
            q.armed = None;
        }
    }
    let dragging = match super::itemdrag::moving() {
        Some(super::itemdrag::Source::Control(id)) => Some(id),
        _ => None,
    };
    let target = match super::itemdrag::target() {
        super::itemdrag::Target::Controls(i) => Some(i),
        _ => None,
    };
    let controls = config::get().controls.clone();
    q.page = q.page.min(view::pages(&controls) - 1);
    // Clear of what is at the screen's other end. Two panels one past the other share the room, three to two.
    let gap = q.surf.px(super::screens::GAP);
    let anchor = q.anchor.clear(q.surf.scale);
    let whole = anchor.room(gap) as f32 / q.surf.scale;
    let two = q.side_t.value() > 0.0;
    let over = two && !anchor.fits_two(q.surf.px(W), q.surf.px(W), gap);
    let room = if over { (whole - super::screens::GAP) * 0.6 } else { whole };
    let mut v = view_of(a);
    (v.dragging, v.target, v.room) = (dragging, target, room);
    let q = &mut a.quick;
    let kept = |t: &mut Tween, list: f32, shown: f32| {
        let max = (list - shown).max(0.0);
        if t.target() > max {
            t.set(max);
        }
        max
    };
    let (want, list, shown) = match q.detail {
        Some(d) => view::detail_height(&v, d),
        None => view::grid_height(&v),
    };
    q.scroll_max = kept(&mut q.scroll, list, shown);
    let (side_h, list, shown) = view::side_height(&v, if over { whole - super::screens::GAP - want } else { whole });
    q.side_max = kept(&mut q.side_scroll, list, shown);
    (v.scroll, v.side_scroll) = (q.scroll.value(), q.side_scroll.value());
    if q.h.value() == 0.0 || anim::reduced() {
        q.h.set(want);
    } else if (q.h.target() - want).abs() > 0.5 {
        q.h.to(want, 200, Curve::Out);
    }
    moving |= !q.h.done();
    let ph = q.h.value();
    let k = q.pres.t.value();
    let dk = q.detail_t.value();
    let page_x = q.page_x.value();
    let detail = q.detail;
    let (mut hits, mut side_hits) = (Vec::new(), Vec::new());
    let mut placed = (Vec::new(), 0);
    let (mut key, mut going) = (q.key, q.going);
    // Placed each time: whatever its height, it keeps its distance from the bar it opened from.
    let size = (q.surf.px(W), q.surf.px(ph));
    let (at, at2) = if two { anchor.place_two(size, (size.0, q.surf.px(side_h)), gap) } else { (anchor.place(size.0, size.1, gap), (0, 0)) };
    // The window is as large as what it holds.
    let first = if two { (at.0.min(at2.0), at.1.min(at2.1)) } else { at };
    q.origin = (first.0 - q.surf.px(M), first.1 - q.surf.px(M));
    let dips = |p: (i32, i32)| ((p.0 - first.0) as f32 / q.surf.scale, (p.1 - first.1) as f32 / q.surf.scale);
    let off = dips(at);
    q.off = off;
    q.side = two.then(|| R::new(M + dips(at2).0, M + dips(at2).1, W, side_h));
    let (side, st) = (q.side, q.side_t.value());
    let (ww, wh) = side.map_or((W, ph), |s| ((off.0 + W).max(s.right() - M), (off.1 + ph).max(s.bottom() - M)));
    let (ox, oy) = q.anchor.origin(W, ph, M);
    let (ox, oy) = (ox + off.0, oy + off.1);
    let (tx, ty) = q.anchor.toward(4.0 * (1.0 - k));
    q.surf.draw(ww + M * 2.0, wh + M * 2.0, |c| {
        if let Some(s) = side {
            // It comes out from behind the control centre.
            let (dx, dy) = if s.x < M + off.0 { (1.0, 0.0) } else if s.x > M + off.0 { (-1.0, 0.0) } else if s.y < M + off.1 { (0.0, 1.0) } else { (0.0, -1.0) };
            let d = 16.0 * (1.0 - st);
            let mut paint = |c: &mut draw::Canvas| {
                c.with_transform(1.0, 0.0, 0.0, dx * d, dy * d, |c| {
                    c.panel(s.x, s.y, s.w, s.h, 16.0);
                    view::paint_side(c, &v, s, &mut side_hits);
                })
            };
            if st < 1.0 { c.with_clip(0.0, 0.0, ww + M * 2.0, wh + M * 2.0, 0.0, st.max(0.02), paint) } else { paint(c) }
        }
        c.with_transform(0.96 + 0.04 * k, ox, oy, tx, ty, |c| {
            c.panel(M + off.0, M + off.1, W, ph, 16.0);
            // Its contents are placed as if it were alone.
            c.with_transform(1.0, 0.0, 0.0, off.0, off.1, |c| {
                let body = |c: &mut draw::Canvas, hits: &mut Vec<(R, Act)>, placed: &mut (Vec<Placed>, usize)| match detail {
                    Some(d) => view::paint_detail(c, &v, d, hits),
                    None => *placed = view::paint_grid(c, &v, page_x, hits),
                };
                let still = dk >= 1.0 && (ph - want).abs() < 0.5 && (page_x - v.page as f32).abs() < 0.001;
                if still {
                    body(c, &mut hits, &mut placed);
                    // The keyboard's place: a new page's first control is known only now.
                    if let Some(go) = going.take() && !hits.iter().any(|h| Some(h.1) == key) {
                        key = focus::step(&hits, None, go);
                    }
                    if let Some((r, _)) = hits.iter().find(|h| Some(h.1) == key) {
                        view::focus_ring(c, *r);
                    }
                } else {
                    // Between pages and heights: kept inside the panel; a page that opens slides in from its side.
                    c.with_clip(M, M, W, ph, 16.0, dk.clamp(0.02, 1.0), |c| {
                        let dx = (1.0 - dk) * if detail.is_some() { 22.0 } else { -22.0 };
                        c.with_transform(1.0, 0.0, 0.0, dx, 0.0, |c| body(c, &mut hits, &mut placed));
                    });
                }
            });
        });
    });
    // Where they are in the window. The hidden ones come last, for the keyboard too.
    hits.iter_mut().for_each(|h| (h.0.x, h.0.y) = (h.0.x + off.0, h.0.y + off.1));
    if q.editing {
        hits.extend(side_hits);
    }
    q.hits = hits;
    (q.key, q.going) = (key, going);
    PLACED.with(|p| *p.borrow_mut() = placed);
    q.surf.present(q.origin.0, q.origin.1, k);
    if moving {
        anim::frame(hwnd);
    }
    // Something is going on: the ring of dots turns.
    if v.scanning || v.looking || v.limits_busy && q.detail == Some(Detail::Limits) || v.busy.is_some() || v.busy_dev.is_some() {
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_SPIN, 100, None);
        }
    }
}

const TIMER_SPIN: usize = 78;

/// The control an action belongs to (to drag it out, or for its menu).
fn control_of(act: Act) -> Option<&'static str> {
    Some(match act {
        Act::Toggle(id) => id,
        Act::Open(d) => d.id(),
        Act::PowerMode(_) => "power",
        Act::Bright | Act::Screen(_) => "brightness",
        Act::Volume => "volume",
        Act::MediaPrev | Act::MediaToggle | Act::MediaNext | Act::Seek => "media",
        Act::Timer(_) | Act::TimerHold | Act::TimerMore | Act::TimerStop => "timer",
        Act::Todo(_) | Act::TodoAdd => "todo",
        _ => return None,
    })
}

/// The control at a point of the panel: its place among the settings' entries, and its id.
fn control_at(x: i32, y: i32) -> Option<(usize, &'static str)> {
    let (dx, dy) = with_app(|a| {
        let (p, off) = (a.quick.surf.dip(x, y), a.quick.off);
        (p.0 - off.0, p.1 - off.1)
    })?;
    PLACED.with(|p| p.borrow().0.iter().find(|p| p.r.contains(dx, dy)).and_then(|p| config::control(&p.id).map(|c| (p.at, c.id))))
}

/// A right click: what can be done with a control, a network or a device.
fn context_menu(x: i32, y: i32) {
    let mut pt = windows::Win32::Foundation::POINT { x, y };
    let hwnd = with_app(|a| a.quick.hwnd).unwrap_or_default();
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt);
    }
    let at = menu::At::Point(pt.x, pt.y);
    let hit = hit_at(x, y).map(|h| h.0);
    let back = || {
        // The panel keeps the keyboard, unless something else was clicked.
        let h = with_app(|a| a.quick.hwnd).unwrap_or_default();
        unsafe {
            let _ = SetTimer(Some(h), TIMER_FOCUS, 60, None);
        }
    };
    match hit {
        Some(Act::Net(i)) => {
            let Some(n) = with_app(|a| a.quick.nets.iter().flatten().flatten().nth(i).cloned()).flatten() else { return };
            let mut e = Vec::new();
            if n.connected {
                e.push(Entry::item(1, icon::CLOSE, "Disconnect"));
            } else {
                e.push(Entry::item(2, icon::WIFI, "Connect"));
            }
            if n.profile.is_some() {
                e.push(Entry::item(3, icon::TRASH, "Forget"));
            }
            e.push(Entry::Sep);
            e.push(Entry::item(4, icon::SETTINGS, "Wi-Fi settings"));
            let state = if n.connected { "Connected" } else if n.profile.is_some() { "Saved" } else if n.secured { "Secured" } else { "Open" };
            menu::open((n.ssid.clone(), state.into(), Some(Mark::Icon(icon::WIFI))), e, at, move |id| match id {
                1 => act(Act::NetLeave(i)),
                2 if view::wants_password(&n, None) => act(Act::Net(i)),
                2 => act(Act::NetJoin(i)),
                3 => act(Act::NetForget(i)),
                _ => act(Act::WindowsSettings(Detail::Wifi)),
            }, back);
        }
        Some(Act::Dev(i)) => {
            let Some(d) = with_app(|a| a.quick.devices.iter().flatten().nth(i).cloned()).flatten() else { return };
            let mut e = Vec::new();
            if d.can_connect() {
                e.push(Entry::item(1, if d.connected { icon::CLOSE } else { icon::BLUETOOTH }, if d.connected { "Disconnect" } else { "Connect" }));
            }
            e.push(Entry::item(2, icon::TRASH, "Forget"));
            e.push(Entry::Sep);
            e.push(Entry::item(3, icon::SETTINGS, "Bluetooth settings"));
            menu::open((d.name.clone(), if d.connected { "Connected".into() } else { "Not connected".into() }, Some(Mark::Icon(icon::BLUETOOTH))), e, at, move |id| match id {
                1 => act(Act::DevConnect(i)),
                2 => act(Act::DevForget(i)),
                _ => act(Act::WindowsSettings(Detail::Bluetooth)),
            }, back);
        }
        _ => {
            let here = control_at(x, y);
            // A control of the grid; elsewhere on the panel (or on a page), the control centre's own menu.
            let Some((at_entry, id)) = here.or_else(|| hit.and_then(control_of).map(|id| (usize::MAX, id))) else {
                let e = vec![Entry::item(1, icon::PENCIL, "Edit controls"), Entry::item(2, icon::SLIDERS, "Hull settings")];
                menu::open(("Control centre".into(), String::new(), Some(Mark::Icon(icon::SLIDERS))), e, at, |id| if id == 1 { act(Act::Edit) } else { act(Act::Toggle("hullsettings")) }, back);
                return;
            };
            let c = config::get();
            let Some(k) = config::control(id) else { return };
            let size = c.controls.get(at_entry).and_then(|e| config::control_entry(e)).map(|e| e.1);
            let mut e = Vec::new();
            if let Some(d) = Detail::of(id) {
                e.push(Entry::item(1, icon::CHEVRON, format!("Open {}", d.title())));
            }
            if !settings_uri(id).is_empty() {
                e.push(Entry::item(2, icon::SETTINGS, "Windows settings"));
            }
            if let Some(now) = size.filter(|_| k.sizes.len() > 1) {
                if !e.is_empty() {
                    e.push(Entry::Sep);
                }
                e.extend(size_entries(k, now));
            }
            if !e.is_empty() {
                e.push(Entry::Sep);
            }
            let can_bar = config::BAR_ITEMS.iter().any(|b| b.0 == id);
            if can_bar && c.zone_of(id).is_none() {
                e.push(Entry::item(3, icon::PIN, if c.bar_is_empty() { "Add to the dock" } else { "Add to the top bar" }));
            }
            e.push(Entry::item(4, icon::PENCIL, "Edit controls"));
            if at_entry != usize::MAX {
                e.push(Entry::item(5, icon::MINUS, "Remove"));
            }
            menu::open((k.label.into(), String::new(), Some(Mark::Icon(super::topbar::icon_of(id)))), e, at, move |pick| match pick {
                1 => {
                    if let Some(d) = Detail::of(id) {
                        act(Act::Open(d));
                    }
                }
                2 => {
                    close(false);
                    super::opening::uri(settings_uri(id));
                }
                3 => {
                    // The right end of whichever bar is in use.
                    config::update(|c| {
                        let z = if c.bar_is_empty() { 4 } else { 2 };
                        c.set_zone(id, Some(z));
                    });
                    super::apply_layout_change();
                }
                4 => act(Act::Edit),
                5 => act(Act::Remove(at_entry)),
                n if n >= 10 => {
                    config::update(|c| resize(c, id, n));
                    with_app(|a| gdi::invalidate(a.quick.hwnd));
                    super::settings::refresh();
                }
                _ => {}
            }, back);
        }
    }
}

/// The sizes a control can have, the smallest first, for its menu: numbered from 10 (see `resize`).
pub fn size_entries(k: &config::Control, now: config::Size) -> Vec<Entry> {
    let mut sizes: Vec<_> = k.sizes.to_vec();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = |s| config::SIZES.iter().position(|x| x.0 == s).unwrap_or(0);
    sizes.into_iter().map(|s| Entry::choice(10 + n(s) as u32, [icon::MINUS, icon::PAGE, icon::WINDOW, icon::GRID][n(s)], config::SIZES[n(s)].2, s == now)).collect()
}

/// Gives a control the size picked in its menu.
pub fn resize(c: &mut config::Config, id: &str, picked: u32) {
    let Some(s) = config::SIZES.get((picked as usize).wrapping_sub(10)).map(|s| s.0) else { return };
    if let Some(e) = c.controls.iter_mut().find(|e| config::entry_id(e) == id) {
        *e = config::entry_of(id, s);
    }
}

fn hit_at(x: i32, y: i32) -> Option<(Act, f32)> {
    with_app(|a| {
        let (dx, dy) = a.quick.surf.dip(x, y);
        a.quick.hits.iter().find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| (*h, dx))
    })
    .flatten()
}

/// The network whose password field shows.
fn field_of(q: &Quick) -> Option<usize> {
    if q.detail != Some(Detail::Wifi) || q.busy.is_some() {
        return None;
    }
    q.nets.iter().flatten().flatten().position(|n| q.sel.as_deref() == Some(n.ssid.as_str()) && view::wants_password(n, q.retype.as_deref()))
}

/// Screenshot mode: made-up networks, devices and programs, so no picture shows real ones; and a page opened.
pub fn shot(d: Option<Detail>, sel: &str, page: usize) {
    with_app(|a| {
        let q = &mut a.quick;
        let n = wifi::Net::sample;
        q.nets = Some(Ok(vec![n("Studio", 92, true, true, true), n("Studio guest", 80, true, true, false), n("Cafe Aurora", 64, false, false, false), n("Harbour 5G", 55, true, false, false), n("Annex", 30, true, false, false)]));
        let b = bt::Device::sample;
        q.devices = Some(vec![b("Headphones", bt::Kind::Audio, true, true), b("Desk mouse", bt::Kind::Mouse, true, true), b("Speaker", bt::Kind::Audio, true, false)]);
        let app = |name: &str, level| mixer::AppVolume { path: name.into(), picture: name.into(), name: name.into(), level, muted: false };
        q.sound = mixer::Sound {
            apps: vec![app("Browser", 0.8), app("Music", 0.55), app("Video call", 1.0)],
            outputs: vec![mixer::Output { id: "1".into(), name: "Speakers".into(), current: true }, mixer::Output { id: "2".into(), name: "Headphones".into(), current: false }],
        };
        let screen = |name: &str, way, percent, main| monitors::Screen { id: name.into(), name: name.into(), percent, way, main };
        q.lights = vec![screen("Built-in screen", monitors::Way::BuiltIn, 70, true), screen("Studio Display", monitors::Way::Ddc, 45, false), screen("Television", monitors::Way::Hdr, 80, false)];
        q.snapshot.get_or_insert_with(Snapshot::default).network = Some(sys::status::Network { name: "Studio".into(), internet: true, wifi: true });
        q.detail = d;
        q.detail_t.set(1.0);
        q.sel = (!sel.is_empty()).then(|| sel.to_string());
        q.page = page;
        q.page_x.set(page as f32);
        q.h.set(0.0);
        gdi::invalidate(q.hwnd);
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // Two panels: what is between them, or beside the shorter one, is not theirs.
            let r = gdi::window_rect(hwnd);
            let (x, y) = util::lparam_point(lparam);
            let inside = with_app(|a| {
                let q = &a.quick;
                let s = q.side?;
                let (x, y) = q.surf.dip(x - r.left, y - r.top);
                Some(s.contains(x, y) || R::new(M + q.off.0, M + q.off.1, W, q.h.value()).contains(x, y))
            });
            match inside.flatten() {
                Some(yes) => LRESULT(if yes { 1 } else { -1 }),
                None => draw::panel_hit(hwnd, lparam, M),
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = util::lparam_point(lparam);
            super::tips::close();
            let hit = hit_at(x, y);
            with_app(|a| (a.quick.pressed, a.quick.key) = (hit.map(|h| h.0), None));
            match hit {
                // Editing: the control is taken, to move.
                Some((Act::Slot(i), _)) => {
                    if let Some(e) = config::get().controls.get(i) {
                        super::itemdrag::press(super::itemdrag::Source::Control(config::entry_id(e).to_string()));
                    }
                }
                // A hidden one, too (a press that does not move shows it).
                Some((Act::Add(i), _)) => {
                    if let Some(k) = config::CONTROLS.get(i) {
                        super::itemdrag::press(super::itemdrag::Source::Control(k.id.to_string()));
                    }
                }
                Some((which, dx)) if slides(which) => {
                    with_app(|a| a.quick.drag = Some(which));
                    drag_to(which, dx);
                }
                // A toggle can be dragged out onto the bar (a press that does not move is a click).
                Some((h, _)) => {
                    if let Some(id) = control_of(h).filter(|_| with_app(|a| a.quick.detail.is_none()).unwrap_or(false)) {
                        super::itemdrag::press(super::itemdrag::Source::Control(id.to_string()));
                    }
                }
                None => {}
            }
            unsafe {
                SetCapture(hwnd);
            }
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let drag = with_app(|a| a.quick.drag).flatten();
            if let Some(which) = drag {
                let dx = with_app(|a| a.quick.surf.dip(x, y).0).unwrap_or(0.0);
                drag_to(which, dx);
                return LRESULT(0);
            }
            if super::itemdrag::on_move() {
                with_app(|a| a.quick.pressed = None);
                return LRESULT(0);
            }
            let hit = hit_at(x, y).map(|h| h.0);
            let changed = with_app(|a| {
                let c = a.quick.hover != hit;
                a.quick.hover = hit;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                super::tips::track_leave(hwnd);
                super::tips::hover(hit.and_then(tip));
            }
            LRESULT(0)
        }
        // The pointer left.
        0x02A3 => {
            with_app(|a| a.quick.hover = None);
            gdi::invalidate(hwnd);
            super::tips::hover(None);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            unsafe {
                let _ = ReleaseCapture();
            }
            let (pressed, dragged) = with_app(|a| (a.quick.pressed.take(), a.quick.drag.take())).unwrap_or((None, None));
            gdi::invalidate(hwnd);
            if dragged == Some(Act::Seek) {
                seek();
            }
            if super::itemdrag::release() {
                return LRESULT(0);
            }
            if dragged.is_none() {
                if let Some((h, _)) = hit_at(x, y) {
                    if Some(h) == pressed {
                        act(h);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let mut pt = windows::Win32::Foundation::POINT { x: util::loword(lparam.0 as usize) as i16 as i32, y: util::hiword(lparam.0 as usize) as i16 as i32 };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            }
            on_wheel(hwnd, msg == WM_MOUSEHWHEEL, util::hiword(wparam.0) as i16 as i32, pt.x, pt.y);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SPIN => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SPIN);
            }
            // The next painting sets it again while there is something to wait for.
            if with_app(|a| a.quick.pres.open).unwrap_or(false) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SWIPE => {
            swipe_over(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_DRAG => {
            // Something held at a side: ask again where it is (the page turns), until it is let go or moves away.
            if super::itemdrag::moving().is_none() || !super::itemdrag::on_move() || TURN.with(|t| t.get()).is_none() && !SCROLLS.with(|s| s.replace(false)) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_DRAG);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_FOCUS => {
            // A menu opened from here closed: the keyboard is the panel's again, unless something else was clicked.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_FOCUS);
            }
            let (open, menu) = with_app(|a| (a.quick.pres.open, a.menu.open.then_some(a.menu.hwnd))).unwrap_or((false, None));
            let fg = unsafe { GetForegroundWindow() };
            if open && menu.is_none() && fg != hwnd {
                let ours = with_app(|a| fg == a.menu.hwnd).unwrap_or(false);
                if fg.is_invalid() || ours { sys::tasks::activate(hwnd) } else { close(true) }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            context_menu(x, y);
            LRESULT(0)
        }
        WM_CHAR => {
            // The Wi-Fi password, while its field shows.
            let ch = char::from_u32(wparam.0 as u32).filter(|c| !c.is_control());
            let typed = with_app(|a| {
                let q = &mut a.quick;
                let field = field_of(q).is_some();
                if field && wparam.0 == 8 {
                    q.password.pop();
                } else if let Some(c) = ch.filter(|_| field && q.password.chars().count() < 63) {
                    q.password.push(c);
                }
                field
            })
            .unwrap_or(false);
            if typed {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Not for a menu opened from here.
            let to = HWND(lparam.0 as *mut _);
            if util::loword(wparam.0) as u32 == WA_INACTIVE && with_app(|a| a.menu.hwnd != to).unwrap_or(true) {
                close(true);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let (field, detail, sel, key) = with_app(|a| (field_of(&a.quick), a.quick.detail, a.quick.sel.is_some(), key_of(&a.quick))).unwrap_or((None, None, false, None));
            let down = |vk: i32| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) } < 0;
            match wparam.0 as u32 {
                // Esc: out of the field, then the page, then the panel.
                0x1B if detail.is_some() && sel => {
                    with_app(|a| open_row(&mut a.quick, None));
                    gdi::invalidate(hwnd);
                }
                // A page open by itself has nothing behind it.
                0x1B if detail.is_some() && with_app(|a| a.quick.alone.is_some()).unwrap_or(false) => close(false),
                // Back to the control the page was opened from, when the keyboard is in use.
                0x1B if detail.is_some() && key.is_some() => press_key(Act::Back),
                0x1B if detail.is_some() => show_detail(None, false),
                0x1B => close(false),
                // The password is typed with the keyboard still on its network: Enter joins.
                0x0D if field.is_some() && matches!(key, None | Some(Act::Net(_))) => {
                    if let Some(i) = field {
                        join(i);
                    }
                }
                // A space is a letter of the password while its field shows.
                k @ (0x0D | 0x20) if k == 0x0D || field.is_none() => {
                    if let Some(key) = key {
                        press_key(key);
                    }
                }
                // The menu key: what a right click offers.
                0x5D => {
                    if let Some(r) = key.and_then(rect_of) {
                        let s = with_app(|a| a.quick.surf.scale).unwrap_or(1.0);
                        context_menu((r.cx() * s) as i32, (r.cy() * s) as i32);
                    }
                }
                0x56 if field.is_some() && down(0x11) => {
                    let t: String = sys::apps::clipboard_text().unwrap_or_default().lines().next().unwrap_or("").chars().take(63).collect();
                    with_app(|a| a.quick.password.push_str(&t));
                    gdi::invalidate(hwnd);
                }
                k => {
                    if let Some(to) = Go::of(k, down(0x10)) {
                        go(to);
                    }
                }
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

/// Screenshot mode: networks and devices being looked for.
/// Filming: the next page of controls slides in.
pub fn film_page(page: usize) {
    with_app(|a| {
        a.quick.page = page;
        a.quick.page_x.to(page as f32, 260, Curve::Out);
        gdi::invalidate(a.quick.hwnd);
    });
}

/// Filming: the picture of what is playing.
pub fn film_art(title: &str, img: Option<std::sync::Arc<sys::image::Image>>) {
    with_app(|a| a.quick.art = img.map(|i| (title.to_string(), i)));
}

pub fn shot_scanning(on: bool) {
    with_app(|a| {
        (a.quick.scanning, a.quick.looking) = (on, on);
        gdi::invalidate(a.quick.hwnd);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_turns_one_page() {
        let mut s = Swipe::default();
        let mut turns = 0;
        // Fingers pushing, then the push fading for half a second after they lift.
        let mags = [4, 12, 30, 55, 70, 80, 85, 70, 60, 50, 40, 32, 26, 20, 16, 12, 9, 7, 5, 4, 3, 2, 1, 1];
        for (i, m) in mags.iter().enumerate() {
            if let Push::Turn(d) = s.push(*m, 10.0 + i as f64 * 0.02, false, false) {
                assert_eq!(d, 1);
                turns += 1;
            }
        }
        assert_eq!(turns, 1);
        // A second push before the first has faded out is a second page.
        let mut t = 10.0 + mags.len() as f64 * 0.02;
        for m in [20, 45, 70, 80, 60] {
            t += 0.02;
            turns += (s.push(m, t, false, false) == Push::Turn(1)) as i32;
        }
        assert_eq!(turns, 2);
    }

    #[test]
    fn small_pushes_follow_and_the_ends_hold() {
        let mut s = Swipe::default();
        assert_eq!(s.push(42, 1.0, false, false), Push::Follow(0.1));
        let mut s = Swipe::default();
        for i in 0..40 {
            assert!(matches!(s.push(60, 1.0 + i as f64 * 0.02, false, true), Push::Follow(x) if x < 0.1), "no page after the last");
        }
        // A wheel: a page a notch.
        let mut s = Swipe::default();
        assert_eq!(s.push(120, 5.0, false, false), Push::Turn(1));
        assert_eq!(s.push(-120, 5.3, false, false), Push::Turn(-1));
    }
}
