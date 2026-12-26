//! What the items beside Hull's own tell: how busy the PC is, the weather, a timer, what there is to do and when, what uses
//! the microphone, how much of an AI plan is left. This module keeps it, follows it while something shows it, and says it
//! in one form (`Tell`), so an item looks the same on the bar, on the dock and in the control centre, in each of its sizes.
//!
//! Nothing here runs for an item nobody has put anywhere: `wanted` decides, once a second.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::draw::icon;
use super::{App, config, gdi, island, spawn, ui_call, with_app};
use crate::sys::{
    ics::{Event, time_said},
    in_use::{self, InUse},
    limits::{self, Account},
    load::{self, Load, Meter},
    plans::{self, Own, Plans, Todo},
    weather::{self, Place, Sky, Weather},
    when::{self, DAY},
    zones,
};

/// Readings kept for the graphs: two minutes of them.
const READINGS: usize = 60;
const EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    /// When it ends, in milliseconds since 1970: it goes on while the PC sleeps and while Hull starts again.
    ends: i64,
    pub total: u64,
    /// What was left when it was stopped for a while.
    held: Option<u64>,
    pub name: String,
}

impl Timer {
    pub fn left(&self) -> u64 {
        self.held.unwrap_or_else(|| ((self.ends - unix_ms()).max(0) as u64).div_ceil(1000))
    }
    pub fn running(&self) -> bool {
        self.held.is_none()
    }
}

/// A code that came in a notification, until it is copied or a while has gone by.
#[derive(Clone, Debug)]
pub struct Code {
    pub code: String,
    pub from: String,
    until: Instant,
}

#[derive(Default)]
pub struct Extras {
    pub load: Load,
    /// The last readings: processor, memory, network.
    pub graphs: [Vec<f32>; 3],
    pub weather: Option<Weather>,
    pub weather_trouble: Option<String>,
    pub plans: Plans,
    /// From calendars of other programs, for the weeks around today.
    others: Vec<Event>,
    pub calendar_trouble: Option<String>,
    pub in_use: InUse,
    pub limits: Vec<Account>,
    pub timer: Option<Timer>,
    pub code: Option<Code>,
    /// Events that were spoken of already.
    reminded: Vec<(String, i64)>,
    /// When each was last asked for.
    weather_at: Option<Instant>,
    limits_at: Option<Instant>,
    others_at: Option<Instant>,
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Now, on the wall; pictures have a time of their own.
pub fn now() -> i64 {
    if super::film::on() || super::shots::active() {
        let t = super::film::local_time();
        return when::day_of(t.wYear as i64, t.wMonth as i64, t.wDay as i64) * DAY + t.wHour as i64 * 60 + t.wMinute as i64;
    }
    zones::now()
}

// ------------------------------------------------------------------------------------------------------------------ telling

/// What an item says now.
#[derive(Clone, Debug, PartialEq)]
pub struct Tell {
    pub icon: &'static str,
    /// The number or word that matters, for the medium size.
    pub value: String,
    /// What the large size has beside it.
    pub full: String,
    /// The second line in the control centre, and the tip.
    pub sub: String,
    /// How full, how far, 0 to 1.
    pub level: Option<f32>,
    /// It should be looked at.
    pub warn: bool,
    pub graph: Vec<f32>,
    /// Nothing to show now: it is not on the bar at all.
    pub nothing: bool,
}

fn say(icon: &'static str, value: impl Into<String>) -> Tell {
    Tell { icon, value: value.into(), full: String::new(), sub: String::new(), level: None, warn: false, graph: Vec::new(), nothing: false }
}

/// The items this module knows.
pub const ITEMS: [&str; 10] = ["cpu", "memory", "disk", "network", "weather", "timer", "event", "todo", "in-use", "limits"];

pub fn is_mine(id: &str) -> bool {
    ITEMS.contains(&id)
}

pub fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

pub fn sky_icon(code: u32, daylight: bool) -> &'static str {
    match weather::sky(code).0 {
        Sky::Clear if daylight => icon::SUN,
        Sky::Clear => icon::MOON,
        Sky::Partly if daylight => icon::CLOUD_SUN,
        Sky::Partly | Sky::Cloud => icon::CLOUD,
        Sky::Fog => icon::FOG,
        Sky::Rain => icon::RAIN,
        Sky::Snow => icon::SNOW,
        Sky::Storm => icon::STORM,
    }
}

