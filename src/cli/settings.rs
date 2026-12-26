//! The commands that read and change the settings file. Each change is checked the way the file is read, so what is refused
//! says so, and what a setting takes comes from the file's own comments.

use super::json::J;
use super::{Cx, Fail, Res, ask, nearest};
use crate::ipc;
use crate::ui::commands::{self, COMMANDS};
use crate::ui::config::{self, BAR_ITEMS, CONTROLS, Config, Edge, PAGE, SIZES, ZONE_COUNT};
use crate::ui::looks::{self, LOOKS};
use crate::ui::settings::{PAGES, page_of};

/// The zones' names, as the file's keys.
const PLACES: [&str; ZONE_COUNT] = ["topbar.left", "topbar.center", "topbar.right", "dock.left", "dock.right", "dock.far_left", "dock.far_right"];

/// Writes the settings and has a running Hull apply them at once.
pub fn save(f: impl FnOnce(&mut Config)) {
    config::load();
    config::update(f);
    let _ = ipc::ask(&["reload"]);
}

struct Setting {
    key: String,
    value: String,
    /// What it takes, from the comment after it.
    about: String,
}

/// The file as settings with full names ("dock.edge"). Pure.
fn flat(toml: &str) -> Vec<Setting> {
    let mut section = "";
    let mut out = Vec::new();
    for line in toml.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']);
            continue;
        }
        let Some((k, v)) = line.split_once(" = ") else { continue };
        // Comments come after three spaces or more; a colour's # is inside quotes.
        let (v, c) = v.split_once("   # ").map(|(v, c)| (v.trim(), c)).unwrap_or((v.trim(), ""));
        if section != "keys" {
            out.push(Setting { key: format!("{section}.{k}"), value: v.to_string(), about: c.trim().to_string() });
        }
    }
    out
}

pub fn keys_list() -> Vec<String> {
    flat(&Config::default().to_toml()).into_iter().map(|s| s.key).collect()
}

/// "corners" or "look.corners" → the full name. Pure.
fn full_key(name: &str) -> Result<String, Fail> {
    let all = keys_list();
    let n = name.to_lowercase().replace('-', "_").replace("top_bar.", "topbar.");
    if all.contains(&n) {
        return Ok(n);
    }
    let last = |k: &'_ String| k.split('.').nth(1).map(str::to_string);
    let same: Vec<&String> = all.iter().filter(|k| last(k).as_ref() == Some(&n)).collect();
    match same.len() {
        1 => Ok(same[0].clone()),
        0 => {
            let near = nearest(&n, all.iter().map(String::as_str)).map(str::to_string).or_else(|| {
                let k = nearest(&n, all.iter().filter_map(|k| k.split('.').nth(1)))?;
                all.iter().find(|a| last(a).as_deref() == Some(k)).cloned()
            });
            Err(Fail::Usage(match near {
                Some(k) => format!("there is no setting '{name}'. Did you mean: {k}"),
                None => format!("there is no setting '{name}'. See them with: hull get"),
            }))
        }
        _ => Err(Fail::Usage(format!("which one: {}", same.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" or ")))),
    }
}

/// A value as a person reads it.
fn plain(v: &str) -> String {
    if v.starts_with('[') {
        v.trim_matches(['[', ']']).replace('"', "").replace("\\\\", "\\")
    } else {
        v.trim_matches('"').replace("\\\\", "\\")
    }
}

