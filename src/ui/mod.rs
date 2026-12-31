//! Hull's windows, in the Studio design: Direct2D into per-pixel-alpha windows (`draw`), with motion (`anim`). One UI thread
//! owns every window, the shell hook and the keyboard hook. Slow work runs on worker threads and hands results back through a
//! mailbox plus a posted message.
//!
//! | window | module | opened by |
//! |---|---|---|
//! | top bar (top edge): desktops, app in front, tray, status | `topbar` | always |
//! | island (top centre): clock, what goes on | `island` | always |
//! | dock (bottom edge) | `taskbar` | always |
//! | shelf: dragged files that wait | `shelf` | its tile on the dock |
//! | colour picker | `picker` | Win+Shift+C |
//! | search palette | `launcher` | dock's search button, Win tap, Win+S |
//! | Alt+Tab switcher | `switcher` | Alt+Tab (keyboard layer) |
//! | control centre | `quick` | status cluster, Win+A |
//! | notifications panel | `notif` | bell, the island, Win+N |
//! | Hull settings | `settings` | Win+Ctrl+I |
//! | welcome | `welcome` | the first start, "Show the welcome" |
//! | snap layouts | `snap_picker` | Win+Z |
//! | wallpaper | `backdrop` | Shell mode only: beside Explorer the desktop is Windows' own |

pub mod anim;
pub mod autohide;
pub mod backdrop;
pub mod calc;
pub mod calendar;
pub mod capture;
pub mod clipboard;
pub mod ghost;
pub mod grab;
pub mod glass;
pub mod itemdrag;
pub mod item_menu;
pub mod codes;
pub mod commands;
pub mod config;
pub mod draw;
pub mod extras;
pub mod film;
pub mod focus;
pub mod gdi;
pub mod island;
pub mod launcher;
pub mod line;
pub mod notif;
pub mod drop;
pub mod icons;
pub mod idle;
pub mod opening;
pub mod overview;
pub mod peek;
pub mod looks;
pub mod menu;
pub mod pins;
pub mod popup;
pub mod screens;
pub mod power_menu;
pub mod trayhold;
pub mod traysync;
pub mod warm;
pub mod welcome;
pub mod quick;
pub mod remote;
pub mod quick_view;
pub mod settings;
pub mod shelf;
pub mod picker;
pub mod shots;
pub mod snap_picker;
pub mod start;
pub mod switcher;
pub mod taskbar;
pub mod tips;
pub mod topbar;
pub mod update;
pub mod update_card;

use std::cell::RefCell;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::sys::{self, mode::Mode};

pub const WM_HULL_TRAY: u32 = WM_APP + 1;
pub const WM_HULL_KEY: u32 = WM_APP + 2;
pub const WM_HULL_MAILBOX: u32 = WM_APP + 3;
pub const WM_HULL_APPBAR: u32 = WM_APP + 4;
pub const WM_HULL_VOLUME: u32 = WM_APP + 5;
pub const WM_HULL_BRIGHTNESS: u32 = WM_APP + 6;
/// Windows uses another output for sound.
pub const WM_HULL_OUTPUT: u32 = WM_APP + 9;
/// A layered window should draw again (see `gdi::invalidate`).
pub const WM_HULL_REDRAW: u32 = WM_APP + 7;
/// The screen is ready for the next frame (see `anim`).
pub const WM_HULL_FRAME: u32 = WM_APP + 8;

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub hide_taskbar: bool,
    pub tray_host: bool,
    pub alt_tab: bool,
    pub win_keys: bool,
    pub keys_dry_run: bool,
    pub osd: bool,
    pub banners: bool,
    /// Do not start the sign-in programs in Shell mode (self-tests).
    pub no_startup: bool,
    /// Snap windows dropped at a screen edge (always on in Shell mode; beside Explorer, Windows does it).
    pub edge_snap: bool,
    pub quit_after: Option<u32>,
    /// Read the look from the settings file (the real app). Self-tests leave it off and get the defaults.
    pub use_config: bool,
    /// Open the Settings window once started (`hull settings`).
    pub open_settings: bool,
    /// Sample notifications in the panel (self-test).
    pub sample_notes: usize,
}

impl Options {
    pub fn from_args(args: &[String]) -> Self {
        let has = |f: &str| args.iter().any(|a| a == f);
        let all = has("--all");
        // No take-over options given: what the settings file says.
        let given = ["--all", "--hide-taskbar", "--tray-host", "--alt-tab", "--win-keys", "--osd", "--banners"].iter().any(|f| has(f));
        if !given {
            let mut c = config::read_file();
            if has("--shots") {
                // Pictures only: the Hull that is running keeps the shell.
                (c.take_alt_tab, c.take_win_keys, c.take_osd, c.take_banners) = (false, false, false, false);
            }
            let take = c.takeover && !has("--shots");
            return Options {
                hide_taskbar: take,
                tray_host: take,
                alt_tab: c.takeover && c.take_alt_tab,
                win_keys: c.takeover && c.take_win_keys,
                keys_dry_run: has("--keys-dry-run"),
                osd: c.takeover && c.take_osd,
                banners: c.takeover && c.take_banners,
                edge_snap: has("--edge-snap"),
                no_startup: has("--no-startup"),
                quit_after: args.iter().position(|a| a == "--for").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()),
                use_config: true,
                open_settings: false,
                sample_notes: 0,
            };
        }
        Options {
            hide_taskbar: all || has("--hide-taskbar"),
            tray_host: all || has("--tray-host"),
            alt_tab: all || has("--alt-tab"),
            win_keys: all || has("--win-keys"),
            keys_dry_run: has("--keys-dry-run"),
            osd: all || has("--osd"),
            banners: all || has("--banners"),
            edge_snap: has("--edge-snap"),
            no_startup: has("--no-startup"),
            quit_after: args.iter().position(|a| a == "--for").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()),
            use_config: true,
            open_settings: false,
            sample_notes: 0,
        }
    }
}

/// Everything the UI thread knows. Borrowed briefly by each window procedure, never across a call that could send a
/// message to one of our own windows (those re-enter a window procedure on the same thread).
pub struct App {
    pub opts: Options,
    pub mode: Mode,
    pub taskbar: taskbar::Taskbar,
    pub topbar: topbar::Topbar,
    pub island: island::Island,
    pub launcher: launcher::Launcher,
    pub switcher: switcher::Switcher,
    pub quick: quick::Quick,
    pub notif: notif::Notif,
    pub snap: snap_picker::SnapPicker,
    pub overview: overview::Overview,
    pub osd: popup::Popup,
    pub peek: peek::Peek,
    pub toast: popup::Popup,
    pub power: power_menu::PowerMenu,
    pub menu: menu::Menu,
    pub clip: clipboard::Clip,
    pub capture: capture::Capture,
    pub calendar: calendar::Calendar,
    pub shelf: shelf::Shelf,
    pub picker: picker::Picker,
    pub ghost: ghost::Ghost,
    pub tips: tips::Tips,
    pub welcome: welcome::Welcome,
    pub update: update_card::UpdateCard,
    /// Most recently activated windows first (from the shell hook).
    pub settings: settings::Settings,
    pub dock_reveal: autohide::Reveal,
    pub bar_reveal: autohide::Reveal,
    /// What the items beside Hull's own tell.
    pub extras: extras::Extras,
    pub keep_awake: bool,
    pub mru: Vec<HWND>,
    /// Windows Show Desktop minimized, to restore them on the second press.
    pub shown_desktop: Vec<HWND>,
    pub index: Vec<sys::apps::Entry>,
    /// The names of the user's files, one list for each folder they are in.
    pub files: Vec<std::sync::Arc<sys::find::Files>>,
}

