//! What the control centre looks like: the grid of controls (four columns, pages), and a page of its own for Wi-Fi,
//! Bluetooth, sound, screens and keyboard layouts. `quick` holds the state and does the work; this file only draws it and
//! says what is where.

use super::config::{self, PAGE, Size};
use super::draw::{self, R, Text, icon, theme};
use super::extras::{self, Tell};
use super::quick::{Act, Detail, Snapshot};
use crate::sys::{self, bt, extra, media::Now, mixer, status::RadioOn, wifi};

pub const W: f32 = 340.0;
/// Room around the panel for its shadow.
pub const M: f32 = 28.0;
pub const PAD: f32 = 16.0;
pub const INNER: f32 = W - PAD * 2.0;
const GAP: f32 = 8.0;
const ROW_GAP: f32 = 10.0;
const EDIT_HEAD: f32 = 44.0;
const CHIP_H: f32 = 36.0;
/// The detail pages' header and their list's greatest height.
const HEAD_H: f32 = 44.0;
const LIST_MAX: f32 = 372.0;
const DETAIL_FOOT: f32 = 44.0;

/// Everything the panel shows, copied out of the app before drawing.
pub struct View {
    pub snap: Snapshot,
    pub vol: Option<sys::audio::Volume>,
    pub bright: Option<u8>,
    pub media: Option<Now>,
    pub art: Option<std::sync::Arc<sys::image::Image>>,
    pub power: Option<sys::power::Mode>,
    pub power_x: f32,
    pub power_open: bool,
    pub armed: Option<Act>,
    pub hover: Option<Act>,
    pub pressed: Option<Act>,
    /// How far on each switch is (animated), by control.
    pub on: Vec<(&'static str, f32)>,
    pub controls: Vec<String>,
    pub page: usize,
    pub editing: bool,
    /// The control being moved (dimmed where it was), and where it would land.
    pub dragging: Option<String>,
    pub target: Option<usize>,
    pub nets: Option<Result<Vec<wifi::Net>, wifi::Why>>,
    /// The network or device opened in its list, the one being worked on, and what went wrong with one.
    pub sel: Option<String>,
    pub busy: Option<String>,
    pub busy_dev: Option<String>,
    pub scanning: bool,
    /// A saved network whose password is asked for again.
    pub retype: Option<String>,
    pub error: Option<(String, String)>,
    pub password: String,
    pub reveal: bool,
    pub devices: Option<Vec<bt::Device>>,
    pub found: Vec<bt::Device>,
    pub looking: bool,
    pub pin: Option<(String, bool)>,
    pub sound: mixer::Sound,
    pub pics: Vec<super::icons::Icon>,
    pub mic: Option<bool>,
    pub projection: Option<extra::Projection>,
    pub screens: u32,
    pub layouts: Vec<extra::Layout>,
    pub layout: Option<extra::Layout>,
    pub hotspot: Option<bool>,
    pub scroll: f32,
    /// The screens that can be dimmed.
    pub lights: Vec<sys::monitors::Screen>,
    /// What the items that tell something say, and what their pages are made of (see `extras`).
    pub tells: Vec<(&'static str, Tell)>,
    pub load: sys::load::Load,
    pub graphs: [Vec<f32>; 3],
    pub weather: Option<sys::weather::Weather>,
    /// A timer is there (running or held).
    pub timer: bool,
    pub todos: Vec<sys::plans::Todo>,
    pub events: Vec<sys::ics::Event>,
    pub limits: Vec<sys::limits::Account>,
}

impl View {
    fn amount(&self, id: &str) -> f32 {
        self.on.iter().find(|o| o.0 == id).map(|o| o.1).unwrap_or(0.0)
    }
    fn hot(&self, a: Act) -> bool {
        self.hover == Some(a)
    }
    fn tell(&self, id: &str) -> Option<&Tell> {
        self.tells.iter().find(|t| t.0 == id).map(|t| &t.1)
    }
}

pub fn radio_on(r: Option<RadioOn>) -> bool {
    r == Some(RadioOn::On)
}

// ------------------------------------------------------------------------------------------------------------------ grid

/// A control in its place.
#[derive(Clone, Debug)]
pub struct Placed {
    /// Its place among the settings' entries.
    pub at: usize,
    pub id: String,
    pub size: Size,
    pub r: R,
}

fn span(s: Size) -> usize {
    match s {
        Size::Small => 1,
        Size::Medium => 2,
        _ => 4,
    }
}

fn height_of(id: &str, s: Size) -> f32 {
    match (s, id) {
        (Size::Small, _) => 92.0,
        (Size::Medium, _) => 52.0,
        (Size::Large, "power") => 36.0,
        (Size::Large, "media" | "cpu" | "memory" | "disk" | "network") => 64.0,
        (Size::Large, _) => 40.0,
        (Size::Full, "media") => 132.0,
        (Size::Full, "weather") => 52.0 + 86.0,
        (Size::Full, "timer") => 52.0 + 42.0,
        (Size::Full, "limits") => 52.0 + 30.0 * 4.0 + 6.0,
        (Size::Full, "volume") => 40.0 + 8.0 + 34.0 * 3.0 + 4.0,
        (Size::Full, "mixer") => 44.0 + 36.0 * 4.0 + 6.0,
        (Size::Full, _) => 52.0 + 34.0 * 4.0 + 6.0,
    }
}

/// How many pages the entries make. Pure.
pub fn pages(entries: &[String]) -> usize {
    entries.iter().filter(|e| *e == PAGE).count() + 1
}

/// Where one page's entries begin and end among all of them. Pure.
pub fn page_range(entries: &[String], page: usize) -> (usize, usize) {
    let breaks: Vec<usize> = entries.iter().enumerate().filter(|(_, e)| *e == PAGE).map(|(i, _)| i).collect();
    let from = if page == 0 { 0 } else { breaks.get(page - 1).map(|b| b + 1).unwrap_or(entries.len()) };
    (from, breaks.get(page).copied().unwrap_or(entries.len()))
}

/// Lays one page's controls out from (x0, y0) across `inner`, in their order, on four columns: each takes the next place
/// that it fits in its row, else a new row. `shows`: whether a control has something to show now. Returns the places and
/// the bottom. Pure.
pub fn layout(entries: &[String], page: usize, x0: f32, y0: f32, inner: f32, shows: impl Fn(&str) -> bool) -> (Vec<Placed>, f32) {
    let (from, to) = page_range(entries, page);
    let col_w = (inner - GAP * 3.0) / 4.0;
    let mut out = Vec::new();
    let (mut y, mut col, mut row_h) = (y0, 0usize, 0.0f32);
    for (i, e) in entries.iter().enumerate().take(to).skip(from) {
        let Some((c, size)) = config::control_entry(e) else { continue };
        if !shows(c.id) {
            continue;
        }
        let n = span(size);
        if col + n > 4 {
            y += row_h + ROW_GAP;
            (col, row_h) = (0, 0.0);
        }
        let h = height_of(c.id, size);
        let w = col_w * n as f32 + GAP * (n - 1) as f32;
        out.push(Placed { at: i, id: c.id.to_string(), size, r: R::new(x0 + col as f32 * (col_w + GAP), y, w, h) });
        col += n;
        row_h = row_h.max(h);
    }
    (out, if col > 0 { y + row_h } else { y })
}

/// The place an entry dropped at (x, y) takes: before the first control the point is above or to the left of (in reading
/// order), else the page's end. Pure.
pub fn place_for(placed: &[Placed], end: usize, x: f32, y: f32) -> usize {
    placed.iter().find(|p| y < p.r.y || (y < p.r.bottom() && x < p.r.cx())).map(|p| p.at).unwrap_or(end)
}

/// The controls not in the control centre now (offered while editing).
fn missing(v: &View) -> Vec<&'static str> {
    config::CONTROLS.iter().map(|c| c.id).filter(|id| !v.controls.iter().any(|x| config::entry_id(x) == *id)).collect()
}

fn shows(v: &View, id: &str) -> bool {
    v.editing
        || match id {
            "brightness" => v.bright.is_some(),
            "media" => v.media.is_some(),
            "power" => v.power.is_some(),
            "battery" => v.snap.battery.is_some(),
            "mic" => v.mic.is_some(),
            _ => true,
        }
}

/// The grid page's height, for the page that shows.
pub fn grid_height(v: &View) -> f32 {
    let mut h = PAD + if v.editing { EDIT_HEAD } else { 0.0 };
    let (_, bottom) = layout(&v.controls, v.page, 0.0, 0.0, INNER, |id| shows(v, id));
    h += bottom.max(if v.editing { 56.0 } else { 0.0 }) + 14.0;
    if v.editing || pages(&v.controls) > 1 {
        h += 18.0;
    }
    if v.editing {
        let n = missing(v).len();
        if n > 0 {
            h += 22.0 + n.div_ceil(2) as f32 * (CHIP_H + 8.0) + 6.0;
        }
    }
    h += 1.0 + 12.0 + 32.0;
    if v.power_open && !v.editing {
        h += 8.0 + 36.0;
    }
    h + PAD
}

fn press_scale(v: &View, act: Act) -> f32 {
    if v.pressed == Some(act) { 0.97 } else { 1.0 }
}

/// What a button-like control shows and does.
struct Spec {
    icon: &'static str,
    label: &'static str,
    sub: String,
    /// A switch (its amount on), or not.
    on: Option<f32>,
    detail: Option<Detail>,
}

fn onoff(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

fn spec(v: &View, id: &str) -> Spec {
    let label = config::control(id).map(|c| c.label).unwrap_or("");
    let s = |icon: &'static str, sub: String, switch: bool| Spec { icon, label, sub, on: switch.then(|| v.amount(id)), detail: Detail::of(id) };
    let radio = |r: Option<RadioOn>| match r {
        Some(RadioOn::On) => "On".to_string(),
        Some(RadioOn::Missing) => "None".into(),
        _ => "Off".into(),
    };
    match id {
        "wifi" => {
            let on = radio_on(v.snap.wifi);
            let name = v.snap.network.as_ref().filter(|n| n.wifi && on).map(|n| n.name.clone());
            s(if on { icon::WIFI } else { icon::WIFI_OFF }, name.unwrap_or_else(|| radio(v.snap.wifi)), true)
        }
        "bluetooth" => {
            let on = radio_on(v.snap.bluetooth);
            let names: Vec<&str> = v.devices.iter().flatten().filter(|d| d.connected && on).map(|d| d.name.as_str()).collect();
            let sub = match names.len() {
                0 => radio(v.snap.bluetooth),
                1 => names[0].to_string(),
                n => format!("{n} devices"),
            };
            s(icon::BLUETOOTH, sub, true)
        }
        "airplane" => s(icon::PLANE, onoff(v.amount(id) > 0.5), true),
        "dnd" => s(if v.amount(id) > 0.5 { icon::DND_F } else { icon::DND }, onoff(v.amount(id) > 0.5), true),
        "dark" => s(icon::CONTRAST, onoff(v.amount(id) > 0.5), true),
        "awake" => s(icon::CUP, onoff(v.amount(id) > 0.5), true),
        "hotspot" => s(icon::HOTSPOT, v.hotspot.map(onoff).unwrap_or_else(|| "Off".into()), true),
        "mic" => s(if v.mic == Some(true) { icon::MIC_OFF } else { icon::MIC }, if v.mic == Some(true) { "Muted".into() } else { "On".into() }, true),
        "nightlight" => s(icon::SUNSET, "Windows".into(), false),
        "hullsettings" => s(icon::SLIDERS, "Open".into(), false),
        "mixer" => s(icon::MIXER, match v.sound.apps.iter().filter(|a| !a.path.is_empty()).count() { 0 => "Sound".into(), 1 => "1 app".into(), n => format!("{n} apps") }, false),
        "project" => s(icon::PROJECT, v.projection.and_then(|p| extra::PROJECTIONS.iter().find(|x| x.0 == p)).map(|x| x.2.to_string()).unwrap_or_else(|| "Screens".into()), false),
        "cast" => s(icon::CAST, "Wireless".into(), false),
        "keyboard" => s(icon::KEYBOARD, v.layout.as_ref().map(|l| l.short.clone()).unwrap_or_default(), false),
        "screenshot" => s(icon::CROP, "Choose area".into(), false),
        "record" => s(icon::RECORD, "Snipping Tool".into(), false),
        "color-picker" => s(icon::DROPPER, "Any colour".into(), false),
        "lock" => s(icon::LOCK, "Now".into(), false),
        "accessibility" => s(icon::PERSON, "Windows".into(), false),
        _ if extras::is_mine(id) => match v.tell(id) {
            Some(t) => s(t.icon, t.sub.lines().next().unwrap_or("").to_string(), false),
            None => s(icon::SETTINGS, String::new(), false),
        },
        "battery" => {
            let sub = match v.snap.battery {
                Some(b) if b.charging => "Charging".to_string(),
                Some(b) if b.on_ac => "Plugged in".into(),
                Some(_) => "On battery".into(),
                None => "None".into(),
            };
            s(icon::BATTERY, sub, false)
        }
        _ => s(icon::SETTINGS, String::new(), false),
    }
}

fn card(c: &mut draw::Canvas, r: R, rad: f32, hot: bool) {
    c.rrect(r.x, r.y, r.w, r.h, rad, if hot { theme::fill_hover() } else { theme::fill() });
    c.rrect_line(r.x, r.y, r.w, r.h, rad, theme::border(), 1.0);
}

/// The round button of a control, with its icon.
fn round(c: &mut draw::Canvas, v: &View, act: Act, sp: &Spec, b: R, size: f32) {
    let on = sp.on.unwrap_or(0.0);
    c.with_transform(press_scale(v, act), b.cx(), b.cy(), 0.0, 0.0, |c| {
        let off = if v.hot(act) { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.5) };
        // A muted microphone is a warning, not a switch that is on.
        let full = if matches!(act, Act::Toggle("mic")) { theme::DANGER } else { theme::accent() };
        c.knob(b.cx(), b.cy(), b.w / 2.0, off.lerp(full, on), None);
        if on < 0.5 {
            c.knob(b.cx(), b.cy(), b.w / 2.0, theme::border(), Some(1.0));
        }
        c.icon(sp.icon, b.cx(), b.cy(), size, theme::text().lerp(theme::on_accent(), on), 1.8);
    });
    // How full it is, around it.
    if let Act::Toggle(id) = act {
        if let Some((l, warn)) = v.tell(id).and_then(|t| Some((t.level?, t.warn))) {
            c.arc(b.cx(), b.cy(), b.w / 2.0 - 1.0, l, if warn { theme::low() } else { theme::accent() }, 2.4);
        }
    }
}

/// A large tile of something that is read all the time: its name, its number, and how it went.
fn load_tile(c: &mut draw::Canvas, v: &View, id: &'static str, r: R, hits: &mut Vec<(R, Act)>) {
    let Some(t) = v.tell(id) else { return };
    let act = Act::Open(Detail::Load);
    card(c, r, 14.0, v.hot(act));
    let label = config::control(id).map(|c| c.label).unwrap_or("");
    let col = if t.warn { theme::low() } else { theme::accent() };
    c.icon(t.icon, r.x + 22.0, r.cy(), 18.0, theme::text_2(), 1.7);
    c.text(label, r.x + 42.0, r.y + 13.0, 120.0, 18.0, &Text::new(12.5, theme::text()).w(600));
    c.text(&t.sub, r.x + 42.0, r.y + 32.0, 150.0, 16.0, &Text::new(11.5, theme::muted()).num());
    let g = R::new(r.right() - 116.0, r.y + 14.0, 102.0, r.h - 28.0);
    match id {
        "disk" => meter(c, R::new(g.x, r.cy() - 3.0, g.w, 6.0), t.level.unwrap_or(0.0), col),
        "network" => c.bars(g, &extras::scaled(&t.graph), col.alpha(0.85)),
        _ => c.bars(g, &t.graph, col.alpha(0.85)),
    }
    hits.push((r, act));
}

/// How full something is, as a line.
fn meter(c: &mut draw::Canvas, r: R, part: f32, col: draw::Color) {
    c.rrect(r.x, r.y, r.w, r.h, r.h / 2.0, theme::fill_sel().alpha(1.6));
    if part > 0.0 {
        c.rrect(r.x, r.y, (r.w * part.min(1.0)).max(r.h), r.h, r.h / 2.0, col);
    }
}

/// One day of the weather, in a column.
fn day_column(c: &mut draw::Canvas, d: &sys::weather::Day, today: i64, r: R) {
    let name = if d.day == today { "Today".into() } else { extras::day_said(d.day, today - 1) };
    let name = if name == "Tomorrow" { "Today".to_string() } else { name };
    c.text(&name, r.x, r.y, r.w, 16.0, &Text::new(11.0, theme::muted()).w(500).center());
    c.icon(extras::sky_icon(d.code, true), r.cx(), r.y + 31.0, 20.0, theme::text_2(), 1.6);
    c.text(&format!("{}°", d.high), r.x, r.y + 46.0, r.w, 16.0, &Text::new(12.0, theme::text()).w(600).num().center());
    c.text(&format!("{}°", d.low), r.x, r.y + 61.0, r.w, 15.0, &Text::new(11.0, theme::faint()).num().center());
}

fn todo_row(c: &mut draw::Canvas, v: &View, i: usize, r: R, hits: &mut Vec<(R, Act)>) {
    let Some(t) = v.todos.get(i) else { return };
    let (act, drop) = (Act::Todo(i), Act::TodoDrop(i));
    let hot = v.hot(act) || v.hot(drop);
    row_bg(c, r, hot, false);
    let b = R::new(r.x + 10.0, r.cy() - 8.0, 16.0, 16.0);
    if t.done {
        c.rrect(b.x, b.y, b.w, b.h, 5.0, theme::accent());
        c.icon(icon::CHECK, b.cx(), b.cy(), 12.0, theme::on_accent(), 2.4);
    } else {
        c.rrect_line(b.x + 0.5, b.y + 0.5, b.w - 1.0, b.h - 1.0, 5.0, if hot { theme::accent() } else { theme::faint() }, 1.4);
    }
    let text = Text::new(12.5, if t.done { theme::faint() } else { theme::text() });
    let w = r.w - 36.0 - 30.0;
    c.text(&t.text, r.x + 36.0, r.y, w, r.h, &text);
    if t.done {
        let tw = draw::measure(&t.text, &text).min(w);
        c.rect(r.x + 36.0, r.cy(), tw, 1.0, theme::faint());
    }
    if hot {
        let x = R::new(r.right() - 30.0, r.cy() - 12.0, 24.0, 24.0);
        if v.hot(drop) {
            c.rrect(x.x, x.y, x.w, x.h, 7.0, theme::fill_sel());
        }
        c.icon(icon::CLOSE, x.cx(), x.cy(), 10.0, theme::muted(), 1.8);
        hits.push((x, drop));
    }
    hits.push((r, act));
}

fn event_row(c: &mut draw::Canvas, e: &sys::ics::Event, r: R) {
    let day = extras::day_said(e.start.div_euclid(sys::when::DAY), extras::now().div_euclid(sys::when::DAY));
    let when = if e.all_day { day } else { format!("{day} {}", sys::ics::time_said(e.start, config::get().clock_24h)) };
    c.rrect(r.x + 12.0, r.y + 7.0, 3.0, r.h - 14.0, 1.5, if e.from == 0 { theme::accent() } else { theme::faint() });
    let t = Text::new(11.5, theme::muted()).num();
    let w = draw::measure(&when, &t);
    c.text(&e.title, r.x + 24.0, r.y, r.w - 24.0 - w - 22.0, r.h, &Text::new(12.5, theme::text()));
    c.text(&when, r.right() - w - 12.0, r.y, w + 2.0, r.h, &t);
}

/// One limit of a plan: its name, how much is used, and when it starts over.
fn limit_row(c: &mut draw::Canvas, name: &str, w: &sys::limits::Window, r: R) {
    let warn = w.used > 0.9;
    c.text(name, r.x + 12.0, r.y, 92.0, r.h, &Text::new(12.0, theme::text_2()));
    let resets = w.resets.map(|t| extras::until(t - sys::limits::unix_now())).unwrap_or_default();
    let m = R::new(r.x + 106.0, r.cy() - 3.0, r.w - 106.0 - 96.0, 6.0);
    meter(c, m, w.used, if warn { theme::low() } else { theme::accent() });
    c.text(&extras::percent(w.used), m.right() + 6.0, r.y, 38.0, r.h, &Text::new(11.5, if warn { theme::low() } else { theme::text() }).w(600).num().right());
    c.text(&resets, r.right() - 50.0, r.y, 40.0, r.h, &Text::new(11.0, theme::faint()).num().right());
}

/// The buttons of a timer: how long, or what to do with the one there is.
fn timer_buttons(c: &mut draw::Canvas, v: &View, r: R, hits: &mut Vec<(R, Act)>) {
    let paused = v.tell("timer").is_some_and(|t| t.sub.ends_with("paused"));
    let all: Vec<(Act, String, bool)> = if v.timer {
        vec![(Act::TimerHold, if paused { "Go on" } else { "Pause" }.into(), paused), (Act::TimerMore, "+1 min".into(), false), (Act::TimerStop, "Stop".into(), false)]
    } else {
        [5u32, 10, 15, 25, 45].iter().map(|m| (Act::Timer(m * 60), format!("{m} min"), false)).collect()
    };
    let w = (r.w - 6.0 * (all.len() - 1) as f32) / all.len() as f32;
    for (i, (act, label, strong)) in all.into_iter().enumerate() {
        let b = R::new(r.x + i as f32 * (w + 6.0), r.y, w, r.h);
        pill(c, v, act, &label, b, strong, act == Act::TimerStop);
        hits.push((b, act));
    }
}

/// The big tiles of what tells something.
fn full_tile(c: &mut draw::Canvas, v: &View, id: &'static str, r: R, hits: &mut Vec<(R, Act)>) {
    card(c, r, 14.0, false);
    head_row(c, v, id, r, hits);
    let note = |c: &mut draw::Canvas, s: &str| c.text(s, r.x + 12.0, r.y + 52.0, r.w - 24.0, r.h - 60.0, &Text::new(12.0, theme::faint()).center().wrap());
    let top = r.y + 52.0;
    match id {
        "weather" => match &v.weather {
            Some(w) => {
                c.text(&format!("{}°", w.degrees), r.right() - 96.0, r.y + 6.0, 64.0, 36.0, &Text::new(22.0, theme::text()).w(600).num().right());
                let n = w.days.len().min(6);
                let cw = (r.w - 16.0) / n.max(1) as f32;
                for (i, d) in w.days.iter().take(6).enumerate() {
                    day_column(c, d, w.days[0].day, R::new(r.x + 8.0 + i as f32 * cw, top + 4.0, cw, 78.0));
                }
            }
            None => note(c, "Choose a place under Settings › Extras"),
        },
        "timer" => timer_buttons(c, v, R::new(r.x + 10.0, top, r.w - 20.0, 30.0), hits),
        "todo" => {
            // What is left to do first.
            let mut order: Vec<usize> = (0..v.todos.len()).filter(|i| !v.todos[*i].done).collect();
            order.extend((0..v.todos.len()).filter(|i| v.todos[*i].done));
            if order.is_empty() {
                note(c, "Nothing to do. Type + in the search to add something.");
            }
            for (k, i) in order.into_iter().take(4).enumerate() {
                todo_row(c, v, i, R::new(r.x + 4.0, top + k as f32 * 34.0, r.w - 8.0, 34.0), hits);
            }
        }
        "event" => {
            if v.events.is_empty() {
                note(c, "Nothing this week");
            }
            for (k, e) in v.events.iter().take(4).enumerate() {
                event_row(c, e, R::new(r.x + 2.0, top + k as f32 * 34.0, r.w - 4.0, 34.0));
            }
        }
        _ => {
            let all: Vec<(String, &sys::limits::Window)> = v.limits.iter().flat_map(|a| a.windows.iter().map(move |w| (format!("{} {}", a.name, w.label), w))).collect();
            if all.is_empty() {
                note(c, "None found yet. The guide says how to connect Claude Code and others.");
            }
            for (k, (name, w)) in all.iter().take(4).enumerate() {
                limit_row(c, name, w, R::new(r.x, top + k as f32 * 30.0, r.w, 30.0));
            }
        }
    }
}

/// One control, drawn in its place.
fn draw_control(c: &mut draw::Canvas, v: &View, p: &Placed, hits: &mut Vec<(R, Act)>) {
    let r = p.r;
    let id = config::control(&p.id).map(|c| c.id).unwrap_or("");
    match (id, p.size) {
        ("power", _) => power_mode(c, v, r, p.size, hits),
        ("brightness" | "volume", Size::Large | Size::Medium) => {
            // Its own page is a button beside it; the brightness has one when there are several screens.
            if p.size == Size::Large && (id == "volume" || v.lights.len() > 1) {
                slider(c, v, id, R::new(r.x, r.y, r.w - 48.0, r.h), hits);
                let b = R::new(r.right() - 40.0, r.y, 40.0, 40.0);
                let act = Act::Open(if id == "volume" { Detail::Sound } else { Detail::Screens });
                c.with_transform(press_scale(v, act), b.cx(), b.cy(), 0.0, 0.0, |c| {
                    card(c, b, 12.0, v.hot(act));
                    c.icon(if id == "volume" { icon::MIXER } else { icon::DESKTOP }, b.cx(), b.cy(), 17.0, theme::text_2(), 1.7);
                });
                hits.push((b, act));
            } else {
                slider(c, v, id, r, hits);
            }
        }
        ("volume", _) => {
            slider(c, v, id, R::new(r.x, r.y, r.w, 40.0), hits);
            let l = R::new(r.x, r.y + 48.0, r.w, r.h - 48.0);
            card(c, l, 12.0, false);
            for (i, o) in v.sound.outputs.iter().take(3).enumerate() {
                output_row(c, v, i, o, R::new(l.x + 2.0, l.y + 2.0 + i as f32 * 34.0, l.w - 4.0, 34.0), hits);
            }
        }
        ("media", s) => media(c, v, r, s, hits),
        ("cpu" | "memory" | "disk" | "network", Size::Large) => load_tile(c, v, id, r, hits),
        ("weather" | "timer" | "todo" | "event" | "limits", Size::Full) => full_tile(c, v, id, r, hits),
        ("mixer", Size::Full) => {
            card(c, r, 14.0, false);
            head_row(c, v, id, r, hits);
            let apps = &v.sound.apps;
            if apps.is_empty() {
                c.text("Nothing is playing sound", r.x, r.y + 44.0, r.w, r.h - 50.0, &Text::new(12.0, theme::faint()).center());
            }
            for (i, _) in apps.iter().take(4).enumerate() {
                app_row(c, v, i, R::new(r.x + 10.0, r.y + 44.0 + i as f32 * 36.0, r.w - 20.0, 36.0), hits);
            }
        }
        ("wifi" | "bluetooth", Size::Full) => {
            card(c, r, 14.0, false);
            head_row(c, v, id, r, hits);
            let (mut y, x, w) = (r.y + 52.0, r.x + 4.0, r.w - 8.0);
            let note = |c: &mut draw::Canvas, s: &str| c.text(s, r.x + 12.0, r.y + 52.0, r.w - 24.0, r.h - 60.0, &Text::new(12.0, theme::faint()).center().wrap());
            if id == "wifi" {
                match &v.nets {
                    _ if !radio_on(v.snap.wifi) => note(c, "Wi-Fi is off"),
                    Some(Ok(n)) => {
                        for (i, _) in n.iter().take(4).enumerate() {
                            net_row(c, v, i, R::new(x, y, w, 34.0), hits);
                            y += 34.0;
                        }
                    }
                    Some(Err(wifi::Why::Location)) => note(c, "Turn on location in Windows to list networks"),
                    Some(Err(_)) => note(c, "No networks"),
                    None => note(c, "Looking for networks…"),
                }
            } else {
                match &v.devices {
                    _ if !radio_on(v.snap.bluetooth) => note(c, "Bluetooth is off"),
                    Some(d) if !d.is_empty() => {
                        for (i, _) in d.iter().take(4).enumerate() {
                            device_row(c, v, i, R::new(x, y, w, 34.0), hits);
                            y += 34.0;
                        }
                    }
                    Some(_) => note(c, "No devices yet"),
                    None => note(c, "Looking for devices…"),
                }
            }
        }
        (_, Size::Small) => {
            let sp = spec(v, id);
            let act = Act::Toggle(id);
            let b = R::new(r.cx() - 26.0, r.y, 52.0, 52.0);
            if id == "battery" {
                // The charge itself, not a picture of a battery.
                battery_level(c, v, b, act);
            } else {
                round(c, v, act, &sp, b, 20.0);
            }
            // The name opens what there is to choose.
            let name = R::new(r.x - 4.0, r.y + 56.0, r.w + 8.0, 34.0);
            let open = sp.detail.map(Act::Open).unwrap_or(act);
            let hot = sp.detail.is_some() && v.hot(open);
            // Names that would be cut under a small button.
            let label = match id {
                "keyboard" => "Keyboard",
                "hotspot" => "Hotspot",
                "accessibility" => "Accessible",
                "disk" => "Disk",
                "todo" => "To do",
                "event" => "Next",
                _ => sp.label,
            };
            c.text(label, name.x, r.y + 58.0, name.w, 16.0, &Text::new(11.5, if hot { theme::text() } else { theme::text_2() }).w(500).center());
            c.text(&sp.sub, r.x, r.y + 74.0, r.w, 14.0, &Text::new(10.5, theme::faint()).center());
            hits.push((b, act));
            hits.push((name, open));
        }
        _ => {
            let sp = spec(v, id);
            let act = Act::Toggle(id);
            let body = sp.detail.map(Act::Open).unwrap_or(act);
            let on = sp.on.unwrap_or(0.0);
            c.with_transform(if sp.detail.is_some() { press_scale(v, body) } else { press_scale(v, act) }, r.cx(), r.cy(), 0.0, 0.0, |c| {
                let base = if v.hot(body) { theme::fill_hover() } else { theme::fill() };
                c.rrect(r.x, r.y, r.w, r.h, 14.0, base.lerp(theme::accent().alpha(0.14), on));
                c.rrect_line(r.x, r.y, r.w, r.h, 14.0, theme::border().lerp(theme::accent().alpha(0.28), on), 1.0);
                let b = R::new(r.x + 9.0, r.cy() - 17.0, 34.0, 34.0);
                if id == "battery" { battery_level(c, v, b, act) } else { round(c, v, act, &sp, b, 16.0) }
                let (tx, tw) = (b.right() + 10.0, r.right() - b.right() - 18.0);
                c.text(sp.label, tx, r.y + 9.0, tw, 18.0, &Text::new(12.5, theme::text()).w(500));
                c.text(&sp.sub, tx, r.y + 26.0, tw, 16.0, &Text::new(11.0, theme::muted()));
                // The round part is the switch, the rest opens the page.
                if sp.detail.is_some() && sp.on.is_some() {
                    hits.push((b, act));
                }
            });
            hits.push((r, body));
        }
    }
}

/// The charge: its number in the same button as the other controls', filled from the bottom as far as there is charge.
fn battery_level(c: &mut draw::Canvas, v: &View, b: R, act: Act) {
    let p = v.snap.battery.and_then(|b| b.percent);
    let state = v.snap.battery.and_then(|b| b.percent.map(|p| super::topbar::charge(p, b))).unwrap_or(super::topbar::Charge::Plenty);
    let r = b.w / 2.0;
    c.knob(b.cx(), b.cy(), r, if v.hot(act) { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.5) }, None);
    // A level, as the sliders show theirs: the accent is for what is switched on.
    let h = (b.h * p.unwrap_or(0) as f32 / 100.0).round();
    let col = super::topbar::charge_colour(state).alpha(if state == super::topbar::Charge::Plenty { 0.2 } else { 0.5 });
    c.in_knob(b.cx(), b.cy(), r, |c| c.rect(b.x, b.bottom() - h, b.w, h, col));
    c.knob(b.cx(), b.cy(), r, theme::border(), Some(1.0));
    let t = p.map(|p| p.to_string()).unwrap_or_else(|| "–".into());
    c.text(&t, b.x, b.y, b.w, b.h, &Text::new(if b.w > 40.0 { 15.0 } else { 12.0 }, theme::text()).w(600).num().center());
}

