//! The `hull` command line: everything Hull can do, for people in a terminal and for agents.
//!
//! One table (`TOPICS`) holds each command with its forms and examples; `hull help`, `hull help <command>`, the message
//! after a wrong word and the PowerShell completion all come from it. `--json` gives what can be read by a program. Exit
//! codes: 0 done, 1 it did not work, 2 it was asked wrongly.
//!
//! Settings are changed in the file, as by hand, so they work with Hull stopped too. Panels and switches that only a
//! running Hull has go through `ipc`.

pub mod json;
mod live;
mod settings;
mod system;

use crate::{ipc, util};
use json::J;

/// How a command went wrong: it was asked wrongly (its forms are then shown), or it did not work.
pub enum Fail {
    Usage(String),
    Failed(String),
}

impl From<String> for Fail {
    fn from(s: String) -> Fail {
        Fail::Failed(s)
    }
}
impl From<&str> for Fail {
    fn from(s: &str) -> Fail {
        Fail::Failed(s.into())
    }
}

pub type Res = Result<(), Fail>;

pub struct Cx {
    pub json: bool,
    /// `--yes`: no question before something that cannot be taken back.
    pub yes: bool,
}

impl Cx {
    /// Says the result: as JSON when asked, else as text.
    pub fn say(&self, j: J, text: impl AsRef<str>) {
        if self.json {
            println!("{j}");
        } else if !text.as_ref().is_empty() {
            println!("{}", text.as_ref());
        }
    }
}

pub struct Topic {
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    /// Each form (after the name) and what it does.
    pub forms: &'static [(&'static str, &'static str)],
    pub examples: &'static [&'static str],
    pub run: fn(&Cx, &[&str]) -> Res,
}

const GROUPS: [&str; 5] = ["Hull", "Look and layout", "Do things", "Windows and apps", "This PC"];

