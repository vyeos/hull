//! `hull --shots <folder> film <script>`: films Hull's own windows, for the README and the launch video.
//!
//! Hull's clock stands still between frames and moves exactly 1/60 s from one to the next, so a motion is smooth however
//! long a frame takes to save. Every frame lists the windows that show, from the back to the front, with the picture each
//! one drew; `media/compose.html` puts them over a wallpaper. Everything that would be the user's own (apps, networks,
//! devices, what is playing, the time) is a sample from the script or from here, and nothing on the PC is changed.
//!
//! The script has one action a line; `wait 60` lets a second go by:
//!
//! ```text
//! task C:\Windows\notepad.exe | Notes | 1500 | 1000      a window on the dock
//! front 0                                                the one in front
//! app Notepad | C:\Windows\notepad.exe                   an app the search finds
//! theme harbour                                          set dock.edge left
//! run control                                            any command of `hull run`
//! open = 20% of 80                                       type 3 text (a letter every 3 frames)
//! volume 0.6                                             level volume 0.6
//! note Mail | Title | Text                               pointer 1440 (over the dock, in pixels)
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING};

use super::config;
use super::with_app;
use crate::sys::{self, tasks::Task};

/// The screen that is filmed, in pixels: 16:9 at 200%.
const SCREEN: RECT = RECT { left: 0, top: 0, right: 2880, bottom: 1620 };
pub const FPS: u32 = 60;

static ON: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicU32 = AtomicU32::new(0);

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The screen's rectangle while filming.
pub fn screen() -> Option<RECT> {
    on().then_some(SCREEN)
}

/// Seconds into the film.
pub fn clock() -> Option<f64> {
    on().then(|| FRAME.load(Ordering::Relaxed) as f64 / FPS as f64)
}

/// The time of day: ten past ten while filming.
pub fn local_time() -> SYSTEMTIME {
    let mut t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if on() {
        (t.wHour, t.wMinute) = (10, 10);
    }
    t
}

struct Drawn {
    seq: u32,
    x: i32,
    y: i32,
    alpha: f32,
    shapes: Vec<super::material::Shape>,
}

#[derive(Default)]
struct Film {
    script: std::collections::VecDeque<String>,
    wait: u32,
    typing: Option<(u32, std::collections::VecDeque<char>)>,
    /// Values on their way: the volume, the pointer over the dock (from, to, first frame, how many).
    ramp: Option<(f32, f32, u32, u32)>,
    sweep: Option<(f32, f32, u32, u32)>,
    tasks: Vec<Task>,
    front: usize,
    apps: Vec<sys::apps::Entry>,
    desks: (usize, usize),
    drawn: HashMap<isize, Drawn>,
    /// The previews a window shows: which of the script's windows, and where.
    previews: HashMap<isize, Vec<(usize, RECT)>>,
    /// The picture last saved for a window, and its number.
    saved: HashMap<isize, (u32, u32)>,
    pictures: u32,
    out: Option<std::fs::File>,
    sample: Sample,
}

struct Sample {
    volume: f32,
    brightness: u8,
    wifi: bool,
    bluetooth: bool,
    dark: bool,
    media: Option<sys::media::Now>,
}

impl Default for Sample {
    fn default() -> Self {
        Sample { volume: 0.4, brightness: 72, wifi: true, bluetooth: true, dark: true, media: None }
    }
}

thread_local! {
    static FILM: RefCell<Film> = RefCell::new(Film { desks: (4, 0), ..Default::default() });
}

// ------------------------------------------------------------------------------------------- what Hull asks while filming

pub fn tasks() -> Option<Vec<Task>> {
    on().then(|| FILM.with(|f| f.borrow().tasks.clone()))
}

pub fn front() -> Option<HWND> {
    on().then(|| FILM.with(|f| f.borrow().tasks.get(f.borrow().front).map(|t| t.hwnd).unwrap_or_default()))
}

pub fn desks() -> Option<(usize, usize)> {
    on().then(|| FILM.with(|f| f.borrow().desks))
}

/// A window handed its picture to Windows.
pub fn drew(hwnd: HWND, x: i32, y: i32, alpha: f32, shapes: &[super::material::Shape]) {
    FILM.with(|f| {
        let mut f = f.borrow_mut();
        let seq = f.drawn.get(&(hwnd.0 as isize)).map_or(1, |d| d.seq + 1);
        f.drawn.insert(hwnd.0 as isize, Drawn { seq, x, y, alpha, shapes: shapes.to_vec() });
    });
}