fn power_mode(c: &mut draw::Canvas, v: &View, r: R, size: Size, hits: &mut Vec<(R, Act)>) {
    use sys::power::Mode;
    let small = size == Size::Medium;
    // Windows' power mode: three segments with a highlight that slides.
    c.rrect(r.x, r.y, r.w, r.h, 11.0, theme::fill());
    c.rrect_line(r.x, r.y, r.w, r.h, 11.0, theme::border(), 1.0);
    let sw = (r.w - 6.0) / 3.0;
    if v.power.is_some() {
        c.rrect(r.x + 3.0 + v.power_x * sw, r.y + 3.0, sw, r.h - 6.0, 8.0, theme::fill_sel().alpha(1.6));
    }
    for (i, (m, ic, label)) in [(Mode::Efficiency, icon::LEAF, "Efficiency"), (Mode::Balanced, icon::BALANCE, "Balanced"), (Mode::Performance, icon::BOLT, "Performance")].iter().enumerate() {
        let sr = R::new(r.x + 3.0 + i as f32 * sw, r.y, sw, r.h);
        let on = v.power == Some(*m);
        let col = if on { theme::text() } else if v.hot(Act::PowerMode(*m)) { theme::text_2() } else { theme::muted() };
        let icol = if on && *m == Mode::Performance { theme::accent() } else { col };
        if small {
            c.icon(ic, sr.cx(), sr.cy(), 16.0, icol, 1.7);
        } else {
            let t = Text::new(12.0, col).w(if on { 600 } else { 500 });
            let tw = draw::measure(label, &t);
            let x = sr.cx() - (14.0 + 6.0 + tw) / 2.0;
            c.icon(ic, x + 7.0, sr.cy(), 14.0, icol, 1.7);
            c.text(label, x + 20.0, sr.y, tw + 2.0, sr.h, &t);
        }
        hits.push((sr, Act::PowerMode(*m)));
    }
}

