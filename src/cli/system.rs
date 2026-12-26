//! The commands about windows, apps and this PC. They do it themselves, so they work with Hull stopped; a running Hull is
//! told to look again.

use windows::Devices::Radios::RadioKind;
use windows::Win32::Foundation::HWND;

use super::json::J;
use super::settings::save;
use super::{Cx, Fail, Res, ask, confirm};
use crate::ipc;
use crate::sys::{self, apps as list, audio, bt, extra, mixer, status, status::RadioOn, tasks, wifi as net};
use crate::ui::config;
use crate::util;

fn refresh() {
    let _ = ipc::ask(&["refresh"]);
}

fn usage(a: &str) -> Res {
    Err(Fail::Usage(format!("what is '{a}'?")))
}

/// The one thing a name means: exactly, else by a part of it. Says which when several match.
fn pick<'a, T>(all: &'a [T], want: &str, what: &str, names: impl Fn(&T) -> Vec<String>) -> Result<&'a T, Fail> {
    if want.is_empty() {
        return Err(Fail::Usage(format!("which {what}?")));
    }
    let w = want.to_lowercase();
    let found = |f: &dyn Fn(&str) -> bool| all.iter().filter(|t| names(t).iter().any(|n| f(&n.to_lowercase()))).collect::<Vec<_>>();
    let mut v = found(&|n| n == w);
    if v.is_empty() {
        v = found(&|n| n.contains(&w));
    }
    match v.len() {
        0 => Err(format!("no {what} matches '{want}'").into()),
        1 => Ok(v[0]),
        n => Err(format!("{n} of them match '{want}': {}", v.iter().take(6).map(|t| names(t)[0].clone()).collect::<Vec<_>>().join("; ")).into()),
    }
}

/// "40", "+5", "-5" → 0 to 100. Pure.
fn level(a: &str, now: f32) -> Option<f32> {
    let n: f32 = a.trim_end_matches('%').parse().ok()?;
    Some(if a.starts_with(['+', '-']) { now + n } else { n }.clamp(0.0, 100.0))
}

// ------------------------------------------------------------------------------------------------------ windows and apps

fn app_of(t: &tasks::Task) -> String {
    t.exe.as_deref().map(util::file_name).unwrap_or("").trim_end_matches(".exe").to_string()
}

pub fn windows(cx: &Cx, a: &[&str]) -> Res {
    let all = tasks::list();
    let id = |h: HWND| format!("{:x}", h.0 as usize);
    match a.first().copied() {
        None | Some("list") => {
            let text: Vec<String> = all.iter().map(|t| format!("{:<8} {:<20} {}{}", id(t.hwnd), app_of(t), t.title, if t.minimized { " (minimized)" } else { "" })).collect();
            let j = all.iter().map(|t| J::obj([("id", J::s(id(t.hwnd))), ("app", J::s(app_of(t))), ("title", J::s(&t.title)), ("minimized", J::B(t.minimized)), ("pid", J::N(t.pid as f64))])).collect();
            cx.say(J::A(j), text.join("\n"));
            Ok(())
        }
        Some(what @ ("focus" | "minimize" | "close")) => {
            let t = pick(&all, &a[1..].join(" "), "window", |t| vec![format!("{} {}", id(t.hwnd), t.title), id(t.hwnd), app_of(t)])?;
            match what {
                "focus" => tasks::activate(t.hwnd),
                "minimize" => tasks::minimize(t.hwnd),
                _ => tasks::close(t.hwnd),
            }
            Ok(())
        }
        Some(x) => usage(x),
    }
}

/// How the dock keeps an app: a program's path or a Store app's ID.
fn pin_of(e: &list::Entry) -> Option<String> {
    match &e.target {
        list::Target::Packaged(id) => Some(id.clone()),
        list::Target::Path(p) => Some(p.clone()),
        list::Target::Shell(_) => e.link.as_ref().map(|l| l.0.clone()),
    }
}