/// The settings with one of them changed, or why not. Pure.
pub fn change(c: &Config, key: &str, value: &str) -> Result<Config, String> {
    let now = flat(&c.to_toml());
    let s = now.iter().find(|s| s.key == key).ok_or_else(|| format!("there is no setting '{key}'"))?;
    let takes = if s.about.is_empty() { String::new() } else { format!(" ({})", s.about) };
    let value = value.trim();
    // An edge the other one is on moves it across; an item is in one place.
    if key == "dock.edge" || key == "topbar.edge" {
        let e = Edge::parse(&value.to_lowercase()).ok_or(format!("an edge is top, bottom, left or right, not '{value}'"))?;
        let mut n = c.clone();
        n.set_edge(key == "dock.edge", e);
        return Ok(n);
    }
    if let Some(z) = PLACES.iter().position(|p| *p == key) {
        let v: Vec<&str> = value.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
        let v: Vec<&str> = v.into_iter().map(config::item_id).collect();
        if let Some(bad) = v.iter().find(|i| !BAR_ITEMS.iter().any(|b| b.0 == **i)) {
            return Err(format!("there is no item '{bad}'. Items: {}", BAR_ITEMS.map(|b| config::item_name(b.0)).join(", ")));
        }
        if z > 2 && v.contains(&"island") {
            return Err("the island belongs to the top bar".into());
        }
        let mut n = c.clone();
        for old in n.zone(z).clone() {
            n.place_item(&old, None);
        }
        for i in v {
            n.place_item(i, Some((z, usize::MAX)));
        }
        return Ok(n);
    }
    let quoted = |x: &str| format!("\"{}\"", x.replace('\\', "\\\\").replace('"', ""));
    let new = if s.value == "true" || s.value == "false" {
        match value.to_lowercase().as_str() {
            "on" | "true" | "yes" | "1" => "true".to_string(),
            "off" | "false" | "no" | "0" => "false".to_string(),
            "toggle" => if s.value == "true" { "false" } else { "true" }.to_string(),
            _ => return Err(format!("{key} is on or off, not '{value}'")),
        }
    } else if s.value.starts_with('[') {
        format!("[{}]", value.split(',').map(str::trim).filter(|x| !x.is_empty()).map(quoted).collect::<Vec<_>>().join(", "))
    } else if s.value.starts_with('"') {
        quoted(value)
    } else {
        value.trim_end_matches('%').parse::<u32>().map_err(|_| format!("{key} is a number{takes}, not '{value}'"))?.to_string()
    };
    // These are taken as they are by the file.
    let one_of: &[&str] = match key {
        "dock.size" => &["small", "medium", "large"],
        "dock.start_button" => &["windows", "search", "hull", "image", "none"],
        "topbar.tray" => &["windows", "all"],
        _ => &[],
    };
    if !one_of.is_empty() && !one_of.contains(&value) {
        return Err(format!("{key} is {}, not '{value}'", one_of.join(", ")));
    }
    let (section, k) = key.split_once('.').unwrap_or(("", key));
    let n = Config::parse(&format!("{}\n[{section}]\n{k} = {new}\n", c.to_toml()));
    let got = flat(&n.to_toml()).into_iter().find(|s| s.key == key).map(|s| s.value).unwrap_or_default();
    if got == s.value && !got.eq_ignore_ascii_case(&new) {
        return Err(format!("{key} does not take '{value}'{takes}"));
    }
    Ok(n)
}

fn show(cx: &Cx, v: &[Setting]) {
    let w = v.iter().map(|s| s.key.len() + 3 + plain(&s.value).chars().count()).filter(|w| *w <= 48).max().unwrap_or(0);
    let text: Vec<String> = v
        .iter()
        .map(|s| {
            let l = format!("{} = {}", s.key, plain(&s.value));
            if s.about.is_empty() { l } else { format!("{l:<w$}   # {}", s.about) }
        })
        .collect();
    cx.say(J::O(v.iter().map(|s| (s.key.clone(), value_json(&s.value))).collect()), text.join("\n"));
}

fn value_json(v: &str) -> J {
    J::parse(v).unwrap_or_else(|| J::s(v))
}

pub fn get(cx: &Cx, a: &[&str]) -> Res {
    let mut all = flat(&config::read_file().to_toml());
    let Some(what) = a.first() else {
        show(cx, &all);
        return Ok(());
    };
    let section = format!("{}.", what.trim_end_matches('.'));
    if all.iter().any(|s| s.key.starts_with(&section)) {
        all.retain(|s| s.key.starts_with(&section));
        show(cx, &all);
        return Ok(());
    }
    let key = full_key(what)?;
    let s = all.into_iter().find(|s| s.key == key).ok_or("not in the settings")?;
    cx.say(value_json(&s.value), plain(&s.value));
    Ok(())
}

