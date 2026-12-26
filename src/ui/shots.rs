//! `hull --shots <folder> [part]`: opens each of Hull's windows in turn and saves a picture of that window alone, then quits. For
//! checking the design without capturing the rest of the screen. Layered windows are saved from the picture Hull drew;
//! the desktop through PrintWindow. `part` takes one part of the tour only: "layout", "control", "search", "clipboard", "shelf", "picker", "settings",
//! "themes", "apps", "notes", "view", "keys", "rest" (no pictures: at rest for a while, to measure). `film <script>` films them instead (see `film`).

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::config::{self, Config};
use super::with_app;

pub const TIMER_SHOT: usize = 30;

pub fn begin(tb: HWND) {
    unsafe {
        let _ = SetTimer(Some(tb), TIMER_SHOT, if super::film::on() { USER_TIMER_MINIMUM } else { 1300 }, None);
    }
}

/// Screenshot mode is on: pictures show app names, never window titles.
pub fn active() -> bool {
    dir().is_some()
}

fn dir() -> Option<std::path::PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == "--shots")?;
    args.get(i + 1).map(std::path::PathBuf::from)
}

#[derive(Clone, Copy)]
enum Win {
    Dock,
    Top,
    Island,
    Launcher,
    Quick,
    Notif,
    Snap,
    Switcher,
    Settings,
    Power,
    Overview,
    Clip,
    Shelf,
    Lens,
    Picker,
    Calendar,
    Peek,
    Menu,
    Tip,
    Welcome,
    Capture,
    CaptureEdit,
    /// The top of the screen as it looks: every Hull window there, where it is, over a plain backdrop.
    SceneTop,
    /// The bottom of the screen, the same way.
    SceneBottom,
    /// The whole screen, the same way.
    Scene,
}

/// What to set up, then which windows to save once it has been drawn.
struct Step {
    setup: Box<dyn Fn()>,
    save: Vec<(Win, String)>,
}

fn step_(save: &[(Win, &str)], setup: impl Fn() + 'static) -> Step {
    Step { setup: Box::new(setup), save: save.iter().map(|(w, n)| (*w, n.to_string())).collect() }
}

/// The settings as the user has them, with nothing auto-hidden (so every bar is in its place for the picture).
fn base() -> Config {
    let mut c = Config::clone(&config::get());
    c.dock_auto_hide = false;
    c.bar_auto_hide = false;
    c
}