/// A thick slider with its icon inside: `value` 0 to 1 (None: not known).
fn bar(c: &mut draw::Canvas, r: R, value: Option<f32>, muted: bool, label: bool, draw_icon: impl FnOnce(&mut draw::Canvas, f32, f32, draw::Color)) {
    c.rrect(r.x, r.y, r.w, r.h, 12.0, theme::fill().alpha(1.4));
    let f = value.unwrap_or(0.0).clamp(0.0, 1.0);
    let fw = (r.w * f).max(if f > 0.0 { 24.0 } else { 0.0 });
    if fw > 0.0 {
        c.with_clip(r.x, r.y, r.w, r.h, 12.0, 1.0, |c| c.rrect(r.x, r.y, fw, r.h, 12.0, if muted { theme::faint() } else { theme::white_fill() }));
    }
    // On the filled part, the icon and number take the background's colour.
    draw_icon(c, r.x + 20.0, r.cy(), if fw > 34.0 { theme::solid() } else { theme::text_2() });
    if label {
        let t = if muted { "Muted".to_string() } else { value.map(|v| format!("{:.0}", v * 100.0)).unwrap_or_default() };
        c.text(&t, r.right() - 48.0, r.y, 36.0, r.h, &Text::new(11.5, if fw > r.w - 30.0 { theme::solid() } else { theme::muted() }).mono().num().right());
    }
}