thread_local! {
    pub static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state, or returns `None` when it is already borrowed (a re-entered window procedure).
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| {
        let mut b = a.try_borrow_mut().ok()?;
        let r = b.as_mut().map(f);
        anim::thaw();
        r
    })
}

/// Results from worker threads, picked up on the UI thread when `WM_HULL_MAILBOX` arrives.
pub enum Mail {
    Index(sys::index::News),
    Quick(quick::Snapshot),
    Toasts(Vec<sys::notify::Toast>),
    Access(sys::notify::Access),
    Media(Option<sys::media::Now>),
    MediaArt(String, Option<std::sync::Arc<sys::image::Image>>),
    Power(Option<sys::power::Mode>),
    StartImage(String, Option<std::sync::Arc<sys::image::Image>>),
    Log(String),
    /// Something to do on the UI thread.
    Call(Box<dyn FnOnce() + Send>),
}

pub static MAILBOX: Mutex<Vec<Mail>> = Mutex::new(Vec::new());
static TASKBAR_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn post_mail(m: Mail) {
    if let Ok(mut q) = MAILBOX.lock() {
        q.push(m);
    }
    let h = HWND(TASKBAR_HWND.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_HULL_MAILBOX, WPARAM(0), LPARAM(0));
    }
}

/// Runs `f` on the UI thread, soon (from a worker).
pub fn ui_call(f: impl FnOnce() + Send + 'static) {
    post_mail(Mail::Call(Box::new(f)));
}

/// Runs a closure on a worker thread with COM (MTA) ready.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || crate::util::with_mta(f));
}