/// Shows Hull with other settings for a picture, without writing the settings file.
fn look(f: impl Fn(&mut Config) + 'static) -> impl Fn() + 'static {
    move || {
        let mut c = BASE.with(|b| b.borrow().clone());
        f(&mut c);
        config::preview(&c);
    }
}

thread_local! {
    static BASE: std::cell::RefCell<Config> = std::cell::RefCell::new(Config::default());
    static STEPS: std::cell::RefCell<Vec<Step>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn list(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn steps() -> Vec<Step> {
    let mut v = vec![
        // Dock and top bar options.
        step_(&[(Win::Dock, "dock-1-medium"), (Win::Top, "bar-1-default"), (Win::Island, "island-1-idle")], look(|_| {})),
        step_(&[(Win::Dock, "dock-2-small")], look(|c| c.dock_size = "small".into())),
        step_(&[(Win::Dock, "dock-3-large")], look(|c| c.dock_size = "large".into())),
        step_(&[(Win::Dock, "dock-4-start-search")], look(|c| c.start_button = "search".into())),
        step_(&[(Win::Dock, "dock-5-start-hull")], look(|c| c.start_button = "hull".into())),
        step_(&[(Win::Dock, "dock-icon-sky")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0x38bdf8);
        })),
        step_(&[(Win::Dock, "dock-icon-teal")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0x2dd4bf);
        })),
        step_(&[(Win::Dock, "dock-icon-lime")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0x84cc16);
        })),
        step_(&[(Win::Dock, "dock-icon-amber")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0xf59e0b);
        })),
        step_(&[(Win::Dock, "dock-icon-coral")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0xfb7185);
        })),
        step_(&[(Win::Dock, "dock-icon-rose")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0xe879f9);
        })),
        step_(&[(Win::Dock, "dock-icon-silver")], look(|c| {
            c.start_button = "hull".into();
            c.icon_color = Some(0xc8c9d4);
        })),
        step_(
            &[(Win::Dock, "dock-5-start-image")],
            look(|c| {
                c.start_button = "image".into();
                c.start_image = concat!(env!("CARGO_MANIFEST_DIR"), "\\assets\\hull-256.png").into();
            }),
        ),
        step_(
            &[(Win::Top, "bar-2-every-item"), (Win::Island, "island-2-with-every-item")],
            look(|c| {
                c.left = list(&["search", "desktops", "app"]);
                c.center = list(&["island"]);
                c.right = list(&["media", "tray", "awake", "status", "clock", "bell"]);
            }),
        ),
        step_(
            &[(Win::Top, "bar-3-clock-centre-no-island")],
            look(|c| {
                c.left = list(&["desktops", "app"]);
                c.center = list(&["clock"]);
                c.right = list(&["tray", "status", "bell"]);
            }),
        ),
        step_(
            &[(Win::Top, "bar-4-minimal"), (Win::Island, "island-4-left")],
            look(|c| {
                c.left = list(&["island"]);
                c.center = vec![];
                c.right = list(&["status", "bell"]);
            }),
        ),
        step_(&[(Win::Top, "bar-5-tray-all")], look(|c| c.tray = "all".into())),
        step_(&[(Win::SceneTop, "scene-bar")], look(|c| c.bar_style = "bar".into())),
        step_(&[(Win::SceneTop, "scene-bar-volume")], || {
            super::island::level(super::island::Level::Volume, Some(0.64));
            super::popup::hold();
        }),
        step_(&[(Win::SceneTop, "scene-bar-note")], || {
            super::island::note(super::notif::Item { id: 0, app: "Hull".into(), title: "Studio is here".into(), body: "A sample notification for the picture.".into(), ..Default::default() });
            super::island::hold();
        }),
        step_(&[(Win::SceneTop, "scene-islands-volume")], || {
            look(|c| c.bar_style = "islands".into())();
            super::island::level(super::island::Level::Brightness, Some(0.4));
            super::popup::hold();
        }),
        step_(&[(Win::SceneTop, "scene-islands-note")], || {
            super::island::note(super::notif::Item { id: 0, app: "Hull".into(), title: "Studio is here".into(), body: "A sample notification for the picture.".into(), ..Default::default() });
            super::island::hold();
        }),
        step_(&[(Win::SceneTop, "scene-note-top-right")], || {
            super::popup::clear();
            super::island::on_timer();
            look(|c| c.note_pos = "top-right".into())();
            super::island::note(super::notif::Item { id: 0, app: "Hull".into(), title: "Studio is here".into(), body: "A sample notification for the picture.".into(), ..Default::default() });
            super::popup::hold();
        }),
        step_(&[(Win::SceneBottom, "scene-bottom")], || {
            super::popup::clear();
            look(|c| { c.note_pos = "bottom-right".into(); c.osd_pos = "bottom".into(); })();
            super::island::note(super::notif::Item { id: 0, app: "Hull".into(), title: "Studio is here".into(), body: "A sample notification for the picture.".into(), ..Default::default() });
            super::island::hint(super::draw::icon::CUP, "Keeping awake");
            super::popup::hold();
        }),
        step_(&[(Win::SceneBottom, "scene-dock-magnify")], || {
            super::popup::clear();
            look(|c| c.dock_magnify = 60)();
            super::taskbar::shot_pointer(Some(0));
        }),
        step_(&[(Win::SceneBottom, "scene-dock-drag")], || {
            look(|c| c.dock_magnify = 0)();
            super::taskbar::shot_pointer(None);
            super::taskbar::shot_drag();
        }),
        step_(&[], super::taskbar::shot_drag_end),
        step_(&[(Win::SceneBottom, "scene-dock-preview")], super::peek::shot_open),
        // Pinned apps (two of them not running), unread badges, the tile menu.
        step_(&[], || {
            super::peek::close();
            look(|c| {
                c.dock_pinned = vec![
                    r"C:\Windows\notepad.exe".into(),
                    "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
                    r"C:\Windows\regedit.exe".into(),
                    r"C:\Windows\System32\mspaint.exe".into(),
                ];
            })();
        }),
        step_(&[(Win::SceneBottom, "scene-dock-pins-badges")], || super::taskbar::shot_badges(&[(0, 3), (2, 12)])),
        step_(&[(Win::SceneBottom, "scene-dock-menu-window")], || super::taskbar::shot_menu(0)),
        step_(&[(Win::SceneBottom, "scene-dock-menu-pinned")], || {
            super::menu::close();
            super::taskbar::shot_menu(2);
        }),
        step_(&[(Win::Clip, "clipboard-panel")], || {
            super::menu::close();
            super::clipboard::shot_open();
        }),
        step_(&[(Win::Quick, "control-centre-dnd")], || {
            super::clipboard::close();
            look(|c| c.dnd = true)();
            super::quick::toggle();
        }),
        step_(&[(Win::Top, "bar-dnd-bell")], || super::quick::close(false)),
        step_(&[], look(|_| {})),
        step_(&[(Win::Settings, "settings-dock-new")], || {
            super::peek::close();
            super::settings::open();
            super::settings::shot("dock", 0.0);
        }),
        step_(&[(Win::Settings, "settings-topbar-popups")], || {
            super::settings::shot("topbar", 330.0);
        }),
        step_(&[], || super::settings::close()),
        step_(&[(Win::Top, "style-islands-every-item"), (Win::Island, "style-islands-island")], look(|c| {
            c.bar_style = "islands".into();
            c.left = list(&["search", "desktops", "app"]);
            c.right = list(&["media", "tray", "awake", "status", "clock", "bell"]);
        })),
        step_(&[(Win::Settings, "settings-dock-hull")], || {
            look(|c| c.start_button = "hull".into())();
            super::settings::open();
            super::settings::shot("dock", 0.0);
        }),
        step_(&[(Win::Settings, "settings-topbar-style")], || {
            super::settings::shot("topbar", 0.0);
        }),
        step_(&[], || {
            super::settings::close();
            look(|_| {})();
        }),
    ];
    // Panels, with the user's own look. Each step's pictures show what that step set up.
    v.extend([
        step_(&[(Win::Launcher, "palette-1-all")], move || {
            look(|_| {})();
            super::launcher::open_with("");
        }),
        step_(&[(Win::Launcher, "palette-2-search")], || {
            let l = with_app(|a| a.launcher.hwnd).unwrap_or_default();
            for ch in "calc".chars() {
                unsafe {
                    let _ = SendMessageW(l, WM_CHAR, Some(windows::Win32::Foundation::WPARAM(ch as usize)), None);
                }
            }
        }),
        step_(&[(Win::Quick, "control-centre")], || {
            super::launcher::close();
            super::quick::toggle();
        }),
        step_(&[(Win::Notif, "notifications-1")], || {
            super::quick::close(false);
            super::notif::SAMPLES.store(true, std::sync::atomic::Ordering::SeqCst);
            with_app(|a| {
                a.notif.items = [("Hull", "Studio is here", "The top bar, island and dock are drawn with Direct2D."), ("Calendar", "Design review", "Today at 15:00 · 30 min"), ("Mail", "Build passed", "Every self-test is green.")]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (app, title, body))| super::notif::Item { id: 9000 + i as u32, app: app.into(), title: title.into(), body: body.into(), ..Default::default() })
                    .collect();
            });
            super::notif::toggle_panel();
        }),
        step_(&[(Win::Notif, "notifications-2-empty")], || {
            super::notif::close(false);
            with_app(|a| a.notif.items.clear());
            super::notif::toggle_panel();
        }),
        // Many notifications: the panel at the bell, scrolled part way, with its scroll bar.
        step_(&[(Win::SceneTop, "scene-notifications-many-scrolled")], || {
            super::notif::close(false);
            with_app(|a| {
                a.notif.items = (0..14)
                    .map(|i| super::notif::Item { id: 9100 + i, app: ["Calendar", "Mail", "Hull"][i as usize % 3].into(), title: format!("Sample notification {}", i + 1), body: "A sample for the picture.".into(), ..Default::default() })
                    .collect();
            });
            super::notif::toggle_panel();
            let n = with_app(|a| a.notif.panel).unwrap_or_default();
            unsafe {
                let _ = SendMessageW(n, WM_KEYDOWN, Some(windows::Win32::Foundation::WPARAM(0x22)), None);
            }
        }),
        step_(&[(Win::SceneTop, "scene-calendar-from-clock")], || {
            super::notif::close(false);
            with_app(|a| a.notif.items.clear());
            super::calendar::open();
        }),
        step_(&[(Win::Calendar, "calendar")], || {}),
        step_(&[(Win::Top, "islands-hover-tray-arrow")], || {
            super::calendar::close();
            look(|c| c.bar_style = "islands".into())();
            super::topbar::shot_hover("more");
        }),
        step_(&[(Win::Top, "islands-hover-bell")], || super::topbar::shot_hover("bell")),
        // The control centre: its controls in your order; editing them; a control dragged within it.
        step_(&[(Win::Quick, "control-centre-new-layout")], || {
            super::topbar::shot_hover("");
            look(|_| {})();
            super::quick::toggle();
        }),
        step_(&[(Win::Quick, "control-centre-editing")], || {
            look(|c| c.controls.retain(|x| x != "airplane" && x != "nightlight" && x != "power"))();
            super::quick::edit_controls();
        }),
        step_(&[(Win::Quick, "control-centre-drop-marker")], || {
            let q = with_app(|a| gdi_rect(a.quick.hwnd)).unwrap_or_default();
            super::itemdrag::shot(Some(super::itemdrag::Source::Control("volume".into())), super::itemdrag::Target::Controls(0), (q.left + 200, q.top + 120));
        }),
        step_(&[(Win::SceneTop, "scene-control-dragged-to-bar")], || {
            let s = super::gdi::screen();
            super::itemdrag::shot(Some(super::itemdrag::Source::Control("dark".into())), super::itemdrag::Target::Zone(2, 0), (s.right - 420, s.top + 20));
        }),
        step_(&[], || {
            super::itemdrag::shot(None, super::itemdrag::Target::None, (0, 0));
            super::quick::close(false);
        }),
        // Controls on the bar.
        step_(&[(Win::Top, "bar-with-controls")], look(|c| c.right = list(&["tray", "wifi", "bluetooth", "dnd", "dark", "volume", "brightness", "status", "bell"]))),
        // Items at the dock's ends, as on Windows' taskbar; the calendar from the dock's clock.
        step_(&[(Win::SceneBottom, "scene-dock-with-items")], || {
            super::menu::close();
            look(|c| {
                c.right = list(&["bell"]);
                c.dock_left = list(&["search", "desktops"]);
                c.dock_right = list(&["tray", "status", "clock"]);
            })();
        }),
        step_(&[(Win::SceneBottom, "scene-dock-calendar")], || super::taskbar::shot_click_item("clock")),
        step_(&[], || {
            super::calendar::close();
            look(|_| {})();
        }),
        step_(&[], || {
            super::topbar::shot_hover("");
            look(|_| {})();
        }),
        step_(&[(Win::Snap, "snap-layouts")], || {
            super::notif::close(false);
            if let Some(t) = with_app(|a| a.taskbar.tasks.first().map(|t| t.hwnd)).flatten() {
                super::snap_picker::open(t);
            }
        }),
        step_(&[(Win::Switcher, "alt-tab")], || {
            super::snap_picker::close();
            super::switcher::next(false, false);
        }),
        step_(&[(Win::Power, "win-x-menu")], || {
            super::switcher::cancel();
            super::power_menu::toggle_at_start();
        }),
        step_(&[(Win::Overview, "task-view")], || {
            super::power_menu::close();
            super::overview::open();
        }),
        step_(&[(Win::Island, "island-5-notification")], || {
            super::overview::close();
            super::island::note(super::notif::Item { id: 0, app: "Hull".into(), title: "Studio is here".into(), body: "A sample notification for the picture.".into(), ..Default::default() });
            super::island::hold();
        }),
    ]);
    v.extend(settings_steps());
    v.extend(layout_steps());
    v.extend(control_steps());
    v.extend(search_steps());
    v.extend(theme_steps());
    // Other looks.
    v.extend([
        step_(
            &[(Win::Settings, "theme-light-settings"), (Win::Top, "theme-light-bar"), (Win::Dock, "theme-light-dock")],
            look(|c| {
                c.background = 0xf4f4f5;
                c.foreground = 0x18181b;
            }),
        ),
        step_(&[(Win::Quick, "theme-light-control-centre")], || {
            super::settings::close();
            super::quick::toggle();
        }),
        step_(&[(Win::Quick, "theme-midnight-teal-control-centre")], || {
            super::quick::close(false);
            look(|c| {
                c.background = 0x10152a;
                c.foreground = 0xe6e9f5;
                c.accent = 0x5eead4;
                c.icon_color = Some(0xf59e0b);
            })();
            super::quick::toggle();
        }),
        step_(&[(Win::Settings, "theme-midnight-teal-amber-icon-settings"), (Win::Dock, "theme-midnight-dock")], || {
            super::quick::close(false);
            super::settings::open();
            super::settings::shot("look", 0.0);
        }),
        step_(&[(Win::Quick, "text-120-control-centre")], || {
            super::settings::close();
            look(|c| c.text_size = 120)();
            super::quick::toggle();
        }),
        step_(&[(Win::Quick, "font-bahnschrift-control-centre")], || {
            super::quick::close(false);
            look(|c| c.font = "Bahnschrift".into())();
            super::quick::toggle();
        }),
        step_(&[], || {
            super::quick::close(false);
            look(|_| {})();
        }),
    ]);
    v
}