pub fn set(cx: &Cx, a: &[&str]) -> Res {
    // `dock.edge=left` works too; an empty value ('') puts back Hull's own (a font).
    let joined;
    let (name, value) = match a {
        [one] if one.contains('=') => one.split_once('=').unwrap_or((one, "")),
        [name, rest @ ..] if !rest.is_empty() => {
            joined = rest.join(" ");
            (*name, joined.as_str())
        }
        _ => return Err(Fail::Usage("which setting, and to what?".into())),
    };
    let key = full_key(name)?;
    let new = change(&config::read_file(), &key, value)?;
    save(|c| *c = new);
    get(cx, &[&key])?;
    if key.starts_with("takeover.") && !cx.json {
        println!("It applies when Hull restarts: hull restart");
    }
    Ok(())
}

pub fn reset(cx: &Cx, a: &[&str]) -> Res {
    let Some(what) = a.first() else { return Err(Fail::Usage("what?".into())) };
    if let Some((i, _)) = page_of(what) {
        save(|c| {
            config::reset_page(c, what);
        });
        let name = match *what {
            "dock" => "The dock",
            "topbar" => "The top bar",
            "items" => "Where items are",
            _ => PAGES[i].1,
        };
        cx.say(J::obj([("reset", J::s(*what))]), format!("{name}: as it came"));
        return Ok(());
    }
    let key = full_key(what)?;
    let d = flat(&Config::default().to_toml()).into_iter().find(|s| s.key == key).map(|s| plain(&s.value)).unwrap_or_default();
    set(cx, &[&key, &d])
}

pub fn open(_: &Cx, a: &[&str]) -> Res {
    let page = a.first().copied().unwrap_or("");
    if !page.is_empty() && page_of(page).is_none() {
        return Err(Fail::Usage(format!("there is no page '{page}'")));
    }
    if ipc::ask(&["state"]).is_none() {
        super::start(&Cx { json: false, yes: false }, &[])?;
    }
    ask(&["open", page]).map(|_| ())
}

pub fn theme(cx: &Cx, a: &[&str]) -> Res {
    let c = config::read_file();
    let on = looks::current(&c).map(|l| l.id);
    let l = match a.first().copied() {
        None | Some("list") => {
            let text: Vec<String> = LOOKS.iter().map(|l| format!("{} {:<12} {}", if on == Some(l.id) { "*" } else { " " }, l.id, l.about)).collect();
            let hex = |v: u32| J::s(format!("#{v:06x}"));
            let j = LOOKS
                .iter()
                .map(|l| {
                    J::obj([
                        ("id", J::s(l.id)),
                        ("name", J::s(l.name)),
                        ("about", J::s(l.about)),
                        ("on", J::B(on == Some(l.id))),
                        ("background", hex(l.background)),
                        ("foreground", hex(l.foreground)),
                        ("accent", hex(l.accent)),
                        ("font", J::s(l.font)),
                        ("corners", J::s(l.corners)),
                    ])
                })
                .collect();
            cx.say(J::A(j), text.join("\n") + if on.is_none() { "\nYours matches none of them." } else { "" });
            return Ok(());
        }
        Some("next") => looks::next(&c),
        Some(n) => looks::find(n).ok_or_else(|| Fail::Usage(format!("there is no theme '{n}'. Themes: {}", LOOKS.iter().map(|l| l.id).collect::<Vec<_>>().join(", "))))?,
    };
    save(|c| looks::apply(c, l));
    cx.say(J::obj([("theme", J::s(l.id))]), l.name);
    Ok(())
}

pub fn dock(cx: &Cx, a: &[&str]) -> Res {
    bar(cx, a, "dock")
}
pub fn topbar(cx: &Cx, a: &[&str]) -> Res {
    bar(cx, a, "topbar")
}

fn bar(cx: &Cx, a: &[&str], which: &str) -> Res {
    match a.first().copied() {
        None => get(cx, &[which]),
        Some(e) if Edge::parse(e).is_some() => set(cx, &[&format!("{which}.edge"), e]),
        Some(x @ ("show" | "hide")) => set(cx, &[&format!("{which}.auto_hide"), if x == "hide" { "on" } else { "off" }]),
        Some(x) => Err(Fail::Usage(format!("'{x}' is not an edge, show or hide"))),
    }
}