fn slider(c: &mut draw::Canvas, v: &View, id: &str, r: R, hits: &mut Vec<(R, Act)>) {
    let wide = r.w > 180.0;
    if id == "volume" {
        let (level, muted) = (v.vol.map(|x| x.level), v.vol.is_some_and(|x| x.muted));
        bar(c, r, level, muted, wide, |c, x, y, col| super::island::speaker(c, x, y, 17.0, if muted { None } else { level }, col));
        hits.push((r, Act::Volume));
    } else {
        bar(c, r, v.bright.map(|b| b as f32 / 100.0), false, wide, |c, x, y, col| c.icon(icon::SUN, x, y, 17.0, col, 1.8));
        hits.push((r, Act::Bright));
    }
}

fn media(c: &mut draw::Canvas, v: &View, r: R, size: Size, hits: &mut Vec<(R, Act)>) {
    card(c, r, if size == Size::Medium { 14.0 } else { 12.0 }, false);
    let a = match size {
        Size::Full => 84.0,
        Size::Medium => 34.0,
        _ => 44.0,
    };
    let inset = if size == Size::Full { 12.0 } else { (r.h - a) / 2.0 };
    let art = R::new(r.x + inset.min(12.0), r.y + inset, a, a);
    let Some(m) = &v.media else {
        // Editing, with nothing playing: where it will show.
        c.rrect(art.x, art.y, art.w, art.h, 10.0, theme::fill_hover());
        c.icon(icon::PLAY, art.cx(), art.cy(), 16.0, theme::faint(), 1.8);
        c.text("Now playing", art.right() + 12.0, r.y, r.right() - art.right() - 20.0, r.h, &Text::new(12.5, theme::muted()).w(500));
        return;
    };
    match &v.art {
        Some(img) => c.image(img, art, 10.0, 1.0),
        None => c.letter_tile(&m.title, art, 10.0),
    }
    let button = |c: &mut draw::Canvas, act: Act, ic: &'static str, b: R, s: f32, hits: &mut Vec<(R, Act)>| {
        c.with_transform(press_scale(v, act), b.cx(), b.cy(), 0.0, 0.0, |c| {
            if v.hot(act) {
                c.circle(b.cx(), b.cy(), b.w / 2.0, theme::fill_hover());
            }
            c.icon(ic, b.cx(), b.cy(), s, theme::text(), 1.8);
        });
        hits.push((b, act));
    };
    let toggle = if m.playing { icon::PAUSE } else { icon::PLAY };
    let x = art.right() + 12.0;
    let artist = if m.artist.is_empty() { "Now playing" } else { &m.artist };
    match size {
        Size::Medium => {
            c.text(&m.title, x - 2.0, r.y, r.right() - x - 36.0, r.h, &Text::new(12.0, theme::text()).w(500));
            button(c, Act::MediaToggle, toggle, R::new(r.right() - 38.0, r.cy() - 16.0, 32.0, 32.0), 14.0, hits);
        }
        Size::Full => {
            let w = r.right() - x - 12.0;
            c.text(&m.title, x, r.y + 12.0, w, 20.0, &Text::new(14.0, theme::text()).w(600));
            c.text(artist, x, r.y + 32.0, w, 18.0, &Text::new(12.0, theme::muted()));
            let y = r.y + 54.0;
            if let Some((at, len)) = m.at {
                // How far it is: a line to pull, the times at its ends.
                let s = R::new(r.x + 48.0, r.bottom() - 22.0, r.w - 96.0, 4.0);
                let part = (at / len) as f32;
                let t = Text::new(10.5, theme::muted()).num();
                c.text(&sys::when::countdown(at as u64), r.x + 6.0, s.y - 8.0, 38.0, 20.0, &t.right());
                c.text(&sys::when::countdown(len as u64), s.right() + 6.0, s.y - 8.0, 44.0, 20.0, &t);
                c.rrect(s.x, s.y, s.w, s.h, 2.0, theme::fill_sel().alpha(1.6));
                c.rrect(s.x, s.y, s.w * part, s.h, 2.0, theme::accent());
                let held = v.hot(Act::Seek) || v.pressed == Some(Act::Seek);
                c.handle(s.x + s.w * part, s.cy(), if held { 6.5 } else { 5.0 }, theme::white_fill(), None);
                hits.push((R::new(s.x, s.y - 9.0, s.w, 22.0), Act::Seek));
            }
            for (i, (act, ic, s)) in [(Act::MediaPrev, icon::PREV, 14.0), (Act::MediaToggle, toggle, 18.0), (Act::MediaNext, icon::NEXT, 14.0)].into_iter().enumerate() {
                button(c, act, ic, R::new(x - 8.0 + i as f32 * 44.0, y, 36.0, 36.0), s, hits);
            }
        }
        _ => {
            let w = r.w - 64.0 - 108.0;
            c.text(&m.title, x, r.y + 13.0, w, 20.0, &Text::new(13.0, theme::text()).w(600));
            c.text(artist, x, r.y + 32.0, w, 18.0, &Text::new(12.0, theme::muted()));
            for (i, (act, ic, s)) in [(Act::MediaPrev, icon::PREV, 13.0), (Act::MediaToggle, toggle, 16.0), (Act::MediaNext, icon::NEXT, 13.0)].into_iter().enumerate() {
                button(c, act, ic, R::new(r.right() - 10.0 - 32.0 * (3 - i) as f32, r.cy() - 16.0, 32.0, 32.0), s, hits);
            }
        }
    }
}

/// The top of a big control: its switch, its name and state, and a way to its page.
fn head_row(c: &mut draw::Canvas, v: &View, id: &'static str, r: R, hits: &mut Vec<(R, Act)>) {
    let sp = spec(v, id);
    let b = R::new(r.x + 9.0, r.y + 6.0, 34.0, 34.0);
    let body = R::new(r.x, r.y, r.w, 46.0);
    let act = Act::Toggle(id);
    round(c, v, act, &sp, b, 16.0);
    c.text(sp.label, b.right() + 10.0, r.y + 6.0, r.w - 80.0, 18.0, &Text::new(12.5, theme::text()).w(600));
    c.text(&sp.sub, b.right() + 10.0, r.y + 23.0, r.w - 80.0, 16.0, &Text::new(11.0, theme::muted()));
    // The next event opens the calendar, which is no page of this panel.
    if id == "event" {
        c.icon(icon::CHEVRON, r.right() - 16.0, body.cy(), 12.0, if v.hot(act) { theme::text() } else { theme::faint() }, 1.8);
        hits.push((body, act));
    }
    if let Some(d) = sp.detail {
        let o = Act::Open(d);
        c.icon(icon::CHEVRON, r.right() - 16.0, body.cy(), 12.0, if v.hot(o) { theme::text() } else { theme::faint() }, 1.8);
        hits.push((b, act));
        hits.push((body, o));
    }
}

// ------------------------------------------------------------------------------------------------------------- list rows

fn row_bg(c: &mut draw::Canvas, r: R, hot: bool, open: bool) {
    if hot || open {
        c.rrect(r.x, r.y + 1.0, r.w, r.h - 2.0, 9.0, if hot { theme::fill_hover() } else { theme::fill() });
    }
}

fn net_row(c: &mut draw::Canvas, v: &View, i: usize, r: R, hits: &mut Vec<(R, Act)>) {
    let Some(Ok(nets)) = &v.nets else { return };
    let Some(n) = nets.get(i) else { return };
    let act = Act::Net(i);
    row_bg(c, r, v.hot(act), v.sel.as_deref() == Some(n.ssid.as_str()));
    // The signal: the whole sign faint, the part received strong.
    let col = if n.connected { theme::accent() } else { theme::text_2() };
    let strong = 0.35 + 0.65 * (n.signal as f32 / 100.0);
    c.icon(icon::WIFI, r.x + 18.0, r.cy(), 16.0, col.alpha(strong), 1.8);
    let state = if v.busy.as_deref() == Some(n.ssid.as_str()) {
        "Connecting…"
    } else if n.connected {
        "Connected"
    } else if n.profile.is_some() {
        "Saved"
    } else {
        ""
    };
    let t = Text::new(11.5, theme::muted());
    let sw = if state.is_empty() { 0.0 } else { draw::measure(state, &t) + 8.0 };
    let lock = if n.secured { 20.0 } else { 0.0 };
    c.text(&n.ssid, r.x + 36.0, r.y, r.w - 46.0 - sw - lock, r.h, &Text::new(12.5, theme::text()).w(if n.connected { 600 } else { 400 }));
    c.text(state, r.right() - 10.0 - lock - sw, r.y, sw, r.h, &t.right());
    if n.secured {
        c.icon(icon::LOCK, r.right() - 16.0, r.cy(), 12.0, theme::faint(), 1.8);
    }
    hits.push((r, act));
}

fn kind_icon(k: bt::Kind) -> &'static str {
    match k {
        bt::Kind::Audio => icon::HEADPHONES,
        bt::Kind::Phone => icon::PHONE,
        bt::Kind::Keyboard => icon::KEYBOARD,
        bt::Kind::Mouse => icon::MOUSE,
        bt::Kind::Gamepad => icon::GAMEPAD,
        bt::Kind::Computer => icon::DESKTOP,
        bt::Kind::Other => icon::BLUETOOTH,
    }
}

fn device_row(c: &mut draw::Canvas, v: &View, i: usize, r: R, hits: &mut Vec<(R, Act)>) {
    let Some(d) = v.devices.iter().flatten().nth(i) else { return };
    let act = Act::Dev(i);
    row_bg(c, r, v.hot(act), v.sel.as_deref() == Some(d.id.as_str()));
    let state = if v.busy_dev.as_deref() == Some(d.id.as_str()) { "Working…" } else if d.connected { "Connected" } else { "" };
    c.icon(kind_icon(d.kind), r.x + 18.0, r.cy(), 16.0, if d.connected { theme::accent() } else { theme::text_2() }, 1.7);
    c.text(&d.name, r.x + 36.0, r.y, r.w - 120.0, r.h, &Text::new(12.5, theme::text()).w(if d.connected { 600 } else { 400 }));
    c.text(state, r.right() - 90.0, r.y, 80.0, r.h, &Text::new(11.5, theme::muted()).right());
    hits.push((r, act));
}