/// Every Settings page, scrolled through.
fn settings_steps() -> Vec<Step> {
    let mut v = vec![step_(&[], || {
        super::island::on_timer();
        look(|c| {
            c.right.insert(0, "cpu".into());
            c.calendars = list(&["https://calendar.example/secret/basic.ics"]);
            c.weather_place = "Lisbon, Portugal".into();
        })();
        super::settings::open();
    })];
    for (id, downs) in [("layout", 3), ("topbar", 2), ("look", 3), ("control", 1), ("extras", 2), ("notifications", 1), ("shortcuts", 2), ("system", 2)] {
        for k in 0..downs {
            v.push(step_(&[], move || super::settings::shot(id, k as f32 * 560.0)));
            v.push(step_(&[(Win::Settings, &format!("settings-{id}-{}", k + 1))], || {}));
        }
    }
    // As it is when used.
    for (name, page, what, at) in [
        ("item", "dock", "item:bell", 0.0),
        ("item-size", "dock", "item:cpu", 0.0),
        ("drag", "dock", "drag:bell", 0.0),
        ("focus", "dock", "focus:", 300.0),
        ("info", "dock", "info:", 300.0),
        ("pick-accent", "look", "pick:accent", 320.0),
        ("pick-background", "look", "pick:background", 320.0),
        ("pick-logo", "look", "pick:icon_color", 420.0),
        ("font", "look", "font:", 300.0),
        ("font-typed", "look", "font:ca", 300.0),
        ("find-hide", "look", "find:hide", 0.0),
        ("find-wifi", "look", "find:wi-fi", 0.0),
        ("find-nothing", "look", "find:zebra", 0.0),
    ] {
        v.push(step_(&[], move || super::settings::shot(page, at)));
        v.push(step_(&[], move || super::settings::shot(what, at)));
        v.push(step_(&[(Win::Settings, &format!("settings-use-{name}"))], || {}));
    }
    for size in ["small", "large"] {
        v.push(step_(&[], move || {
            super::settings::shot(if size == "small" { "size:small" } else { "size:large" }, 0.0);
            super::settings::shot("layout", 0.0);
        }));
        v.push(step_(&[(Win::Settings, &format!("settings-{size}"))], || {}));
        v.push(step_(&[], || super::settings::shot("look", 0.0)));
        v.push(step_(&[(Win::Settings, &format!("settings-{size}-look"))], || {}));
        v.push(step_(&[], || super::settings::shot("item:bell", 0.0)));
        v.push(step_(&[(Win::Settings, &format!("settings-{size}-item"))], || {}));
    }
    // A side dock, and a restart waiting.
    v.push(step_(&[], || {
        look(|c| {
            c.set_edge(true, super::config::Edge::Left);
            c.take_osd = !c.take_osd;
        })();
        super::settings::shot("layout", 0.0);
    }));
    v.push(step_(&[(Win::Settings, "settings-side-dock-restart")], || {}));
    // Nothing on the bar: the warning.
    v.push(step_(&[], || {
        look(|c| {
            c.left.clear();
            c.center.clear();
            c.right.clear();
        })();
        super::settings::shot("topbar", 0.0);
    }));
    v.push(step_(&[(Win::Settings, "settings-empty-bar"), (Win::Scene, "scene-empty-bar")], || {}));
    v.push(step_(&[], || {
        super::settings::close();
        look(|_| {})();
    }));
    v
}