/// The dock's pinned apps: name and ID.
fn pins() -> Vec<(String, String)> {
    let all = list::list_apps();
    config::read_file().dock_pinned.iter().map(|p| (crate::ui::pins::name(p, &all), p.clone())).collect()
}

pub fn apps(cx: &Cx, a: &[&str]) -> Res {
    let app = || -> Result<list::Entry, Fail> {
        let want = a[1..].join(" ");
        if want.is_empty() {
            return Err(Fail::Usage("which app?".into()));
        }
        let all = list::list_apps();
        list::search(&all, &want, 1).first().map(|e| (*e).clone()).ok_or_else(|| format!("no app matches '{want}'").into())
    };
    match a.first().copied() {
        Some("open") => {
            let e = app()?;
            list::launch_entry(&e)?;
            cx.say(J::obj([("opened", J::s(&e.name))]), &e.name);
            return Ok(());
        }
        Some("pinned") => {}
        Some("pin") => {
            let e = app()?;
            let id = pin_of(&e).ok_or_else(|| format!("{} has no program to pin", e.name))?;
            save(|c| {
                if !c.dock_pinned.iter().any(|p| p.eq_ignore_ascii_case(&id)) {
                    c.dock_pinned.push(id);
                }
            });
        }
        Some("unpin") => {
            let v = pins();
            let gone = pick(&v, &a[1..].join(" "), "pinned app", |p| vec![p.0.clone(), p.1.clone()])?.1.clone();
            save(|c| c.dock_pinned.retain(|p| *p != gone));
        }
        _ => {
            let all = list::list_apps();
            let want = a.join(" ");
            let mut v: Vec<&list::Entry> = if want.is_empty() { all.iter().collect() } else { list::search(&all, &want, 30) };
            if want.is_empty() {
                v.sort_by_key(|e| e.name.to_lowercase());
            }
            if v.is_empty() {
                return Err(format!("no app matches '{want}'").into());
            }
            cx.say(J::A(v.iter().map(|e| J::obj([("name", J::s(&e.name)), ("id", J::opt(pin_of(e), J::s))])).collect()), v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join("\n"));
            return Ok(());
        }
    }
    // After a change, and for "pinned": what is pinned now.
    let v = pins();
    cx.say(J::A(v.iter().map(|(n, p)| J::obj([("name", J::s(n)), ("id", J::s(p))])).collect()), v.iter().map(|(n, p)| format!("{n:<24} {p}")).collect::<Vec<_>>().join("\n"));
    Ok(())
}

pub fn media(cx: &Cx, a: &[&str]) -> Res {
    use sys::media::{Cmd, now, send};
    let cmd = match a.first().copied() {
        None => {
            match now() {
                Some(n) => {
                    let by = if n.artist.is_empty() { String::new() } else { format!(", {}", n.artist) };
                    cx.say(J::obj([("title", J::s(&n.title)), ("artist", J::s(&n.artist)), ("playing", J::B(n.playing))]), format!("{}{by} ({})", n.title, if n.playing { "playing" } else { "paused" }));
                }
                None => cx.say(J::Null, "Nothing is playing"),
            }
            return Ok(());
        }
        Some("play" | "pause" | "toggle") => Cmd::Toggle,
        Some("next") => Cmd::Next,
        Some("previous" | "prev") => Cmd::Prev,
        Some(x) => return usage(x),
    };
    if send(cmd) { Ok(()) } else { Err("nothing is playing".into()) }
}

// --------------------------------------------------------------------------------------------------------------- radios

fn word(r: RadioOn) -> &'static str {
    match r {
        RadioOn::On => "on",
        RadioOn::Off => "off",
        RadioOn::Unavailable => "unavailable",
        RadioOn::Missing => "missing",
    }
}