/// "There is no <kind> 'x'", with the likeliest one.
fn no_such<'a>(kind: &str, n: &str, all: impl Iterator<Item = &'a str>) -> Fail {
    Fail::Usage(format!("there is no {kind} '{n}'{}", nearest(n, all).map(|x| format!(". Did you mean: {x}")).unwrap_or_default()))
}

pub fn items(cx: &Cx, a: &[&str]) -> Res {
    let item = |i: usize| -> Result<&'static str, Fail> {
        let n = a.get(i).ok_or_else(|| Fail::Usage("which item?".into()))?;
        BAR_ITEMS.iter().find(|b| b.0 == config::item_id(n)).map(|b| b.0).ok_or_else(|| no_such("item", n, BAR_ITEMS.iter().map(|b| config::item_name(b.0))))
    };
    match a.first().copied() {
        None | Some("list") => {}
        Some("add" | "move") => {
            let it = item(1)?;
            let place = a.get(2).ok_or_else(|| Fail::Usage("where?".into()))?.replace('-', "_");
            let z = PLACES.iter().position(|p| *p == place).ok_or_else(|| no_such("place", &place, PLACES.iter().copied()))?;
            if it == "island" && z > 2 {
                return Err("the island belongs to the top bar".into());
            }
            // Positions are counted from 1.
            let at = a.get(3).and_then(|s| s.parse::<usize>().ok()).map(|n| n.saturating_sub(1)).unwrap_or(usize::MAX);
            save(|c| c.place_item(it, Some((z, at))));
        }
        Some("size") => {
            let it = item(1)?;
            let has = config::sizes_of(it);
            let s = a.get(2).map(|s| s.to_lowercase()).unwrap_or_default();
            let of = |x: &config::Size| SIZES.iter().find(|y| y.0 == *x).map(|y| y.1).unwrap_or("");
            let Some(size) = has.iter().find(|x| of(x) == s) else {
                return Err(if has.len() < 2 { format!("{} has one size", config::item_name(it)).into() } else { Fail::Usage(format!("{} comes in {}", config::item_name(it), has.iter().map(of).collect::<Vec<_>>().join(", "))) });
            };
            save(|c| c.set_item_size(it, *size));
        }
        Some("remove") => {
            let it = item(1)?;
            save(|c| c.place_item(it, None));
        }
        Some(x) => return Err(Fail::Usage(format!("what is '{x}'?"))),
    }
    let c = config::read_file();
    let of = |id: &str| c.zone_of(id).map(|z| PLACES[z]);
    let mut text: Vec<String> = PLACES.iter().enumerate().map(|(z, p)| format!("{p:<14} {}", if c.zone(z).is_empty() { "-".into() } else { c.zone(z).iter().map(|i| config::item_name(i)).collect::<Vec<_>>().join(", ") })).collect();
    text.push(format!("{:<14} {}", "not shown", BAR_ITEMS.iter().map(|b| b.0).filter(|i| of(i).is_none()).map(config::item_name).collect::<Vec<_>>().join(", ")));
    cx.say(J::A(BAR_ITEMS.iter().map(|(id, label)| J::obj([("id", J::s(config::item_name(id))), ("label", J::s(*label)), ("place", J::opt(of(id), J::s)), ("size", J::s(SIZES.iter().find(|y| y.0 == c.item_size(id)).map(|y| y.1).unwrap_or("")))])).collect()), text.join("\n"));
    Ok(())
}