const SHORT_DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// "Today", "Tomorrow", "Mon", "12 Jan". Pure.
pub fn day_said(day: i64, today: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match day - today {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..=6 => SHORT_DAYS[when::weekday(day) as usize].into(),
        _ => {
            let (_, m, d) = when::civil(day);
            format!("{d} {}", MONTHS[(m - 1) as usize])
        }
    }
}

/// How long until a limit starts over: "2 h", "3 d". Pure.
pub fn until(seconds: i64) -> String {
    let m = seconds.max(0) / 60;
    if m >= 48 * 60 { format!("{} d", m / 1440) } else if m >= 60 { format!("{} h", (m + 30) / 60) } else { format!("{} min", m.max(1)) }
}

impl Extras {
    /// Everything on at some time between two: Hull's own and the others', in order.
    pub fn events(&self, from: i64, to: i64) -> Vec<Event> {
        let mut v = self.plans.events(from, to);
        v.extend(self.others.iter().filter(|e| e.start < to && e.end.max(e.start + 1) > from).cloned());
        v.sort_by(|a, b| (a.start, !a.all_day, &a.title).cmp(&(b.start, !b.all_day, &b.title)));
        v
    }

    /// The next thing with a time, within a week; one that has just begun still counts.
    pub fn next(&self, now: i64) -> Option<Event> {
        self.events(now - 5, now + 7 * DAY).into_iter().find(|e| !e.all_day && e.start >= now - 5)
    }

