//! `hull probe <part>`: each system part on its own, printed as plain text. Every probe is read-only, except `tray`, which
//! runs the tray host for a few seconds beside Explorer (relaying everything to it) and then stops it.

use crate::sys::{self, mode::Mode};
use crate::util;

pub fn run(part: &str, args: &[String]) {
    util::with_mta(|| match part {
        "mode" => mode(),
        "tasks" => tasks(),
        "apps" => apps(args),
        "files" => files(),
        "search" => search(args),
        "audio" => audio(),
        "brightness" => brightness(),
        "status" => status(),
        "notify" => notify(),
        "media" => {
            // Titles are the user's: only whether something plays and the thumbnail's size.
            let now = sys::media::now();
            println!("media session: {}", if now.is_some() { "yes" } else { "none" });
            if let Some(n) = now {
                println!("playing: {}", n.playing);
                println!("thumbnail: {:?}", sys::media::thumbnail(160).map(|i| (i.w, i.h)));
            }
        }
        "startup" => startup(),
        "desktop" => desktop(),
        "sign-in" => println!("{}", sys::sign_in::said()),
        "taskbars" => taskbars(),
        "tray" => tray(args),
        "update" => update(),
        "limits" => limits(),
        "start-pins" => {
            // What Windows' own Start menu has pinned, in its order, as the search would pin it.
            match sys::startpins::read(&sys::apps::list_apps()) {
                Some(found) => found.iter().for_each(|p| println!("{p}")),
                None => println!("Windows did not tell what its Start menu has pinned"),
            }
        }
        "pins" => {
            // What Windows' own taskbar has pinned, in its order, as Hull would pin it.
            for p in sys::taskpins::read(&sys::apps::list_apps()) {
                println!("{p}");
            }
        }
        "all" => {
            for p in ["mode", "tasks", "audio", "brightness", "status", "notify", "startup", "taskbars"] {
                println!("\n===== {p} =====");
                run(p, &[]);
            }
            println!("\n===== apps =====");
            apps(&["10".to_string()]);
        }
        _ => {
            eprintln!("unknown part '{part}'. Parts: mode tasks apps files search audio brightness status notify startup sign-in taskbars tray desktop update limits pins all");
        }
    })
}

/// Asks GitHub, and tries this version's download and its check. Nothing is installed.
fn update() {
    use sys::update as u;
    println!("installed by the installer: {}", u::installed());
    println!("newer than {}: {:?}", env!("CARGO_PKG_VERSION"), u::newer());
    if let Some(v) = u::parse(env!("CARGO_PKG_VERSION")) {
        println!("this version's installer, downloaded and checked: {:?}", u::fetch(v));
        u::clean();
    }
}

/// Where Claude Code and Codex are, what each Claude Code answers when asked for its limits, and what is written down.
/// Addresses are the user's: only how they begin is printed. Nothing is written.
fn limits() {
    use sys::limits as l;
    let c = crate::ui::config::read_file().limits_choice();
    for p in l::places(&c) {
        println!("{} in {} ({}, {:?}, signed in: {})", p.name(), p.folder.display(), if p.usual { "its usual folder" } else { "one more" }, p.link, if p.email.is_empty() { "not known".into() } else { l::masked(&p.email) });
        if p.tool == l::Tool::Claude {
            let t = std::time::Instant::now();
            match l::ask_claude(&p.folder, p.usual) {
                Ok(v) => println!("  asked, {:?}: {}", t.elapsed(), l::Account { windows: v, ..Default::default() }.said()),
                Err(e) => println!("  asked, {:?}: {e}", t.elapsed()),
            }
        }
    }
    println!("written down in {}:", l::folder().display());
    for a in l::read(&c) {
        println!("  {} ({}): {}", a.name, a.id, a.said());
    }
}

fn mode() {
    let m = sys::mode::detect();
    println!("mode: {:?}", m);
    println!("shell window owner: {}", sys::mode::shell_owner());
    if m == Mode::Beside {
        println!("(Hull would run beside Explorer: nothing of Explorer's is changed unless asked)");
    }
}