pub const TOPICS: &[Topic] = &[
    Topic { name: "status", group: "Hull", about: "Whether Hull runs, and what it shows", forms: &[("", "where the dock and bar are, what is open, how many notifications")], examples: &["hull status --json"], run: hull_status },
    Topic { name: "start", group: "Hull", about: "Start Hull", forms: &[("", "with what the settings say")], examples: &[], run: start },
    Topic { name: "stop", group: "Hull", about: "Stop Hull; Windows gets everything back", forms: &[("", "")], examples: &[], run: stop },
    Topic { name: "restart", group: "Hull", about: "Restart Hull", forms: &[("", "needed only for the takeover settings")], examples: &[], run: restart },
    Topic { name: "settings", group: "Hull", about: "Open Hull Settings", forms: &[("[page]", "layout, look, control, notifications, shortcuts, system")], examples: &["hull settings shortcuts"], run: settings::open },
    Topic { name: "path", group: "Hull", about: "Have `hull` work in every terminal", forms: &[("", "whether it does"), ("on | off", "add Hull's folder to your PATH, or take it out")], examples: &["hull path on"], run: path_cmd },
    Topic { name: "completion", group: "Hull", about: "Tab completion for PowerShell", forms: &[("powershell", "prints it; add it to your profile")], examples: &["hull completion powershell >> $PROFILE"], run: completion },
    Topic {
        name: "get",
        group: "Look and layout",
        about: "Read settings",
        forms: &[("", "all of them, with what each takes"), ("<setting>", "one, such as dock.edge (or corners, when only one has that name)"), ("<section>", "a section, such as dock")],
        examples: &["hull get dock", "hull get look.accent"],
        run: settings::get,
    },
    Topic {
        name: "set",
        group: "Look and layout",
        about: "Change a setting; Hull applies it at once",
        forms: &[("<setting> <value>", "on/off/toggle for switches; lists with commas")],
        examples: &["hull set dock.auto_hide on", "hull set look.accent '#f472b6'", "hull set trackpad.three_finger_click control"],
        run: settings::set,
    },
    Topic { name: "reset", group: "Look and layout", about: "Put settings back as they came", forms: &[("<page>", "layout (or dock, topbar, items), look, control, notifications, shortcuts, system"), ("<setting>", "one setting")], examples: &["hull reset dock", "hull reset look.font"], run: settings::reset },
    Topic { name: "theme", group: "Look and layout", about: "Themes: colours, fonts and corners together", forms: &[("", "list them; * is the one that is on"), ("<name>", "use it"), ("next", "the one after")], examples: &["hull theme harbour"], run: settings::theme },
    Topic { name: "dock", group: "Look and layout", about: "Where the dock is", forms: &[("", "its settings"), ("top | bottom | left | right", "move it to that edge"), ("show | hide", "keep it shown, or hide it until the pointer comes")], examples: &["hull dock left"], run: settings::dock },
    Topic { name: "topbar", group: "Look and layout", about: "Where the top bar is", forms: &[("", "its settings"), ("top | bottom | left | right", "move it to that edge"), ("show | hide", "keep it shown, or hide it until the pointer comes")], examples: &["hull topbar bottom"], run: settings::topbar },
    Topic { name: "tray", group: "Windows and apps", about: "Tray icons: whose, and where each shows", forms: &[("", "on the bar, behind the arrow, or Windows' own")], examples: &["hull tray --json"], run: hull_tray },
    Topic {
        name: "items",
        group: "Look and layout",
        about: "What is on the top bar and the dock",
        forms: &[("", "every item and where it is"), ("add <item> <place> [position]", "places: topbar.left, topbar.center, topbar.right, dock.left, dock.right, dock.far_left, dock.far_right"), ("size <item> <size>", "sizes: s, m, l, as far as the item has them"), ("remove <item>", "take it off")],
        examples: &["hull items add weather topbar.right", "hull items size cpu l", "hull items remove awake"],
        run: settings::items,
    },
    Topic {
        name: "controls",
        group: "Look and layout",
        about: "What is in the control centre",
        forms: &[("", "every control, its size and page"), ("add <control> [size] [page]", "sizes: s, m, l, xl"), ("size <control> <size>", ""), ("remove <control>", ""), ("reset", "as it came")],
        examples: &["hull controls add mic m 2", "hull controls size wifi xl"],
        run: settings::controls,
    },
    Topic {
        name: "keys",
        group: "Look and layout",
        about: "Keyboard shortcuts",
        forms: &[("", "every command and its keys"), ("set <command> <keys> [more keys]", "such as Win+Shift+C; taken from whatever had them"), ("clear <command>", "no shortcut"), ("reset [command]", "as it came")],
        examples: &["hull keys set calendar Win+C", "hull keys clear power-menu"],
        run: settings::keys,
    },
    Topic { name: "run", group: "Do things", about: "Run any of Hull's commands", forms: &[("", "list them"), ("<command>", "the same as its shortcut")], examples: &["hull run overview", "hull run control", "hull run screenshot"], run: run_cmd },
    Topic { name: "search", group: "Do things", about: "Open the search", forms: &[("[text]", "with something typed already; prefixes work: > = / @ , ; # +")], examples: &["hull search '=12*4'"], run: search },
    Topic {
        name: "notify",
        group: "Do things",
        about: "Show a notification",
        forms: &[("<title> [text]", "--app <name> says who it is from; --force shows it in Do not disturb")],
        examples: &["hull notify 'Build finished' '0 errors' --app Cargo"],
        run: notify,
    },
    Topic { name: "notifications", group: "Do things", about: "Notifications (how many; never what they say)", forms: &[("", "how many there are"), ("show", "open the panel"), ("clear", "clear them all")], examples: &[], run: notifications },
    Topic { name: "timer", group: "Do things", about: "A timer, on the island and wherever its item is", forms: &[("", "what is left"), ("<how long> [what for]", "10, 90s, 1h30"), ("pause", "stop it for a while, or go on"), ("stop", "")], examples: &["hull timer 25 tea"], run: live::timer },
    Topic { name: "todo", group: "Do things", about: "The to-do list", forms: &[("", "what is on it"), ("add <text>", ""), ("done | undo | remove <number>", ""), ("clear", "take away what is done")], examples: &["hull todo add Send the invoice", "hull todo done 1"], run: live::todo },
    Topic { name: "event", group: "Do things", about: "Hull's own appointments", forms: &[("", "the next 60 days"), ("add <what and when>", "")], examples: &["hull event add dentist tomorrow 15:00"], run: live::event },
    Topic { name: "weather", group: "Do things", about: "The weather, from open-meteo.com", forms: &[("", "now"), ("<town>", "show it for this town"), ("off", "ask nobody any more")], examples: &["hull weather Berlin"], run: live::weather },
    Topic {
        name: "limits",
        group: "Do things",
        about: "How much of your AI plans is used",
        forms: &[("", "every plan Hull knows of"), ("claude", "for Claude Code's status line: reads its limits, prints a line")],
        examples: &["hull limits --json"],
        run: live::limits,
    },
    Topic { name: "agent", group: "Do things", about: "Coding agents tell here that they are done or wait for you", forms: &[("", "for Claude Code's hooks: reads what the hook writes"), ("<json>", "for Codex's notify")], examples: &[], run: live::agent },
    Topic {
        name: "windows",
        group: "Windows and apps",
        about: "Open windows",
        forms: &[("", "list them"), ("focus | minimize | close <window>", "by its id, or part of its title or program")],
        examples: &["hull windows focus notepad", "hull windows --json"],
        run: system::windows,
    },
    Topic {
        name: "apps",
        group: "Windows and apps",
        about: "Installed apps, and the ones on the dock",
        forms: &[("[text]", "find apps"), ("open <app>", "start one"), ("pinned", "the dock's pinned apps"), ("pin | unpin <app>", "keep it on the dock, or not")],
        examples: &["hull apps open calculator", "hull apps pin notepad"],
        run: system::apps,
    },
    Topic { name: "media", group: "Windows and apps", about: "What is playing", forms: &[("", "what it is"), ("play | next | previous", "play or pause, skip")], examples: &["hull media next"], run: system::media },
    Topic {
        name: "wifi",
        group: "This PC",
        about: "Wi-Fi",
        forms: &[
            ("", "on or off, and the network"),
            ("on | off | toggle", ""),
            ("list", "networks in reach"),
            ("connect <name>", "asks for the password when it needs one; --password-stdin reads it from a pipe"),
            ("disconnect", ""),
            ("forget <name>", "Windows forgets its password"),
        ],
        examples: &["hull wifi connect Cafe"],
        run: system::wifi,
    },
    Topic {
        name: "bluetooth",
        group: "This PC",
        about: "Bluetooth",
        forms: &[("", "on or off, and your devices"), ("on | off | toggle", ""), ("scan", "devices ready to pair (10 seconds)"), ("pair <name>", ""), ("connect | disconnect <name>", "headphones and speakers; others connect when you use them"), ("forget <name>", "")],
        examples: &["hull bluetooth connect headphones"],
        run: system::bluetooth,
    },
    Topic {
        name: "volume",
        group: "This PC",
        about: "Volume, of everything or of one app",
        forms: &[("", "how loud"), ("<0-100> | +5 | -5", ""), ("mute | unmute | toggle", ""), ("apps", "each app's"), ("app <name> <0-100|mute|unmute>", ""), ("outputs", "speakers and headphones"), ("output <name>", "play on this one")],
        examples: &["hull volume 40", "hull volume app spotify 20"],
        run: system::volume,
    },
    Topic { name: "brightness", group: "This PC", about: "How bright the screens are, external ones too", forms: &[("", "how bright each is"), ("<0-100> | +10 | -10", "the laptop's, else the main one"), ("<0-100> | +10 | -10 <name>", "the screen with this name")], examples: &["hull brightness 60", "hull brightness +10 dell"], run: system::brightness },
    Topic { name: "mic", group: "This PC", about: "The microphone", forms: &[("", "whether it is muted"), ("mute | unmute | toggle", "")], examples: &[], run: system::mic },
    Topic {
        name: "switch",
        group: "This PC",
        about: "Do not disturb, dark mode, keep awake and others",
        forms: &[("", "all of them"), ("<name> [on|off|toggle]", "dnd, dark, awake, airplane, hotspot")],
        examples: &["hull switch dnd on", "hull switch dark toggle"],
        run: system::switch,
    },
    Topic { name: "display", group: "This PC", about: "Project to another screen", forms: &[("", "how the screens are used"), ("pc | duplicate | extend | second", "")], examples: &["hull display extend"], run: system::display },
    Topic { name: "battery", group: "This PC", about: "The battery", forms: &[("", "")], examples: &[], run: system::battery },
    Topic {
        name: "power",
        group: "This PC",
        about: "Power mode, locking, sleeping, turning off",
        forms: &[("", "the power mode"), ("saver | balanced | performance", "change it"), ("lock | sleep", ""), ("sign-out | reboot | shut-down", "asks first; --yes does not ask")],
        examples: &["hull power performance"],
        run: system::power,
    },
];