fn radio(cx: &Cx, kind: RadioKind, want: &str) -> Res {
    let on = match want {
        "on" => true,
        "off" => false,
        _ => status::radio_state(kind) != RadioOn::On,
    };
    status::set_radio(kind, on)?;
    let now = status::radio_state(kind);
    refresh();
    if (now == RadioOn::On) != on {
        return Err(format!("Windows left it {}", word(now)).into());
    }
    cx.say(J::obj([("state", J::s(word(now)))]), word(now));
    Ok(())
}

fn nets() -> Result<Vec<net::Net>, Fail> {
    net::list().map_err(|w| match w {
        net::Why::None => "there is no Wi-Fi adapter, or it is off".into(),
        net::Why::Location => "Windows shows networks only with Location on for desktop apps (Settings > Privacy & security > Location)".into(),
        net::Why::Failed(e) => format!("Windows could not list networks ({e})").into(),
    })
}

/// A password from the terminal, unseen; or the first line of a pipe.
fn password(stdin: bool, name: &str) -> Result<String, Fail> {
    use std::io::IsTerminal;
    use windows::Win32::System::Console::*;
    if !stdin && !std::io::stdin().is_terminal() {
        return Err(format!("{name} needs a password: pipe it in with --password-stdin").into());
    }
    let mut s = String::new();
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE).map_err(|e| e.message())?;
        let mut mode = CONSOLE_MODE(0);
        let tty = !stdin && GetConsoleMode(h, &mut mode).is_ok();
        if tty {
            eprint!("Password for {name}: ");
            let _ = SetConsoleMode(h, mode & !ENABLE_ECHO_INPUT);
        }
        let r = std::io::stdin().read_line(&mut s);
        if tty {
            let _ = SetConsoleMode(h, mode);
            eprintln!();
        }
        r.map_err(|e| e.to_string())?;
    }
    let s = s.trim_end_matches(['\r', '\n']).to_string();
    if s.is_empty() { Err("no password was given".into()) } else { Ok(s) }
}

pub fn wifi(cx: &Cx, a: &[&str]) -> Res {
    let stdin = a.contains(&"--password-stdin");
    let name = || a.iter().skip(1).filter(|w| **w != "--password-stdin").copied().collect::<Vec<_>>().join(" ");
    let names = |n: &net::Net| vec![n.ssid.clone()];
    match a.first().copied() {
        None => {
            let (r, n) = (status::wifi(), status::network());
            let on = n.as_ref().filter(|n| n.wifi).map(|n| n.name.clone());
            let j = J::obj([("state", J::s(word(r))), ("network", J::opt(on.clone(), J::s)), ("internet", J::B(n.as_ref().is_some_and(|n| n.internet)))]);
            cx.say(j, format!("{}{}", word(r), on.map(|n| format!(", connected to {n}")).unwrap_or_default()));
        }
        Some(w @ ("on" | "off" | "toggle")) => return radio(cx, RadioKind::WiFi, w),
        Some("list" | "scan") => {
            nets()?;
            net::scan();
            let v = nets()?;
            let text: Vec<String> =
                v.iter().map(|n| format!("{} {:<32} {:>3}%  {}{}", if n.connected { "*" } else { " " }, n.ssid, n.signal, if n.secured { "password" } else { "open" }, if n.profile.is_some() { ", known" } else { "" })).collect();
            let j = v.iter().map(|n| J::obj([("name", J::s(&n.ssid)), ("signal", J::N(n.signal as f64)), ("secured", J::B(n.secured)), ("known", J::B(n.profile.is_some())), ("connected", J::B(n.connected))])).collect();
            cx.say(J::A(j), text.join("\n"));
        }
        Some("connect") => {
            let all = nets()?;
            let n = pick(&all, &name(), "network", names)?;
            if n.profile.is_none() && !n.simple {
                return Err("it signs in with a user name: join it in Windows Settings".into());
            }
            let key = if n.secured && n.profile.is_none() { Some(password(stdin, &n.ssid)?) } else { None };
            net::connect(n, key.as_deref())?;
            refresh();
            cx.say(J::obj([("connected", J::s(&n.ssid))]), format!("connected to {}", n.ssid));
        }
        Some("disconnect") => {
            net::disconnect()?;
            refresh();
        }
        Some("forget") => {
            let all = nets()?;
            let n = pick(&all, &name(), "network", names)?;
            let p = n.profile.as_deref().ok_or_else(|| format!("{} is not a known network", n.ssid))?;
            confirm(cx, &format!("Forget {}? Its password is needed to join it again.", n.ssid))?;
            net::forget(p)?;
            refresh();
        }
        Some(x) => return usage(x),
    }
    Ok(())
}