/// The dock and the bar on other edges, the dock's far ends, its bar style.
fn layout_steps() -> Vec<Step> {
    use super::config::Edge;
    let full = |c: &mut Config| {
        c.left = list(&["desktops", "app"]);
        c.center = list(&["island"]);
        c.right = list(&["tray", "awake", "status", "bell"]);
    };
    let far = |c: &mut Config| {
        c.right = list(&["bell"]);
        c.dock_left.clear();
        c.dock_right.clear();
        c.dock_far_left = list(&["search", "desktops"]);
        c.dock_far_right = list(&["tray", "status", "clock"]);
    };
    vec![
        step_(&[(Win::Scene, "layout-dock-left")], look(move |c| {
            full(c);
            c.set_edge(true, Edge::Left);
        })),
        step_(&[(Win::Scene, "layout-dock-left-control")], || { super::commands::run("control"); }),
        step_(&[(Win::Scene, "layout-dock-left-menu")], || {
            super::quick::close(false);
            super::taskbar::shot_menu(0);
        }),
        step_(&[(Win::Scene, "layout-dock-left-power")], || {
            super::menu::close();
            super::power_menu::toggle_at_start();
        }),
        step_(&[(Win::Scene, "layout-dock-right-bar-bottom")], move || {
            super::power_menu::close();
            look(move |c| {
                full(c);
                c.set_edge(false, Edge::Bottom);
                c.set_edge(true, Edge::Right);
            })();
        }),
        step_(&[(Win::Scene, "layout-bar-left")], look(move |c| {
            full(c);
            c.set_edge(false, Edge::Left);
        })),
        step_(&[(Win::Scene, "layout-bar-left-control")], || { super::commands::run("control"); }),
        step_(&[(Win::Scene, "layout-bar-left-bar-style")], move || {
            super::quick::close(false);
            look(move |c| {
                full(c);
                c.bar_style = "bar".into();
                c.set_edge(false, Edge::Left);
            })();
        }),
        step_(&[(Win::Scene, "layout-swapped")], look(move |c| {
            full(c);
            c.set_edge(true, Edge::Top);
        })),
        step_(&[(Win::Scene, "layout-swapped-notifications")], || { super::commands::run("notifications"); }),
        step_(&[(Win::Scene, "layout-far-islands")], move || {
            super::notif::close(false);
            look(far)();
        }),
        step_(&[(Win::Scene, "layout-far-islands-control")], || { super::commands::run("control"); }),
        step_(&[(Win::Scene, "layout-far-bar")], move || {
            super::quick::close(false);
            look(move |c| {
                far(c);
                c.dock_style = "bar".into();
            })();
        }),
        step_(&[(Win::Scene, "layout-far-bar-start")], look(move |c| {
            far(c);
            c.dock_style = "bar".into();
            c.dock_align = "start".into();
        })),
        step_(&[(Win::Scene, "layout-far-left-edge")], look(move |c| {
            far(c);
            c.set_edge(true, Edge::Left);
        })),
        step_(&[(Win::Dock, "dock-hover-item")], move || {
            look(far)();
            super::topbar::shot_hover("status");
        }),
        step_(&[(Win::Scene, "layout-dock-items-only")], move || {
            super::topbar::shot_hover("");
            look(move |c| {
                far(c);
                c.dock_apps = false;
                c.start_button = "none".into();
            })();
        }),
        step_(&[], look(|_| {})),
    ]
}

/// The battery in each of its states, on the dock and in the control centre.
fn battery_steps() -> Vec<Step> {
    use crate::sys::status::Battery;
    let mut v = vec![step_(&[], look(|c| c.set_zone("status", Some(6))))];
    for (name, percent, charging, on_ac) in [("charging", 64, true, true), ("charging-low", 8, true, true), ("plugged", 80, false, true), ("plenty", 57, false, false), ("low", 18, false, false), ("empty", 7, false, false)] {
        v.push(Step {
            setup: Box::new(move || {
                with_app(|a| {
                    for s in [&mut a.taskbar.status, &mut a.quick.snapshot].into_iter().flatten() {
                        s.battery = Some(Battery { percent: Some(percent), charging, on_ac });
                    }
                    super::gdi::invalidate(a.taskbar.hwnd);
                });
            }),
            save: vec![(Win::Dock, format!("battery-{name}"))],
        });
    }
    v
}

/// The items that tell something: in each size on the bar and the dock, on the island, as tiles and as pages.
fn extra_steps() -> Vec<Step> {
    use super::quick::{self, Detail};
    let sized = |s: char, ids: &[&str]| ids.iter().map(|i| format!("{i}:{s}")).collect::<Vec<_>>();
    const A: [&str; 5] = ["cpu", "memory", "disk", "network", "limits"];
    const B: [&str; 5] = ["weather", "timer", "event", "todo", "in-use"];
    let mut v = vec![step_(&[], || {
        look(|_| {})();
        super::extras::shot();
        with_app(|a| {
            a.quick.media = Some(crate::sys::media::Now { title: "Evening song".into(), artist: "Studio".into(), playing: true, at: Some((74.0, 212.0)) });
            a.taskbar.volume = Some(crate::sys::audio::Volume { level: 0.62, muted: false });
            a.taskbar.brightness = Some(70);
        });
        super::extras::shot_code();
    })];
    for s in ['s', 'm', 'l'] {
        for style in ["bar", "islands"] {
            v.push(step_(&[(Win::Top, &format!("extras-{style}-{s}")), (Win::Island, &format!("extras-{style}-{s}-island"))], look(move |c| {
                c.bar_style = style.into();
                (c.left, c.center, c.right) = (list(&A), list(&["island"]), list(&B));
                c.item_sizes = [sized(s, &A), sized(s, &B)].concat();
            })));
        }
    }
    v.push(step_(&[(Win::Top, "extras-controls-l")], look(move |c| {
        c.bar_style = "bar".into();
        (c.left, c.center, c.right) = (list(&["media", "wifi", "bluetooth"]), vec![], list(&["volume", "brightness", "battery", "clock"]));
        c.item_sizes = sized('l', &["media", "wifi", "bluetooth", "volume", "brightness", "battery", "clock"]);
    })));
    v.push(step_(&[(Win::Dock, "extras-dock")], look(|c| {
        (c.dock_left, c.dock_right) = (list(&["weather", "cpu", "memory"]), list(&["timer", "limits", "todo", "clock"]));
        c.item_sizes = vec!["weather:l".into(), "limits:l".into()];
    })));
    v.push(step_(&[(Win::Dock, "extras-dock-left")], look(|c| {
        c.dock_edge = config::Edge::Left;
        (c.dock_left, c.dock_right) = (list(&["weather", "cpu", "memory"]), list(&["timer", "limits", "todo", "clock"]));
    })));
    v.push(step_(&[], || {
        look(|c| c.controls = list(&["weather:xl", "timer:xl", "cpu:l", "memory:l", "|", "todo:xl", "event:xl", "brightness:l", "|", "limits:xl", "media:xl", "network:l", "disk:l", "|", "cpu:s", "memory:s", "disk:s", "network:s", "weather:m", "timer:m", "todo:m", "event:m", "limits:l", "weather:l", "event:l"]))();
        quick::toggle();
    }));
    for p in 0..4 {
        v.push(step_(&[(Win::Quick, &format!("extras-control-{}", p + 1))], move || quick::shot(None, "", p)));
    }
    for (d, n) in [(Detail::Screens, "screens"), (Detail::Load, "load"), (Detail::Weather, "weather"), (Detail::Timer, "timer"), (Detail::Todo, "todo"), (Detail::Limits, "limits")] {
        v.push(step_(&[(Win::Quick, &format!("extras-page-{n}"))], move || quick::shot(Some(d), "", 0)));
    }
    v.push(step_(&[], || {
        quick::close(false);
        super::calendar::open();
    }));
    v.push(step_(&[(Win::Calendar, "extras-calendar")], || {}));
    v.push(step_(&[], || {
        super::calendar::close();
        super::capture::shot(false);
    }));
    v.push(step_(&[(Win::Capture, "extras-screenshot-card")], || {}));
    v.push(step_(&[], || super::capture::shot(true)));
    v.push(step_(&[(Win::CaptureEdit, "extras-screenshot-edit")], || {}));
    v.push(step_(&[], super::capture::close_edit));
    v
}