pub fn run(opts: Options) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if opts.use_config {
        config::load();
    }
    film::prepare();
    let mode = sys::mode::detect();
    crate::log!("starting in {:?} mode (shell window: {}) with {:?}", mode, sys::mode::shell_owner(), opts);
    install_ctrl_c();

    let shell = mode == Mode::Shell;
    // Explorer's taskbar goes first, before Hull's windows are made: at sign-in it would show all the while. The guard is
    // there already and gives it back when Hull dies, `mind_start` when Hull hangs.
    let hide = opts.hide_taskbar && !shell;
    if hide {
        sys::appbar::hide_explorer_taskbar();
        mind_start();
    }
    let tb = taskbar::Taskbar::create(shell);
    TASKBAR_HWND.store(tb.hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
    let tb_hwnd = tb.hwnd;
    let app = App {
        opts: opts.clone(),
        mode,
        taskbar: tb,
        topbar: topbar::Topbar::create(),
        island: island::Island::create(),
        launcher: launcher::Launcher::create(),
        switcher: switcher::Switcher::create(),
        quick: quick::Quick::create(),
        notif: notif::Notif::create(),
        snap: snap_picker::SnapPicker::create(),
        overview: overview::Overview::create(),
        osd: popup::Popup::create(popup::Kind::Osd),
        peek: peek::Peek::create(),
        toast: popup::Popup::create(popup::Kind::Toast),
        power: power_menu::PowerMenu::create(),
        menu: menu::Menu::create(),
        clip: clipboard::Clip::create(),
        capture: capture::Capture::create(),
        calendar: calendar::Calendar::create(),
        shelf: shelf::Shelf::create(),
        picker: picker::Picker::create(),
        ghost: ghost::Ghost::create(),
        tips: tips::Tips::create(),
        welcome: welcome::Welcome::create(),
        update: update_card::UpdateCard::create(),
        settings: settings::Settings::create(),
        dock_reveal: autohide::Reveal::new(),
        bar_reveal: autohide::Reveal::new(),
        extras: Default::default(),
        keep_awake: false,
        mru: Vec::new(),
        shown_desktop: Vec::new(),
        index: Vec::new(),
        files: Vec::new(),
    };
    let top_hwnd = app.topbar.hwnd;
    APP.with(|a| *a.borrow_mut() = Some(app));
    anim::init(tb_hwnd);
    crate::log!("windows made");

    apply_config(&config::get(), true);
    if !shell {
        topbar::first_look(top_hwnd);
        taskbar::first_look(tb_hwnd);
        crate::log!("bars drawn");
    }
    topbar::start(top_hwnd);
    taskbar::start(tb_hwnd);
    // A dock and bar on the other screens too, when asked.
    screens::sync();
    island::start();
    quick::screens_changed();
    crate::log!("bars placed");
    if opts.open_settings {
        settings::open();
    }
    if opts.sample_notes > 0 {
        notif::load_samples(opts.sample_notes);
    }

    // Shell mode: the calls only a real shell makes.
    if shell {
        sys::mode::become_shell(backdrop::create(), tb_hwnd);
        sys::mode::hide_minimized_bars();
        // Filming happens on a desktop of its own, where Hull looks like the shell of a new sign-in.
        if !opts.no_startup && !film::on() {
            run_startup_once();
        }
    }
    if hide {
        started();
        // What else Windows' shell shows beside Explorer: its notification banners and snap bar.
        sys::shell_hide::start(opts.banners);
    }
    if opts.tray_host || shell {
        sys::tray::set_rect_of(topbar::tray_rect);
        if let Err(e) = sys::tray::start(tb_hwnd, WM_HULL_TRAY, !shell) {
            crate::log!("tray host failed: {e}");
        }
        // Once the programs that listen have sent theirs.
        traysync::look(std::time::Duration::from_millis(2500));
    }
    let media_keys = opts.osd && (opts.hide_taskbar || shell);
    // Hull shows volume and brightness itself: Windows' own pop-up stays minimized.
    if media_keys {
        sys::shell_hide::hide_osd(true);
    }
    if opts.alt_tab || opts.win_keys || opts.keys_dry_run || media_keys {
        let cfg = sys::keys::Config { alt_tab: opts.alt_tab || opts.keys_dry_run, win_keys: opts.win_keys || opts.keys_dry_run, media_keys };
        if let Err(e) = sys::keys::install(tb_hwnd, WM_HULL_KEY, cfg, opts.keys_dry_run) {
            crate::log!("keyboard layer failed: {e}");
        }
        if opts.win_keys {
            start::watch();
        }
    }
    let _drag_hook = (opts.edge_snap || shell || opts.hide_taskbar).then(|| install_drag_hook(opts.edge_snap || shell));
    // Volume and brightness changes always reach the taskbar (its status text), and the OSD when asked for.
    follow_sound();
    let tbh = tb_hwnd.0 as isize;
    sys::brightness::follow(move |b| unsafe {
        let _ = PostMessageW(Some(HWND(tbh as *mut _)), WM_HULL_BRIGHTNESS, WPARAM(b as usize), LPARAM(0));
    });

    idle::follow_screen(tb_hwnd);
    idle::follow_lock(tb_hwnd);
    // Clipboard history: Hull hears each copy, and Win+V is Hull's, while it is on. Saved entries are the real Hull's: a
    // self-test and a Hull started for pictures leave them alone.
    clipboard::start(clipboard::trying_out() || opts.use_config && opts.quit_after.is_none() && !std::env::args().any(|a| a == "--shots"));
    extras::start(opts.use_config && opts.quit_after.is_none() && !std::env::args().any(|a| a == "--shots"));
    shelf::start(opts.use_config && opts.quit_after.is_none() && !std::env::args().any(|a| a == "--shots"));
    let clip_on = hears_copies(&config::get());
    sys::clip::listen(tb_hwnd, clip_on);
    drop::register(tb_hwnd);
    if let Some(bar) = with_app(|a| a.topbar.hwnd) {
        drop::register_bar(bar);
    }

    // The search index and the notification watcher, off the UI thread.
    spawn("hull-index", || sys::index::follow(|n| post_mail(Mail::Index(n))));
    notif::start_watcher();
    follow_kept();
    // Pictures and films have made-up ones.
    if !film::on() && !std::env::args().any(|a| a == "--shots") {
        extras::follow_in_use();
    }

    if let Some(secs) = opts.quit_after {
        unsafe {
            let _ = SetTimer(Some(tb_hwnd), taskbar::TIMER_QUIT, secs * 1000, None);
        }
    }

    if std::env::args().any(|a| a == "--shots") {
        shots::begin(tb_hwnd);
    }
    // The command line asks the Hull that runs (not the ones started for pictures or a test).
    if opts.use_config && opts.quit_after.is_none() && !std::env::args().any(|a| a == "--shots") {
        crate::ipc::serve();
        update::start();
        sys::sign_in::start();
        spawn("hull-launcher", crate::cli::refresh_launcher);
    }
    crate::log!("ready");
    warm::start();
    welcome::start(&opts);
    install_open_settings_message();
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if launcher::pre_translate(&msg) {
                continue;
            }
            if msg.message != 0 && msg.message == open_settings_message() {
                settings::open();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    shutdown();
}

thread_local! {
    /// Which output is used now, and its volume events.
    static VOLUME: RefCell<(Option<String>, Option<sys::audio::Subscription>)> = const { RefCell::new((None, None)) };
}

/// How long Windows may be without a taskbar while Hull makes its own.
const START_MOST: std::time::Duration = std::time::Duration::from_secs(10);
/// Whether Hull's own bars are there. Held while Explorer's taskbar is given back, so the two never cross.
static STARTED: Mutex<bool> = Mutex::new(false);

/// Explorer's taskbar is hidden and Hull's bars are not there yet: should they not come soon, it is shown again.
fn mind_start() {
    std::thread::spawn(|| {
        std::thread::sleep(START_MOST);
        let there = STARTED.lock().unwrap_or_else(|e| e.into_inner());
        if !*there {
            crate::log!("starting takes long: Explorer's taskbar shown meanwhile");
            sys::appbar::show_explorer_taskbar();
        }
    });
}

/// Hull's bars are there: Explorer's taskbar is hidden, whatever happened to it meanwhile.
fn started() {
    *STARTED.lock().unwrap_or_else(|e| e.into_inner()) = true;
    if sys::appbar::is_hidden() { sys::appbar::keep_hidden() } else { sys::appbar::hide_explorer_taskbar() }
}

/// Hears which output is used, and its volume. Sound may not be ready as Hull starts at sign-in: called again until it is.
pub fn follow_sound() {
    thread_local! {
        static HEARD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if HEARD.get() {
        return;
    }
    let h = HWND(TASKBAR_HWND.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
    match sys::audio::follow_output(h, WM_HULL_OUTPUT) {
        Ok(()) => HEARD.set(true),
        Err(e) => crate::log!("changes of the output: {e}"),
    }
    follow_volume();
}

/// Follows the volume of the output that is used now (again, when another one was chosen or plugged in).
pub fn follow_volume() {
    let id = sys::mixer::default_output();
    // The same one is asked again where following it failed: its device was not ready.
    if VOLUME.with(|v| v.borrow().1.is_some() && v.borrow().0 == id) {
        return;
    }
    follow_volume_of(id);
}

/// Windows uses another output, or the one it used came back: its volume events start anew.
pub fn output_changed() {
    let id = sys::mixer::default_output();
    crate::log!("the output changed: {}", if id.is_some() { "following it" } else { "there is none" });
    follow_volume_of(id);
}

fn follow_volume_of(id: Option<String>) {
    let h = HWND(TASKBAR_HWND.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
    // The one before lets go first.
    drop(VOLUME.with(|v| v.take()));
    let sub = id.as_ref().and_then(|_| sys::audio::follow(h, WM_HULL_VOLUME).map_err(|e| crate::log!("volume events: {e}")).ok());
    let vol = id.as_ref().and_then(|_| sys::audio::get());
    VOLUME.with(|v| *v.borrow_mut() = (id, sub));
    with_app(|a| {
        a.taskbar.volume = vol;
        gdi::invalidate(a.quick.hwnd);
        gdi::invalidate(a.topbar.hwnd);
        gdi::invalidate(a.taskbar.hwnd);
    });
}

/// Everything Hull changed, undone: the keyboard hook, the tray (icons handed back), the appbar, Explorer's taskbar.
pub fn shutdown() {
    // Another program that does not answer must not keep Hull alive: after a while it ends anyway, and the guard undoes
    // whatever was left.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        crate::log!("stopping took too long: ended");
        crate::util::end_process(1);
    });
    sys::desktops::stop();
    sys::power::keep_awake(false);
    sys::clip_store::flush();
    sys::keys::uninstall();
    drop(VOLUME.with(|v| v.take()));
    sys::audio::unfollow_output();
    sys::tray::stop();
    // Every screen's dock and bar gives its strip back.
    let bars: Vec<HWND> = with_app(|a| a.taskbar.views.iter().map(|v| v.hwnd).chain(a.topbar.views.iter().map(|v| v.hwnd)).collect()).unwrap_or_default();
    for h in bars {
        sys::appbar::unregister(h);
    }
    if sys::appbar::owes_restore() {
        sys::appbar::show_explorer_taskbar();
    }
    // One that took nothing over (a self-test, pictures) may run beside the user's own Hull, whose these are.
    if with_app(|a| a.opts.hide_taskbar || a.opts.banners || a.mode == Mode::Shell).unwrap_or(true) {
        sys::shell_hide::stop();
        sys::touchpad::restore();
    }
    sys::shell_hide::hide_osd(false);
    // While Direct2D is still there: left to the end of the process, the windows' pictures went after Direct3D had begun to,
    // and Windows wrote down a crash (0xc000000d in ntdll) as Hull stopped.
    drop(APP.with(|a| a.take()));
    draw::stop();
    crate::log!("stopped; everything Hull changed was undone");
}

fn install_ctrl_c() {
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    unsafe extern "system" fn handler(_: u32) -> windows::core::BOOL {
        let h = HWND(TASKBAR_HWND.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(handler), true);
    }
}

/// Starts the sign-in programs once per Windows session (a marker file named after the boot time).
fn run_startup_once() {
    let boot = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000);
    let dir = std::env::temp_dir().join("hull");
    let _ = std::fs::create_dir_all(&dir);
    let marker = dir.join(format!("startup-{}", boot / 60));
    if marker.exists() {
        crate::log!("startup: already run in this session");
        return;
    }
    let _ = std::fs::write(&marker, b"");
    spawn("hull-startup", || match sys::startup::run() {
        Ok(n) => post_mail(Mail::Log(format!("startup: started {n} programs"))),
        Err(e) => post_mail(Mail::Log(format!("startup: {e}"))),
    });
}

/// Drag-to-edge snapping: a WinEvent hook for "a move or resize ended", out of context (Windows calls back on this thread).
static EDGE_SNAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Window drags: Hull's snap layouts near the top of the screen (beside Explorer, whose snap bar Hull turns off), and in
/// Shell mode (or with `--edge-snap`) the drop-at-an-edge snapping Explorer would otherwise do.
fn install_drag_hook(edge: bool) -> windows::Win32::UI::Accessibility::HWINEVENTHOOK {
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    EDGE_SNAP.store(edge, std::sync::atomic::Ordering::SeqCst);
    unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
        if id_object != OBJID_WINDOW.0 {
            return;
        }
        if event == EVENT_SYSTEM_MOVESIZESTART {
            snap_picker::drag_start(hwnd);
            return;
        }
        if event != EVENT_SYSTEM_MOVESIZEEND {
            return;
        }
        if snap_picker::drag_end(hwnd) {
            crate::log!("drag snap: placed in a layout zone");
            return;
        }
        if !EDGE_SNAP.load(std::sync::atomic::Ordering::SeqCst) || !sys::tasks::is_task(hwnd) {
            return;
        }
        let mut pt = windows::Win32::Foundation::POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        if let Some(edge) = sys::snap::on_move_end(hwnd, pt.x, pt.y) {
            crate::log!("edge snap: {:?}", edge);
        }
    }
    let h = unsafe {
        SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
    };
    crate::log!("window drags: {}", if h.is_invalid() { "hook failed" } else if edge { "snap layouts at the top, edge snapping" } else { "snap layouts at the top" });
    h
}

