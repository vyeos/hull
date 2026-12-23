//! The search palette (Start + search): one box over every app, the user's files and Hull's own commands. Opened by the dock's
//! search button, a tap of the Win key and Win+R. Type to search, Up/Down to choose, Enter to start, Esc to close. Empty box:
//! all apps. It opens and closes with no motion: it is summoned by key dozens of times a day.
//!
//! A first character narrows it (`?` lists them): `>` commands, `=` a sum, `/` files, `@` open windows, `,` settings pages,
//! `;` the clipboard, `#` themes. A sum typed without `=` is worked out too.
//!
//! The text box is Hull's own (no EDIT control): typed characters arrive as `WM_CHAR`, Backspace and Ctrl+Backspace delete,
//! Ctrl+V pastes.
//!
//! What was copied (`;`) is pasted as from Win+V: Enter with its formatting, Shift+Enter the text alone, Ctrl+C only copies.

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::commands::{self, Command};
use super::icons::{self, Icon};
use super::clipboard::{self, look};
use super::{App, calc, config, gdi, looks, with_app};
use crate::sys::apps::{self, Entry};
use crate::sys::clip_store;
use crate::util;

const W: f32 = 640.0;
const M: f32 = 28.0;
const INPUT_H: f32 = 56.0;
const ROW: f32 = 40.0;
const ROWS: usize = 8;
const FOOT: f32 = 38.0;
const TIMER_CARET: usize = 1;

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
    Help,
}

/// The prefixes: character, mode, name, what it finds, icon.
const PREFIXES: [(char, Mode, &str, &str, &str); 8] = [
    ('>', Mode::Commands, "Commands", "Anything Hull can do, with its shortcut", icon::SLIDERS),
    ('=', Mode::Calc, "Calculate", "12.5 * 4, 20% of 80, sqrt(2). Enter copies it", icon::PLUS),
    ('/', Mode::Files, "Files", "Only files, no apps", icon::FOLDER),
    ('@', Mode::Windows, "Open windows", "Go to a window", icon::WINDOW),
    (',', Mode::Settings, "Settings", "A page of Windows' settings, or of Hull's", icon::SETTINGS),
    (';', Mode::Clipboard, "Clipboard", "Paste a text or picture you copied", icon::CLIPBOARD),
    ('#', Mode::Themes, "Themes", "Change how Hull looks", icon::CONTRAST),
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
}

impl Item {
    fn name(&self) -> &str {
        match self {
            Item::Entry(e) => &e.name,
            Item::Cmd(c) => c.label,
            Item::Calc(s) | Item::Clip(_, s) | Item::Page(s, _) | Item::Window(_, s, _) => s,
            Item::Theme(i) => looks::LOOKS[*i].name,
            Item::Prefix(i) => PREFIXES[*i].2,
        }
    }
}

pub struct Launcher {
    pub hwnd: HWND,
    pub open: bool,
    query: String,
    results: Vec<Item>,
    sel: usize,
    /// How far the list is scrolled, in DIPs (smooth: the wheel eases it, keys jump).
    scroll: Tween,
    caret: bool,
    surf: Surface,
    rows: Vec<(R, usize)>,
    origin: (i32, i32),
    /// The window that was in front: what is picked from the clipboard is pasted there.
    before: HWND,
}

impl Launcher {
    pub fn create() -> Launcher {
        let class = gdi::register_class("HullLauncher", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST);
        Launcher {
            hwnd,
            open: false,
            query: String::new(),
            results: Vec::new(),
            sel: 0,
            scroll: Tween::new(0.0),
            caret: true,
            surf: Surface::new(hwnd),
            rows: Vec::new(),
            origin: (0, 0),
            before: HWND::default(),
        }
    }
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
        edit(|q| *q = text.to_string());
    } else {
        open_palette(text);
    }
}