/// A window shows these live previews.
pub fn previews(dest: HWND, want: &[(HWND, RECT)]) {
    FILM.with(|f| {
        let mut f = f.borrow_mut();
        let v = want.iter().filter_map(|(h, r)| f.tasks.iter().position(|t| t.hwnd == *h).map(|i| (i, *r))).collect();
        f.previews.insert(dest.0 as isize, v);
    });
}

// ----------------------------------------------------------------------------------------------------------------- filming

/// The script's path and where the film goes.
fn args() -> Option<(String, std::path::PathBuf)> {
    let a: Vec<String> = std::env::args().collect();
    let i = a.iter().position(|x| x == "--shots")?;
    (a.get(i + 2)? == "film").then(|| Some((a.get(i + 3)?.clone(), a.get(i + 1)?.into())))?
}

/// Called before Hull makes its windows.
pub fn prepare() {
    let Some((script, out)) = args() else { return };
    let text = match std::fs::read_to_string(&script) {
        Ok(t) => t,
        Err(e) => {
            crate::log!("film: {script}: {e}");
            std::process::exit(1);
        }
    };
    let _ = std::fs::create_dir_all(&out);
    FILM.with(|f| {
        let mut f = f.borrow_mut();
        f.script = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        f.out = std::fs::File::create(out.join("frames.jsonl")).ok();
    });
    ON.store(true, Ordering::Relaxed);
}

/// One frame: what Hull drew for this moment is saved, the script goes on, and the clock moves.
pub fn step() {
    save_frame();
    FRAME.fetch_add(1, Ordering::Relaxed);
    let typed = FILM.with(|f| {
        let mut f = f.borrow_mut();
        let n = FRAME.load(Ordering::Relaxed);
        let (every, left) = f.typing.as_mut()?;
        let c = n.is_multiple_of(*every).then(|| left.pop_front()).flatten();
        if left.is_empty() {
            f.typing = None;
        }
        c
    });
    if let Some(c) = typed {
        let l = with_app(|a| a.launcher.hwnd).unwrap_or_default();
        unsafe {
            SendMessageW(l, WM_CHAR, Some(WPARAM(c as usize)), None);
        }
    }
    loop {
        let line = FILM.with(|f| {
            let mut f = f.borrow_mut();
            if f.wait > 0 {
                f.wait -= 1;
                return None;
            }
            f.script.pop_front().or(Some("end".into()))
        });
        let Some(line) = line else { break };
        if line == "end" {
            let tb = with_app(|a| a.taskbar.hwnd).unwrap_or_default();
            unsafe {
                let _ = PostMessageW(Some(tb), WM_CLOSE, Default::default(), Default::default());
            }
            return;
        }
        act(&line);
    }
    let n = FRAME.load(Ordering::Relaxed);
    let along = |(a, b, first, len): (f32, f32, u32, u32)| {
        let t = (n.saturating_sub(first) as f32 / len.max(1) as f32).min(1.0);
        (a + (b - a) * super::anim::Curve::InOut.ease(t as f64) as f32, t >= 1.0)
    };
    let (volume, pointer) = FILM.with(|f| {
        let mut f = f.borrow_mut();
        let (v, p) = (f.ramp.map(along), f.sweep.map(along));
        if v.is_some_and(|v| v.1) {
            f.ramp = None;
        }
        if p.is_some_and(|p| p.1) {
            f.sweep = None;
        }
        if let Some((v, _)) = v {
            f.sample.volume = v;
        }
        (v.is_some(), p)
    });
    dress();
    if volume {
        draw_all();
    }
    if let Some((x, _)) = pointer {
        super::taskbar::film_pointer(Some(x));
    }
    super::anim::tick();
}

/// The sample state of the PC, in place of its own.
fn dress() {
    use sys::status::{Battery, Network, RadioOn};
    let on = |b: bool| if b { RadioOn::On } else { RadioOn::Off };
    let (s, apps) = FILM.with(|f| {
        let f = f.borrow();
        let s = &f.sample;
        (Sample { volume: s.volume, brightness: s.brightness, wifi: s.wifi, bluetooth: s.bluetooth, dark: s.dark, media: s.media.clone() }, f.apps.clone())
    });
    with_app(|a| {
        a.index = apps;
        a.taskbar.volume = Some(sys::audio::Volume { level: s.volume, muted: false });
        a.taskbar.brightness = Some(s.brightness);
        let snap = super::quick::Snapshot {
            brightness: Some(s.brightness),
            wifi: Some(on(s.wifi)),
            bluetooth: Some(on(s.bluetooth)),
            network: s.wifi.then(|| Network { name: "Studio".into(), internet: true, wifi: true }),
            battery: Some(Battery { percent: Some(84), charging: false, on_ac: false }),
            dark: s.dark,
        };
        a.taskbar.status = Some(snap.clone());
        let q = &mut a.quick;
        q.snapshot = Some(snap);
        q.media = s.media;
        (q.mic_muted, q.hotspot) = (Some(false), Some(false));
    });
}