/// What Hull's menu on the desktop goes by: where Explorer's icons are, and what asking takes. Not their names.
fn desktop() {
    use sys::desk_click::{Icons, clear};
    unsafe {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let t = std::time::Instant::now();
    let Some(icons) = Icons::find() else { return println!("Explorer's desktop was not found") };
    println!("found in {:?}; Windows shows its icons: {}", t.elapsed(), icons.shown());
    let t = std::time::Instant::now();
    let Some(places) = icons.places() else { return println!("Explorer does not say where they are") };
    println!("{} icons read in {:?}", places.len(), t.elapsed());
    // New folder asks it to open the name for typing.
    let answers = crate::aside::explorers_desktop().and_then(|v| unsafe { v.Folder()?.Items()?.Count() });
    println!("Explorer answers for its desktop: {}", answers.map_or_else(|e| e.message(), |n| format!("{n} things on it")));
    let s = crate::ui::gdi::screen();
    let (mut asked, mut wrong, mut longest) = (0, 0, std::time::Duration::ZERO);
    for y in (s.top..s.bottom).step_by(40) {
        for x in (s.left..s.right).step_by(40) {
            let t = std::time::Instant::now();
            let icon = icons.at((x, y));
            longest = longest.max(t.elapsed());
            asked += 1;
            wrong += (icon != Some(false) && clear(&places, (x, y))) as u32;
        }
    }
    let t = std::time::Instant::now();
    let free = (0..1000).filter(|i| sys::desk_click::is_desktop((s.left + (s.right - s.left) * i / 1000, (s.top + s.bottom) / 2))).count();
    println!("the hook's own look at what is under the pointer: {:?} each ({free} of 1000 points were the desktop, with no window over it)", t.elapsed() / 1000);
    println!("{asked} points of the main screen asked about one by one, {longest:?} at most: {wrong} with an icon where the places say there is none");
}

fn tasks() {
    let t = sys::tasks::list();
    println!("{} task windows (front to back):", t.len());
    for t in t {
        let exe = t.exe.as_deref().map(util::file_name).unwrap_or("?");
        println!("  {:<24} {}{}", exe, t.title.chars().take(70).collect::<String>(), if t.minimized { "  [minimized]" } else { "" });
    }
}

fn apps(args: &[String]) {
    let started = std::time::Instant::now();
    let apps = std::thread::spawn(sys::apps::list_apps).join().unwrap_or_default();
    let packaged = apps.iter().filter(|a| matches!(a.target, sys::apps::Target::Packaged(_))).count();
    let linked = apps.iter().filter(|a| a.link.is_some()).count();
    let shell_only = apps.iter().filter(|a| matches!(a.target, sys::apps::Target::Shell(_)) && a.link.is_none() && sys::apps::split_known_folder(match &a.target { sys::apps::Target::Shell(s) => s, _ => "" }).is_none()).count();
    println!("{} apps ({} Store apps, {} with a shortcut target, {} that only the shell's namespace can start) in {:?}", apps.len(), packaged, linked, shell_only, started.elapsed());
    let n: usize = args.first().and_then(|a| a.parse().ok()).unwrap_or(25);
    for a in apps.iter().take(n) {
        println!("  {:<40} {:?}", a.name, a.target);
    }
}

fn files() {
    let started = std::time::Instant::now();
    let f = sys::index::read_all();
    println!("{} files and folders indexed in {:?}", f.iter().map(|f| f.len()).sum::<usize>(), started.elapsed());
}

fn search(args: &[String]) {
    let q = args.join(" ");
    let started = std::time::Instant::now();
    let apps = std::thread::spawn(sys::apps::list_apps).join().unwrap_or_default();
    let files = sys::index::read_all();
    let built = started.elapsed();
    let t = std::time::Instant::now();
    let hits = sys::find::search(&apps, &files, &q, 15);
    println!("index of {} entries built in {:?}; query '{}' took {:?}", apps.len() + files.iter().map(|f| f.len()).sum::<usize>(), built, q, t.elapsed());
    for (_, h) in hits {
        println!("  {} {:<40} {:?}", if h.is_app { "app " } else { "file" }, h.name, h.target);
    }
}

fn audio() {
    match sys::audio::get() {
        Some(v) => println!("volume {:.0}%{}", v.level * 100.0, if v.muted { " (muted)" } else { "" }),
        None => println!("no audio output"),
    }
}

fn brightness() {
    let t = std::time::Instant::now();
    match sys::brightness::get() {
        Some(b) => println!("screen brightness {b}% (WMI, {:?})", t.elapsed()),
        None => println!("no WMI brightness control on this screen ({:?})", t.elapsed()),
    }
}

fn status() {
    println!("wifi radio: {:?}", sys::status::wifi());
    println!("bluetooth radio: {:?}", sys::status::bluetooth());
    match sys::status::network() {
        Some(n) => println!("network: {} ({}, internet: {})", n.name, if n.wifi { "Wi-Fi" } else { "wired/other" }, n.internet),
        None => println!("network: not connected"),
    }
    match sys::status::battery() {
        Some(b) => println!("battery: {:?}% charging {} on AC {}", b.percent, b.charging, b.on_ac),
        None => println!("battery: none"),
    }
    println!("dark mode: {}", sys::status::dark_mode());
}

fn notify() {
    let a = sys::notify::access();
    println!("notification access: {:?}", a);
    if a == sys::notify::Access::Allowed {
        match sys::notify::list() {
            // Texts are the user's: only counts and app names are printed.
            Ok(l) => {
                println!("{} notifications in Windows' list", l.len());
                for t in l.iter().take(10) {
                    let logo = t.logo.as_ref().map(|i| format!("logo {}x{}", i.w, i.h)).unwrap_or_else(|| "no logo".into());
                    println!("  from {} ({} chars, {logo})", if t.app.is_empty() { "?" } else { &t.app }, t.title.len() + t.body.len());
                }
            }
            Err(e) => println!("could not read the list: {e}"),
        }
    } else {
        println!("(turn on Settings > Privacy & security > Notifications > 'Let apps access your notifications' to allow it)");
    }
}

fn startup() {
    let items = sys::startup::list();
    println!("{} startup entries (what Hull would run in Shell mode):", items.len());
    for i in items {
        println!("  {} {:<14?} {:<28} {}", if i.enabled { "on " } else { "off" }, i.source, i.name, i.command.chars().take(80).collect::<String>());
    }
}

fn taskbars() {
    let t = sys::appbar::explorer_taskbars();
    println!("{} Explorer taskbar windows", t.len());
    for h in t {
        println!("  {} visible {}", util::class_name(h), unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(h).as_bool() });
    }
}