fn open_palette(text: &str) {
    super::autohide::wake();
    super::peek::close();
    let Some(hwnd) = with_app(|a| a.launcher.hwnd) else { return };
    let before = unsafe { GetForegroundWindow() };
    super::close_popups_except(hwnd);
    with_app(|a| {
        let l = &mut a.launcher;
        l.open = true;
        l.before = before;
        l.query = text.to_string();
        l.caret = true;
        // On the screen it was opened from (a dock there, or the pointer, with docks on every screen).
        let s = super::screens::panel_screen();
        l.origin = ((s.left + s.right - l.surf.px(W + M * 2.0)) / 2, s.top + ((s.bottom - s.top) as f32 * 0.18) as i32 - l.surf.px(M));
    });
    requery();
    with_app(render);
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_CARET, 530, None);
    }
    with_app(|a| gdi::invalidate(a.taskbar.hwnd));
}

pub fn close() {
    with_app(|a| {
        if !a.launcher.open {
            return;
        }
        a.launcher.open = false;
        unsafe {
            let _ = KillTimer(Some(a.launcher.hwnd), TIMER_CARET);
            let _ = ShowWindow(a.launcher.hwnd, SW_HIDE);
        }
        // Its picture goes; the next open draws a new one.
        a.launcher.surf.rest();
        gdi::invalidate(a.taskbar.hwnd);
    });
}

/// Runs the search for the box's text.
pub fn requery() {
    let Some(q) = with_app(|a| a.launcher.query.clone()) else { return };
    let (mode, rest) = split(&q);
    let results = find(mode, rest);
    if let Ok(mut f) = FIRST_RESULT.lock() {
        *f = results.first().map(|i| i.name().to_string()).unwrap_or_default();
    }
    // Of what was copied, the last thing first, wherever the pinned ones put it: `;` and Enter paste it.
    let at = |i: &Item| if let Item::Clip(e, _) = i { e.at } else { 0 };
    let sel = if rest.is_empty() { (0..results.len()).rev().max_by_key(|i| at(&results[*i])).unwrap_or(0) } else { 0 };
    with_app(|a| {
        a.launcher.results = results;
        a.launcher.sel = sel;
        a.launcher.scroll.set((sel + 1).saturating_sub(ROWS) as f32 * ROW);
        gdi::invalidate(a.launcher.hwnd);
    });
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
        "system" => "general startup shell",
        _ => "",
    }
}

fn ranked(mut v: Vec<(u32, Item)>, by_score: bool) -> Vec<Item> {
    if by_score {
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name().len().cmp(&b.1.name().len())));
    }
    v.into_iter().map(|(_, i)| i).collect()
}