fn draw_all() {
    with_app(|a| {
        for h in [a.taskbar.hwnd, a.topbar.hwnd, a.island.hwnd, a.quick.hwnd] {
            super::gdi::invalidate(h);
        }
    });
}

fn act(line: &str) {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
    let num = |i: usize| rest.split_whitespace().nth(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
    let sample = |f: &dyn Fn(&mut Sample)| FILM.with(|x| f(&mut x.borrow_mut().sample));
    crate::log!("film: {} at frame {}", line, FRAME.load(Ordering::Relaxed));
    match cmd {
        "wait" => FILM.with(|f| f.borrow_mut().wait = num(0) as u32),
        "task" => {
            let size = |i: usize, d: i32| parts.get(i).and_then(|x| x.parse().ok()).unwrap_or(d);
            let hwnd = app_window(parts.get(1).unwrap_or(&""), size(2, 1600), size(3, 1000));
            FILM.with(|f| f.borrow_mut().tasks.push(Task { hwnd, title: parts.get(1).unwrap_or(&"").to_string(), pid: 0, exe: Some(parts[0].into()), minimized: false }));
            super::taskbar::refresh_tasks();
        }
        "front" => {
            FILM.with(|f| f.borrow_mut().front = num(0) as usize);
            super::taskbar::refresh_tasks();
            super::topbar::refresh();
            draw_all();
        }
        "app" => FILM.with(|f| f.borrow_mut().apps.push(sys::apps::Entry { name: parts[0].into(), target: sys::apps::classify(parts.get(1).unwrap_or(&"")), is_app: true, link: None })),
        "desk" => {
            FILM.with(|f| f.borrow_mut().desks.1 = num(0) as usize);
            super::topbar::refresh();
        }
        "theme" => {
            if let Some(l) = super::looks::LOOKS.iter().find(|l| l.id == rest) {
                let mut c = config::get();
                super::looks::apply(&mut c, l);
                config::preview(&c);
            }
        }
        "set" => {
            let (k, v) = rest.split_once(' ').unwrap_or((rest, ""));
            match crate::cli::changed(&config::get(), k, v) {
                Ok(c) => config::preview(&c),
                Err(e) => crate::log!("film: {e}"),
            }
        }
        "run" => {
            super::commands::run(rest);
        }
        "open" => super::launcher::open_with(rest),
        "type" => {
            let (every, text) = rest.split_once(' ').unwrap_or(("4", rest));
            FILM.with(|f| f.borrow_mut().typing = Some((every.parse().unwrap_or(4).max(1), text.chars().collect())));
        }
        "close" => {
            super::close_popups_except(HWND::default());
            super::peek::close();
            super::switcher::cancel();
            super::settings::close();
        }
        // The control centre opened and closed as by a click, with motion.
        "control" => super::quick::toggle_animated(),
        "page" => super::quick::film_page(num(0) as usize),
        "detail" => {
            super::quick::shot(super::quick::Detail::of(rest), "", 0);
        }
        "volume" => sample(&|s| s.volume = num(0)),
        "brightness" => sample(&|s| s.brightness = num(0) as u8),
        "wifi" => sample(&|s| s.wifi = rest == "on"),
        "bluetooth" => sample(&|s| s.bluetooth = rest == "on"),
        "dnd" => {
            with_app(|a| a.quick.focus = rest == "on");
        }
        "awake" => {
            with_app(|a| a.keep_awake = rest == "on");
        }
        "media" => sample(&|s| s.media = Some(sys::media::Now { title: parts[0].into(), artist: parts.get(1).unwrap_or(&"").to_string(), playing: true })),
        "art" => super::quick::film_art(parts[0], sys::image::from_file(parts.get(1).unwrap_or(&""), 320)),
        "level" => {
            let k = if rest.starts_with("volume") { super::island::Level::Volume } else { super::island::Level::Brightness };
            super::island::level(k, Some(num(1)));
            super::popup::hold();
        }
        "note" => {
            let p = |i: usize| parts.get(i).unwrap_or(&"").to_string();
            super::island::note(super::notif::Item { id: 0, app: p(0), title: p(1), body: p(2), logo: None, app_id: String::new() });
            super::island::hold();
            super::popup::hold();
        }
        "unnote" => super::island::on_timer(),
        "unlevel" => super::popup::film_fade(),
        "list" => {
            let p = |i: usize| parts.get(i).unwrap_or(&"").to_string();
            super::notif::SAMPLES.store(true, Ordering::SeqCst);
            with_app(|a| {
                let id = 9000 + a.notif.items.len() as u32;
                a.notif.items.push(super::notif::Item { id, app: p(0), title: p(1), body: p(2), logo: None, app_id: String::new() });
            });
        }
        // ramp 0.4 0.8 30: the volume; sweep 1100 1700 60: the pointer along the dock.
        "ramp" => FILM.with(|f| f.borrow_mut().ramp = Some((num(0), num(1), FRAME.load(Ordering::Relaxed), num(2) as u32))),
        "sweep" => FILM.with(|f| f.borrow_mut().sweep = Some((num(0), num(1), FRAME.load(Ordering::Relaxed), num(2) as u32))),
        "pointer" => super::taskbar::film_pointer(rest.parse::<f32>().ok()),
        "settings" => {
            super::settings::open();
            super::settings::shot(rest, 0.0);
        }
        "next" => super::switcher::next(false, false),
        // A key for the search box or Task View, by its number.
        "key" => {
            let h = with_app(|a| if a.overview.open { a.overview.hwnd } else { a.launcher.hwnd }).unwrap_or_default();
            unsafe {
                SendMessageW(h, WM_KEYDOWN, Some(WPARAM(num(0) as usize)), None);
            }
        }
        _ => crate::log!("film: what is '{line}'?"),
    }
    if matches!(cmd, "volume" | "brightness" | "wifi" | "bluetooth" | "dnd" | "awake" | "media" | "art") {
        dress();
        draw_all();
    }
}

/// A window of the script's apps: never seen, only there for its size and name.
fn app_window(title: &str, w: i32, h: i32) -> HWND {
    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let class = super::gdi::register_class("HullFilmApp", Some(proc_));
    unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, class, &HSTRING::from(title), WS_POPUP, 0, 0, w, h, None, None, None, None) }.unwrap_or_default()
}