/// The control centre: pages, sizes, and the page behind each control (with made-up networks and devices).
fn control_steps() -> Vec<Step> {
    use super::quick::{self, Detail};
    let mut v = vec![
        step_(&[], || {
            look(|c| c.controls = Config::default().controls)();
            quick::toggle();
        }),
        step_(&[(Win::Quick, "control-page-1")], || quick::shot(None, "", 0)),
        step_(&[(Win::Quick, "control-page-2")], || quick::shot(None, "", 1)),
        step_(&[(Win::Quick, "control-page-2-round")], || {
            look(|c| {
                c.controls = vec!["battery".into(), "battery:s".into(), "mixer".into(), "lock".into()];
                c.corners = "round".into();
            })();
            quick::shot(None, "", 0);
        }),
        step_(&[], look(|c| c.controls = Config::default().controls)),
        step_(&[(Win::Quick, "control-wifi")], || quick::shot(Some(Detail::Wifi), "", 0)),
        step_(&[(Win::Quick, "control-wifi-password")], || quick::shot(Some(Detail::Wifi), "Harbour 5G", 0)),
        step_(&[(Win::Quick, "control-wifi-known")], || quick::shot(Some(Detail::Wifi), "Studio", 0)),
        step_(&[(Win::Quick, "control-bluetooth")], || quick::shot(Some(Detail::Bluetooth), "Speaker", 0)),
        step_(&[(Win::Quick, "control-sound")], || quick::shot(Some(Detail::Sound), "", 0)),
        step_(&[(Win::Quick, "control-project")], || quick::shot(Some(Detail::Project), "", 0)),
        step_(&[(Win::Quick, "control-keyboard")], || quick::shot(Some(Detail::Keyboard), "", 0)),
    ];
    v.extend([
        step_(&[(Win::Quick, "control-big")], || {
            look(|c| c.controls = list(&["wifi:xl", "bluetooth:m", "dnd:m", "volume:xl", "|", "media:xl", "brightness:m", "power:m", "mixer:xl"]))();
            quick::shot(None, "", 0);
        }),
        step_(&[(Win::Quick, "control-big-2")], || quick::shot(None, "", 1)),
        step_(&[(Win::Quick, "control-edit")], || {
            look(|c| c.controls = Config::default().controls)();
            quick::shot(None, "", 0);
            quick::edit_controls();
        }),
        step_(&[], || {
            quick::close(false);
            look(|_| {})();
        }),
    ]);
    v
}

/// What shows only while something goes on: looking for networks, empty bars an item is dragged to, the volume, the second
/// power panel.
fn hint_steps() -> Vec<Step> {
    use super::itemdrag::{self, Source, Target};
    use super::quick::{self, Detail};
    let empty = |bar: bool| {
        look(move |c| {
            (c.left, c.center, c.right) = (vec![], vec![], vec![]);
            (c.dock_left, c.dock_right, c.dock_far_left, c.dock_far_right) = (vec![], vec![], vec![], vec![]);
            c.bar_style = if bar { "bar".into() } else { "islands".into() };
        })
    };
    let drag = |z: usize| {
        move || {
            let s = super::gdi::screen();
            itemdrag::shot(Some(Source::Control("dark".into())), Target::Zone(z, 0), (s.right - 420, s.top + 20));
        }
    };
    let (bar, islands) = (empty(true), empty(false));
    let (d1, d2) = (drag(2), drag(2));
    vec![
        step_(&[], quick::toggle),
        step_(&[(Win::Quick, "wifi-scanning")], || {
            quick::shot(Some(Detail::Wifi), "Studio guest", 0);
            quick::shot_scanning(true);
        }),
        step_(&[(Win::Quick, "bluetooth-scanning")], || quick::shot(Some(Detail::Bluetooth), "Headphones", 0)),
        step_(&[], move || {
            quick::shot_scanning(false);
            quick::close(false);
            bar();
        }),
        step_(&[], d1),
        step_(&[(Win::SceneTop, "hints-bar")], || {}),
        step_(&[], move || islands()),
        step_(&[(Win::SceneTop, "hints-islands")], d2),
        step_(&[], || {
            itemdrag::shot(None, Target::None, (0, 0));
            look(|_| {})();
        }),
        step_(&[], || super::power_menu::toggle_at_start()),
        step_(&[(Win::Power, "power-session"), (Win::Scene, "power-scene")], super::power_menu::shot_session),
        step_(&[], super::power_menu::close),
        step_(&[(Win::Scene, "volume")], || super::popup::show(super::island::Show::Level(super::island::Level::Volume, Some(0.4)))),
    ]
}

/// The search palette's prefixes (not the clipboard or windows: those would show real ones).
fn search_steps() -> Vec<Step> {
    let mut v: Vec<Step> = [("help", "?"), ("commands", ">"), ("commands-dark", "> dark"), ("sum", "12.5*(4+1)"), ("calc", "=20% of 80"), ("settings", ",blue"), ("themes", "#"), ("add", "+ dentist tomorrow 15:00"), ("timer", "timer 25 tea"), ("web", "how tides work")]
        .into_iter()
        .map(|(n, t)| step_(&[(Win::Launcher, &format!("search-{n}"))], move || super::launcher::open_with(t)))
        .collect();
    v.push(step_(&[], super::launcher::close));
    v
}