/// Whether the first word is one of these commands (else Hull itself starts, or an older option is meant).
pub fn takes(first: &str) -> bool {
    matches!(first, "help" | "--help" | "-h" | "version" | "--version" | "--json") || !first.starts_with('-') && !matches!(first, "probe" | "selftest" | "startup")
}

/// Runs one command line and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    attach_console();
    util::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
    let has = |f: &str| args.iter().any(|a| a == f);
    let cx = Cx { json: has("--json"), yes: has("--yes") || has("-y") };
    let help = has("--help") || has("-h");
    let v: Vec<&str> = args.iter().map(String::as_str).filter(|a| !["--json", "--yes", "-y", "--help", "-h"].contains(a)).collect();
    let Some((first, rest)) = v.split_first() else {
        overview(&cx);
        return 0;
    };
    match *first {
        "help" => match rest.first() {
            Some(n) => match find(n) {
                Some(t) => explain(&cx, t),
                None => return unknown(n),
            },
            None => overview(&cx),
        },
        "version" | "--version" => cx.say(J::obj([("version", J::s(env!("CARGO_PKG_VERSION")))]), format!("hull {}", env!("CARGO_PKG_VERSION"))),
        name => {
            let Some(t) = find(name) else { return unknown(name) };
            if help {
                explain(&cx, t);
                return 0;
            }
            return match util::with_mta(|| (t.run)(&cx, rest)) {
                Ok(()) => 0,
                Err(Fail::Failed(e)) => {
                    if cx.json { println!("{}", J::obj([("error", J::s(e))])) } else { eprintln!("hull: {e}") }
                    1
                }
                Err(Fail::Usage(e)) => {
                    if cx.json { println!("{}", J::obj([("error", J::s(e)), ("help", topic_json(t))])) } else { eprintln!("hull {}: {e}\n\n{}", t.name, forms(t)) }
                    2
                }
            };
        }
    }
    0
}