fn save_frame() {
    let Some((_, out)) = args() else { return };
    unsafe extern "system" fn cb(h: HWND, v: LPARAM) -> BOOL {
        unsafe { (*(v.0 as *mut Vec<HWND>)).push(h) };
        BOOL(1)
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize));
    }
    let me = std::process::id();
    let mut items = Vec::new();
    FILM.with(|f| {
        let f = &mut *f.borrow_mut();
        // Back to front.
        for h in all.into_iter().rev() {
            let k = h.0 as isize;
            if crate::util::window_pid(h) != me || !super::gdi::visible(h) {
                continue;
            }
            let Some(d) = f.drawn.get(&k) else { continue };
            if d.alpha <= 0.0 {
                continue;
            }
            let pic = match f.saved.get(&k) {
                Some((seq, n)) if *seq == d.seq => *n,
                _ => {
                    let Some((px, pw, ph)) = super::draw::last_picture(h) else { continue };
                    f.pictures += 1;
                    let n = f.pictures;
                    let mut file = Vec::with_capacity(px.len() + 8);
                    file.extend((pw as u32).to_le_bytes());
                    file.extend((ph as u32).to_le_bytes());
                    file.extend(px);
                    let _ = std::fs::write(out.join(format!("{n:06}.raw")), file);
                    f.saved.insert(k, (d.seq, n));
                    n
                }
            };
            let shapes: Vec<String> = d.shapes.iter().map(|s| format!("[{:.2},{:.2},{:.2},{:.2},{:.2},{}]", s.at[0], s.at[1], s.at[2], s.at[3], s.corner, s.within.map_or("null".into(), |w| format!("[{:.2},{:.2},{:.2},{:.2}]", w[0], w[1], w[2], w[3])))).collect();
            let previews: Vec<String> = f.previews.get(&k).into_iter().flatten().map(|(i, r)| format!("[{i},{},{},{},{}]", r.left, r.top, r.right - r.left, r.bottom - r.top)).collect();
            items.push(format!(
                "{{\"w\":\"{}\",\"p\":{pic},\"x\":{},\"y\":{},\"a\":{:.4},\"s\":[{}],\"v\":[{}]}}",
                crate::util::class_name(h),
                d.x,
                d.y,
                d.alpha,
                shapes.join(","),
                previews.join(",")
            ));
        }
        let c = config::get();
        if let Some(o) = &mut f.out {
            let _ = writeln!(o, "{{\"f\":{},\"bg\":\"#{:06x}\",\"accent\":\"#{:06x}\",\"material\":\"{}\",\"l\":[{}]}}", FRAME.load(Ordering::Relaxed), c.background, c.accent, c.material.id(), items.join(","));
        }
    });
}