/// What the keyboard layer asked for, on the UI thread.
pub fn on_key(kind: usize, value: isize) {
    if kind >= 100 {
        crate::log!("keys (dry run): would act on {:?}", sys::keys::Out::decode(kind - 100, value));
        return;
    }
    let Some(out) = sys::keys::Out::decode(kind, value) else { return };
    use sys::keys::Out;
    // What is typed is nobody's business, not even the log's.
    if !matches!(out, Out::SwitchType(_)) {
        crate::log!("keys: {:?}", out);
    }
    match out {
        Out::WinTap => start::tapped(),
        Out::SwitchNext(back) => switcher::next(back, false),
        Out::SwitchApp(back) => switcher::next(back, true),
        Out::SwitchArrow(vk) => switcher::arrow(vk),
        Out::SwitchType(vk) => switcher::typed(vk),
        Out::SwitchCommit => switcher::commit(),
        Out::SwitchCancel => switcher::cancel(),
        Out::Chord(c) => on_chord(c),
        Out::Recorded(c) => settings::recorded(c),
        Out::Media(vk) => on_media_key(vk),
    }
}

/// A volume or media key Hull took: the volume changes here (the island follows the change), media goes to the app playing.
fn on_media_key(vk: u32) {
    match vk {
        0xAD => {
            sys::audio::toggle_mute();
        }
        0xAE => {
            sys::audio::step(-0.02);
        }
        0xAF => {
            sys::audio::step(0.02);
        }
        _ => {
            let cmd = match vk {
                0xB0 => sys::media::Cmd::Next,
                0xB1 => sys::media::Cmd::Prev,
                _ => sys::media::Cmd::Toggle,
            };
            spawn("hull-media-key", move || {
                sys::media::send(cmd);
                quick::refresh_media();
            });
        }
    }
}

/// A shortcut: the command it stands for.
fn on_chord(c: u32) {
    if let Some((_, id)) = commands::bindings(&config::get()).into_iter().find(|b| b.0 == c) {
        commands::run(id);
        // Taking a window to any of the desktops is one thing to the card.
        welcome::tried(if id.starts_with("window-to-desktop-") { "window-to-desktop-1" } else { id });
    }
}

thread_local! {
    /// Whether what three and four fingers open was open when they landed.
    static AT_LANDING: std::cell::Cell<[bool; 2]> = const { std::cell::Cell::new([false; 2]) };
}

/// What the fingers did on the trackpad.
pub fn on_trackpad(h: sys::touchpad::Heard) {
    use sys::touchpad::Heard;
    match h {
        Heard::Landed => fingers_landed(),
        Heard::Click(n) => on_fingers(n),
        Heard::Swipe(n, dir) => on_swipe(n, dir),
        Heard::Step(n) => on_swipe_step(n),
        Heard::Lifted => {
            if HELD.with(|h| h.replace("")) == "switch-windows" && switcher_open() {
                switcher::commit();
            }
        }
    }
}