fn output_row(c: &mut draw::Canvas, v: &View, i: usize, o: &mixer::Output, r: R, hits: &mut Vec<(R, Act)>) {
    let act = Act::Output(i);
    choice_row(c, v, act, if o.name.to_lowercase().contains("head") { icon::HEADPHONES } else { icon::SPEAKER }, &o.name, "", o.current, true, r);
    hits.push((r, act));
}

/// A row that is one of several choices, with a tick when it is the one now.
#[allow(clippy::too_many_arguments)]
fn choice_row(c: &mut draw::Canvas, v: &View, act: Act, ic: &'static str, label: &str, sub: &str, on: bool, live: bool, r: R) {
    row_bg(c, r, live && v.hot(act), false);
    let col = if !live { theme::dim() } else if on { theme::accent() } else { theme::text_2() };
    c.icon(ic, r.x + 18.0, r.cy(), 16.0, col, 1.7);
    let t = Text::new(12.5, if live { theme::text() } else { theme::faint() }).w(if on { 600 } else { 400 });
    let w = draw::measure(label, &t).min(r.w - 70.0);
    c.text(label, r.x + 36.0, r.y, w + 2.0, r.h, &t);
    if !sub.is_empty() {
        c.text(sub, r.x + 44.0 + w, r.y, (r.w - w - 76.0).max(0.0), r.h, &Text::new(11.5, theme::faint()));
    }
    if on {
        c.icon(icon::CHECK, r.right() - 16.0, r.cy(), 14.0, theme::accent(), 2.0);
    }
}

fn app_row(c: &mut draw::Canvas, v: &View, i: usize, r: R, hits: &mut Vec<(R, Act)>) {
    let Some(a) = v.sound.apps.get(i) else { return };
    let mute = Act::AppMute(i);
    let ib = R::new(r.x, r.cy() - 12.0, 24.0, 24.0);
    c.with_transform(press_scale(v, mute), ib.cx(), ib.cy(), 0.0, 0.0, |c| {
        use super::icons::Icon;
        match v.pics.get(i).cloned().unwrap_or(Icon::None) {
            Icon::Ready(p) => c.picture(&p, ib.x + 1.0, ib.y + 1.0, 22.0, if a.muted { 0.35 } else { 1.0 }),
            Icon::Coming => c.rrect(ib.x, ib.y, ib.w, ib.h, 7.0, theme::fill()),
            Icon::None if a.path.is_empty() => c.icon(icon::WINDOWS, ib.cx(), ib.cy(), 15.0, theme::text_2(), 1.7),
            Icon::None => c.letter_tile(&a.name, ib, 7.0),
        }
        if a.muted {
            c.icon(icon::MUTE_X, ib.cx() - 4.0, ib.cy(), 18.0, theme::DANGER, 2.0);
        }
    });
    hits.push((ib, mute));
    let t = Text::new(12.0, theme::text_2());
    c.text(&a.name, r.x + 34.0, r.y, 84.0, r.h, &t);
    // A thin line with a knob: the thick bar above is the whole volume.
    let s = R::new(r.x + 126.0, r.cy() - 2.0, r.w - 126.0 - 34.0, 4.0);
    let act = Act::AppVol(i);
    let on = s.w * a.level;
    c.rrect(s.x, s.y, s.w, s.h, 2.0, theme::fill_sel().alpha(1.6));
    c.rrect(s.x, s.y, on, s.h, 2.0, if a.muted { theme::faint() } else { theme::accent() });
    c.handle(s.x + on, s.cy(), if v.hot(act) || v.pressed == Some(act) { 7.0 } else { 6.0 }, theme::white_fill(), None);
    c.text(&format!("{:.0}", a.level * 100.0), r.right() - 28.0, r.y, 28.0, r.h, &Text::new(11.0, theme::muted()).mono().num().right());
    hits.push((R::new(s.x, r.y, s.w, r.h), act));
}

// ---------------------------------------------------------------------------------------------------------------- detail

/// One line of a detail page's list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Label(&'static str),
    Note(String),
    Net(usize),
    /// What can be done with the opened network or device.
    NetOpen(usize),
    Dev(usize),
    DevOpen(usize),
    Found(usize),
    Pin,
    Button(Act, &'static str, &'static str),
    Volume,
    Output(usize),
    App(usize),
    Mic,
    Proj(usize),
    Lay(usize),
    Screen(usize),
    /// A reading: processor, memory, network, then the disks.
    Meter(usize),
    /// The weather now, and a day of it.
    Sky,
    Day(usize),
    Clock,
    Buttons,
    Todo(usize),
    Name(String),
    /// A limit: which plan, which of its limits.
    Limit(usize, usize),
}

fn row_h(v: &View, r: &Row) -> f32 {
    match r {
        Row::Label(_) => 26.0,
        Row::Note(t) => 20.0 + 17.0 * (t.chars().count() as f32 / 46.0).ceil(),
        Row::NetOpen(i) => {
            let field = v.nets.iter().flatten().flatten().nth(*i).is_some_and(|n| wants_password(n, v.retype.as_deref()));
            let err = v.error.is_some();
            12.0 + 34.0 + if field { 42.0 } else { 0.0 } + if err { 20.0 } else { 0.0 }
        }
        Row::DevOpen(_) => 12.0 + 34.0 + if v.error.is_some() { 20.0 } else { 0.0 },
        Row::Pin => 96.0,
        Row::Volume => 48.0,
        Row::Button(..) => 40.0,
        Row::Screen(_) => 70.0,
        Row::Meter(_) => 58.0,
        Row::Sky => 74.0,
        Row::Clock => 92.0,
        Row::Buttons => 42.0,
        Row::Name(_) => 30.0,
        Row::Limit(..) => 32.0,
        _ => 38.0,
    }
}

/// Whether joining it needs a password typed here.
pub fn wants_password(n: &wifi::Net, retype: Option<&str>) -> bool {
    n.secured && n.simple && !n.connected && (n.profile.is_none() || retype == Some(n.ssid.as_str()))
}

fn rows(v: &View, d: Detail) -> Vec<Row> {
    let mut out = Vec::new();
    match d {
        Detail::Wifi => match &v.nets {
            _ if !radio_on(v.snap.wifi) => out.push(Row::Note("Wi-Fi is off. Turn it on to see networks.".into())),
            Some(Ok(n)) if !n.is_empty() => {
                for (i, n) in n.iter().enumerate() {
                    out.push(Row::Net(i));
                    if v.sel.as_deref() == Some(n.ssid.as_str()) {
                        out.push(Row::NetOpen(i));
                    }
                }
            }
            Some(Ok(_)) => out.push(Row::Note("No networks in reach.".into())),
            Some(Err(wifi::Why::Location)) => {
                out.push(Row::Note("Windows lists networks only while location is on for desktop apps.".into()));
                out.push(Row::Button(Act::Location, "Open location settings", icon::SETTINGS));
            }
            Some(Err(_)) => out.push(Row::Note("This PC has no Wi-Fi adapter that answers.".into())),
            None => out.push(Row::Note("Looking for networks…".into())),
        },
        Detail::Bluetooth => {
            if !radio_on(v.snap.bluetooth) {
                out.push(Row::Note("Bluetooth is off. Turn it on to see devices.".into()));
                return out;
            }
            if v.pin.is_some() {
                out.push(Row::Pin);
            }
            match &v.devices {
                Some(list) => {
                    for (i, d) in list.iter().enumerate() {
                        out.push(Row::Dev(i));
                        if v.sel.as_deref() == Some(d.id.as_str()) {
                            out.push(Row::DevOpen(i));
                        }
                    }
                    if list.is_empty() && !v.looking {
                        out.push(Row::Note("No devices yet.".into()));
                    }
                }
                None => out.push(Row::Note("Reading the devices…".into())),
            }
            if v.looking || !v.found.is_empty() {
                out.push(Row::Label("Nearby"));
                out.extend((0..v.found.len()).map(Row::Found));
                if v.looking && v.found.is_empty() {
                    out.push(Row::Note("Looking… put the device in pairing mode.".into()));
                }
            }
            if !v.looking {
                out.push(Row::Button(Act::Look, "Add a device", icon::PLUS));
            }
        }
        Detail::Sound => {
            out.push(Row::Volume);
            if v.mic.is_some() {
                out.push(Row::Mic);
            }
            if !v.sound.outputs.is_empty() {
                out.push(Row::Label("Output"));
                out.extend((0..v.sound.outputs.len()).map(Row::Output));
            }
            out.push(Row::Label("Apps"));
            out.extend((0..v.sound.apps.len()).map(Row::App));
            if v.sound.apps.is_empty() {
                out.push(Row::Note("Nothing is playing sound.".into()));
            }
        }
        Detail::Project => {
            out.extend((0..extra::PROJECTIONS.len()).map(Row::Proj));
            if v.screens < 2 {
                out.push(Row::Note("No second screen is connected.".into()));
            }
            out.push(Row::Button(Act::Toggle("cast"), "Cast to a wireless display", icon::CAST));
        }
        Detail::Keyboard => out.extend((0..v.layouts.len()).map(Row::Lay)),
        Detail::Screens => {
            out.extend((0..v.lights.len()).map(Row::Screen));
            if v.lights.is_empty() {
                out.push(Row::Note("No screen here lets a program change its brightness. Some monitors have it switched off: look for DDC/CI in the monitor's own menu.".into()));
            }
        }
        Detail::Load => out.extend((0..3 + v.load.disks.len()).map(Row::Meter)),
        Detail::Weather => match &v.weather {
            Some(w) => {
                out.push(Row::Sky);
                out.extend((0..w.days.len()).map(Row::Day));
                out.push(Row::Button(Act::Place, "Another place", icon::PENCIL));
            }
            None => {
                let t = v.tell("weather").map(|t| t.sub.clone()).unwrap_or_default();
                out.push(Row::Note(if t == "Choose a place" { "Name a town, and Hull asks Open-Meteo for its weather every half hour while it shows somewhere. Until then nobody is asked.".into() } else { t }));
                out.push(Row::Button(Act::Place, "Choose a place", icon::PENCIL));
            }
        },
        Detail::Timer => out.extend([Row::Clock, Row::Buttons, Row::Note("Or type it in the search: timer 1h30 tea".into())]),
        Detail::Todo => {
            out.extend((0..v.todos.len()).filter(|i| !v.todos[*i].done).map(Row::Todo));
            out.extend((0..v.todos.len()).filter(|i| v.todos[*i].done).map(Row::Todo));
            if v.todos.is_empty() {
                out.push(Row::Note("Nothing to do.".into()));
            }
            out.push(Row::Button(Act::TodoAdd, "Add something", icon::PLUS));
            if v.todos.iter().any(|t| t.done) {
                out.push(Row::Button(Act::TodoClear, "Clear what is done", icon::TRASH));
            }
        }
        Detail::Limits => {
            for (a, x) in v.limits.iter().enumerate() {
                out.push(Row::Name(x.name.clone()));
                out.extend((0..x.windows.len()).map(|w| Row::Limit(a, w)));
            }
            if v.limits.is_empty() {
                out.push(Row::Note("Nothing found on this PC yet. Codex is read by itself; Claude Code needs hull limits claude as its status line.".into()));
            }
        }
    }
    out
}