fn find(name: &str) -> Option<&'static Topic> {
    let name = match name {
        "bt" => "bluetooth",
        "bar" | "top-bar" => "topbar",
        "themes" => "theme",
        "shortcuts" => "keys",
        "window" => "windows",
        "app" => "apps",
        "item" => "items",
        "control" => "controls",
        "vol" => "volume",
        "commands" => "run",
        "config" => "get",
        n => n,
    };
    TOPICS.iter().find(|t| t.name == name)
}

fn unknown(name: &str) -> i32 {
    // One of the commands of `hull run` is a likely slip.
    if crate::ui::commands::find(name).is_some() {
        eprintln!("hull: there is no command '{name}'. Did you mean: hull run {name}");
    } else if let Some(n) = nearest(name, TOPICS.iter().map(|t| t.name)) {
        eprintln!("hull: there is no command '{name}'. Did you mean: hull {n}");
    } else {
        eprintln!("hull: there is no command '{name}'.");
    }
    eprintln!("See all of them with: hull help");
    2
}

fn forms(t: &Topic) -> String {
    let line = |f: &str| if f.is_empty() { format!("hull {}", t.name) } else { format!("hull {} {f}", t.name) };
    let w = t.forms.iter().map(|f| line(f.0).len()).max().unwrap_or(0);
    let lines: Vec<String> = t.forms.iter().map(|(f, d)| format!("  {:w$}   {d}", line(f)).trim_end().to_string()).collect();
    lines.join("\n")
}

fn explain(cx: &Cx, t: &Topic) {
    if cx.json {
        println!("{}", topic_json(t));
        return;
    }
    println!("{}\n\n{}", t.about, forms(t));
    if !t.examples.is_empty() {
        println!("\nFor example:\n  {}", t.examples.join("\n  "));
    }
}