fn devices(cx: &Cx, v: &[bt::Device], state: Option<RadioOn>) {
    let kind = |d: &bt::Device| format!("{:?}", d.kind).to_lowercase();
    let mut text: Vec<String> = state.map(|s| word(s).to_string()).into_iter().collect();
    text.extend(v.iter().map(|d| format!("{} {:<32} {}", if d.connected { "*" } else { " " }, d.name, kind(d))));
    let list = J::A(v.iter().map(|d| J::obj([("name", J::s(&d.name)), ("kind", J::s(kind(d))), ("paired", J::B(d.paired)), ("connected", J::B(d.connected))])).collect());
    let j = match state {
        Some(s) => J::obj([("state", J::s(word(s))), ("devices", list)]),
        None => list,
    };
    cx.say(j, if text.is_empty() { "None found. Is it in pairing mode?".into() } else { text.join("\n") });
}

/// Devices in pairing mode, over ten seconds.
fn near() -> Vec<bt::Device> {
    let found = std::sync::Arc::new(std::sync::Mutex::new(Vec::<bt::Device>::new()));
    let f = found.clone();
    bt::look(10, move |d| f.lock().unwrap_or_else(|e| e.into_inner()).push(d));
    let mut v = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()));
    bt::tidy(&mut v);
    v
}