/// The colour picker: its glass over a made-up picture, in the middle and in a corner, and the values of two colours.
fn picker_steps() -> Vec<Step> {
    use super::picker::{self, shot_dropper, shot_lens, shot_panel};
    const SOME: [u32; 5] = [0xb4340f, 0xf59e0b, 0xfdf6e3, 0x2dd4bf, 0x1c1c1e];
    vec![
        step_(&[], || shot_lens(false, 2, &[])),
        step_(&[(Win::Lens, "picker-glass")], || {}),
        step_(&[], || shot_lens(false, 0, &[0xb4340f])),
        step_(&[(Win::Lens, "picker-glass-far")], || {}),
        step_(&[], || shot_lens(false, 5, &SOME)),
        step_(&[(Win::Lens, "picker-glass-near")], || {}),
        step_(&[], || shot_panel(&SOME)),
        step_(&[(Win::Picker, "picker-several")], || {}),
        step_(&[], picker::close),
        step_(&[], shot_dropper),
        step_(&[(Win::Lens, "picker-pointer")], || {}),
        step_(&[], || {
            look(|c| c.picker_format = "oklch".into())();
            shot_lens(true, 2, &[]);
        }),
        step_(&[(Win::Lens, "picker-glass-corner")], || {}),
        step_(&[], || shot_panel(&[0x2dd4bf])),
        step_(&[(Win::Picker, "picker-values")], || {}),
        step_(&[], || shot_panel(&[0x1c1c1e])),
        step_(&[(Win::Picker, "picker-values-dark")], || {}),
        step_(&[], || {
            picker::close();
            look(|c| (c.background, c.foreground) = (0xf7f5f0, 0x1c1c1e))();
            shot_panel(&[0xfdf6e3]);
        }),
        step_(&[(Win::Picker, "picker-values-light")], || {}),
        step_(&[], || {
            picker::close();
            look(|_| {})();
            super::settings::open();
        }),
        step_(&[], || super::settings::shot("find:color picker", 0.0)),
        step_(&[(Win::Settings, "picker-settings")], || {}),
    ]
}

/// The shelf with files of this repository: offered to a drag, holding one and several, its panel, its menu, every edge.
fn shelf_steps() -> Vec<Step> {
    use super::shelf::{self, shot, shot_select};
    const ONE: [&str; 1] = [concat!(env!("CARGO_MANIFEST_DIR"), "\\media\\apps\\reading.png")];
    const SOME: [&str; 6] = [
        concat!(env!("CARGO_MANIFEST_DIR"), "\\README.md"),
        concat!(env!("CARGO_MANIFEST_DIR"), "\\Cargo.toml"),
        concat!(env!("CARGO_MANIFEST_DIR"), "\\docs"),
        concat!(env!("CARGO_MANIFEST_DIR"), "\\assets\\hull-256.png"),
        concat!(env!("CARGO_MANIFEST_DIR"), "\\media\\apps\\playing.png"),
        concat!(env!("CARGO_MANIFEST_DIR"), "\\media\\apps\\viewing.png"),
    ];
    let mut v = vec![
        step_(&[(Win::Dock, "shelf-none")], look(|_| {})),
        step_(&[(Win::Dock, "shelf-offered")], || shot(&[], true)),
        step_(&[], || shot(&ONE, false)),
        step_(&[(Win::Dock, "shelf-one")], || {}),
        step_(&[(Win::Dock, "shelf-offered-one")], || shot(&ONE, true)),
        step_(&[], || {
            shot(&SOME, false);
            shelf::open();
        }),
        step_(&[(Win::SceneBottom, "shelf-panel")], || {}),
        step_(&[(Win::Shelf, "shelf-selected")], shot_select),
        step_(&[(Win::Shelf, "shelf-empty")], || shot(&[], false)),
    ];
    for e in [config::Edge::Left, config::Edge::Right, config::Edge::Top] {
        v.push(step_(&[], move || {
            shelf::close();
            look(move |c| c.set_edge(true, e))();
            shot(&SOME, false);
        }));
        v.push(step_(&[(Win::Scene, &format!("shelf-{}", e.name()))], shelf::open));
    }
    v.push(step_(&[], || {
        shelf::close();
        look(|c| {
            c.dock_style = "bar".into();
            c.dock_align = "end".into();
        })();
    }));
    v.push(step_(&[(Win::Dock, "shelf-bar-end")], || {}));
    v.push(step_(&[(Win::Dock, "shelf-off")], look(|c| c.dock_shelf = "off".into())));
    v.push(step_(&[], super::settings::open));
    v.push(step_(&[], || super::settings::shot("find:shelf", 0.0)));
    v.push(step_(&[(Win::Settings, "shelf-settings")], || {}));
    v
}

/// The clipboard's panel with sample entries: what a text can be, a picture, a search, the question, then the same entries in
/// the search palette and in Settings.
fn clipboard_steps() -> Vec<Step> {
    use super::clipboard::{self, shot_choose, shot_search};
    let mut v = vec![step_(&[], clipboard::shot_open)];
    for (name, starts) in [("picture", ""), ("text", "Studio"), ("long", "1. A"), ("code", "fn "), ("link", "https"), ("colour", "#7c")] {
        v.push(step_(&[], move || shot_choose(starts, false)));
        v.push(step_(&[(Win::Clip, &format!("clipboard-{name}"))], || {}));
    }
    v.push(step_(&[(Win::Clip, "clipboard-delete")], || shot_choose("https", true)));
    v.push(step_(&[], || shot_choose("https", false)));
    for (name, q) in [("search", "sample"), ("search-nothing", "zebra")] {
        v.push(step_(&[], move || shot_search(q)));
        v.push(step_(&[(Win::Clip, &format!("clipboard-{name}"))], || {}));
    }
    v.push(step_(&[], clipboard::close));
    for (name, q) in [("palette", ";"), ("palette-search", ";sample")] {
        v.push(step_(&[(Win::Launcher, &format!("clipboard-{name}"))], move || super::launcher::open_with(q)));
    }
    v.push(step_(&[], || {
        super::launcher::close();
        super::settings::open();
    }));
    v.push(step_(&[], || super::settings::shot("system", 500.0)));
    v.push(step_(&[(Win::Settings, "clipboard-settings")], || {}));
    v
}

/// Notifications with their apps' own icons: the card in the corner, then the panel.
fn notes_steps() -> Vec<Step> {
    let notes = || -> Vec<super::notif::Item> {
        [
            ("Microsoft.ScreenSketch_8wekyb3d8bbwe!App", "Snipping Tool", "Screenshot copied to clipboard", "Automatically saved to screenshots folder."),
            ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Calculator", "A sample notification", "With a body too long for the one line there is for it, so that it has to end early."),
            ("", "Mail", "Build passed", "From an app without an icon."),
            // Parts of Windows: a logo in colours, a white and a black symbol, one in a resource index, none at all.
            ("Windows.Defender.SecurityCenter", "Windows Security", "A sample notification", "A logo in colours."),
            ("Windows.SystemToast.BthQuickPair", "Bluetooth", "A sample notification", "A white symbol."),
            ("Windows.SystemToast.BackgroundAccess", "Background access", "A sample notification", "A black symbol."),
            ("Windows.SystemToast.WiFiNetworkManager", "Wi-Fi", "A sample notification", "A symbol in a resource index."),
            ("Windows.SystemToast.Usb.Notification", "USB", "A sample notification", "Hull's own icon."),
            ("Windows.SystemToast.HelloFace", "Windows Hello", "A sample notification", "Hull's own icon."),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (id, app, title, body))| super::notif::Item {
            id: 9000 + i as u32,
            app: app.into(),
            title: title.into(),
            body: body.into(),
            logo: crate::sys::notify::logo_by_id(id),
            app_id: id.into(),
            ..Default::default()
        })
        .collect()
    };
    vec![
        step_(&[(Win::SceneBottom, "notes-card")], move || {
            super::notif::SAMPLES.store(true, std::sync::atomic::Ordering::SeqCst);
            look(|c| c.note_pos = "bottom-right".into())();
            super::island::note(notes().remove(0));
            super::popup::hold();
        }),
        step_(&[(Win::Notif, "notes-panel")], move || {
            super::popup::clear();
            with_app(|a| a.notif.items = notes()[..3].to_vec());
            super::notif::toggle_panel();
        }),
        step_(&[(Win::Notif, "notes-panel-windows")], move || {
            super::notif::close(false);
            with_app(|a| a.notif.items = notes()[3..].to_vec());
            super::notif::toggle_panel();
        }),
        step_(&[(Win::Notif, "notes-panel-windows-light")], move || {
            super::notif::close(false);
            look(|c| (c.background, c.foreground) = (0xf4f4f5, 0x18181b))();
            super::notif::toggle_panel();
        }),
    ]
}