fn topic_json(t: &Topic) -> J {
    J::obj([
        ("command", J::s(t.name)),
        ("group", J::s(t.group)),
        ("about", J::s(t.about)),
        ("forms", J::A(t.forms.iter().map(|f| J::obj([("usage", J::s(format!("hull {} {}", t.name, f.0).trim())), ("about", J::s(f.1))])).collect())),
        ("examples", J::A(t.examples.iter().map(|e| J::s(*e)).collect())),
    ])
}

fn overview(cx: &Cx) {
    if cx.json {
        println!("{}", J::A(TOPICS.iter().map(topic_json).collect()));
        return;
    }
    println!("hull {}: the Hull shell, from a terminal\n\nUsage: hull <command> [words] [--json]", env!("CARGO_PKG_VERSION"));
    for g in GROUPS {
        println!("\n{g}");
        for t in TOPICS.iter().filter(|t| t.group == g) {
            println!("  {:<14} {}", t.name, t.about);
        }
    }
    println!("\nMore on one:    hull help <command>\nFor a program:  add --json to any of them (hull help --json lists everything)\nExit codes:     0 done, 1 it did not work, 2 it was asked wrongly\nSettings file:  {}", crate::ui::config::path().display());
}

/// The closest of some names to a mistyped one, when it is close. Pure.
pub fn nearest<'a>(name: &str, all: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let n = name.to_lowercase();
    all.map(|a| (if a.contains(&n) && n.len() > 2 { 1 } else { distance(&n, a) }, a)).filter(|(d, a)| *d <= (a.len().max(n.len()) / 3).max(1)).min_by_key(|x| x.0).map(|x| x.1)
}

/// How many letters must be added, dropped, changed or swapped. Pure.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    d[0] = (0..=b.len()).collect();
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = (a[i - 1] != b[j - 1]) as usize;
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// Asks the running Hull; an error when none runs.
pub fn ask(args: &[&str]) -> Result<String, Fail> {
    match ipc::ask(args) {
        Some(Ok(s)) => Ok(s),
        Some(Err(e)) => Err(Fail::Failed(e)),
        None if hull_window().is_some() => Err("the Hull that runs is an older one: hull stop, then hull start".into()),
        None => Err("Hull is not running (hull start)".into()),
    }
}

/// Yes or no on the terminal (`--yes` answers it).
pub fn confirm(cx: &Cx, question: &str) -> Res {
    if cx.yes {
        return Ok(());
    }
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Err(format!("{question} Add --yes to go ahead.").into());
    }
    eprint!("{question} [y/N] ");
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    if matches!(s.trim().to_lowercase().as_str(), "y" | "yes") { Ok(()) } else { Err("left as it was".into()) }
}

// ------------------------------------------------------------------------------------------------------- Hull itself

/// The settings with one changed, for a film.
pub fn changed(c: &crate::ui::config::Config, key: &str, value: &str) -> Result<crate::ui::config::Config, String> {
    settings::change(c, key, value)
}

pub fn hull_window() -> Option<windows::Win32::Foundation::HWND> {
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(windows::core::w!("HullTaskbar"), windows::core::PCWSTR::null()) }.ok().filter(|h| !h.is_invalid())
}

fn hull_tray(cx: &Cx, _: &[&str]) -> Res {
    let text = ask(&["tray"])?;
    let rows: Vec<(&str, &str)> = text.lines().filter_map(|l| l.split_once('\t')).collect();
    let word = |at: &str| match at {
        "bar" => "shown",
        "arrow" => "behind the arrow",
        _ => "Windows' own (in the control centre)",
    };
    let plain: Vec<String> = rows.iter().map(|(at, p)| format!("{p:<30} {}", word(at))).collect();
    cx.say(J::A(rows.iter().map(|(at, p)| J::obj([("program", J::s(*p)), ("place", J::s(*at))])).collect()), if plain.is_empty() { "no icons".to_string() } else { plain.join("\n") });
    Ok(())
}