pub fn controls(cx: &Cx, a: &[&str]) -> Res {
    let control = |i: usize| -> Result<&'static config::Control, Fail> {
        let n = a.get(i).ok_or_else(|| Fail::Usage("which control?".into()))?;
        config::control(n).ok_or_else(|| no_such("control", n, CONTROLS.iter().map(|b| b.id)))
    };
    let size = |c: &config::Control, s: &str| -> Result<config::Size, Fail> {
        let has = c.sizes.iter().filter_map(|x| SIZES.iter().find(|y| y.0 == *x)).map(|y| y.1).collect::<Vec<_>>().join(", ");
        SIZES.iter().find(|x| x.1 == s.to_lowercase()).map(|x| x.0).filter(|x| c.sizes.contains(x)).ok_or_else(|| Fail::Usage(format!("{} comes in {has}, not '{s}'", c.id)))
    };
    match a.first().copied() {
        None | Some("list") => {}
        Some("reset") => save(|c| c.controls = Config::default().controls),
        Some("remove") => {
            let x = control(1)?;
            save(|c| {
                c.controls.retain(|e| config::entry_id(e) != x.id);
                config::tidy_pages(&mut c.controls);
            });
        }
        Some("size") => {
            let x = control(1)?;
            let s = size(x, a.get(2).copied().unwrap_or(""))?;
            if !config::read_file().controls.iter().any(|e| config::entry_id(e) == x.id) {
                return Err(format!("{} is not in the control centre (hull controls add {})", x.id, x.id).into());
            }
            save(|c| {
                for e in c.controls.iter_mut().filter(|e| config::entry_id(e) == x.id) {
                    *e = config::entry_of(x.id, s);
                }
            });
        }
        Some("add") => {
            let x = control(1)?;
            let words = &a[2..];
            let s = match words.iter().find(|w| w.parse::<usize>().is_err()) {
                Some(w) => size(x, w)?,
                None => x.sizes[0],
            };
            let page = words.iter().find_map(|w| w.parse::<usize>().ok());
            save(|c| add(&mut c.controls, config::entry_of(x.id, s), page));
        }
        Some(x) => return Err(Fail::Usage(format!("what is '{x}'?"))),
    }
    let c = config::read_file();
    let mut page = 1;
    let (mut j, mut text) = (Vec::new(), vec!["Page 1".to_string()]);
    for e in &c.controls {
        if e == PAGE {
            page += 1;
            text.push(format!("Page {page}"));
        } else if let Some((x, s)) = config::control_entry(e) {
            let s = SIZES.iter().find(|y| y.0 == s).map(|y| y.1).unwrap_or("");
            text.push(format!("  {:<14} {s:<3} {}", x.id, x.label));
            j.push(J::obj([("id", J::s(x.id)), ("label", J::s(x.label)), ("size", J::s(s)), ("page", J::N(page as f64))]));
        }
    }
    let off: Vec<&str> = CONTROLS.iter().map(|x| x.id).filter(|id| !c.controls.iter().any(|e| config::entry_id(e) == *id)).collect();
    if !off.is_empty() {
        text.push(format!("Not shown\n  {}", off.join(", ")));
    }
    cx.say(J::A(j), text.join("\n"));
    Ok(())
}

/// Puts a control at the end of a page (from 1; none: the last one). Past the last page, on a new one. Pure.
fn add(v: &mut Vec<String>, entry: String, page: Option<usize>) {
    v.retain(|e| config::entry_id(e) != config::entry_id(&entry));
    let breaks: Vec<usize> = v.iter().enumerate().filter(|e| e.1 == PAGE).map(|e| e.0).collect();
    match page.and_then(|p| breaks.get(p.saturating_sub(1))) {
        Some(b) => v.insert(*b, entry),
        None => {
            if page.is_some_and(|p| p > breaks.len() + 1) {
                v.push(PAGE.into());
            }
            v.push(entry);
        }
    }
    config::tidy_pages(v);
}