/// Runs the tray host beside Explorer for N seconds (default 8), relaying everything, then prints what it learned.
fn tray(args: &[String]) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let secs: u64 = args.first().and_then(|a| a.parse().ok()).unwrap_or(8);
    let relay = sys::mode::detect() == Mode::Beside;
    let host = match sys::tray::start(windows::Win32::Foundation::HWND::default(), 0, relay) {
        Ok(h) => h,
        Err(e) => {
            println!("could not start the tray host: {e}");
            return;
        }
    };
    println!("tray host running for {secs} s (relay to Explorer: {relay}); programs are re-adding their icons...");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut msg = MSG::default();
    while std::time::Instant::now() < end {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
        }
        sys::tray::tick();
    }
    sys::tray::MODEL.with(|m| {
        let m = m.borrow();
        println!("messages seen: appbar {} / notify {} / icon-rect {}; unexpected block sizes: {:?}", m.seen[0], m.seen[1], m.seen[3], m.odd_sizes);
        println!("{} icons:", m.icons.len());
        for i in &m.icons {
            let owner = util::process_path(util::window_pid(i.owner_hwnd())).map(|p| util::file_name(&p).to_string()).unwrap_or_default();
            println!("  {:<24} v{} {}{}{}", owner, i.version, i.tip.lines().next().unwrap_or(""), if i.hidden { " [hidden]" } else { "" }, if i.icon.is_some() { "" } else { " [no picture]" });
        }
    });
    sys::tray::stop();
    let _ = host;
    println!("tray host stopped; icons handed back to Explorer");
}