pub fn bluetooth(cx: &Cx, a: &[&str]) -> Res {
    let name = || a[1..].join(" ");
    let names = |d: &bt::Device| vec![d.name.clone()];
    match a.first().copied() {
        None | Some("list") => devices(cx, &bt::paired(), Some(status::bluetooth())),
        Some(w @ ("on" | "off" | "toggle")) => return radio(cx, RadioKind::Bluetooth, w),
        Some("scan") => devices(cx, &near(), None),
        Some("pair") => {
            if a.len() < 2 {
                return Err(Fail::Usage("which device?".into()));
            }
            let v = near();
            let d = pick(&v, &name(), "device ready to pair", names)?;
            let yes = cx.yes;
            bt::pair(&d.id, move |pin, shown| {
                if shown {
                    eprintln!("Type {pin} on the device");
                } else if yes {
                    bt::answer(true);
                } else {
                    // On a thread of its own: Windows waits for this call to return.
                    std::thread::spawn(move || bt::answer(confirm(&Cx { json: false, yes: false }, &format!("Does the device show {pin}?")).is_ok()));
                }
            })?;
            refresh();
            cx.say(J::obj([("paired", J::s(&d.name))]), format!("paired with {}", d.name));
        }
        Some(w @ ("connect" | "disconnect")) => {
            let v = bt::paired();
            let d = pick(&v, &name(), "device", names)?;
            if !d.can_connect() {
                return Err(format!("{} connects by itself when you use it; Windows can only be asked for headphones and speakers", d.name).into());
            }
            bt::connect(d, w == "connect")?;
            refresh();
        }
        Some("forget") => {
            let v = bt::paired();
            let d = pick(&v, &name(), "device", names)?;
            confirm(cx, &format!("Forget {}? It must be paired again to be used.", d.name))?;
            bt::forget(d)?;
            refresh();
        }
        Some(x) => return usage(x),
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------------ sound and screen

pub fn volume(cx: &Cx, a: &[&str]) -> Res {
    let none = || Fail::Failed("there is no sound output".into());
    match a.first().copied() {
        None => {}
        Some("mute") => audio::set_muted(true).map_err(|_| none())?,
        Some("unmute") => audio::set_muted(false).map_err(|_| none())?,
        Some("toggle") => {
            audio::toggle_mute().ok_or_else(none)?;
        }
        Some("apps") => {
            let s = mixer::read();
            let j = s.apps.iter().map(|x| J::obj([("name", J::s(&x.name)), ("level", J::N((x.level * 100.0).round() as f64)), ("muted", J::B(x.muted))])).collect();
            let text: Vec<String> = s.apps.iter().map(|x| format!("{:<28} {:>3}%{}", x.name, (x.level * 100.0).round(), if x.muted { " muted" } else { "" })).collect();
            cx.say(J::A(j), if text.is_empty() { "No app has sound open".into() } else { text.join("\n") });
            return Ok(());
        }
        Some("app") => {
            let Some((what, name)) = a[1..].split_last().filter(|x| !x.1.is_empty()) else { return Err(Fail::Usage("which app, and how loud?".into())) };
            let s = mixer::read();
            let x = pick(&s.apps, &name.join(" "), "app with sound open", |x| vec![x.name.clone()])?;
            match *what {
                "mute" => mixer::mute_app(&x.path, true),
                "unmute" => mixer::mute_app(&x.path, false),
                w => mixer::set_app(&x.path, level(w, x.level * 100.0).ok_or_else(|| Fail::Usage(format!("how loud is '{w}'?")))? / 100.0),
            }
            return Ok(());
        }
        Some("outputs") => {
            let v = mixer::outputs().map_err(|e| e.message())?;
            let j = v.iter().map(|o| J::obj([("name", J::s(&o.name)), ("current", J::B(o.current))])).collect();
            cx.say(J::A(j), v.iter().map(|o| format!("{} {}", if o.current { "*" } else { " " }, o.name)).collect::<Vec<_>>().join("\n"));
            return Ok(());
        }
        Some("output") => {
            let v = mixer::outputs().map_err(|e| e.message())?;
            let o = pick(&v, &a[1..].join(" "), "output", |o| vec![o.name.clone()])?;
            mixer::set_output(&o.id)?;
            refresh();
            cx.say(J::obj([("output", J::s(&o.name))]), &o.name);
            return Ok(());
        }
        Some(x) => {
            let now = audio::get().ok_or_else(none)?;
            let l = level(x, now.level * 100.0).ok_or_else(|| Fail::Usage(format!("how loud is '{x}'?")))?;
            audio::set_level(l / 100.0).map_err(|_| none())?;
            if l > 0.0 && now.muted {
                let _ = audio::set_muted(false);
            }
        }
    }
    let v = audio::get().ok_or_else(none)?;
    let p = (v.level * 100.0).round();
    cx.say(J::obj([("level", J::N(p as f64)), ("muted", J::B(v.muted))]), format!("{p}%{}", if v.muted { " muted" } else { "" }));
    Ok(())
}

pub fn brightness(cx: &Cx, a: &[&str]) -> Res {
    use sys::monitors::{self, Way};
    let mut all: Vec<monitors::Screen> = sys::brightness::get().and_then(monitors::built_in).into_iter().collect();
    // The laptop's own screen needs no other to be asked, which takes a while.
    if a.len() != 1 || all.is_empty() {
        all.extend(monitors::list());
    }
    if all.is_empty() {
        return Err("no screen here lets a program change its brightness".into());
    }
    let own = all[0].way == Way::BuiltIn;
    // The one named, else the PC's own, else the main one.
    let which = match a.get(1..).unwrap_or(&[]).join(" ").to_lowercase() {
        n if n.is_empty() => all.iter().position(|s| own || s.main).unwrap_or(0),
        n => all.iter().position(|s| s.name.to_lowercase().contains(&n)).ok_or_else(|| Fail::Usage(format!("no screen is called '{n}'")))?,
    };
    if let Some(x) = a.first() {
        let now = all[which].percent;
        let p = level(x, now as f32).ok_or_else(|| Fail::Usage(format!("how bright is '{x}'?")))?.round() as u8;
        match all[which].way {
            Way::BuiltIn => sys::brightness::set(p)?,
            _ => monitors::set(&all[which].id, p)?,
        }
        cx.say(J::obj([("level", J::N(p as f64)), ("screen", J::S(all[which].name.clone()))]), format!("{p}%"));
        return Ok(());
    }
    let j = J::obj([("level", J::N(all[which].percent as f64)), ("screens", J::A(all.iter().map(|s| J::obj([("name", J::S(s.name.clone())), ("level", J::N(s.percent as f64)), ("main", J::B(s.main))])).collect()))]);
    let said = if all.len() == 1 { format!("{}%", all[0].percent) } else { all.iter().map(|s| format!("{:>3}%  {}", s.percent, s.name)).collect::<Vec<_>>().join("\n") };
    cx.say(j, said);
    Ok(())
}

pub fn mic(cx: &Cx, a: &[&str]) -> Res {
    let now = mixer::mic_muted().ok_or("there is no microphone")?;
    let want = match a.first().copied() {
        None => now,
        Some("mute") => true,
        Some("unmute") => false,
        Some("toggle") => !now,
        Some(x) => return usage(x),
    };
    if want != now {
        if !mixer::set_mic_muted(want) {
            return Err("Windows did not change it".into());
        }
        refresh();
    }
    cx.say(J::obj([("muted", J::B(want))]), if want { "muted" } else { "on" });
    Ok(())
}

pub fn display(cx: &Cx, a: &[&str]) -> Res {
    let Some(x) = a.first() else {
        let p = extra::projection().and_then(|p| extra::PROJECTIONS.iter().find(|x| x.0 == p));
        cx.say(J::obj([("mode", J::opt(p, |p| J::s(p.1))), ("screens", J::N(extra::screens() as f64))]), p.map(|p| p.2).unwrap_or("not known"));
        return Ok(());
    };
    let Some(p) = extra::PROJECTIONS.iter().find(|p| p.1 == *x) else { return usage(x) };
    extra::project(p.0)?;
    Ok(())
}

pub fn battery(cx: &Cx, _: &[&str]) -> Res {
    let b = status::battery().ok_or("this PC has no battery")?;
    cx.say(
        J::obj([("percent", J::opt(b.percent, |p| J::N(p as f64))), ("charging", J::B(b.charging)), ("plugged_in", J::B(b.on_ac))]),
        format!("{}{}", b.percent.map(|p| format!("{p}%")).unwrap_or("not known".into()), if b.charging { ", charging" } else if b.on_ac { ", plugged in" } else { "" }),
    );
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------- switches

const SWITCHES: [(&str, &str); 5] = [("dnd", "Do not disturb"), ("dark", "Dark mode"), ("awake", "Keep awake"), ("airplane", "Airplane mode"), ("hotspot", "Mobile hotspot")];

/// None: not known now (no Hull runs to say, or this PC cannot).
fn state(id: &str) -> Option<bool> {
    match id {
        "dark" => Some(status::dark_mode()),
        "dnd" => Some(config::read_file().dnd),
        "awake" => Some(config::read_file().keep_awake),
        "hotspot" => extra::hotspot(),
        _ => ipc::ask(&["switch", id, ""])?.ok().map(|s| s == "on"),
    }
}

pub fn switch(cx: &Cx, a: &[&str]) -> Res {
    let onoff = |v: Option<bool>| match v {
        Some(true) => "on",
        Some(false) => "off",
        None => "not available now",
    };
    let Some(name) = a.first() else {
        let v: Vec<(&str, &str, Option<bool>)> = SWITCHES.iter().map(|(id, l)| (*id, *l, state(id))).collect();
        cx.say(J::O(v.iter().map(|(id, _, s)| (id.to_string(), J::opt(*s, J::B))).collect()), v.iter().map(|(id, l, s)| format!("{id:<10} {:<18} {l}", onoff(*s))).collect::<Vec<_>>().join("\n"));
        return Ok(());
    };
    let Some((id, _)) = SWITCHES.iter().find(|s| s.0 == *name) else { return Err(Fail::Usage(format!("there is no switch '{name}'"))) };
    if let Some(w) = a.get(1).copied() {
        if !["on", "off", "toggle"].contains(&w) {
            return usage(w);
        }
        let on = if w == "toggle" { !state(id).unwrap_or(false) } else { w == "on" };
        match *id {
            "dark" => {
                status::set_dark_mode(on);
                refresh();
            }
            "dnd" => save(|c| c.dnd = on),
            // Held by the running Hull; else for when it starts.
            "awake" => save(|c| c.keep_awake = on),
            "hotspot" => {
                extra::set_hotspot(on)?;
                refresh();
            }
            _ => {
                ask(&["switch", id, if on { "on" } else { "off" }])?;
            }
        }
    }
    let s = state(id);
    cx.say(J::obj([("on", J::opt(s, J::B))]), onoff(s));
    Ok(())
}

pub fn power(cx: &Cx, a: &[&str]) -> Res {
    use sys::power::Mode;
    const MODES: [(Mode, &str); 3] = [(Mode::Efficiency, "saver"), (Mode::Balanced, "balanced"), (Mode::Performance, "performance")];
    match a.first().copied() {
        None => {}
        Some("lock") => {
            unsafe { windows::Win32::System::Shutdown::LockWorkStation().map_err(|e| e.message())? };
            return Ok(());
        }
        Some("sleep") => {
            unsafe {
                let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
            }
            return Ok(());
        }
        Some(x @ ("sign-out" | "reboot" | "shut-down")) => {
            let (args, say): (&[&str], &str) = match x {
                // Windows takes no delay with signing out.
                "sign-out" => (&["/l"], "Sign out of Windows now?"),
                "reboot" => (&["/r", "/t", "0"], "Restart the PC now?"),
                _ => (&["/s", "/t", "0"], "Turn the PC off now?"),
            };
            confirm(cx, &format!("{say} What is not saved is lost."))?;
            std::process::Command::new("shutdown.exe").args(args).status().map_err(|e| e.to_string())?;
            return Ok(());
        }
        Some(x) => {
            let Some((m, _)) = MODES.iter().find(|m| m.1 == x) else { return usage(x) };
            if !sys::power::set(*m) {
                return Err("Windows did not change the power mode".into());
            }
            refresh();
        }
    }
    let m = sys::power::get().and_then(|m| MODES.iter().find(|x| x.0 == m)).map(|m| m.1);
    cx.say(J::obj([("mode", J::opt(m, J::s))]), m.unwrap_or("not known"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(level("40", 10.0), Some(40.0));
        assert_eq!(level("+5", 98.0), Some(100.0));
        assert_eq!(level("-20%", 10.0), Some(0.0));
        assert_eq!(level("loud", 10.0), None);
    }

    #[test]
    fn names_mean_one_thing() {
        let v = ["Headphones", "Headphones Pro", "Mouse"];
        let n = |s: &&str| vec![s.to_string()];
        assert_eq!(pick(&v, "headphones", "device", n).ok(), Some(&"Headphones"));
        assert_eq!(pick(&v, "mou", "device", n).ok(), Some(&"Mouse"));
        assert!(pick(&v, "phones", "device", n).is_err() && pick(&v, "", "device", n).is_err() && pick(&v, "pen", "device", n).is_err());
    }
}