    pub fn tell(&self, id: &str, h24: bool) -> Tell {
        let l = &self.load;
        let now = now();
        match id {
            "cpu" => Tell { level: Some(l.cpu), sub: percent(l.cpu), warn: l.cpu > 0.92, graph: self.graphs[0].clone(), ..say(icon::CPU, percent(l.cpu)) },
            "memory" => Tell {
                level: Some(l.memory),
                sub: format!("{} of {}", load::size(l.memory_used), load::size(l.memory_total)),
                warn: l.memory > 0.92,
                graph: self.graphs[1].clone(),
                ..say(icon::MEMORY, percent(l.memory))
            },
            "disk" => {
                let Some(d) = l.disks.iter().find(|d| d.letter == 'C').or(l.disks.first()) else { return Tell { sub: "None".into(), ..say(icon::DISK, "") } };
                Tell { level: Some(d.full()), full: format!("free on {}:", d.letter), sub: format!("{} free on {}:", load::size(d.free), d.letter), warn: d.full() > 0.93, ..say(icon::DISK, load::size(d.free)) }
            }
            "network" => Tell { full: format!("↑ {}", load::speed(l.up)), sub: format!("↓ {}  ↑ {}", load::speed(l.down), load::speed(l.up)), graph: self.graphs[2].clone(), ..say(icon::TRAFFIC, format!("↓ {}", load::speed(l.down))) },
            "weather" => match &self.weather {
                Some(w) => {
                    let words = weather::sky(w.code).1;
                    let day = w.days.first().map(|d| format!("{words}, {}° / {}°", d.high, d.low)).unwrap_or_else(|| words.into());
                    Tell { full: words.into(), sub: day, ..say(sky_icon(w.code, w.daylight), format!("{}°", w.degrees)) }
                }
                None => Tell { sub: if config::get().weather_place.is_empty() { "Choose a place".into() } else { self.weather_trouble.clone().unwrap_or_else(|| "Asking…".into()) }, ..say(icon::CLOUD_SUN, "") },
            },
            "timer" => match &self.timer {
                Some(t) => {
                    let left = t.left();
                    let of = when::length_said(t.total);
                    Tell {
                        level: Some(left as f32 / t.total.max(1) as f32),
                        full: if t.name.is_empty() { format!("of {of}") } else { t.name.clone() },
                        sub: format!("{}{}", when::countdown(left), if t.running() { "" } else { ", paused" }),
                        ..say(if t.running() { icon::TIMER } else { icon::PAUSE }, when::countdown(left))
                    }
                }
                None => Tell { sub: "Off".into(), ..say(icon::TIMER, "") },
            },
            "event" => match self.next(now) {
                Some(e) => {
                    let (day, today) = (e.start.div_euclid(DAY), now.div_euclid(DAY));
                    let time = time_said(e.start, h24);
                    let at = if day == today { time.clone() } else { format!("{} {time}", day_said(day, today)) };
                    Tell { full: e.title.clone(), sub: format!("{}, {at}", e.title), warn: e.start - now <= 10, ..say(icon::CALENDAR, at) }
                }
                None => Tell { sub: "Nothing this week".into(), nothing: true, ..say(icon::CALENDAR, "") },
            },
            "todo" => {
                let left = self.plans.left();
                let first = self.plans.todos.iter().find(|t| !t.done).map(|t| t.text.clone()).unwrap_or_default();
                Tell { sub: if left == 0 { "All done".into() } else { first.clone() }, full: first, ..say(icon::TODO, if left == 0 { String::new() } else { left.to_string() }) }
            }
            "in-use" => {
                let u = &self.in_use;
                let who = u.mic.first().or(u.camera.first()).cloned().unwrap_or_default();
                let line = |what: &str, v: &[String]| if v.is_empty() { String::new() } else { format!("{what}: {}", v.join(", ")) };
                let sub = [line("Microphone", &u.mic), line("Camera", &u.camera)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                Tell { sub, nothing: !u.any(), warn: true, ..say(if u.camera.is_empty() { icon::MIC } else { icon::CAMERA }, who) }
            }
            _ => {
                let worst = self.limits.iter().map(Account::worst).fold(0.0, f32::max);
                if self.limits.is_empty() {
                    return Tell { sub: "None found yet".into(), ..say(icon::GAUGE, "") };
                }
                let sub = self.limits.iter().map(|a| format!("{} {}", a.name, percent(a.worst()))).collect::<Vec<_>>().join(", ");
                Tell { level: Some(worst), sub, warn: worst > 0.9, ..say(icon::GAUGE, percent(worst)) }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- following

/// Whether an item shows somewhere now: on the bar or the dock, or in the control centre while that is open.
fn wanted(a: &App, c: &config::Config, id: &str) -> bool {
    c.zone_of(id).is_some() || a.quick.pres.open && (c.controls.iter().any(|e| config::entry_id(e) == id) || a.quick.shows_page(id))
}

fn redraw(a: &App) {
    super::quick::redraw(a);
}

/// Hull starts: what was kept is read.
pub fn start(real: bool) {
    if !real {
        return;
    }
    spawn("hull-plans", || {
        let p = plans::load(&plans::path());
        let t = load_timer();
        ui_call(move || {
            with_app(|a| {
                a.extras.plans = p;
                a.extras.timer = t;
                redraw(a);
            });
            island::refit();
        });
    });
    look_in_use();
}

/// Windows wrote down that a program began or stopped using the microphone or the camera.
pub fn look_in_use() {
    spawn("hull-in-use", || {
        let u = in_use::read();
        ui_call(move || {
            let new = with_app(|a| {
                let new = a.extras.in_use != u;
                a.extras.in_use = u;
                if new {
                    redraw(a);
                }
                new
            });
            if new == Some(true) {
                island::refit();
            }
        });
    });
}

/// Once a second.
pub fn tick() {
    let c = config::get();
    let quiet = super::idle::screen_off() || super::film::on() || super::shots::active();
    let Some((load, weather, limits, mut others)) = with_app(|a| {
        (
            ["cpu", "memory", "disk", "network"].iter().any(|i| wanted(a, &c, i)),
            wanted(a, &c, "weather") && !c.weather_at.is_empty(),
            wanted(a, &c, "limits"),
            !c.calendars.is_empty() && (wanted(a, &c, "event") || a.calendar.open || c.remind > 0),
        )
    }) else {
        return;
    };
    others &= !quiet;
    if load && !quiet {
        follow_load();
    }
    let due = |at: Option<Instant>, every: u64| at.is_none_or(|t| t.elapsed().as_secs() >= every);
    let (w, l, o) = with_app(|a| {
        let x = &mut a.extras;
        let go = (weather && !quiet && due(x.weather_at, 30 * 60), limits && !quiet && due(x.limits_at, 60), others && due(x.others_at, 15 * 60));
        let now = Some(Instant::now());
        if go.0 {
            x.weather_at = now;
        }
        if go.1 {
            x.limits_at = now;
        }
        if go.2 {
            x.others_at = now;
        }
        go
    })
    .unwrap_or_default();
    if w {
        ask_weather();
    }
    if l {
        spawn("hull-limits", || {
            let v = limits::read();
            ui_call(move || {
                with_app(|a| {
                    if a.extras.limits != v {
                        a.extras.limits = v;
                        redraw(a);
                    }
                });
            });
        });
    }
    if o {
        ask_calendars(c.calendars.clone());
    }
    tick_timer();
    remind(&c);
    let gone = with_app(|a| {
        let over = a.extras.code.as_ref().is_some_and(|c| Instant::now() >= c.until);
        if over {
            a.extras.code = None;
        }
        over
    });
    if gone == Some(true) {
        island::refit();
    }
}

/// Reads how busy the PC is every other second, on a thread that ends when nothing shows it any more.
fn follow_load() {
    static RUNS: AtomicBool = AtomicBool::new(false);
    if RUNS.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn("hull-load", || {
        let mut m = Meter::default();
        m.read();
        std::thread::sleep(Duration::from_millis(400));
        loop {
            let l = m.read();
            let (tx, rx) = std::sync::mpsc::channel();
            ui_call(move || {
                let c = config::get();
                let on = with_app(|a| {
                    on_load(&mut a.extras, l);
                    redraw(a);
                    ["cpu", "memory", "disk", "network"].iter().any(|i| wanted(a, &c, i))
                });
                let _ = tx.send(on.unwrap_or(true) && !super::idle::screen_off());
            });
            if !rx.recv_timeout(Duration::from_secs(20)).unwrap_or(false) {
                break;
            }
            std::thread::sleep(EVERY);
        }
        RUNS.store(false, Ordering::SeqCst);
    });
}

fn on_load(x: &mut Extras, l: Load) {
    let speed = (l.down + l.up) as f32;
    for (g, v) in x.graphs.iter_mut().zip([l.cpu, l.memory, speed]) {
        g.push(v);
        let n = g.len().saturating_sub(READINGS);
        g.drain(..n);
    }
    x.load = l;
}

/// The network's graph against its own highest reading (at least 100 KB a second, so that a quiet line stays flat). Pure.
pub fn scaled(g: &[f32]) -> Vec<f32> {
    let top = g.iter().copied().fold(100.0 * 1024.0, f32::max);
    g.iter().map(|v| (v / top).sqrt()).collect()
}

fn ask_weather() {
    let c = config::get();
    let at = c.weather_at.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
    let Some(at) = at else { return };
    let f = c.fahrenheit;
    spawn("hull-weather", move || {
        let r = weather::now(&Place { at, ..Default::default() }, f);
        ui_call(move || {
            with_app(|a| {
                match r {
                    Ok(w) => (a.extras.weather, a.extras.weather_trouble) = (Some(w), None),
                    Err(e) => {
                        crate::log!("weather: {e}");
                        a.extras.weather_trouble = Some("Not reached".into());
                        // Again in five minutes; the last answer still shows.
                        a.extras.weather_at = Instant::now().checked_sub(Duration::from_secs(25 * 60));
                    }
                }
                redraw(a);
            });
        });
    });
}

/// The place whose weather is shown ("" for none): looked up once, then only its coordinates are used.
pub fn set_place(name: &str) {
    let name = name.trim().to_string();
    if name.is_empty() {
        super::settings::apply(|c| (c.weather_place, c.weather_at) = Default::default());
        with_app(|a| (a.extras.weather, a.extras.weather_trouble) = (None, None));
        return;
    }
    spawn("hull-place", move || {
        let r = weather::find(&name);
        ui_call(move || match r {
            Ok(p) => {
                let said = if p.country.is_empty() { p.name.clone() } else { format!("{}, {}", p.name, p.country) };
                super::settings::apply(|c| {
                    c.weather_place = said.clone();
                    c.weather_at = format!("{:.4},{:.4}", p.at.0, p.at.1);
                });
                weather_again();
                island::hint(icon::CLOUD_SUN, format!("Weather for {said}"));
            }
            Err(e) => island::hint(icon::WARN, e),
        });
    });
}

/// Another place, or other degrees.
pub fn weather_again() {
    with_app(|a| (a.extras.weather, a.extras.weather_at, a.extras.weather_trouble) = (None, None, None));
}

fn ask_calendars(places: Vec<String>) {
    let now = now();
    spawn("hull-calendars", move || {
        let (from, to) = (now - 45 * DAY, now + 400 * DAY);
        let (mut all, mut trouble) = (Vec::new(), None);
        for (i, p) in places.iter().enumerate() {
            match plans::calendar(p, from, to) {
                Ok(v) => all.extend(v.into_iter().map(|e| Event { from: i + 1, ..e })),
                Err(e) => {
                    crate::log!("calendar {}: {e}", i + 1);
                    trouble = Some(format!("Calendar {}: {e}", i + 1));
                }
            }
        }
        ui_call(move || {
            with_app(|a| {
                // One that cannot be reached now keeps what it had.
                if trouble.is_none() || !all.is_empty() || a.extras.others.is_empty() {
                    a.extras.others = all;
                }
                a.extras.calendar_trouble = trouble;
                redraw(a);
                gdi::invalidate(a.calendar.hwnd);
            });
        });
    });
}

/// The settings' list of calendars changed.
pub fn calendars_again() {
    with_app(|a| {
        a.extras.others.clear();
        (a.extras.others_at, a.extras.calendar_trouble) = (None, None);
        redraw(a);
    });
}

/// What Hull says on its own behalf, with one of its icons: `kind` is "timer", "event", "agent" or "code".
pub fn tell_user(kind: &str, app: &str, title: String, body: String) {
    island::note(super::notif::Item { app: app.into(), title, body, app_id: format!("Hull.{kind}"), ..Default::default() });
}

fn chime() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    unsafe {
        let _ = PlaySoundW(windows::core::w!("Notification.Reminder"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
    }
}

fn remind(c: &config::Config) {
    if c.remind == 0 {
        return;
    }
    let now = now();
    let due = with_app(|a| {
        let x = &mut a.extras;
        x.reminded.retain(|r| r.1 > now - DAY);
        let v: Vec<Event> = x.events(now, now + c.remind as i64 + 1).into_iter().filter(|e| !e.all_day && e.start >= now && e.start - now <= c.remind as i64 && !x.reminded.contains(&(e.title.clone(), e.start))).collect();
        x.reminded.extend(v.iter().map(|e| (e.title.clone(), e.start)));
        v
    })
    .unwrap_or_default();
    for e in due {
        let m = e.start - now;
        let body = format!("{}, {}", time_said(e.start, c.clock_24h), if m == 0 { "now".into() } else { format!("in {m} min") });
        tell_user("event", "Calendar", e.title, body);
        chime();
    }
}

// -------------------------------------------------------------------------------------------------------------------- timer

fn timer_file() -> std::path::PathBuf {
    plans::path().with_file_name("timer.txt")
}

fn save_timer(t: &Option<Timer>) {
    let text = t.as_ref().map(|t| format!("{}\n{}\n{}\n{}", t.ends, t.total, t.held.map(|h| h.to_string()).unwrap_or_default(), t.name.replace('\n', " ")));
    spawn("hull-timer-save", move || {
        let f = timer_file();
        match text {
            Some(t) => {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&f, t);
            }
            None => {
                let _ = std::fs::remove_file(&f);
            }
        }
    });
}

fn load_timer() -> Option<Timer> {
    read_timer(&std::fs::read_to_string(timer_file()).ok()?, unix_ms())
}

/// One that ended while Hull was not there is told of, unless that is long ago. Pure.
fn read_timer(text: &str, now: i64) -> Option<Timer> {
    let mut l = text.lines();
    let ends = l.next()?.parse().ok()?;
    let total = l.next()?.parse().ok()?;
    let held = l.next().and_then(|h| h.parse().ok());
    let t = Timer { ends, total, held, name: l.next().unwrap_or("").to_string() };
    (t.held.is_some() || ends > now - 10 * 60_000).then_some(t)
}

fn change_timer(f: impl FnOnce(&mut Option<Timer>)) {
    let t = with_app(|a| {
        f(&mut a.extras.timer);
        redraw(a);
        a.extras.timer.clone()
    });
    if let Some(t) = t {
        if !super::shots::active() {
            save_timer(&t);
        }
    }
    island::refit();
}

pub fn timer_start(secs: u64, name: &str) {
    let t = Timer { ends: unix_ms() + secs as i64 * 1000, total: secs, held: None, name: name.trim().to_string() };
    change_timer(|x| *x = Some(t));
    let where_ = with_app(|a| config::get().island_shows("timer") && a.island.idle_shown).unwrap_or(false);
    if !where_ {
        island::hint(icon::TIMER, format!("Timer: {}", when::length_said(secs)));
    }
}

pub fn timer_hold() {
    change_timer(|x| {
        if let Some(t) = x {
            match t.held.take() {
                Some(left) => t.ends = unix_ms() + left as i64 * 1000,
                None => t.held = Some(((t.ends - unix_ms()).max(0) as u64).div_ceil(1000)),
            }
        }
    });
}

pub fn timer_add(secs: u64) {
    change_timer(|x| {
        if let Some(t) = x {
            t.total += secs;
            t.ends += secs as i64 * 1000;
            t.held = t.held.map(|h| h + secs);
        }
    });
}

pub fn timer_stop() {
    change_timer(|x| *x = None);
}

fn tick_timer() {
    let Some((on, over)) = with_app(|a| match &a.extras.timer {
        Some(t) => {
            if t.running() {
                redraw(a);
                gdi::invalidate(a.island.hwnd);
            }
            (true, (t.running() && t.left() == 0).then(|| t.clone()))
        }
        None => (false, None),
    }) else {
        return;
    };
    if !on {
        return;
    }
    if let Some(t) = over {
        timer_stop();
        let of = when::length_said(t.total);
        // Asked for by the user: it is said in Do not disturb, too.
        tell_user("timer", "Timer", if t.name.is_empty() { "Time is up".into() } else { t.name }, format!("{of} are over"));
        chime();
    }
}

// -------------------------------------------------------------------------------------------------------------------- plans

fn change_plans(f: impl FnOnce(&mut Plans)) {
    let p = with_app(|a| {
        f(&mut a.extras.plans);
        redraw(a);
        gdi::invalidate(a.calendar.hwnd);
        a.extras.plans.clone()
    });
    let Some(p) = p.filter(|_| !super::shots::active()) else { return };
    // In the order they were made, whichever thread is first.
    static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    spawn("hull-plans-save", move || {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if n > *last {
            *last = n;
            if let Err(e) = plans::save(&plans::path(), &p) {
                ui_call(move || island::hint(icon::WARN, format!("Not saved: {e}")));
            }
        }
    });
}

pub fn todo_add(text: &str) {
    let text = text.trim().to_string();
    if !text.is_empty() {
        change_plans(|p| p.todos.push(Todo { text, done: false }));
    }
}

/// Ticks one off, or takes the tick back.
pub fn todo_tick(i: usize) {
    change_plans(|p| {
        if let Some(t) = p.todos.get_mut(i) {
            t.done = !t.done;
        }
    });
}

pub fn todo_drop(i: usize) {
    change_plans(|p| {
        if i < p.todos.len() {
            p.todos.remove(i);
        }
    });
}

pub fn todo_clear_done() {
    change_plans(|p| p.todos.retain(|t| !t.done));
}

pub fn event_add(s: &when::Said) {
    let e = Own { title: s.title.clone(), start: s.day * DAY + s.time.unwrap_or(0), length: if s.time.is_some() { 60 } else { 0 } };
    change_plans(|p| {
        // What is long over is not kept for ever.
        let old = e.start.min(now()) - 400 * DAY;
        p.own.retain(|x| x.start > old);
        p.own.push(e);
    });
}

/// Takes one of Hull's own appointments away.
pub fn event_drop(e: &Event) {
    change_plans(|p| {
        if let Some(i) = p.own.iter().position(|o| o.title == e.title && o.start == e.start) {
            p.own.remove(i);
        }
    });
}

// ------------------------------------------------------------------------------------------------------------ codes and agents

/// A notification came: a code in it waits in the island. Returns whether there was one.
pub fn on_note(title: &str, body: &str, app: &str) -> bool {
    if !config::get().island_shows("codes") {
        return false;
    }
    let Some(code) = super::codes::find(&format!("{title}\n{body}")) else { return false };
    with_app(|a| a.extras.code = Some(Code { code, from: app.to_string(), until: Instant::now() + Duration::from_secs(60) }));
    island::refit();
    true
}

/// The code goes on the clipboard, and out of the island.
pub fn code_take() {
    let Some((c, h)) = with_app(|a| a.extras.code.take().map(|c| (c, a.clip.hwnd))).flatten() else { return };
    if crate::sys::clip::write(h, &c.code) {
        island::hint(icon::CLIPBOARD, format!("{} copied", c.code));
    }
    island::refit();
}

/// A coding agent is done, or waits for the user.
pub fn on_agent(t: limits::Told) -> bool {
    if !config::get().island_shows("agents") {
        return false;
    }
    tell_user("agent", &t.who, t.title, t.body);
    if t.asks {
        chime();
    }
    true
}

/// Screenshot mode: a code waits.
pub fn shot_code() {
    with_app(|a| a.extras.code = Some(Code { code: "482 913".into(), from: "Studio".into(), until: Instant::now() + Duration::from_secs(600) }));
}

/// Screenshot mode: made-up readings, so that no picture shows real ones.
pub fn shot() {
    let now = now();
    let today = now.div_euclid(DAY);
    with_app(|a| {
        let x = &mut a.extras;
        let g = |k: f32| (0..READINGS).map(|i| ((i as f32 * k).sin() * 0.28 + 0.42 + (i as f32 * k * 2.7).cos() * 0.14).clamp(0.02, 1.0)).collect::<Vec<_>>();
        x.load = Load { cpu: 0.37, memory: 0.61, memory_used: 10 << 30, memory_total: 16 << 30, disks: vec![load::Disk { letter: 'C', free: 212 << 30, total: 475 << 30 }, load::Disk { letter: 'D', free: 60 << 30, total: 931 << 30 }], down: 3_400_000, up: 260_000 };
        x.graphs = [g(0.31), g(0.07), g(0.23).into_iter().map(|v| v * 4e6).collect()];
        let day = |i: i64, code, high, low| weather::Day { day: today + i, code, high, low };
        x.weather = Some(Weather { degrees: 7, code: 2, daylight: true, days: vec![day(0, 2, 9, 3), day(1, 61, 8, 4), day(2, 3, 6, 1), day(3, 71, 1, -3), day(4, 0, 4, -2), day(5, 95, 5, 0)] });
        x.plans = Plans {
            todos: [("Send the invoice", false), ("Book the train", false), ("Water the plants", true), ("Reply to Ana", false)].iter().map(|(t, d)| Todo { text: t.to_string(), done: *d }).collect(),
            own: vec![Own { title: "Design review".into(), start: now + 25, length: 45 }, Own { title: "Dentist".into(), start: (today + 1) * DAY + 900, length: 60 }, Own { title: "Lena's birthday".into(), start: (today + 2) * DAY, length: 0 }],
        };
        let w = |label: &str, used, h: i64| limits::Window { label: label.into(), used, resets: Some(limits::unix_now() + h * 3600) };
        x.limits = vec![Account { name: "Claude".into(), windows: vec![w("5 h", 0.42, 2), w("7 d", 0.63, 70)] }, Account { name: "Codex".into(), windows: vec![w("5 h", 0.12, 4), w("7 d", 0.93, 30)] }];
        x.in_use = InUse { mic: vec!["Video call".into()], camera: vec!["Video call".into()] };
        x.timer = Some(Timer { ends: 0, total: 1500, held: Some(1123), name: "Tea".into() });
        redraw(a);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_outlives_hull() {
        let t = read_timer("600000\n300\n\ntea", 400_000).unwrap();
        assert_eq!((t.total, t.name.as_str(), t.running()), (300, "tea", true));
        assert!(read_timer("600000\n300\n\ntea", 600_000 + 5 * 60_000).is_some(), "just over: still told");
        assert!(read_timer("600000\n300\n\ntea", 600_000 + 60 * 60_000).is_none());
        assert_eq!(read_timer("600000\n300\n42\n", i64::MAX / 2).unwrap().left(), 42, "held, it waits");
        assert!(read_timer("x", 0).is_none());
    }

    #[test]
    fn every_item_says_something() {
        let x = Extras::default();
        for id in ITEMS {
            let t = x.tell(id, true);
            assert!(!t.icon.is_empty());
            assert!(config::BAR_ITEMS.iter().any(|b| b.0 == id), "{id}");
        }
        assert!(x.tell("event", true).nothing && x.tell("in-use", true).nothing);
        assert!(!x.tell("weather", true).nothing, "it says what is missing");
    }

    #[test]
    fn what_is_next() {
        let mut x = Extras::default();
        let own = |t: &str, start, length| Own { title: t.into(), start, length };
        x.plans.own = vec![own("later", 5000, 30), own("soon", 1010, 30), own("all day", 0, 0), own("over", 900, 30)];
        x.others = vec![Event { title: "theirs".into(), start: 1005, end: 1035, all_day: false, from: 1 }];
        assert_eq!(x.next(1000).unwrap().title, "theirs");
        assert_eq!(x.next(1011).unwrap().title, "soon", "it began a minute ago");
        assert_eq!(x.next(1100).unwrap().title, "later");
        assert_eq!(x.events(0, DAY).len(), 4);
        assert_eq!((day_said(20813, 20813), day_said(20815, 20813), day_said(20830, 20813)), ("Today".into(), "Mon".into(), "12 Jan".into()));
        assert_eq!((until(7100), until(40), until(400_000)), ("2 h".into(), "1 min".into(), "4 d".into()));
    }
}
