//! What the running Hull does for the `hull` command line (see `ipc`). On the UI thread.

use super::{commands, config, quick, with_app};
use crate::cli::json::J;

pub fn handle(args: &[String]) -> Result<String, String> {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    match a(0) {
        "run" => {
            if commands::run(a(1)) { Ok(String::new()) } else { Err(format!("there is no command '{}'", a(1))) }
        }
        "open" => {
            if a(1).is_empty() { super::settings::open() } else { super::settings::open_at(a(1)) }
            Ok(String::new())
        }
        "search" => {
            super::launcher::open_with(a(1));
            Ok(String::new())
        }
        "switch" => {
            let id = a(1);
            let now = with_app(|x| quick::state(x, id)).flatten();
            let want = match a(2) {
                "on" => true,
                "off" => false,
                _ => return Ok(if now == Some(true) { "on" } else { "off" }.into()),
            };
            if now.unwrap_or(false) != want {
                quick::run(id);
            }
            Ok(String::new())
        }
        "reload" => {
            super::watch_config();
            Ok(String::new())
        }
        // Something was changed behind Hull's back (a radio, dark mode): read it again.
        "refresh" => {
            quick::refresh_async();
            Ok(String::new())
        }
        "notify" => {
            if with_app(|x| x.quick.focus).unwrap_or(false) && a(4) != "force" {
                return Err("Do not disturb is on (--force shows it anyway)".into());
            }
            let app = if a(3).is_empty() { "Hull" } else { a(3) };
            super::island::note(super::notif::Item { app: app.into(), title: a(1).into(), body: a(2).into(), ..Default::default() });
            Ok(String::new())
        }
        "clear-notifications" => {
            let n = with_app(|x| x.notif.items.len()).unwrap_or(0);
            super::notif::clear_all();
            Ok(n.to_string())
        }
        "state" => Ok(state()),
        "tray" => Ok(super::topbar::tray_state().iter().map(|(p, at)| format!("{at}\t{p}")).collect::<Vec<_>>().join("\n")),
        other => Err(format!("this Hull does not know '{other}': restart it (hull restart)")),
    }
}

fn state() -> String {
    let c = config::get();
    let (dock_empty, bar_empty) = config::empty();
    with_app(|a| {
        let open = [("search", a.launcher.open), ("control", a.quick.pres.open), ("notifications", a.notif.pres.open), ("calendar", a.calendar.open), ("tray", a.topbar.flyout_open()), ("overview", a.overview.open), ("power-menu", a.power.open), ("shelf", a.shelf.open), ("color-picker", a.picker.open || a.picker.picking())];
        J::obj([
            ("version", J::s(env!("CARGO_PKG_VERSION"))),
            ("pid", J::N(std::process::id() as f64)),
            ("mode", J::s(if a.mode == crate::sys::mode::Mode::Shell { "shell" } else { "beside explorer" })),
            ("takeover", J::B(a.opts.hide_taskbar)),
            ("uptime_seconds", J::N(crate::util::uptime().floor())),
            ("open", J::A(open.iter().filter(|o| o.1).map(|o| J::s(o.0)).collect())),
            ("dock", J::obj([("edge", J::s(c.dock_edge.name())), ("empty", J::B(dock_empty)), ("windows", J::N(a.taskbar.tasks.len() as f64))])),
            ("topbar", J::obj([("edge", J::s(c.bar_edge.name())), ("empty", J::B(bar_empty))])),
            ("notifications", J::N(a.notif.items.len() as f64)),
            ("do_not_disturb", J::B(a.quick.focus)),
            ("keep_awake", J::B(a.keep_awake)),
            ("airplane", J::B(a.quick.airplane)),
        ])
        .to_string()
    })
    .unwrap_or_default()
}