/// (the page's height, how tall its list is, how much of it shows).
pub fn detail_height(v: &View, d: Detail) -> (f32, f32, f32) {
    let list: f32 = rows(v, d).iter().map(|r| row_h(v, r)).sum();
    let shown = list.min(LIST_MAX);
    (PAD + HEAD_H + shown + 10.0 + 1.0 + DETAIL_FOOT + 4.0, list, shown)
}

fn pill(c: &mut draw::Canvas, v: &View, act: Act, label: &str, r: R, strong: bool, danger: bool) {
    c.with_transform(press_scale(v, act), r.cx(), r.cy(), 0.0, 0.0, |c| {
        let hot = v.hot(act);
        let (bg, fg) = if strong {
            (if hot { theme::accent().alpha(0.88) } else { theme::accent() }, theme::on_accent())
        } else if danger && hot {
            (theme::DANGER.alpha(0.18), theme::DANGER)
        } else {
            (if hot { theme::fill_hover().alpha(1.6) } else { theme::fill_sel() }, theme::text_2())
        };
        c.rrect(r.x, r.y, r.w, r.h, 9.0, bg);
        c.text(label, r.x, r.y, r.w, r.h, &Text::new(12.0, fg).w(if strong { 600 } else { 500 }).center());
    });
}

/// A switch, `on` from 0 to 1.
fn switch(c: &mut draw::Canvas, r: R, on: f32, hot: bool) {
    c.rrect(r.x, r.y, r.w, r.h, r.h / 2.0, theme::fill_sel().alpha(if hot { 2.2 } else { 1.6 }).lerp(theme::accent(), on));
    let k = r.h / 2.0 - 3.0;
    c.knob(r.x + 3.0 + k + (r.w - 6.0 - k * 2.0) * on, r.cy(), k, theme::text().lerp(theme::on_accent(), on), None);
}

/// Where a page's list begins and ends, from the row under it.
pub fn list_span(foot: R) -> (f32, f32) {
    (M + PAD + HEAD_H - 4.0, foot.y - 15.0)
}

/// Around the control the keyboard is on.
pub fn focus_ring(c: &mut draw::Canvas, r: R) {
    let r = r.inset(-2.0);
    c.rrect_line(r.x, r.y, r.w, r.h, 12.0f32.min(r.h / 2.0), theme::text(), 2.0);
}

/// A detail page. `h`: the panel's height now.
pub fn paint_detail(c: &mut draw::Canvas, v: &View, d: Detail, hits: &mut Vec<(R, Act)>) {
    let x0 = M + PAD;
    let y0 = M + PAD - 4.0;
    // Back, the title, and its switch.
    let back = R::new(x0 - 6.0, y0, 32.0, 32.0);
    c.with_transform(press_scale(v, Act::Back), back.cx(), back.cy(), 0.0, 0.0, |c| {
        if v.hot(Act::Back) {
            c.rrect(back.x, back.y, back.w, back.h, 10.0, theme::fill_hover());
        }
        c.icon(icon::CHEVRON_LEFT, back.cx(), back.cy(), 15.0, theme::text(), 2.0);
    });
    hits.push((back, Act::Back));
    c.text(d.title(), back.right() + 6.0, y0, 160.0, 32.0, &Text::new(14.5, theme::text()).w(600));
    let mut rx = x0 + INNER;
    if let Some(id) = match d {
        Detail::Wifi => Some("wifi"),
        Detail::Bluetooth => Some("bluetooth"),
        _ => None,
    } {
        let s = R::new(rx - 40.0, y0 + 5.0, 40.0, 22.0);
        let act = Act::Toggle(id);
        switch(c, s, v.amount(id), v.hot(act));
        hits.push((R::new(s.x - 4.0, y0, 48.0, 32.0), act));
        rx -= 52.0;
        let working = if d == Detail::Wifi { v.scanning } else { v.looking };
        if v.amount(id) > 0.5 && working {
            // Looking: said, with the ring of dots turning.
            c.spinner(rx - 14.0, y0 + 16.0, 7.0, theme::accent());
            c.text("Scanning…", rx - 112.0, y0, 84.0, 32.0, &Text::new(11.5, theme::muted()).right());
        } else if v.amount(id) > 0.5 && d == Detail::Wifi {
            let b = R::new(rx - 30.0, y0 + 1.0, 30.0, 30.0);
            if v.hot(Act::Rescan) {
                c.rrect(b.x, b.y, b.w, b.h, 10.0, theme::fill_hover());
            }
            c.with_transform(press_scale(v, Act::Rescan), b.cx(), b.cy(), 0.0, 0.0, |c| c.icon(icon::REFRESH, b.cx(), b.cy(), 15.0, theme::text_2(), 1.8));
            hits.push((b, Act::Rescan));
        }
    }
    // The list, scrolled and clipped.
    let (_, list_h, shown) = detail_height(v, d);
    let clip = R::new(x0 - 6.0, M + PAD + HEAD_H - 4.0, INNER + 12.0, shown);
    let mut own: Vec<(R, Act)> = Vec::new();
    c.push_clip(clip);
    let mut y = clip.y - v.scroll;
    for row in rows(v, d) {
        let h = row_h(v, &row);
        if y + h > clip.y && y < clip.bottom() {
            detail_row(c, v, &row, R::new(clip.x, y, clip.w, h), &mut own);
        }
        y += h;
    }
    c.pop_clip();
    if list_h > shown + 1.0 {
        let th = (shown * shown / list_h).max(24.0);
        let ty = clip.y + (shown - th) * (v.scroll / (list_h - shown)).clamp(0.0, 1.0);
        c.rrect(M + W - 6.0, ty, 3.0, th, 1.5, theme::fill_hover().alpha(2.0));
    }
    // Only what shows can be clicked.
    hits.extend(own.into_iter().filter_map(|(r, a)| {
        let (t, b) = (r.y.max(clip.y), r.bottom().min(clip.bottom()));
        (b > t).then_some((R::new(r.x, t, r.w, b - t), a))
    }));
    // Windows' own settings for it.
    let fy = clip.bottom() + 10.0;
    c.rect(x0, fy, INNER, 1.0, theme::border());
    let f = R::new(x0 - 6.0, fy + 5.0, INNER + 12.0, DETAIL_FOOT - 8.0);
    let act = Act::WindowsSettings(d);
    row_bg(c, f, v.hot(act), false);
    c.text(d.more(), f.x + 10.0, f.y, f.w - 40.0, f.h, &Text::new(12.5, theme::text_2()).w(500));
    c.icon(icon::CHEVRON, f.right() - 14.0, f.cy(), 12.0, theme::faint(), 1.8);
    hits.push((f, act));
}