fn hull_status(cx: &Cx, _: &[&str]) -> Res {
    let Some(r) = ipc::ask(&["state"]) else {
        let old = hull_window().is_some();
        cx.say(J::obj([("running", J::B(old))]), if old { "Hull runs, but it is an older one that does not answer: hull stop, then hull start" } else { "Hull is not running (hull start)" });
        return Ok(());
    };
    let Some(J::O(mut v)) = J::parse(&r?) else { return Err("Hull's answer could not be read".into()) };
    v.insert(0, ("running".into(), J::B(true)));
    let theme = crate::ui::looks::current(&crate::ui::config::read_file()).map(|l| l.name).unwrap_or("your own");
    v.push(("theme".into(), J::s(theme)));
    fn plain(j: &J) -> String {
        match j {
            J::S(s) => s.clone(),
            J::B(b) => if *b { "yes" } else { "no" }.into(),
            J::A(v) if v.is_empty() => "nothing".into(),
            J::A(v) => v.iter().map(plain).collect::<Vec<_>>().join(", "),
            J::O(v) => v.iter().filter(|(_, x)| *x != J::B(false)).map(|(k, x)| if *x == J::B(true) { k.clone() } else { format!("{k} {}", plain(x)) }).collect::<Vec<_>>().join(", "),
            x => x.to_string(),
        }
    }
    let text: Vec<String> = v.iter().map(|(k, x)| format!("{:<16} {}", k.replace('_', " "), plain(x))).collect();
    cx.say(J::O(v), text.join("\n"));
    Ok(())
}

fn start(_: &Cx, _: &[&str]) -> Res {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    if hull_window().is_some() {
        println!("Hull is running already");
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    const DETACHED_PROCESS: u32 = 8;
    Command::new(exe).arg("--shell").creation_flags(DETACHED_PROCESS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if ipc::ask(&["state"]).is_some() {
            println!("Hull started");
            return Ok(());
        }
    }
    Err("Hull was started, but does not answer yet".into())
}

fn stop(_: &Cx, _: &[&str]) -> Res {
    let Some(h) = hull_window() else {
        println!("Hull is not running");
        return Ok(());
    };
    let pid = util::window_pid(h);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(h), windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, Default::default(), Default::default());
    }
    if !util::wait_for_exit(pid, 10_000) || hull_window().is_some() {
        return Err("Hull was asked to stop, but still runs".into());
    }
    println!("Hull stopped");
    Ok(())
}

fn restart(cx: &Cx, _: &[&str]) -> Res {
    if hull_window().is_some() {
        stop(cx, &[])?;
    }
    start(cx, &[])
}

fn run_cmd(cx: &Cx, a: &[&str]) -> Res {
    use crate::ui::commands::{self, COMMANDS};
    match a.first() {
        None => {
            let c = crate::ui::config::read_file();
            let mut o = String::new();
            let mut g = "";
            for x in &COMMANDS {
                if x.group != g {
                    g = x.group;
                    o += &format!("{}{g}\n", if o.is_empty() { "" } else { "\n" });
                }
                let k: Vec<String> = commands::keys_of(&c, x).into_iter().map(commands::chord_name).collect();
                o += format!("  {:<20} {:<28} {}", x.id, x.label, k.join(", ")).trim_end();
                o += "\n";
            }
            cx.say(J::A(COMMANDS.iter().map(|x| J::obj([("id", J::s(x.id)), ("label", J::s(x.label)), ("group", J::s(x.group))])).collect()), o.trim_end());
            Ok(())
        }
        Some(id) if commands::find(id).is_some() => ask(&["run", id]).map(|_| ()),
        Some(id) => Err(Fail::Usage(match nearest(id, COMMANDS.iter().map(|c| c.id)) {
            Some(n) => format!("there is no command '{id}'. Did you mean: {n}"),
            None => format!("there is no command '{id}'. See them with: hull run"),
        })),
    }
}

fn search(_: &Cx, a: &[&str]) -> Res {
    ask(&["search", &a.join(" ")]).map(|_| ())
}

fn notify(_: &Cx, a: &[&str]) -> Res {
    let (mut words, mut app, mut force) = (Vec::new(), "", "");
    let mut it = a.iter();
    while let Some(w) = it.next() {
        match *w {
            "--app" => app = it.next().ok_or_else(|| Fail::Usage("--app needs a name".into()))?,
            "--force" => force = "force",
            w => words.push(w),
        }
    }
    let Some(title) = words.first() else { return Err(Fail::Usage("say what".into())) };
    ask(&["notify", title, &words[1..].join(" "), app, force]).map(|_| ())
}