/// What tells the keys and what is worked with them: a tip, the control centre with the keyboard on it, the start button's
/// menu, the card for a new user.
fn key_steps() -> Vec<Step> {
    use super::{power_menu, quick, tips, welcome};
    let press = |keys: &'static [usize]| {
        move || {
            let q = with_app(|a| a.quick.hwnd).unwrap_or_default();
            for k in keys {
                unsafe {
                    let _ = SendMessageW(q, WM_KEYDOWN, Some(windows::Win32::Foundation::WPARAM(*k)), None);
                }
            }
        }
    };
    vec![
        step_(&[(Win::Dock, "keys-dock"), (Win::Top, "keys-bar")], look(|_| {})),
        step_(&[(Win::Tip, "keys-tip")], || tips::shot("Search", "search")),
        step_(&[(Win::Tip, "keys-tip-lines")], || tips::shot("Studio\nInternet access", "")),
        step_(&[], quick::toggle),
        step_(&[], || quick::shot(None, "", 0)),
        // Tab, Tab.
        step_(&[(Win::Quick, "keys-control")], press(&[0x09, 0x09])),
        // Down three times.
        step_(&[(Win::Quick, "keys-control-down")], press(&[0x28, 0x28, 0x28])),
        step_(&[], || quick::shot(Some(quick::Detail::Wifi), "", 0)),
        step_(&[(Win::Quick, "keys-wifi")], press(&[0x24, 0x28])),
        step_(&[(Win::Quick, "keys-wifi-back")], press(&[0x1B])),
        step_(&[(Win::Power, "keys-start-menu"), (Win::Scene, "keys-start-menu-scene")], || {
            quick::close(false);
            power_menu::toggle_at_start();
        }),
        step_(&[], power_menu::close),
        step_(&[(Win::Welcome, "keys-welcome")], || welcome::open(vec!["a.exe".into(), "b.exe".into(), "c.exe".into()])),
        step_(&[(Win::Welcome, "keys-welcome-nothing-pinned")], || welcome::open(vec![])),
    ]
}

/// Every theme: its card and the rest of the page, the dock and bar, the control centre, the search.
fn theme_steps() -> Vec<Step> {
    let mut v = Vec::new();
    for l in &super::looks::LOOKS {
        let set = look(move |c| {
            c.controls = Config::default().controls;
            super::looks::apply(c, l);
        });
        v.push(step_(&[], move || {
            super::quick::close(false);
            set();
            super::settings::open();
            super::settings::shot("look", 0.0);
        }));
        v.push(step_(&[(Win::Settings, &format!("theme-{}-settings", l.id)), (Win::Scene, &format!("theme-{}-screen", l.id))], || {
            super::quick::toggle();
            super::quick::shot(None, "", 0);
        }));
    }
    v.push(step_(&[], || {
        super::quick::close(false);
        super::settings::close();
        look(|_| {})();
    }));
    v
}

/// One step per timer tick: save what the last step set up, then set up the next one.
pub fn step() {
    static STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // A setup can pump messages, and so this timer: one step at a time.
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _done = Done;
    let n = STEP.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let Some(out) = dir() else { return };
    let _ = std::fs::create_dir_all(&out);
    if n == 0 {
        BASE.with(|b| *b.borrow_mut() = base());
        let part = std::env::args().skip_while(|a| a != "--shots").nth(2).unwrap_or_default();
        STEPS.with(|s| {
            *s.borrow_mut() = match part.as_str() {
                "layout" => layout_steps(),
                "control" => control_steps(),
                "extras" => extra_steps(),
                "battery" => battery_steps(),
                "round" => hint_steps(),
                "search" => search_steps(),
                "clipboard" => clipboard_steps(),
                "shelf" => shelf_steps(),
                "picker" => picker_steps(),
                "settings" => settings_steps(),
                "themes" => theme_steps(),
                // Nothing but the dock and the bar, as the settings have them, for measuring.
                "rest" => (0..12).map(|_| step_(&[], || {})).collect(),
                "apps" => vec![
                    step_(&[(Win::Dock, "apps-dots")], || super::taskbar::shot_badges(&[(0, 3), (1, 12)])),
                    step_(&[(Win::Peek, "apps-preview")], super::peek::shot_open),
                    step_(&[(Win::Menu, "apps-menu")], || {
                        super::peek::close();
                        super::taskbar::shot_windows_menu();
                    }),
                    step_(&[], super::menu::close),
                ],
                "notes" => notes_steps(),
                "keys" => key_steps(),
                "view" => vec![step_(&[(Win::Overview, "task-view")], super::overview::open), step_(&[], super::overview::close)],
                "use-clipboard" => vec![step_(&[], super::clipboard::try_out), step_(&[], || {})],
                "use-settings" => vec![step_(&[], || {
                    let bad = super::settings::try_out();
                    println!("settings tried out: {}", if bad.is_empty() { "everything does what it should".into() } else { bad.join("\n  ") });
                })],
                _ => steps(),
            }
        });
    }
    let w = with_app(|a| (a.taskbar.hwnd, a.topbar.hwnd, a.island.hwnd, a.launcher.hwnd, a.quick.hwnd, a.notif.panel, a.snap.hwnd, a.switcher.hwnd, a.settings.hwnd));
    let Some((tb, top, island, launcher, quick, notif, snap, switcher, settings)) = w else { return };
    let total = STEPS.with(|s| s.borrow().len());
    if n > 0 {
        let saves = STEPS.with(|s| s.borrow().get(n - 1).map(|st| st.save.clone())).unwrap_or_default();
        for (win, name) in saves {
            let h = match win {
                Win::Dock => tb,
                Win::Top => top,
                Win::Island => island,
                Win::Launcher => launcher,
                Win::Quick => quick,
                Win::Notif => notif,
                Win::Snap => snap,
                Win::Switcher => switcher,
                Win::Settings => settings,
                Win::Power => with_app(|a| a.power.hwnd).unwrap_or_default(),
                Win::Overview => with_app(|a| a.overview.hwnd).unwrap_or_default(),
                Win::Clip => with_app(|a| a.clip.hwnd).unwrap_or_default(),
                Win::Shelf => with_app(|a| a.shelf.hwnd).unwrap_or_default(),
                Win::Lens => super::picker::windows().unwrap_or_default().1,
                Win::Picker => super::picker::windows().unwrap_or_default().2,
                Win::Calendar => with_app(|a| a.calendar.hwnd).unwrap_or_default(),
                Win::Peek => with_app(|a| a.peek.hwnd).unwrap_or_default(),
                Win::Menu => with_app(|a| a.menu.hwnd).unwrap_or_default(),
                Win::Tip => with_app(|a| a.tips.hwnd).unwrap_or_default(),
                Win::Capture => super::capture::shot_window(false),
                Win::CaptureEdit => super::capture::shot_window(true),
                Win::Welcome => with_app(|a| a.welcome.hwnd).unwrap_or_default(),
                Win::SceneTop | Win::SceneBottom | Win::Scene => {
                    let wins = with_app(|a| vec![a.taskbar.hwnd, a.peek.hwnd, a.topbar.hwnd, a.island.hwnd, a.osd.hwnd, a.toast.hwnd, a.menu.hwnd, a.notif.panel, a.calendar.hwnd, a.quick.hwnd, a.topbar.flyout_hwnd(), a.ghost.hwnd, a.power.hwnd, a.shelf.hwnd]).unwrap_or_default();
                    save_scene(&wins, win, &out, &name);
                    continue;
                }
            };
            save(h, &out, &name);
        }
    }
    if n < total {
        // Run the setup outside the borrow: it can draw, which can come back here.
        let setup = STEPS.with(|s| s.borrow_mut().get_mut(n).map(|st| std::mem::replace(&mut st.setup, Box::new(|| {}))));
        if let Some(f) = setup {
            f();
        }
    } else {
        unsafe {
            let _ = PostMessageW(Some(tb), WM_CLOSE, Default::default(), Default::default());
        }
    }
}