fn detail_row(c: &mut draw::Canvas, v: &View, row: &Row, r: R, hits: &mut Vec<(R, Act)>) {
    let b = |act: Act, label: &str, x: f32, w: f32, y: f32, strong: bool, danger: bool, c: &mut draw::Canvas, hits: &mut Vec<(R, Act)>| {
        let p = R::new(x, y, w, 30.0);
        pill(c, v, act, label, p, strong, danger);
        hits.push((p, act));
    };
    match row {
        Row::Label(t) => c.text(t, r.x + 8.0, r.y + 4.0, r.w, r.h - 4.0, &Text::new(11.5, theme::faint()).w(600)),
        Row::Note(t) => c.text(t, r.x + 8.0, r.y, r.w - 16.0, r.h, &Text::new(12.0, theme::muted()).wrap()),
        Row::Net(i) => net_row(c, v, *i, r, hits),
        Row::NetOpen(i) => {
            let Some(n) = v.nets.iter().flatten().flatten().nth(*i) else { return };
            let (x, w) = (r.x + 36.0, r.w - 46.0);
            let mut y = r.y + 4.0;
            let busy = v.busy.as_deref() == Some(n.ssid.as_str());
            if wants_password(n, v.retype.as_deref()) {
                // The password, typed here: dots, unless shown.
                let f = R::new(x, y, w, 34.0);
                c.rrect(f.x, f.y, f.w, f.h, 9.0, theme::fill());
                c.rrect_line(f.x, f.y, f.w, f.h, 9.0, theme::accent().alpha(0.8), 1.2);
                let t = Text::new(13.0, theme::text());
                let show = if v.reveal { v.password.clone() } else { "•".repeat(v.password.chars().count()) };
                let tw = draw::measure(&show, &t);
                let room = f.w - 52.0;
                c.push_clip(R::new(f.x + 10.0, f.y, room, f.h));
                if show.is_empty() {
                    c.text("Password", f.x + 14.0, f.y, room, f.h, &t.color(theme::dim()));
                } else {
                    c.text(&show, f.x + 10.0 - (tw - room + 4.0).max(0.0), f.y, tw + 4.0, f.h, &t);
                }
                c.rrect(f.x + 10.0 + tw.min(room - 3.0), f.cy() - 8.0, 1.5, 16.0, 0.75, theme::accent());
                c.pop_clip();
                let e = R::new(f.right() - 34.0, f.y + 2.0, 30.0, 30.0);
                c.icon(icon::EYE, e.cx(), e.cy(), 15.0, if v.reveal { theme::accent() } else { theme::muted() }, 1.7);
                hits.push((e, Act::Reveal));
                y += 42.0;
            }
            if let Some((who, msg)) = &v.error {
                if *who == n.ssid {
                    c.text(msg, x, y, w, 18.0, &Text::new(11.5, theme::DANGER));
                }
                y += 20.0;
            }
            let half = (w - 8.0) / 2.0;
            if n.connected {
                b(Act::NetLeave(*i), "Disconnect", x, half, y, false, false, c, hits);
                b(Act::NetForget(*i), "Forget", x + half + 8.0, half, y, false, true, c, hits);
            } else if !n.simple && n.profile.is_none() {
                b(Act::WindowsSettings(Detail::Wifi), "Join in Windows Settings", x, w, y, false, false, c, hits);
            } else {
                let w1 = if n.profile.is_some() { half } else { w };
                b(Act::NetJoin(*i), if busy { "Connecting…" } else { "Connect" }, x, w1, y, true, false, c, hits);
                if n.profile.is_some() {
                    b(Act::NetForget(*i), "Forget", x + half + 8.0, half, y, false, true, c, hits);
                }
            }
        }
        Row::Dev(i) => device_row(c, v, *i, r, hits),
        Row::DevOpen(i) => {
            let Some(d) = v.devices.iter().flatten().nth(*i) else { return };
            let (x, w) = (r.x + 36.0, r.w - 46.0);
            let mut y = r.y + 4.0;
            if let Some((who, msg)) = &v.error {
                if *who == d.id {
                    c.text(msg, x, y, w, 18.0, &Text::new(11.5, theme::DANGER));
                }
                y += 20.0;
            }
            let half = (w - 8.0) / 2.0;
            if d.can_connect() {
                b(Act::DevConnect(*i), if v.busy_dev.as_deref() == Some(d.id.as_str()) { "Working…" } else if d.connected { "Disconnect" } else { "Connect" }, x, half, y, !d.connected, false, c, hits);
                b(Act::DevForget(*i), "Forget", x + half + 8.0, half, y, false, true, c, hits);
            } else {
                c.text(if d.connected { "In use" } else { "Connects when used" }, x, y, half + 8.0, 30.0, &Text::new(11.5, theme::faint()));
                b(Act::DevForget(*i), "Forget", x + half + 8.0, half, y, false, true, c, hits);
            }
        }
        Row::Found(i) => {
            let Some(d) = v.found.get(*i) else { return };
            let act = Act::Pair(*i);
            row_bg(c, r, v.hot(act), false);
            c.icon(kind_icon(d.kind), r.x + 18.0, r.cy(), 16.0, theme::text_2(), 1.7);
            c.text(&d.name, r.x + 36.0, r.y, r.w - 120.0, r.h, &Text::new(12.5, theme::text()));
            let failed = v.error.as_ref().is_some_and(|e| e.0 == d.id);
            let st = if v.busy_dev.as_deref() == Some(d.id.as_str()) { "Pairing…" } else if failed { "Try again" } else { "Pair" };
            c.text(st, r.right() - 90.0, r.y, 80.0, r.h, &Text::new(11.5, if failed { theme::DANGER } else { theme::accent() }).w(500).right());
            hits.push((r, act));
        }
        Row::Pin => {
            let Some((pin, typed)) = &v.pin else { return };
            let p = R::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 8.0);
            card(c, p, 12.0, false);
            c.text(if *typed { "Type this on the device" } else { "Does the device show this number?" }, p.x + 14.0, p.y + 8.0, p.w - 28.0, 18.0, &Text::new(12.0, theme::muted()));
            c.text(pin, p.x + 14.0, p.y + 28.0, 140.0, 44.0, &Text::new(22.0, theme::text()).w(600).mono());
            if !*typed {
                b(Act::Pin(true), "Yes", p.right() - 138.0, 60.0, p.y + 38.0, true, false, c, hits);
                b(Act::Pin(false), "No", p.right() - 70.0, 56.0, p.y + 38.0, false, false, c, hits);
            }
        }
        Row::Button(act, label, ic) => {
            let p = R::new(r.x + 4.0, r.y + 4.0, r.w - 8.0, r.h - 6.0);
            c.with_transform(press_scale(v, *act), p.cx(), p.cy(), 0.0, 0.0, |c| {
                card(c, p, 10.0, v.hot(*act));
                c.icon(ic, p.x + 17.0, p.cy(), 14.0, theme::text_2(), 1.8);
                c.text(label, p.x + 34.0, p.y, p.w - 40.0, p.h, &Text::new(12.5, theme::text_2()).w(500));
            });
            hits.push((p, *act));
        }
        Row::Volume => slider(c, v, "volume", R::new(r.x + 6.0, r.y + 2.0, r.w - 12.0, 40.0), hits),
        Row::Output(i) => {
            if let Some(o) = v.sound.outputs.get(*i) {
                output_row(c, v, *i, o, r, hits);
            }
        }
        Row::App(i) => app_row(c, v, *i, R::new(r.x + 10.0, r.y, r.w - 18.0, r.h), hits),
        Row::Mic => {
            let muted = v.mic == Some(true);
            let act = Act::Toggle("mic");
            row_bg(c, r, v.hot(act), false);
            c.icon(if muted { icon::MIC_OFF } else { icon::MIC }, r.x + 20.0, r.cy(), 16.0, if muted { theme::DANGER } else { theme::text_2() }, 1.7);
            c.text("Microphone", r.x + 40.0, r.y, 160.0, r.h, &Text::new(12.5, theme::text()));
            switch(c, R::new(r.right() - 46.0, r.cy() - 10.0, 36.0, 20.0), 1.0 - v.amount("mic"), v.hot(act));
            hits.push((r, act));
        }
        Row::Proj(i) => {
            let (p, _, label) = extra::PROJECTIONS[*i];
            let live = v.screens > 1 || p == extra::Projection::PcOnly;
            choice_row(c, v, Act::Proj(*i), if p == extra::Projection::PcOnly { icon::DESKTOP } else { icon::PROJECT }, label, "", v.projection == Some(p), live, r);
            if live {
                hits.push((r, Act::Proj(*i)));
            }
        }
        Row::Screen(i) => {
            let Some(s) = v.lights.get(*i) else { return };
            let name = if s.way == sys::monitors::Way::Hdr { format!("{} (HDR)", s.name) } else { s.name.clone() };
            c.text(&name, r.x + 8.0, r.y, r.w - 16.0, 22.0, &Text::new(12.0, theme::text_2()).w(500));
            let b = R::new(r.x + 6.0, r.y + 24.0, r.w - 12.0, 38.0);
            bar(c, b, Some(s.percent as f32 / 100.0), false, true, |c, x, y, col| c.icon(icon::SUN, x, y, 17.0, col, 1.8));
            hits.push((b, Act::Screen(*i)));
        }
        Row::Meter(i) => {
            let l = &v.load;
            let (ic, name, value, sub, part, g) = match i {
                0 => (icon::CPU, "Processor".to_string(), extras::percent(l.cpu), String::new(), l.cpu, Some(v.graphs[0].clone())),
                1 => (icon::MEMORY, "Memory".into(), extras::percent(l.memory), format!("{} of {}", sys::load::size(l.memory_used), sys::load::size(l.memory_total)), l.memory, Some(v.graphs[1].clone())),
                2 => (icon::TRAFFIC, "Network".into(), String::new(), format!("↓ {}/s   ↑ {}/s", sys::load::size(l.down), sys::load::size(l.up)), 0.0, Some(extras::scaled(&v.graphs[2]))),
                n => {
                    let Some(d) = l.disks.get(n - 3) else { return };
                    (icon::DISK, format!("Disk {}:", d.letter), extras::percent(d.full()), format!("{} free of {}", sys::load::size(d.free), sys::load::size(d.total)), d.full(), None)
                }
            };
            let warn = part > 0.92;
            let col = if warn { theme::low() } else { theme::accent() };
            c.icon(ic, r.x + 20.0, r.cy(), 17.0, theme::text_2(), 1.7);
            c.text(&name, r.x + 42.0, r.y + 9.0, 110.0, 20.0, &Text::new(12.5, theme::text()).w(500));
            c.text(&sub, r.x + 42.0, r.y + 28.0, 170.0, 16.0, &Text::new(11.0, theme::muted()).num());
            c.text(&value, r.right() - 52.0, r.y, 44.0, r.h, &Text::new(13.0, if warn { theme::low() } else { theme::text() }).w(600).num().right());
            let m = R::new(r.right() - 146.0, r.y + 14.0, if value.is_empty() { 138.0 } else { 90.0 }, 30.0);
            match g {
                Some(g) => c.bars(m, &g, col.alpha(0.85)),
                None => meter(c, R::new(m.x, r.cy() - 3.0, m.w, 6.0), part, col),
            }
        }
        Row::Sky => {
            let Some(w) = &v.weather else { return };
            c.icon(extras::sky_icon(w.code, w.daylight), r.x + 38.0, r.y + 34.0, 46.0, theme::accent(), 1.3);
            c.text(&format!("{}°", w.degrees), r.x + 78.0, r.y + 4.0, 110.0, 44.0, &Text::new(34.0, theme::text()).w(600).num());
            c.text(sys::weather::sky(w.code).1, r.x + 80.0, r.y + 46.0, r.w - 90.0, 20.0, &Text::new(12.5, theme::muted()));
            c.text(&config::get().weather_place, r.x + 150.0, r.y + 8.0, r.w - 160.0, 20.0, &Text::new(12.0, theme::text_2()).w(500).right());
        }
        Row::Day(i) => {
            let Some((d, first)) = v.weather.as_ref().and_then(|w| Some((w.days.get(*i)?, w.days.first()?.day))) else { return };
            c.text(&extras::day_said(d.day, first), r.x + 10.0, r.y, 90.0, r.h, &Text::new(12.5, theme::text()).w(if *i == 0 { 600 } else { 400 }));
            c.icon(extras::sky_icon(d.code, true), r.x + 114.0, r.cy(), 17.0, theme::text_2(), 1.6);
            c.text(sys::weather::sky(d.code).1, r.x + 134.0, r.y, 100.0, r.h, &Text::new(11.5, theme::muted()));
            c.text(&format!("{}°", d.high), r.right() - 82.0, r.y, 36.0, r.h, &Text::new(12.5, theme::text()).w(600).num().right());
            c.text(&format!("{}°", d.low), r.right() - 44.0, r.y, 36.0, r.h, &Text::new(12.5, theme::faint()).num().right());
        }
        Row::Clock => {
            let t = v.tell("timer").cloned();
            let (value, level, full) = t.filter(|_| v.timer).map(|t| (t.value, t.level.unwrap_or(0.0), t.full)).unwrap_or(("0:00".into(), 0.0, "How long?".into()));
            c.text(&value, r.x, r.y + 6.0, r.w, 48.0, &Text::new(38.0, if v.timer { theme::text() } else { theme::dim() }).w(600).num().center());
            c.text(&full, r.x, r.y + 52.0, r.w, 18.0, &Text::new(12.0, theme::muted()).center());
            meter(c, R::new(r.x + 30.0, r.y + 78.0, r.w - 60.0, 5.0), level, theme::accent());
        }
        Row::Buttons => timer_buttons(c, v, R::new(r.x + 6.0, r.y + 6.0, r.w - 12.0, 30.0), hits),
        Row::Todo(i) => todo_row(c, v, *i, r, hits),
        Row::Name(n) => c.text(n, r.x + 12.0, r.y + 4.0, r.w - 24.0, r.h - 4.0, &Text::new(12.5, theme::text()).w(600)),
        Row::Limit(a, w) => {
            if let Some(w) = v.limits.get(*a).and_then(|a| a.windows.get(*w)) {
                limit_row(c, &w.label, w, r);
            }
        }
        Row::Lay(i) => {
            let Some(l) = v.layouts.get(*i) else { return };
            choice_row(c, v, Act::Layout(*i), icon::KEYBOARD, &l.language, &l.layout, v.layout.as_ref().is_some_and(|x| x.hkl == l.hkl), true, r);
            hits.push((r, Act::Layout(*i)));
        }
    }
}

// ------------------------------------------------------------------------------------------------------------------ page