fn notifications(cx: &Cx, a: &[&str]) -> Res {
    match a.first().copied() {
        None => {
            let n = match J::parse(&ask(&["state"])?) {
                Some(J::O(v)) => v.into_iter().find(|x| x.0 == "notifications").map(|x| x.1.to_string()).unwrap_or_default(),
                _ => String::new(),
            };
            cx.say(J::obj([("count", J::N(n.parse().unwrap_or(0.0)))]), n);
            Ok(())
        }
        Some("show") => ask(&["run", "notifications"]).map(|_| ()),
        Some("clear") => {
            let n = ask(&["clear-notifications"])?;
            cx.say(J::obj([("cleared", J::N(n.parse().unwrap_or(0.0)))]), format!("{n} cleared"));
            Ok(())
        }
        Some(x) => Err(Fail::Usage(format!("what is '{x}'?"))),
    }
}

fn completion(_: &Cx, a: &[&str]) -> Res {
    if a.first() != Some(&"powershell") {
        return Err(Fail::Usage("which shell? Only PowerShell so far".into()));
    }
    let names = |v: &[&str]| v.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(",");
    // The second word: the plain words of each command's forms.
    let mut subs: Vec<String> = Vec::new();
    for t in TOPICS {
        let plain = |w: &&str| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !w.starts_with('-');
        let mut w: Vec<&str> = t.forms.iter().flat_map(|f| f.0.split(['|', ' '])).filter(plain).collect();
        match t.name {
            "run" => w = crate::ui::commands::COMMANDS.iter().map(|c| c.id).collect(),
            "theme" => w.extend(crate::ui::looks::LOOKS.iter().map(|l| l.id)),
            "switch" => w = vec!["dnd", "dark", "awake", "airplane", "hotspot"],
            "settings" | "reset" => w = crate::ui::settings::PAGES.iter().map(|p| p.0).chain(["dock", "topbar", "items"]).collect(),
            _ => {}
        }
        if !w.is_empty() {
            subs.push(format!("    '{}' = @({})", t.name, names(&w)));
        }
    }
    let keys = settings::keys_list();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let first: Vec<&str> = TOPICS.iter().map(|t| t.name).chain(["help"]).collect();
    println!("{}", COMPLETION.replace("FIRST", &names(&first)).replace("NEXT", &subs.join("\n")).replace("KEYS", &names(&keys)));
    Ok(())
}

const COMPLETION: &str = r#"# Tab completion for hull
Register-ArgumentCompleter -Native -CommandName hull -ScriptBlock {
  param($word, $ast, $pos)
  $first = @(FIRST)
  $next = @{
NEXT
  }
  $settings = @(KEYS)
  $w = @($ast.CommandElements | ForEach-Object { $_.ToString() })
  $n = if ($word) { $w.Count - 1 } else { $w.Count }
  $from = if ($n -le 1) { $first }
    elseif ($n -eq 2 -and $w[1] -eq 'help') { $first }
    elseif ($n -eq 2 -and $w[1] -in 'get', 'set') { $settings }
    elseif ($n -eq 2) { $next[$w[1]] }
  $from | Where-Object { $_ -like "$word*" } | ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}"#;

// ------------------------------------------------------------------------------------------------- the PATH, the console

fn folder() -> Option<String> {
    Some(std::env::current_exe().ok()?.parent()?.to_string_lossy().into_owned())
}

fn same_dir(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

/// The user's own PATH as it is written, with its %VARIABLES%. An error when it is there but could not be read.
fn user_path() -> Result<String, String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::*;
    use windows::core::w;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut n = 0u32;
    unsafe {
        let r = RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), flags, None, None, Some(&mut n));
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(String::new());
        }
        let mut b = vec![0u16; n as usize / 2 + 2];
        let mut n = (b.len() * 2) as u32;
        let r = if r == ERROR_SUCCESS { RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), flags, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)) } else { r };
        if r != ERROR_SUCCESS {
            return Err(format!("your PATH could not be read ({})", r.0));
        }
        Ok(util::from_wide(&b))
    }
}

/// Whether the user's PATH has Hull's folder.
pub fn on_path() -> bool {
    folder().is_some_and(|f| user_path().unwrap_or_default().split(';').any(|p| same_dir(p, &f)))
}