pub fn keys(cx: &Cx, a: &[&str]) -> Res {
    let cmd = |i: usize| -> Result<&'static commands::Command, Fail> {
        let n = a.get(i).ok_or_else(|| Fail::Usage("which command?".into()))?;
        commands::find(n).ok_or_else(|| no_such("command", n, COMMANDS.iter().map(|b| b.id)))
    };
    let names = |c: &Config, x: &commands::Command| commands::keys_of(c, x).into_iter().map(commands::chord_name).collect::<Vec<_>>();
    let one = |x: &'static commands::Command, chords: Vec<u32>| {
        let mut lost = Vec::new();
        save(|c| lost = commands::set_keys(c, x.id, chords));
        let now = names(&config::read_file(), x);
        let mut t = format!("{}: {}", x.label, if now.is_empty() { "no shortcut".into() } else { now.join(", ") });
        for l in lost {
            t += &format!("\n(taken from {l})");
        }
        cx.say(J::obj([("command", J::s(x.id)), ("keys", J::A(now.into_iter().map(J::S).collect()))]), t);
    };
    match a.first().copied() {
        None | Some("list") => {
            let c = config::read_file();
            let text: Vec<String> = COMMANDS.iter().map(|x| format!("{:<20} {:<24} {}", x.id, names(&c, x).join(", "), x.label)).collect();
            let j = COMMANDS.iter().map(|x| J::obj([("command", J::s(x.id)), ("label", J::s(x.label)), ("keys", J::A(names(&c, x).into_iter().map(J::S).collect()))])).collect();
            cx.say(J::A(j), text.join("\n"));
        }
        Some("set") => {
            let x = cmd(1)?;
            if a.len() < 3 {
                return Err(Fail::Usage("which keys? Such as Win+Shift+C".into()));
            }
            let mut v = Vec::new();
            for k in &a[2..] {
                let chord = commands::parse_chord(k).ok_or_else(|| Fail::Usage(format!("'{k}' is not a shortcut (such as Win+Shift+C)")))?;
                if let Some(why) = commands::refuse(chord) {
                    return Err(format!("{k}: {why}").into());
                }
                v.push(chord);
            }
            one(x, v);
        }
        Some("clear") => one(cmd(1)?, Vec::new()),
        Some("reset") if a.len() > 1 => {
            let x = cmd(1)?;
            one(x, x.keys.iter().filter_map(|k| commands::parse_chord(k)).collect());
        }
        Some("reset") => {
            save(|c| c.keys.clear());
            cx.say(J::obj([("reset", J::B(true))]), "Every shortcut is as it came");
        }
        Some(x) => return Err(Fail::Usage(format!("what is '{x}'?"))),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_change_or_say_why() {
        let c = Config::default();
        assert!(change(&c, "dock.auto_hide", "on").unwrap().dock_auto_hide);
        assert!(change(&c, "dock.auto_hide", "toggle").unwrap().dock_auto_hide);
        assert_eq!(change(&c, "look.accent", "#f472b6").unwrap().accent, 0xf472b6);
        for (k, v) in [
            ("dock.auto_hide", "maybe"),
            ("look.accent", "red"),
            ("look.corners", "pointy"),
            ("dock.size", "huge"),
            ("dock.shelf", "maybe"),
            ("picker.format", "cmyk"),
            ("picker.left_click", "cancel"),
            ("dock.hide_delay", "soon"),
            ("dock.edge", "middle"),
            ("trackpad.three_finger_click", "x"),
            ("topbar.left", "clock, nope"),
            ("dock.left", "island"),
        ] {
            assert!(change(&c, k, v).is_err(), "{k} {v}");
        }
        // The same value again is no error; a number out of range becomes the nearest it takes.
        assert_eq!(change(&c, "look.corners", "soft").unwrap(), c);
        assert_eq!(change(&c, "look.font", "Georgia").unwrap().font, "Georgia");
        let n = change(&c, "dock.edge", "top").unwrap();
        assert_eq!((n.dock_edge, n.bar_edge), (Edge::Top, Edge::Bottom));
        let n = change(&c, "dock.far_right", "clock, bell").unwrap();
        assert_eq!(n.dock_far_right, ["clock", "bell"]);
        assert!(!n.right.contains(&"bell".to_string()), "moved");
    }

    #[test]
    fn every_setting_reads_back_as_written() {
        let c = Config::default();
        for s in flat(&c.to_toml()) {
            assert_eq!(change(&c, &s.key, &plain(&s.value)).unwrap_or_else(|e| panic!("{}: {e}", s.key)), c, "{}", s.key);
        }
        assert!(full_key("corners").is_ok_and(|k| k == "look.corners"));
        assert!(full_key("edge").is_err(), "two have that name");
    }

    #[test]
    fn controls_go_to_their_page() {
        let v = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let go = |from: &str, e: &str, p| {
            let mut x = v(from);
            add(&mut x, e.into(), p);
            x.join(" ")
        };
        assert_eq!(go("wifi | mic", "lock", None), "wifi | mic lock");
        assert_eq!(go("wifi | mic", "lock:m", Some(1)), "wifi lock:m | mic");
        assert_eq!(go("wifi | mic", "lock", Some(9)), "wifi | mic | lock");
        assert_eq!(go("wifi | mic", "mic:m", Some(1)), "wifi mic:m");
    }
}