/// The grid: the pages at `page_x` (between two while sliding), the dots, and the footer. Returns the controls drawn on
/// the page that shows, and where that page ends among the entries.
pub fn paint_grid(c: &mut draw::Canvas, v: &View, page_x: f32, hits: &mut Vec<(R, Act)>) -> (Vec<Placed>, usize) {
    let x0 = M + PAD;
    let mut y = M + PAD;
    if v.editing {
        c.text("Edit controls", x0, y, INNER, 20.0, &Text::new(14.0, theme::text()).w(600));
        c.text("Drag to move, onto the bar or the dock too. Right-click for sizes.", x0, y + 20.0, INNER, 16.0, &Text::new(11.0, theme::muted()));
        y += EDIT_HEAD;
    }
    let n = pages(&v.controls);
    let mut out = (Vec::new(), v.controls.len());
    let mut bottom = y;
    for p in 0..n {
        let off = (p as f32 - page_x) * W;
        if off.abs() >= W - 0.5 && p != v.page {
            continue;
        }
        let (placed, b) = layout(&v.controls, p, x0 + off, y, INNER, |id| shows(v, id));
        let mut own = Vec::new();
        controls(c, v, &placed, &mut own);
        if p == v.page {
            bottom = b;
            if v.editing && placed.is_empty() {
                let r = R::new(x0 + off, y, INNER, 56.0);
                c.rrect_line(r.x, r.y, r.w, r.h, 12.0, theme::border(), 1.0);
                c.text("A new page: drag controls here", r.x, r.y, r.w, r.h, &Text::new(12.0, theme::faint()).center());
            }
            hits.extend(own);
            out = (placed, page_range(&v.controls, p).1);
        }
    }
    // Where a control being moved would land.
    if let Some(t) = v.target {
        let mark = match (out.0.iter().find(|p| p.at >= t), out.0.last()) {
            (Some(p), _) if span(p.size) < 4 => R::new(p.r.x - 5.5, p.r.y + 4.0, 3.0, p.r.h - 8.0),
            (Some(p), _) => R::new(p.r.x, p.r.y - 6.5, p.r.w, 3.0),
            (None, Some(p)) if p.r.right() < x0 + INNER - 60.0 => R::new(p.r.right() + 2.5, p.r.y + 4.0, 3.0, p.r.h - 8.0),
            (None, Some(p)) => R::new(x0, p.r.bottom() + 3.5, INNER, 3.0),
            (None, None) => R::new(x0, y, INNER, 3.0),
        };
        c.rrect(mark.x, mark.y, mark.w, mark.h, 1.5, theme::accent());
    }
    y = bottom.max(y + if v.editing { 56.0 } else { 0.0 }) + 14.0;

    // The pages: a dot each, and a way to add one while editing.
    if v.editing || n > 1 {
        let add = if v.editing { 28.0 } else { 0.0 };
        let mut dx = M + W / 2.0 - (n as f32 * 14.0 + add) / 2.0;
        for p in 0..n {
            let on = (1.0 - (p as f32 - page_x).abs()).clamp(0.0, 1.0);
            let act = Act::Page(p);
            let w = 6.0 + 8.0 * on;
            c.rrect(dx + 7.0 - w / 2.0, y - 1.0, w, 6.0, 3.0, theme::dim().lerp(theme::text(), if v.hot(act) { 0.8 } else { on }));
            hits.push((R::new(dx, y - 8.0, 14.0, 20.0), act));
            dx += 14.0;
        }
        if v.editing {
            let b = R::new(dx + 6.0, y - 8.0, 20.0, 20.0);
            c.rrect(b.x, b.y, b.w, b.h, 10.0, if v.hot(Act::AddPage) { theme::fill_sel().alpha(1.8) } else { theme::fill_sel() });
            c.icon(icon::PLUS, b.cx(), b.cy(), 10.0, theme::text_2(), 2.0);
            hits.push((b, Act::AddPage));
        }
        y += 18.0;
    }

    // Editing: the controls not shown, to add back.
    if v.editing {
        let miss = missing(v);
        if !miss.is_empty() {
            c.text("More controls", x0, y, INNER, 16.0, &Text::new(11.5, theme::faint()).w(600));
            y += 22.0;
            let cw = (INNER - 8.0) / 2.0;
            for (k, id) in miss.iter().enumerate() {
                let r = R::new(x0 + (k % 2) as f32 * (cw + 8.0), y + (k / 2) as f32 * (CHIP_H + 8.0), cw, CHIP_H);
                let idx = config::CONTROLS.iter().position(|c| c.id == *id).unwrap_or(0);
                let hv = v.hot(Act::Add(idx));
                card(c, r, 10.0, hv);
                c.icon(super::topbar::icon_of(id), r.x + 18.0, r.cy(), 14.0, theme::text_2(), 1.7);
                c.text(config::CONTROLS[idx].label, r.x + 34.0, r.y, r.w - 58.0, r.h, &Text::new(12.0, theme::text_2()).w(500));
                c.icon(icon::PLUS, r.right() - 16.0, r.cy(), 12.0, if hv { theme::accent() } else { theme::muted() }, 2.0);
                hits.push((r, Act::Add(idx)));
            }
            y += miss.len().div_ceil(2) as f32 * (CHIP_H + 8.0) + 6.0;
        }
    }
    footer(c, v, x0, y, hits);
    out
}

/// One page's controls.
fn controls(c: &mut draw::Canvas, v: &View, placed: &[Placed], hits: &mut Vec<(R, Act)>) {
    // While editing, a press anywhere on a control takes it (to move it), and its badge takes it away.
    let mut badges: Vec<(R, Act)> = Vec::new();
    let mut slots: Vec<(R, Act)> = Vec::new();
    for p in placed {
        let r = p.r;
        let mut own = Vec::new();
        if v.dragging.as_deref() == Some(p.id.as_str()) {
            c.with_clip(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0, 0.0, 0.3, |c| draw_control(c, v, p, &mut own));
        } else {
            draw_control(c, v, p, &mut own);
        }
        if !v.editing {
            hits.extend(own);
            continue;
        }
        let (bx, by) = if p.size == Size::Small { (r.cx() - 24.0, r.y + 2.0) } else { (r.x - 5.0, r.y - 5.0) };
        let act = Act::Remove(p.at);
        let hot = v.hot(act);
        c.circle(bx + 9.0, by + 9.0, 9.5, theme::stage());
        c.circle(bx + 9.0, by + 9.0, 8.5, if hot { theme::DANGER } else { theme::fill_sel().alpha(2.0) });
        c.icon(icon::MINUS, bx + 9.0, by + 9.0, 10.0, if hot { theme::white_fill() } else { theme::text() }, 2.0);
        badges.push((R::new(bx - 2.0, by - 2.0, 22.0, 22.0), act));
        slots.push((r, Act::Slot(p.at)));
    }
    hits.extend(badges);
    hits.extend(slots);
}

/// Battery, then edit, lock, settings and power; while editing, Reset and Done.
fn footer(c: &mut draw::Canvas, v: &View, x0: f32, mut y: f32, hits: &mut Vec<(R, Act)>) {
    c.rect(x0, y, INNER, 1.0, theme::border());
    y += 12.0;
    if v.editing {
        let hot = v.hot(Act::ResetControls);
        let t = Text::new(12.5, if hot { theme::text() } else { theme::muted() }).w(500);
        let rr = R::new(x0, y, draw::measure("Reset", &t) + 20.0, 32.0);
        if hot {
            c.rrect(rr.x, rr.y, rr.w, rr.h, 10.0, theme::fill_hover());
        }
        c.text("Reset", rr.x, rr.y, rr.w, rr.h, &t.center());
        hits.push((rr, Act::ResetControls));
        let dr = R::new(x0 + INNER - 70.0, y, 70.0, 32.0);
        c.with_transform(press_scale(v, Act::Done), dr.cx(), dr.cy(), 0.0, 0.0, |c| {
            c.rrect(dr.x, dr.y, dr.w, dr.h, 16.0, if v.hot(Act::Done) { theme::accent().alpha(0.88) } else { theme::accent() });
            c.text("Done", dr.x, dr.y, dr.w, dr.h, &Text::new(12.5, theme::on_accent()).w(600).center());
        });
        hits.push((dr, Act::Done));
        return;
    }
    match v.snap.battery.and_then(|b| b.percent.map(|p| (p, b))) {
        Some((p, b)) => {
            super::topbar::battery(c, x0 + 2.0, y + 16.0, p, b);
            let t = if b.charging { format!("{p}% · Charging") } else if b.on_ac { format!("{p}% · Plugged in") } else { format!("{p}%") };
            c.text(&t, x0 + 32.0, y, 150.0, 32.0, &Text::new(12.0, theme::muted()).num());
        }
        None => c.text("Plugged in", x0, y, 150.0, 32.0, &Text::new(12.0, theme::muted())),
    }
    let mut bx = x0 + INNER - 32.0 * 4.0 - 4.0 * 3.0;
    for (act, ic) in [(Act::Edit, icon::PENCIL), (Act::Toggle("lock"), icon::LOCK), (Act::Settings, icon::SETTINGS), (Act::Power, icon::POWER)] {
        let b = R::new(bx, y, 32.0, 32.0);
        let on = act == Act::Power && v.power_open;
        c.with_transform(press_scale(v, act), b.cx(), b.cy(), 0.0, 0.0, |c| {
            if v.hot(act) || on {
                c.rrect(b.x, b.y, b.w, b.h, 10.0, if on { theme::fill_sel() } else { theme::fill_hover() });
            }
            c.icon(ic, b.cx(), b.cy(), 16.0, if on { theme::text() } else { theme::text_2() }, 1.7);
        });
        hits.push((b, act));
        bx += 36.0;
    }
    y += 32.0;
    // Power row: press again to confirm.
    if v.power_open {
        y += 8.0;
        let items = [(Act::Sleep, "Sleep", "Sleep"), (Act::Restart, "Restart", "Restart?"), (Act::ShutDown, "Shut down", "Shut down?"), (Act::SignOut, "Sign out", "Sign out?")];
        let bw = (INNER - 6.0 * 3.0) / 4.0;
        for (i, (act, label, ask)) in items.iter().enumerate() {
            let b = R::new(x0 + i as f32 * (bw + 6.0), y, bw, 36.0);
            let armed = v.armed == Some(*act);
            c.with_transform(press_scale(v, *act), b.cx(), b.cy(), 0.0, 0.0, |c| {
                let bg = if armed { theme::DANGER.alpha(0.18) } else if v.hot(*act) { theme::fill_hover() } else { theme::fill() };
                c.rrect(b.x, b.y, b.w, b.h, 10.0, bg);
                c.rrect_line(b.x, b.y, b.w, b.h, 10.0, if armed { theme::DANGER.alpha(0.5) } else { theme::border() }, 1.0);
                c.text(if armed { ask } else { label }, b.x, b.y, b.w, b.h, &Text::new(12.0, if armed { theme::DANGER } else { theme::text_2() }).w(500).center());
            });
            hits.push((b, *act));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn controls_flow_on_four_columns() {
        let e = v(&["wifi:m", "airplane", "dnd", "volume", "dark:s", "bluetooth:m", "awake:m"]);
        let (p, bottom) = layout(&e, 0, 0.0, 0.0, 308.0, |_| true);
        // Half, a quarter, a quarter: one row; the volume its own; then a quarter and a half, and what no longer fits below.
        assert_eq!(p[0].r.y, p[2].r.y);
        assert!(p[3].r.y > p[2].r.y && p[3].r.w == 308.0);
        assert_eq!(p[4].r.y, p[5].r.y);
        assert!(p[6].r.y > p[5].r.y && p[6].r.x == 0.0);
        assert_eq!(bottom, p[6].r.bottom());
        // Something that shows nothing now takes no room.
        let (q, _) = layout(&e, 0, 0.0, 0.0, 308.0, |id| id != "volume");
        assert_eq!(q.len(), 6);
    }

    #[test]
    fn pages_split_the_entries() {
        let e = v(&["wifi", "|", "mic", "lock", "|"]);
        assert_eq!(pages(&e), 3);
        assert_eq!((page_range(&e, 0), page_range(&e, 1), page_range(&e, 2)), ((0, 1), (2, 4), (5, 5)));
        let (p, _) = layout(&e, 1, 0.0, 0.0, 308.0, |_| true);
        assert_eq!(p.iter().map(|p| p.at).collect::<Vec<_>>(), [2, 3]);
        // A drop: before the control it is left of, or at the page's end.
        assert_eq!(place_for(&p, 4, 0.0, 10.0), 2);
        assert_eq!(place_for(&p, 4, 300.0, 10.0), 4);
    }
}