/// A layered window's last picture, over the Studio stage colour (BMP has no alpha that viewers agree on).
fn save_layered(hwnd: HWND, dir: &std::path::Path, name: &str) -> bool {
    let Some((mut px, w, h)) = super::draw::last_picture(hwnd) else { return false };
    let bg = [0x0b_u8, 0x09, 0x09];
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        for i in 0..3 {
            p[i] = (p[i] as u32 + bg[i] as u32 * (255 - a) / 255).min(255) as u8;
        }
        p[3] = 255;
    }
    write_bmp(dir, name, &px, w, h);
    crate::log!("shots: saved {name} ({w}x{h}, from Hull's own picture)");
    true
}

/// Hull's windows at their places on the screen over a plain backdrop: the top or bottom of it, or all.
fn save_scene(wins: &[HWND], part: Win, dir: &std::path::Path, name: &str) {
    let s = super::gdi::screen();
    let h = match part {
        Win::SceneTop => 300,
        Win::SceneBottom => 760,
        _ => s.bottom - s.top,
    };
    let w = s.right - s.left;
    let y0 = if matches!(part, Win::SceneBottom) { s.bottom - h } else { s.top };
    let mut px = vec![0u8; (w * h * 4) as usize];
    // The made-up wallpaper, as Windows would fill the screen with it: the glass of the panels shows the same one.
    let back = crate::sys::wallpaper::sample();
    let (bw, bh) = (back.w as f32, back.h as f32);
    let k = (w as f32 / bw).max((s.bottom - s.top) as f32 / bh);
    let (left, top) = ((w as f32 - bw * k) / 2.0, ((s.bottom - s.top) as f32 - bh * k) / 2.0);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let at = |v: f32, most: f32| v.clamp(0.0, most - 1.0);
            let (u, v) = (at((x as f32 - left) / k - 0.5, bw), at(((y + y0 - s.top) as f32 - top) / k - 0.5, bh));
            let (fx, fy) = (u.fract(), v.fract());
            for c in 0..3 {
                let p = |dx: u32, dy: u32| back.px[(((v as u32 + dy).min(back.h - 1) * back.w + (u as u32 + dx).min(back.w - 1)) * 4) as usize + c] as f32;
                px[i + c] = ((p(0, 0) * (1.0 - fx) + p(1, 0) * fx) * (1.0 - fy) + (p(0, 1) * (1.0 - fx) + p(1, 1) * fx) * fy) as u8;
            }
            px[i + 3] = 255;
        }
    }
    for &hwnd in wins {
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let Some((src, sw, sh)) = super::draw::last_picture(hwnd) else { continue };
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &mut rc);
        }
        for yy in 0..sh {
            let dy = rc.top + yy - y0;
            if dy < 0 || dy >= h {
                continue;
            }
            for xx in 0..sw {
                let dx = rc.left + xx - s.left;
                if dx < 0 || dx >= w {
                    continue;
                }
                let si = ((yy * sw + xx) * 4) as usize;
                let di = ((dy * w + dx) * 4) as usize;
                let a = src[si + 3] as u32;
                for k in 0..3 {
                    px[di + k] = (src[si + k] as u32 + px[di + k] as u32 * (255 - a) / 255).min(255) as u8;
                }
            }
        }
    }
    write_bmp(dir, name, &px, w, h);
    crate::log!("shots: saved {name} (scene)");
}

fn write_bmp(dir: &std::path::Path, name: &str, px: &[u8], w: i32, h: i32) {
    let mut f = Vec::with_capacity(54 + px.len());
    f.extend_from_slice(b"BM");
    f.extend_from_slice(&(54 + px.len() as u32).to_le_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&54u32.to_le_bytes());
    f.extend_from_slice(&40u32.to_le_bytes());
    f.extend_from_slice(&w.to_le_bytes());
    f.extend_from_slice(&(-h).to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&32u16.to_le_bytes());
    f.extend_from_slice(&[0; 24]);
    f.extend_from_slice(px);
    let _ = std::fs::write(dir.join(format!("{name}.bmp")), f);
}

fn save(hwnd: HWND, dir: &std::path::Path, name: &str) {
    if save_layered(hwnd, dir, name) {
        return;
    }
    unsafe {
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 {
            crate::log!("shots: {name}: window has no size");
            return;
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(2)).as_bool();
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        // Windows with child controls can come back black from PrintWindow: then copy the window's area of the screen (it
        // is topmost and visible, so that area is the window itself).
        let from_screen = px.chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0);
        if from_screen {
            let _ = BitBlt(mem, 0, 0, w, h, Some(screen), rc.left, rc.top, SRCCOPY);
            GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        }
        // GDI leaves alpha undefined; themed controls set it on some pixels, which makes viewers treat the picture as
        // mostly transparent. Opaque throughout.
        for p in px.chunks_mut(4) {
            p[3] = 255;
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        write_bmp(dir, name, &px, w, h);
        let path = dir.join(format!("{name}.bmp"));
        crate::log!("shots: saved {} ({w}x{h}, PrintWindow ok: {ok}, from screen: {from_screen})", path.display());
    }
}

fn gdi_rect(h: windows::Win32::Foundation::HWND) -> windows::Win32::Foundation::RECT {
    super::gdi::window_rect(h)
}