/// Adds Hull's folder to the user's PATH or takes it out; the rest of it stays as it is.
pub fn set_on_path(on: bool) -> Result<(), String> {
    use windows::Win32::System::Registry::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;
    let f = folder().ok_or("Hull's folder is not known")?;
    if on {
        refresh_launcher();
    }
    let old = user_path()?;
    let mut parts: Vec<&str> = old.split(';').filter(|p| !p.trim().is_empty() && !same_dir(p, &f)).collect();
    if on {
        parts.push(&f);
    }
    let v = util::wide(&parts.join(";"));
    unsafe {
        let r = RegSetKeyValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), REG_EXPAND_SZ.0, Some(v.as_ptr() as *const _), (v.len() * 2) as u32);
        if r.is_err() {
            return Err(format!("your PATH could not be changed ({})", r.0));
        }
        let s = util::wide("Environment");
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, Default::default(), windows::Win32::Foundation::LPARAM(s.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    Ok(())
}

/// The console launcher beside Hull, under the name Windows looks for first (see `bin/hull-cli.rs`).
pub fn refresh_launcher() {
    let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) else { return };
    let (from, to) = (d.join("hull-cli.exe"), d.join("hull.com"));
    let time = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let Some(t) = time(&from) {
        if time(&to).is_none_or(|o| o < t) {
            if let Err(e) = std::fs::copy(&from, &to) {
                crate::log!("command line: hull.com not made: {e}");
            }
        }
    }
}

fn path_cmd(cx: &Cx, a: &[&str]) -> Res {
    match a.first().copied() {
        None => {}
        Some("on") => set_on_path(true)?,
        Some("off") => set_on_path(false)?,
        Some(x) => return Err(Fail::Usage(format!("on or off, not '{x}'"))),
    }
    let on = on_path();
    let f = folder().unwrap_or_default();
    cx.say(J::obj([("on", J::B(on)), ("folder", J::s(&f))]), if on { format!("on: {f} is in your PATH. New terminals can run hull.") } else { format!("off: {f} is not in your PATH (hull path on)") });
    Ok(())
}

/// Hull is a windowed program: it has no console of its own. Started from one, it uses that one.
fn attach_console() {
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Console::*;
    use windows::core::w;
    // GENERIC_READ and GENERIC_WRITE.
    const READ_WRITE: u32 = 0xC000_0000;
    unsafe {
        let ids = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
        // Handed-down handles (a pipe, a file, the launcher's console) are kept.
        let had = ids.map(|i| GetStdHandle(i).ok().filter(|h| !h.is_invalid() && !h.0.is_null()));
        let attached = AttachConsole(ATTACH_PARENT_PROCESS).is_ok();
        for (i, h) in ids.iter().zip(had) {
            if let Some(h) = h {
                let _ = SetStdHandle(*i, h);
            } else if attached {
                let name = if *i == STD_INPUT_HANDLE { w!("CONIN$") } else { w!("CONOUT$") };
                if let Ok(h) = CreateFileW(name, READ_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None) {
                    let _ = SetStdHandle(*i, h);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_explains_itself() {
        let mut seen = std::collections::HashSet::new();
        for t in TOPICS {
            assert!(seen.insert(t.name), "{} twice", t.name);
            assert!(GROUPS.contains(&t.group) && !t.about.is_empty() && !t.forms.is_empty(), "{}", t.name);
            assert!(t.examples.iter().all(|e| e.starts_with(&format!("hull {}", t.name))), "{}: example", t.name);
            assert!(forms(t).contains(t.name));
        }
    }

    #[test]
    fn slips_are_guessed() {
        let n = |s| nearest(s, TOPICS.iter().map(|t| t.name));
        assert_eq!(n("volum"), Some("volume"));
        assert_eq!(n("tehme"), Some("theme"));
        assert_eq!(n("notif"), Some("notify"));
        assert_eq!(n("xyzzy"), None);
    }

    #[test]
    fn only_hulls_own_options_start_it() {
        for w in ["help", "status", "nonsense", "--help", "--version"] {
            assert!(takes(w), "{w}");
        }
        for w in ["--all", "--for", "--shell", "--shots", "--guard", "probe", "selftest", "startup"] {
            assert!(!takes(w), "{w}");
        }
    }
}