fn find(mode: Mode, q: &str) -> Vec<Item> {
    let ql = q.to_lowercase();
    let pages = |ql: &str| -> Vec<(u32, Item)> {
        let mut v: Vec<(u32, Item)> = super::settings::PAGES.iter().filter_map(|(id, name, _)| match_of(&format!("Hull {name}"), &format!("{name} {}", old_names(id)), ql).map(|s| (s + 5, Item::Page(format!("Hull: {name}"), format!("hull:{id}"))))).collect();
        v.extend(PAGES.iter().filter_map(|(name, uri, words)| match_of(name, words, ql).map(|s| (s, Item::Page(name.to_string(), uri.to_string())))));
        v
    };
    let commands = |ql: &str| -> Vec<(u32, Item)> { commands::COMMANDS.iter().filter_map(|c| match_of(c.label, &format!("{} {}", c.id, c.group), ql).map(|s| (s, Item::Cmd(c)))).collect() };
    match mode {
        Mode::All => {
            let sum = calc::is_sum(q).then(|| calc::eval(q)).flatten().map(|v| Item::Calc(calc::show(v)));
            let mut out: Vec<Item> = sum.into_iter().collect();
            out.extend(
                with_app(|a| {
                    let entries = apps::search(&a.index, q, if q.is_empty() { 400 } else { 24 });
                    if ql.is_empty() {
                        // All apps, A to Z.
                        let mut all: Vec<Item> = entries.into_iter().cloned().map(Item::Entry).collect();
                        all.sort_by_cached_key(|i| i.name().to_lowercase());
                        return all;
                    }
                    // Commands and settings pages rank between apps (+150) and files (+0) of the same match quality.
                    let mut scored: Vec<(u32, Item)> = entries
                        .into_iter()
                        .map(|e| (apps::score(&e.name, &ql).unwrap_or(0) + if e.is_app { 150 } else { 0 }, Item::Entry(e.clone())))
                        .collect();
                    scored.extend(commands(&ql).into_iter().map(|(s, i)| (s + 100, i)));
                    scored.extend(pages(&ql).into_iter().map(|(s, i)| (s + 50, i)));
                    let mut v = ranked(scored, true);
                    v.truncate(24);
                    v
                })
                .unwrap_or_default(),
            );
            out
        }
        Mode::Commands => ranked(commands(&ql), !ql.is_empty()),
        Mode::Settings => ranked(pages(&ql), !ql.is_empty()),
        Mode::Calc => calc::eval(q).map(|v| Item::Calc(calc::show(v))).into_iter().collect(),
        Mode::Files => with_app(|a| a.index.iter().filter(|e| !e.is_app).filter_map(|e| match_of(&e.name, "", &ql).map(|s| (s, e))).collect::<Vec<_>>().into_iter().map(|(s, e)| (s, Item::Entry(e.clone()))).collect::<Vec<_>>())
            .map(|v| {
                let mut v = ranked(v, !ql.is_empty());
                v.truncate(60);
                v
            })
            .unwrap_or_default(),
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

/// Ctrl+C: the copied thing that is chosen goes on the clipboard again, and is not pasted.
fn copy_selected() {
    if let Some(Some(Item::Clip(e, _))) = with_app(|a| a.launcher.results.get(a.launcher.sel).cloned()) {
        close();
        clipboard::copy(&e);
    }
}

/// Starts, opens or pastes what is chosen. `shift`: the other way to, where there is one.
fn start_selected(shift: bool) {
    let Some((item, before)) = with_app(|a| (a.launcher.results.get(a.launcher.sel).cloned(), a.launcher.before)) else { return };
    if let Some(Item::Prefix(i)) = item {
        // Help: the prefix goes into the box.
        edit(|q| *q = PREFIXES[i].0.to_string());
        return;
    }
    close();
    match item {
        Some(Item::Entry(e)) => super::opening::entry(e),
        Some(Item::Cmd(c)) => {
            // As from the window that was in front: snapping and closing act on it.
            if matches!(c.group, "Windows" | "Capture") && !before.is_invalid() {
                crate::sys::tasks::activate(before);
            }
            commands::run(c.id);
        }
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
        Some(Item::Prefix(_)) | None => {}
    }
}

fn move_sel(delta: isize) {
    with_app(|a| {
        let l = &mut a.launcher;
        let n = l.results.len();
        if n == 0 {
            return;
        }
        l.sel = (l.sel as isize + delta).clamp(0, n as isize - 1) as usize;
        // Keys jump (nothing a key does animates).
        let top = l.scroll.target();
        let (y0, y1) = (l.sel as f32 * ROW, (l.sel + 1) as f32 * ROW);
        if y0 < top {
            l.scroll.set(y0);
        } else if y1 > top + ROWS as f32 * ROW {
            l.scroll.set(y1 - ROWS as f32 * ROW);
        }
        gdi::invalidate(l.hwnd);
    });
}

fn edit(f: impl FnOnce(&mut String)) {
    with_app(|a| {
        f(&mut a.launcher.query);
        a.launcher.caret = true;
    });
    requery();
}

fn paste() {
    let text = crate::sys::apps::clipboard_text().unwrap_or_default();
    let line: String = text.lines().next().unwrap_or("").chars().take(200).collect();
    edit(|q| q.push_str(&line));
}

/// Kept for the message loop: the palette has no child controls to steal keys from any more.
pub fn pre_translate(_: &MSG) -> bool {
    false
}

fn render(a: &mut App) {
    let indexing = a.index.is_empty();
    let l = &mut a.launcher;
    if !l.open {
        return;
    }
    let n = l.results.len();
    let shown = n.clamp(1, ROWS);
    let h = INPUT_H + 1.0 + 8.0 + ROW * shown as f32 + 8.0 + 1.0 + FOOT;
    let sc = l.scroll.value();
    let first = (sc / ROW).floor().max(0.0) as usize;
    let frac = sc - first as f32 * ROW;
    let scrolling = !l.scroll.done();
    let query = l.query.clone();
    let mode = split(&query).0;
    let cfg = config::get();
    let caret = l.caret;
    let sel = l.sel;
    let results: Vec<Item> = l.results.iter().skip(first).take(ROWS + 1).cloned().collect();
    let list = R::new(M, M + INPUT_H + 1.0 + 8.0, W, ROW * shown as f32);
    // What is looked for in what was copied, to mark it there.
    let copied = if mode == Mode::Clipboard { look::lower(split(&query).1) } else { String::new() };
    let rich = matches!(l.results.get(sel), Some(Item::Clip(e, _)) if e.body.is_rich());
    let mut rows = Vec::new();
    l.surf.draw(W + M * 2.0, h + M * 2.0, |c| {
        c.panel(M, M, W, h, 16.0);
        // The box.
        let cy = M + INPUT_H / 2.0;
        // The sign of what it searches: a prefix changes it.
        let pre = PREFIXES.iter().find(|p| p.1 == mode);
        c.icon(pre.map(|p| p.4).unwrap_or(icon::SEARCH), M + 26.0, cy, 18.0, if pre.is_some() { theme::accent() } else { theme::faint() }, 1.8);
        let t = Text::new(16.0, theme::text());
        let tx = M + 48.0;
        if query.is_empty() {
            // The caret stands before the placeholder, not on its first letter.
            c.text("Search apps, files and commands", tx + 5.0, M, W - 145.0, INPUT_H, &t.color(theme::dim()));
        } else {
            c.text(&query, tx, M, W - 140.0, INPUT_H, &t);
        }
        if caret {
            let cx = if query.is_empty() { tx } else { tx + draw::measure(&query, &t).min(W - 140.0) + 1.0 };
            c.rrect(cx, cy - 10.0, 2.0, 20.0, 1.0, theme::accent());
        }
        c.kbd("Esc", M + W - 52.0, cy);
        if let Some(p) = pre {
            let t = Text::new(11.5, theme::accent()).w(600).center();
            let w = draw::measure(p.2, &t) + 20.0;
            c.rrect(M + W - 64.0 - w, cy - 11.0, w, 22.0, 11.0, theme::accent().alpha(0.14));
            c.text(p.2, M + W - 64.0 - w, cy - 11.0, w, 22.0, &t);
            if query.chars().count() == 1 && mode != Mode::Help {
                c.text(p.3, tx + draw::measure(&query, &t) + 12.0, M, W - 200.0 - w, INPUT_H, &Text::new(14.0, theme::dim()));
            }
        }
        c.rect(M, M + INPUT_H, W, 1.0, theme::border());

        // Results, scrolled by pixels and clipped to the list.
        let mut y = list.y - frac;
        if results.is_empty() {
            let msg = match mode {
                Mode::Calc => "Type a sum",
                Mode::Clipboard if !cfg.clipboard_history => "Clipboard history is off (Settings › System)",
                Mode::Clipboard if query.trim().chars().count() > 1 => "Nothing found",
                Mode::Clipboard => "Nothing copied yet",
                _ if indexing => "Indexing apps and files…",
                _ => "No results",
            };
            c.text(msg, M, list.y, W, ROW, &Text::new(13.0, theme::faint()).center());
        }
        c.push_clip(list);
        for (i, item) in results.iter().enumerate() {
            let idx = first + i;
            let r = R::new(M + 8.0, y, W - 16.0, ROW);
            let on = idx == sel;
            if on {
                c.rrect(r.x, r.y, r.w, r.h, 10.0, theme::fill_sel());
            }
            let ib = R::new(r.x + 10.0, r.cy() - 13.0, 26.0, 26.0);
            let (kind, sub) = match item {
                Item::Entry(e) => {
                    picture(c, ib, picture_of(item), &e.name);
                    (if e.is_app { "App" } else { "File" }, if e.is_app { String::new() } else { folder_of(e) })
                }
                Item::Cmd(cmd) => {
                    glyph(c, ib, cmd.icon);
                    ("Command", if mode == Mode::Commands { cmd.group.to_string() } else { String::new() })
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
                    c.circle(ib.cx(), ib.cy(), 12.0, draw::hex(l.background, 1.0));
                    c.circle_line(ib.cx(), ib.cy(), 12.0, theme::border().alpha(2.5), 1.0);
                    c.circle(ib.cx(), ib.cy(), 5.0, draw::hex(l.accent, 1.0));
                    ("Theme", l.about.to_string())
                }
                Item::Prefix(p) => {
                    glyph(c, ib, PREFIXES[*p].4);
                    ("", PREFIXES[*p].3.to_string())
                }
            };
            let nt = Text::new(13.5, if on { theme::text() } else { theme::text_2() }).w(if on { 500 } else { 400 });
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
                c.text(&sub, nx + name_w + 10.0, r.y, r.right() - 110.0 - (nx + name_w + 10.0), r.h, &Text::new(12.0, theme::dim()));
            }
            if !keys.is_empty() {
                let mut kx = r.right() - 10.0;
                for k in keys.iter().rev() {
                    kx -= kbd_width(k);
                    c.kbd(k, kx, r.cy());
                    kx -= 4.0;
                }
            } else if on {
                c.kbd("↵", r.right() - 32.0, r.cy());
            } else {
                c.text(kind, r.right() - 90.0, r.y, 78.0, r.h, &Text::new(11.5, theme::dim()).right());
            }
            if r.cy() > list.y && r.cy() < list.bottom() {
                rows.push((r, idx));
            }
            y += ROW;
        }
        c.pop_clip();
        // Where in the list: a thin bar, only while there is more than fits.
        if n > ROWS {
            let total = n as f32 * ROW;
            let th = (list.h * list.h / total).max(24.0);
            let ty = list.y + (list.h - th) * (sc / (total - list.h)).clamp(0.0, 1.0);
            c.rrect(M + W - 6.0, ty + 2.0, 3.0, th - 4.0, 1.5, theme::fill_hover().alpha(2.0));
        }

        // Footer: the keys.
        let fy = M + h - FOOT;
        c.rect(M, fy, W, 1.0, theme::border());
        let fcy = fy + FOOT / 2.0;
        let mut x = M + 16.0;
        let keys: &[(&str, &str)] = match mode {
            Mode::Clipboard if rich => &[("↵", "Paste"), ("Shift ↵", "Paste as plain text"), ("Ctrl C", "Copy"), ("Esc", "Close")],
            Mode::Clipboard if n > 0 => &[("↑↓", "Move"), ("↵", "Paste"), ("Ctrl C", "Copy"), ("Esc", "Close")],
            _ => &[("↑↓", "Move"), ("↵", "Open"), ("Esc", "Close"), ("?", "Prefixes")],
        };
        for (k, label) in keys {
            x += c.kbd(k, x, fcy) + 6.0;
            let lt = Text::new(11.5, theme::faint());
            c.text(label, x, fy, 160.0, FOOT, &lt);
            x += draw::measure(label, &lt) + 16.0;
        }
        c.text("Hull", M + W - 76.0, fy, 60.0, FOOT, &Text::new(11.5, theme::dim()).mono().right());
    });
    l.rows = rows;
    l.surf.present(l.origin.0, l.origin.1, 1.0);
    if scrolling {
        anim::frame(l.hwnd);
    }
}

fn kbd_width(k: &str) -> f32 {
    (draw::measure(k, &Text::new(11.0, theme::muted()).mono()) + 10.0).max(20.0)
}

/// The shell's picture of a row (None: rows of its kind have none).
fn picture_of(item: &Item) -> Icon {
    match item {
        Item::Entry(e) => picture_source(e).map_or(Icon::None, |s| icons::get(&s, 48)),
        Item::Window(_, _, Some(source)) => icons::get(source, 48),
        _ => Icon::None,
    }
}

/// A row's picture in `b`: plain while it is on its way, the first letter of its name when there is none.
fn picture(c: &mut draw::Canvas, b: R, p: Icon, name: &str) {
    match p {
        Icon::Ready(p) => c.picture(&p, b.x + 1.0, b.y + 1.0, 24.0, 1.0),
        Icon::Coming => c.rrect(b.x, b.y, b.w, b.h, 7.0, theme::fill()),
        Icon::None => c.letter_tile(name, b, 7.0),
    }
}

/// Asks for the pictures of the rows that show when it opens, and of the next few.
pub fn fetch_pictures(a: &App) {
    for item in a.launcher.results.iter().take(ROWS * 3) {
        picture_of(item);
    }
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.launcher.open {
        return;
    }
    a.launcher.open = true;
    render(a);
    a.launcher.open = false;
    a.launcher.surf.rest();
}

/// A small tile with an icon, for what has no picture of its own.
fn glyph(c: &mut draw::Canvas, b: R, ic: &'static str) {
    c.rrect(b.x, b.y, b.w, b.h, 7.0, theme::fill());
    c.rrect_line(b.x, b.y, b.w, b.h, 7.0, theme::border(), 1.0);
    c.icon(ic, b.cx(), b.cy(), 15.0, theme::text_2(), 1.7);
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
        let mut seen = std::collections::HashSet::new();
        assert!(PREFIXES.iter().all(|p| seen.insert(p.0)));
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ctrl = || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift = || unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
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
                0x1B => close(),
                0x56 if ctrl() => paste(),
                0x43 if ctrl() => copy_selected(),
                _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let ch = wparam.0 as u32;
            match ch {
                0x08 => edit(|q| {
                    q.pop();
                }),
                0x7F => edit(|q| {
                    // Ctrl+Backspace: the last word.
                    let t = q.trim_end().len();
                    q.truncate(t);
                    let cut = q.rfind([' ', '\\', '/', '.', '-']).map(|i| i + 1).unwrap_or(0);
                    q.truncate(cut);
                }),
                c if c >= 0x20 && !ctrl() => {
                    if let Some(c) = char::from_u32(c) {
                        edit(|q| q.push(c));
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            with_app(|a| {
                let (dx, dy) = a.launcher.surf.dip(x, y);
                if let Some((_, i)) = a.launcher.rows.iter().find(|(r, _)| r.contains(dx, dy)) {
                    if a.launcher.sel != *i {
                        a.launcher.sel = *i;
                        gdi::invalidate(hwnd);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let on_row = with_app(|a| {
                let (dx, dy) = a.launcher.surf.dip(x, y);
                a.launcher.rows.iter().any(|(r, _)| r.contains(dx, dy))
            })
            .unwrap_or(false);
            if on_row {
                start_selected(shift());
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // About one row per notch (a touchpad sends smaller steps), eased; the selection stays where it is.
            let delta = util::hiword(wparam.0) as i16 as f32;
            with_app(|a| {
                let l = &mut a.launcher;
                let max = (l.results.len().saturating_sub(ROWS)) as f32 * ROW;
                let to = (l.scroll.target() - delta / 120.0 * ROW).clamp(0.0, max);
                l.scroll.to(to, 180, Curve::Out);
                gdi::invalidate(hwnd);
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_CARET => {
            with_app(|a| a.launcher.caret = !a.launcher.caret);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE {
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