thread_local! {
    /// What the swipe in progress goes on doing until the fingers lift ("": nothing).
    static HELD: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    /// It moves back through the windows as it goes on (a swipe to the left).
    static BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn switcher_open() -> bool {
    with_app(|a| gdi::visible(a.switcher.hwnd)).unwrap_or(false)
}

/// What a swipe does, by the settings.
fn swipe_does(c: &config::Config, n: usize, dir: sys::touchpad::Dir) -> &str {
    config::SWIPES.iter().position(|s| s.fingers == n && s.dir == dir).map(|i| c.swipes[i].as_str()).unwrap_or("none")
}

/// Three or four fingers went one way.
fn on_swipe(n: usize, dir: sys::touchpad::Dir) {
    use sys::touchpad::Dir;
    let c = config::get();
    let (what, undo) = (swipe_does(&c, n, dir), swipe_does(&c, n, dir.opposite()));
    HELD.with(|h| h.set(""));
    crate::log!("trackpad: {n} fingers {dir:?}: {what}");
    // What the opposite way opened goes away again, before this way does its own.
    if commands::is_open(undo) == Some(true) {
        commands::run(undo);
        return;
    }
    if undo == "desktop" && what != "desktop" && with_app(|a| !a.shown_desktop.is_empty()).unwrap_or(false) && sys::tasks::list().iter().all(|t| t.minimized) {
        show_desktop();
        return;
    }
    match what {
        "none" => {}
        // Alt+Tab has it open already: that is whose it is.
        "switch-windows" if switcher_open() => {}
        "switch-windows" => {
            close_popups_except(HWND::default());
            let back = matches!(dir, Dir::Left | Dir::Up);
            BACK.with(|b| b.set(back));
            HELD.with(|h| h.set("switch-windows"));
            switcher::next(back, false);
        }
        // Open already (the same way twice): it stays.
        id if commands::is_open(id) == Some(true) => {}
        id => {
            HELD.with(|h| h.set(["volume-up", "volume-down"].into_iter().find(|v| *v == id).unwrap_or("")));
            commands::run(id);
        }
    }
}

/// The swipe goes on, `n` steps farther (negative: back).
fn on_swipe_step(n: i32) {
    let held = HELD.with(|h| h.get());
    for _ in 0..n.unsigned_abs() {
        match held {
            "switch-windows" if switcher_open() => switcher::next(BACK.with(|b| b.get()) == (n > 0), false),
            "volume-up" | "volume-down" => quick::nudge("volume", (held == "volume-up") == (n > 0)),
            _ => return,
        }
    }
}

/// Three fingers are down: what is open now, before a press of the pad (a click of the mouse, too) closes it.
pub fn fingers_landed() {
    let c = config::get();
    AT_LANDING.with(|l| l.set([&c.three_click, &c.four_click].map(|id| commands::is_open(id) == Some(true))));
}

/// Three or four fingers clicked (or tapped) on the trackpad: their panel opens, or closes when it was open.
pub fn on_fingers(n: usize) {
    let c = config::get();
    let what = if n == 3 { c.three_click.clone() } else { c.four_click.clone() };
    let was = AT_LANDING.with(|l| l.replace([false; 2]))[(n > 3) as usize];
    crate::log!("trackpad: {n} fingers: {what}{}", if was { " (was open)" } else { "" });
    // Open when the fingers landed and closed by the press itself: that was the closing.
    if what == "none" || (was && commands::is_open(&what) == Some(false)) {
        return;
    }
    commands::run(&what);
}

/// Hears the trackpad while a click or a swipe of three or four fingers does something, and keeps Windows' own action for
/// those fingers away meanwhile.
fn apply_trackpad(c: &config::Config) {
    thread_local! {
        static LAST: std::cell::Cell<Option<sys::touchpad::Ours>> = const { std::cell::Cell::new(None) };
    }
    // Self-tests and pictures leave Windows' settings alone.
    if !with_app(|a| a.opts.use_config && (a.opts.hide_taskbar || a.mode == Mode::Shell)).unwrap_or(false) {
        return;
    }
    // Windows has one switch for all four ways of as many fingers.
    let swipes = |n: usize| config::SWIPES.iter().zip(&c.swipes).any(|(s, v)| s.fingers == n && v != "none");
    let mut want = [c.three_click != "none", c.four_click != "none", swipes(3), swipes(4)];
    if !sys::touchpad::readable() {
        want = [false; 4];
    }
    if LAST.with(|l| l.replace(Some(want))) == Some(want) {
        return;
    }
    if let Some(h) = with_app(|a| a.taskbar.hwnd) {
        sys::touchpad::listen(h, want.contains(&true));
        spawn("hull-trackpad", move || sys::touchpad::quiet(want));
    }
}

/// Hull ends as it does when its window is closed: Windows gets everything back.
pub fn quit() {
    let tb = with_app(|a| a.taskbar.hwnd).unwrap_or_default();
    unsafe {
        let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Whether Win+D brings back what was minimized (`away`), or shows the desktop again: windows were opened since (`open`: those
/// there are, `front`: the one in front). One of `away` that is still open and not in front only did not let itself be
/// minimized. Pure.
fn comes_back(away: &[HWND], open: &[HWND], front: HWND) -> bool {
    !away.is_empty() && open.iter().all(|h| away.contains(h) && *h != front)
}

/// What there is to bring back once `done` was minimized: that, and what was away before and still is. Pure.
fn all_away(done: Vec<HWND>, before: Vec<HWND>, minimized: impl Fn(HWND) -> bool) -> Vec<HWND> {
    let still: Vec<HWND> = before.into_iter().filter(|h| !done.contains(h) && minimized(*h)).collect();
    done.into_iter().chain(still).collect()
}

/// Win+M: minimizes everything. Win+Shift+M and Win+D bring it back.
pub fn minimize_all() {
    let done = sys::tasks::minimize_all();
    with_app(|a| a.shown_desktop = all_away(done, std::mem::take(&mut a.shown_desktop), |h| unsafe { IsIconic(h).as_bool() }));
}

/// Win+Shift+M: brings back what Win+M or Win+D minimized.
pub fn restore_all() {
    let away = with_app(|a| std::mem::take(&mut a.shown_desktop)).unwrap_or_default();
    crate::log!("{} windows to bring back", away.len());
    for h in away.iter().rev() {
        unsafe {
            let _ = ShowWindowAsync(*h, SW_RESTORE);
        }
    }
}

/// Win+D: minimize everything, or restore what we minimized.
pub fn show_desktop() {
    let away = with_app(|a| a.shown_desktop.clone()).unwrap_or_default();
    let open: Vec<HWND> = sys::tasks::list().into_iter().filter(|t| !t.minimized && !sys::tasks::out_of_reach(t.hwnd)).map(|t| t.hwnd).collect();
    if !comes_back(&away, &open, unsafe { GetForegroundWindow() }) {
        // The dock takes the keyboard first (Windows' desktop does not take it from us). Done after minimizing, Windows would already
        // have handed the focus to the next window in line, which may be one Hull cannot take it from (an administrator's).
        let desk = with_app(|a| a.taskbar.hwnd);
        if let Some(d) = desk {
            sys::tasks::activate(d);
            crate::log!("show desktop: focus on {} (in front: {})", crate::util::class_name(d), crate::util::class_name(unsafe { GetForegroundWindow() }));
        }
        let done = sys::tasks::minimize_all();
        let n = done.len();
        let stored = with_app(|a| a.shown_desktop = done).is_some();
        crate::log!("show desktop: minimized {n}, remembered {stored}");
    } else {
        restore_all();
    }
}

/// Closes every pop-up except `keep` (one pop-up at a time, as Windows' flyouts behave).
pub fn close_popups_except(keep: HWND) {
    let Some((l, q, n, sn, ov, pm, mn)) = with_app(|a| (a.launcher.hwnd, a.quick.hwnd, a.notif.panel, a.snap.hwnd, a.overview.hwnd, a.power.hwnd, a.menu.hwnd)) else { return };
    tips::close();
    if keep != mn {
        menu::close();
    }
    if with_app(|a| a.clip.hwnd != keep).unwrap_or(false) {
        clipboard::close();
    }
    if with_app(|a| a.calendar.hwnd != keep).unwrap_or(false) {
        calendar::close();
    }
    if with_app(|a| a.shelf.hwnd != keep).unwrap_or(false) {
        shelf::close();
    }
    if with_app(|a| a.picker.hwnd != keep).unwrap_or(false) {
        picker::close();
    }
    if keep != ov {
        overview::close();
    }
    if keep != pm {
        power_menu::close();
    }
    if keep != l {
        launcher::close();
    }
    if keep != q {
        quick::close(false);
    }
    if keep != n {
        notif::close(false);
    }
    if keep != sn {
        snap_picker::close();
    }
}

/// Whether something wants to know when something is copied: the history, or the card of a screenshot.
fn hears_copies(c: &config::Config) -> bool {
    c.clipboard_history || c.island_shows("shots")
}

/// The main screen less the strips the dock and the bar keep for themselves.
fn free_area() -> RECT {
    let c = config::get();
    let mut strips = Vec::new();
    let (dock, bar) = with_app(|a| (taskbar::rest(a), topbar::rest(a))).unwrap_or_default();
    if c.dock_reserves() && dock.right > dock.left {
        strips.push((c.dock_edge, dock));
    }
    if c.bar_reserves() && bar.right > bar.left {
        strips.push((c.bar_edge, bar));
    }
    sys::appbar::left_over(gdi::screen(), &strips)
}

/// Shell mode: the work area is the screen less the top bar and the dock (nobody answers appbar messages).
pub fn shell_work_area() {
    sys::mode::set_work_area(free_area());
}

/// An area for windows that is not as it should be: since when it was seen so, how it is and how it should be.
type Wrong = (std::time::Instant, RECT, RECT);

/// Whether the area is still as wrong as it was seen to be a tick of the clock ago, and what to remember of it. Pure.
fn still_wrong(seen: Option<Wrong>, work: RECT, want: RECT, now: std::time::Instant) -> (Option<Wrong>, bool) {
    if taskbar::same(&work, &want) {
        return (None, false);
    }
    match seen {
        Some((since, a, b)) if taskbar::same(&a, &work) && taskbar::same(&b, &want) => (seen, now.duration_since(since).as_millis() >= 900),
        _ => (Some((now, work, want)), false),
    }
}

/// With Explorer's taskbar hidden, the usable area on the edges Hull uses is ours to know: where the dock or the bar ends,
/// or the screen's edge when it hides. Explorer works it out from the strips it gave (`appbar`); while it is behind (its
/// taskbar still held the bottom edge, or it did not answer), maximized windows would stop at an empty strip: put it right.
pub fn beside_work_area() {
    if !sys::appbar::is_hidden() {
        return;
    }
    let c = config::get();
    // The edges Hull has been on since it started (the other ones may hold another program's bar). The bottom always: it
    // was Explorer's.
    thread_local! {
        static USED: std::cell::Cell<[bool; 4]> = const { std::cell::Cell::new([false, true, false, false]) };
    }
    let idx = |e: config::Edge| config::EDGES.iter().position(|x| x.0 == e).unwrap_or(0);
    let used = USED.with(|u| {
        let mut v = u.get();
        v[idx(c.dock_edge)] = true;
        v[idx(c.bar_edge)] = true;
        u.set(v);
        v
    });
    thread_local! {
        static MADE: RefCell<Vec<std::time::Instant>> = const { RefCell::new(Vec::new()) };
        static SEEN: std::cell::Cell<Option<Wrong>> = const { std::cell::Cell::new(None) };
    }
    // While a full-screen app covers the dock, the strip is left as it is. What was seen before says nothing afterwards.
    if !with_app(|a| a.taskbar.hwnd).is_some_and(|d| unsafe { IsWindowVisible(d).as_bool() }) {
        SEEN.with(|s| s.set(None));
        return;
    }
    let free = free_area();
    let mut work = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    let want = RECT {
        top: if used[0] { free.top } else { work.top },
        bottom: if used[1] { free.bottom } else { work.bottom },
        left: if used[2] { free.left } else { work.left },
        right: if used[3] { free.right } else { work.right },
    };
    // Explorer sets the area itself a moment after a bar took its strip, and moves the windows that were maximized or in
    // the strip; set from here, no window moves. So only an area that stayed wrong from one tick of the clock to the next
    // is put right, and no more than ten times a minute, so the two never chase each other.
    let now = std::time::Instant::now();
    let (seen, stayed) = still_wrong(SEEN.with(|s| s.get()), work, want, now);
    SEEN.with(|s| s.set(seen));
    if stayed {
        let go = MADE.with(|m| {
            let mut m = m.borrow_mut();
            m.retain(|t| now.duration_since(*t).as_secs() < 60);
            let go = m.len() < 10;
            if go {
                m.push(now);
                SEEN.with(|s| s.set(None));
            }
            go
        });
        if !go {
            return;
        }
        crate::log!("work area: {},{} {},{} put right to {},{} {},{}", work.left, work.top, work.right, work.bottom, want.left, want.top, want.right, want.bottom);
        let mut rc = want;
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut rc as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        tell_work_area_changed();
    }
}

/// Tells every window but Explorer's that the work area changed (maximized windows fit it again). Not Explorer: told,
/// it works the area out again without the dock (its hidden taskbar holds the bottom edge) and undoes the change, and
/// the two would correct each other forever.
fn tell_work_area_changed() {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> windows::core::BOOL {
        let pid = crate::util::window_pid(h);
        let explorer = crate::util::process_path(pid).is_some_and(|p| crate::util::file_name(&p).eq_ignore_ascii_case("explorer.exe"));
        if !explorer && pid != std::process::id() {
            unsafe {
                let _ = SendNotifyMessageW(h, WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
            }
        }
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(0));
    }
}

/// Every dock and bar put in its place again (an edge, a size or what they reserve changed, or Explorer started again).
pub fn place_bars() {
    with_app(|a| (a.taskbar.away, a.topbar.away) = (None, None));
    let (shell, top, dock) = with_app(|a| (a.mode == Mode::Shell, a.topbar.hwnd, a.taskbar.hwnd)).unwrap_or_default();
    // The one along the top or bottom first: one at the side goes beside it.
    let c = config::get();
    // On new edges: both give their old strips back first, or one would be put beside where the other still was.
    thread_local! {
        static LAST: std::cell::Cell<Option<(config::Edge, config::Edge)>> = const { std::cell::Cell::new(None) };
    }
    let edges = (c.dock_edge, c.bar_edge);
    if LAST.with(|l| l.replace(Some(edges))).is_some_and(|l| l != edges) {
        let all: Vec<HWND> = with_app(|a| a.taskbar.views.iter().map(|v| v.hwnd).chain(a.topbar.views.iter().map(|v| v.hwnd)).collect()).unwrap_or_default();
        all.into_iter().for_each(sys::appbar::unregister);
    }
    if c.bar_edge.vertical() {
        taskbar::place(dock, shell, true);
        topbar::place(top, shell, true);
    } else {
        topbar::place(top, shell, true);
        taskbar::place(dock, shell, true);
    }
    // The other screens' docks and bars: made, taken away or placed again.
    screens::sync();
}

/// Nothing shows on the dock now.
fn dock_empty(a: &App) -> bool {
    let c = config::get();
    !shelf::stays(a) && (c.dock_is_empty() || (c.start_button == "none" && (3..config::ZONE_COUNT).all(|z| c.zone(z).is_empty()) && c.dock_pinned.is_empty() && !taskbar::any_window(&a.taskbar)))
}

/// The dock or the bar came to hold nothing, or something again: hidden, or back with its strip.
pub fn check_empty() {
    let c = config::get();
    let changed = with_app(|a| {
        let ch = config::set_empty(dock_empty(a), c.bar_is_empty());
        if ch {
            autohide::configure(a);
        }
        ch
    })
    .unwrap_or(false);
    if changed {
        crate::log!("empty: dock {}, top bar {}", config::empty().0, config::empty().1);
        place_bars();
    }
}

/// The screen `s` a dock or bar's strip is taken from: one on a side edge starts beside the other one, when that lies along
/// the top or bottom and stays shown.
pub fn beside_other(s: RECT, dock: bool, hwnd: HWND) -> RECT {
    let c = config::get();
    let (dock_empty, bar_empty) = config::empty();
    let (me, other) = if dock { (c.dock_edge, c.bar_edge) } else { (c.bar_edge, c.dock_edge) };
    let (hidden, everywhere, t) = if dock { (c.bar_auto_hide || bar_empty, c.bar_all_monitors, topbar::thickness()) } else { (c.dock_auto_hide || dock_empty, c.dock_all_monitors, taskbar::thickness()) };
    if !me.vertical() || other.vertical() || hidden || !(everywhere || taskbar::same(&s, &gdi::screen())) {
        return s;
    }
    let t = gdi::px(hwnd, t as i32);
    let mut r = s;
    if other == config::Edge::Top { r.top += t } else { r.bottom -= t }
    r
}

/// Items moved between the bar, the dock's ends and the control centre: everything showing them is laid out again.
pub fn apply_layout_change() {
    check_empty();
    with_app(|a| {
        a.topbar.layout_changed();
        for v in &a.topbar.views {
            gdi::invalidate(v.hwnd);
        }
        for v in &a.taskbar.views {
            gdi::invalidate(v.hwnd);
        }
    });
    island::refit();
    settings::refresh();
    redraw_all();
}

/// Every always-there window draws again (a setting changed, the screen came back on).
pub fn redraw_all() {
    with_app(|a| {
        (a.taskbar.away, a.topbar.away, a.island.away) = (None, None, false);
        for h in [a.topbar.hwnd, a.island.hwnd, a.taskbar.hwnd, a.quick.hwnd, a.notif.panel, a.launcher.hwnd, a.settings.hwnd, a.welcome.hwnd] {
            gdi::invalidate(h);
        }
    });
}

/// Applies the settings: auto-hide, shortcuts, and every window redrawn (accent, sizes, clock...).
pub fn apply_config(c: &config::Config, first: bool) {
    let changed_hide = with_app(|a| {
        let was = (a.dock_reveal.enabled, a.bar_reveal.enabled);
        config::set_empty(dock_empty(a), c.bar_is_empty());
        autohide::configure(a);
        was != (a.dock_reveal.enabled, a.bar_reveal.enabled)
    })
    .unwrap_or(false);
    thread_local! {
        static LAST_SIZE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }
    let size_changed = LAST_SIZE.with(|l| {
        let mut l = l.borrow_mut();
        let key = format!(
            "{}|{}|{}|{}|{}|{:?}|{:?}|{}|{}|{}|{:?}",
            c.dock_size, c.dock_reserve, c.bar_reserve, c.dock_all_monitors, c.bar_all_monitors, c.dock_edge, c.bar_edge, c.dock_style, c.bar_style, c.bar_size, config::empty()
        );
        let ch = !l.is_empty() && *l != key;
        *l = key;
        ch
    });
    if (changed_hide || size_changed) && !first {
        place_bars();
    }
    taskbar::load_start_image(c);
    topbar::look_for_workspaces();
    if !first {
        // Whose workspaces show, and which, may have changed.
        topbar::refresh();
    }
    // Clipboard history switched on or off. Off, nothing new is kept; what was kept stays until it is deleted.
    thread_local! {
        static CLIP: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
    // What is asked of somebody else is asked again when it is about something else.
    thread_local! {
        static ASKED: std::cell::RefCell<Option<(String, bool, Vec<String>)>> = const { std::cell::RefCell::new(None) };
    }
    let asks = (c.weather_at.clone(), c.fahrenheit, c.calendars.clone());
    if let Some(was) = ASKED.with(|a| a.replace(Some(asks.clone()))) {
        if (&was.0, was.1) != (&asks.0, asks.1) {
            extras::weather_again();
        }
        if was.2 != asks.2 {
            extras::calendars_again();
        }
    }
    let hears = hears_copies(c);
    if CLIP.with(|l| l.replace(Some(hears))).is_some_and(|was| was != hears) {
        if let Some(h) = with_app(|a| a.taskbar.hwnd) {
            sys::clip::listen(h, hears);
        }
    }
    see_through();
    if c.wallpaper_colours != config::has_wallpaper() {
        wallpaper_changed();
    }
    quick::apply_state(c);
    let shell = with_app(|a| a.mode == Mode::Shell).unwrap_or(false);
    sys::keys::set_chords(&commands::taken(c, shell));
    apply_trackpad(c);
    // Pinned apps (their logos), and Do not disturb as the settings say.
    taskbar::pins_changed();
    with_app(|a| {
        if a.quick.focus != c.dnd {
            a.quick.focus = c.dnd;
            gdi::invalidate(a.topbar.hwnd);
            gdi::invalidate(a.quick.hwnd);
        }
    });
    island::refit();
    if let Some(h) = with_app(|a| a.settings.hwnd) {
        set_app_icon(h);
    }
    with_app(|a| a.topbar.layout_changed());
    // Where the pop-ups go may have changed: put away what shows, the next one goes to its new place.
    popup::clear();
    redraw_all();
}

/// What is kept by Windows or in a file, and can change without Hull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Settings,
    Desktops,
    Tray,
    /// Which programs use the microphone or the camera.
    InUse,
    Wallpaper,
    /// Dark or light, and whether things may be see-through.
    Look,
    /// komorebi started, or ended.
    Workspaces,
}

static FOLLOWING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Whether Windows tells Hull of its changes. If not, it is looked at every so often.
pub fn following(k: Kept) -> bool {
    FOLLOWING.load(std::sync::atomic::Ordering::Relaxed) & 1 << k as u32 != 0
}

/// Sleeps until one of those changes, on a thread of its own, and has it read again.
fn follow_kept() {
    use sys::watch::{Of, Watch};
    // A film has desktops of its own.
    if film::on() {
        return;
    }
    spawn("hull-watch", || {
        let mut w = Watch::default();
        let file = config::path();
        if let Some(dir) = file.parent() {
            w.folder(Kept::Settings as usize, dir, Of::Files);
        }
        w.key(Kept::Desktops as usize, sys::desktops::WHERE);
        w.key(Kept::Tray as usize, sys::tray::PROMOTED);
        w.key(Kept::InUse as usize, sys::in_use::WHERE);
        w.key(Kept::Wallpaper as usize, sys::wallpaper::WHERE);
        w.key(Kept::Look as usize, sys::status::LOOK);
        // Not there before it ran for the first time: then a window that comes to the front has it looked for.
        w.folder(Kept::Workspaces as usize, &sys::workspaces::komorebi::home(), Of::Here);
        loop {
            let on = [Kept::Settings, Kept::Desktops, Kept::Tray, Kept::InUse, Kept::Wallpaper, Kept::Look, Kept::Workspaces].into_iter().filter(|k| w.has(*k as usize)).fold(0, |v, k| v | 1 << k as u32);
            if FOLLOWING.swap(on, std::sync::atomic::Ordering::Relaxed) != on {
                crate::log!("changes Windows tells of: {on:07b} (from the right: settings file, desktops, tray, microphone and camera, wallpaper, Windows' look, komorebi)");
            }
            if on == 0 {
                return;
            }
            let Some(first) = w.wait(None) else { continue };
            // Until it is quiet: an editor empties the file and then writes it, and several values change together.
            let mut ids = vec![first.id];
            let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while let Some(c) = w.wait(Some(std::time::Duration::from_millis(if ids.contains(&0) { 250 } else { 30 }))) {
                ids.push(c.id);
                if std::time::Instant::now() > until {
                    break;
                }
            }
            for (k, f) in [(Kept::Settings, watch_config as fn()), (Kept::Desktops, topbar::desks_changed), (Kept::Tray, topbar::promoted_changed), (Kept::InUse, sys::in_use::registry_changed), (Kept::Wallpaper, wallpaper_changed), (Kept::Look, see_through), (Kept::Workspaces, topbar::look_for_workspaces)] {
                if ids.contains(&(k as usize)) {
                    ui_call(f);
                }
            }
        }
    });
}

/// Whether panels can be glass may have changed: the settings, Windows' "Transparency effects", or it saves energy now.
pub fn see_through() {
    let was = glass::on();
    glass::refresh(config::get().glass > 0);
    if glass::on() != was {
        redraw_all();
        island::refit();
    }
    // Its page says what is missing.
    settings::refresh();
}

/// The wallpaper is another one, or the settings ask for it for the first time: its colours are read.
pub fn wallpaper_changed() {
    let c = config::get();
    if !c.wallpaper_colours {
        // Nothing needs it: nor is it kept.
        config::set_wallpaper(None);
        return;
    }
    if shots::active() {
        return config::set_wallpaper(sys::wallpaper::of(&sys::wallpaper::sample()));
    }
    spawn("hull-wallpaper", || {
        // A slide show writes the setting before the picture is there.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let w = sys::wallpaper::read();
        ui_call(move || {
            config::set_wallpaper(w);
            redraw_all();
            island::refit();
        });
    });
}

/// The settings file changed on disk (edited by hand or by an agent): apply it.
pub fn watch_config() {
    // Self-tests run with the defaults, whatever the file says.
    if !with_app(|a| a.opts.use_config).unwrap_or(false) {
        return;
    }
    if let Some(c) = config::changed_on_disk() {
        crate::log!("settings: the file changed; applied");
        apply_config(&c, false);
    }
}

/// Hull's own icon (resource 1 in the program) on one of its windows, for the dock, Alt+Tab and the title.
pub fn set_app_icon(hwnd: HWND) {
    let scale = gdi::dpi(hwnd) as i32;
    for (size, which) in [(32 * scale / 96, ICON_BIG), (16 * scale / 96, ICON_SMALL)] {
        // Drawn in the settings' icon colour; the one built into the program if that fails.
        let h = draw::keel_icon(size.max(16)).or_else(|| unsafe {
            let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
            LoadImageW(Some(hinst.into()), windows::core::PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).ok().map(|h| HICON(h.0))
        });
        if let Some(h) = h {
            let old = unsafe { SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(h.0 as isize))) };
            if old.0 != 0 {
                unsafe {
                    let _ = DestroyIcon(HICON(old.0 as *mut _));
                }
            }
        }
    }
}

/// Stops Hull the normal way (everything it changed undone): asked by any of its windows receiving WM_CLOSE, as
/// `taskkill` (without /f) sends to every top-level window of the process.
pub fn request_quit() {
    let h = HWND(TASKBAR_HWND.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Sent by `hull settings` to a Hull that is already running.
pub fn open_settings_message() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(windows::core::w!("HullOpenSettings")) })
}

/// Lets `hull settings` (an ordinary-integrity process) reach our main window even when Hull runs elevated.
fn install_open_settings_message() {
    let _ = open_settings_message();
}

thread_local! {
    /// The screen a full-screen app covers (see `fullscreen_check`).
    static FULL: std::cell::Cell<Option<(i32, i32, i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// Whether a full-screen app (a game, a video) is in front.
pub fn fullscreen() -> bool {
    covered().is_some()
}

/// The screen a full-screen app covered when it was last looked at.
pub fn covered() -> Option<RECT> {
    FULL.with(|f| f.get()).map(|(left, top, right, bottom)| RECT { left, top, right, bottom })
}

/// Hides the bars and the island while a full-screen app (a game, a video) is in front, as Windows' taskbar does.
pub fn fullscreen_check() {
    let fg = unsafe { GetForegroundWindow() };
    // The screen a full-screen app covers (a game, a video), if one is in front.
    let full: Option<windows::Win32::Foundation::RECT> = (!fg.is_invalid() && crate::util::window_pid(fg) != std::process::id())
        .then(|| {
            let class = crate::util::class_name(fg);
            // A maximized window is not full-screen, even when it covers the screen because the bars auto-hide. One
            // without any frame is: games' "windowed full-screen" (World of Warcraft) is a maximized popup.
            let framed = unsafe { GetWindowLongW(fg, GWL_STYLE) } as u32 & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0;
            // Nor is Windows' own Run box: a small box in a see-through window as large as the screen.
            if ["Progman", "WorkerW", "ShellUXFrameWindowClass"].contains(&class.as_str()) || framed && unsafe { IsZoomed(fg).as_bool() } {
                return None;
            }
            let mut r = windows::Win32::Foundation::RECT::default();
            unsafe {
                let _ = GetWindowRect(fg, &mut r);
            }
            let s = gdi::monitor_of(fg);
            (r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom).then_some(s)
        })
        .flatten();
    let key = full.map(|r| (r.left, r.top, r.right, r.bottom));
    if FULL.with(|l| l.replace(key)) == key {
        return;
    }
    crate::log!("full-screen app in front: {}", full.is_some());
    let main = full.is_some_and(|r| taskbar::same(&r, &gdi::screen()));
    island::hidden(main);
    taskbar::set_fullscreen(full);
    topbar::set_fullscreen(full);
    // A game in front keeps its screen edges: no strips there.
    let c = config::get();
    autohide::set_fullscreen(full);
    let _ = c;
    autohide::screen_changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows(v: &[isize]) -> Vec<HWND> {
        v.iter().map(|h| HWND(*h as *mut _)).collect()
    }

    #[test]
    fn win_d_shows_the_desktop_again_once_windows_were_opened() {
        let away = windows(&[1, 2, 3]);
        let (dock, one, new) = (HWND(90 as *mut _), away[0], HWND(7 as *mut _));
        assert!(!comes_back(&[], &[], dock), "nothing to bring back");
        assert!(comes_back(&away, &[], dock), "pressed twice");
        assert!(comes_back(&away, &[one], dock), "one that cannot be minimized");
        assert!(!comes_back(&away, &[one], one), "one that was opened again");
        assert!(!comes_back(&away, &[new], dock) && !comes_back(&away, &[new], new), "a new one");
    }

    #[test]
    fn explorer_has_a_second_to_set_the_area_itself() {
        let area = |bottom| RECT { left: 0, top: 0, right: 1920, bottom };
        let (is, want, other) = (area(1080), area(1020), area(1000));
        let start = std::time::Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let (seen, go) = still_wrong(None, is, want, at(0));
        assert!(seen.is_some() && !go, "just seen");
        assert!(!still_wrong(seen, is, want, at(500)).1, "Explorer may still be at it");
        assert!(still_wrong(seen, is, want, at(1000)).1, "it stayed wrong");
        assert!(still_wrong(seen, want, want, at(1000)).0.is_none(), "right again: forgotten");
        // Another wrong one, or a dock that went somewhere else meanwhile: a second from then.
        for (is, want) in [(other, want), (is, other)] {
            let (seen, go) = still_wrong(seen, is, want, at(1000));
            assert!(!go && !still_wrong(seen, is, want, at(1500)).1 && still_wrong(seen, is, want, at(2000)).1);
        }
    }

    #[test]
    fn win_m_twice_forgets_no_window() {
        let is_away = |h: HWND| h.0 as isize != 3;
        assert_eq!(all_away(vec![], windows(&[1, 2]), is_away), windows(&[1, 2]));
        // 2 was opened again, 3 as well or it was closed.
        assert_eq!(all_away(windows(&[2]), windows(&[1, 2, 3]), is_away), windows(&[2, 1]));
    }
}
