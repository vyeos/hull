//! `hull selftest <part>`: drives a part with real Windows input or real programs and reports what happened.
//!
//! - `tray`: Hull hosts the tray; a second process adds an icon with `Shell_NotifyIcon`, Hull clicks it, the program
//!   removes it. Real programs re-adding their icons after `TaskbarCreated` are counted too.
//! - `keys [--edge]`: Hull runs with Alt+Tab and the Win keys on; a test window from a second process is the foreground app;
//!   the test types the shortcuts with `SendInput` and checks each result. Its input carries a marker the keyboard layer
//!   accepts only during a self-test. `--edge` also drags the test window to the top edge (drag-to-edge snapping).
//! - `launch`: starts a Store app, a desktop app from its shortcut and a Control Panel item the way the launcher does,
//!   waits for their windows and closes them.
//! - `speed`: how long panels take to open, straight after they were used and after a rest, as the settings file has Hull
//!   look; and how long the UI thread is ever busy while nothing is asked of it. Takes nothing over.
//! - `dock`: with the real mouse, a click on a tile minimizes and brings back, previews stay and show their window, and
//!   apps started from a pin or from search open in front.
//! - `shelf`: with the real mouse, files and things that are no files yet are dragged from another program onto the shelf,
//!   also with the dock hidden, and all of them out again into that program.
//! - `picker`: with the real mouse, a colour is picked from a window of known colours, and copied (only when the clipboard
//!   holds nothing but plain text, which is put back).
//! - `banner`: Hull runs with banners on; a test notification is posted through Windows, Hull's banner must show it; the
//!   notification is removed again.
//! - `notes`: a click on a notification brings its app to the front, from each place one shows and whether the app runs, is
//!   minimized or has to start.
//!
//! Everything the tests change is put back: windows they open are closed, windows they move are restored, keys are released.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, WHITE_BRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::{sys, ui, util};

static RESULTS: Mutex<Vec<(String, bool, String)>> = Mutex::new(Vec::new());

fn check(name: &str, ok: bool, detail: impl Into<String>) -> bool {
    let d = detail.into();
    crate::log!("{} {name}: {d}", if ok { "PASS" } else { "FAIL" });
    RESULTS.lock().unwrap().push((name.into(), ok, d));
    ok
}

fn finish() -> ! {
    let r = RESULTS.lock().unwrap();
    println!("\nResults:");
    for (n, ok, d) in r.iter() {
        println!("  {} {n}: {d}", if *ok { "PASS" } else { "FAIL" });
    }
    let fails = r.iter().filter(|x| !x.1).count();
    println!("{} passed, {} failed", r.len() - fails, fails);
    let _ = std::io::stdout().flush();
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

fn wait_until(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if f() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Runs this thread's messages for `ms`.
fn pump_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() >= end {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn make_window(class: PCWSTR, title: PCWSTR, proc_: WNDPROC, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, r: (i32, i32, i32, i32)) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: proc_,
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(ex, class, title, style, r.0, r.1, r.2, r.3, None, None, Some(hinst.into()), None).unwrap_or_default()
    }
}

unsafe extern "system" fn plain_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Starts `hull selftest <role>` and collects its output lines.
fn helper(role: &str) -> (Child, Arc<Mutex<Vec<String>>>) {
    let exe = std::env::current_exe().expect("own path");
    let mut child = Command::new(exe).args(["selftest", role]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("helper process");
    let lines = Arc::new(Mutex::new(Vec::new()));
    let out = child.stdout.take().unwrap();
    let l2 = lines.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            l2.lock().unwrap().push(line);
        }
    });
    (child, lines)
}

fn exe_of(hwnd: HWND) -> String {
    util::process_path(util::window_pid(hwnd)).map(|p| util::file_name(&p).to_string()).unwrap_or_else(|| "?".into())
}

pub fn run(part: &str, args: &[String]) {
    match part {
        "tray" => tray(args.iter().any(|a| a == "--alone")),
        "tray-client" => tray_client(),
        "tray-silent" => tray_silent(),
        "keys" => keys(args.iter().any(|a| a == "--edge")),
        "dummy" => dummy(),
        "launch" => launch(args.iter().any(|a| a == "--with-ui")),
        "exit-explorer" => exit_explorer(),
        "store" => store(),
        "takeover" => takeover(),
        "restore-explorer" => restore_explorer(),
        "shell" => shell(),
        "startup-mark" => {
            if let Some(p) = args.first() {
                let _ = std::fs::write(p, b"started by Hull's startup run");
            }
        }
        "banner" => banner(),
        "notes" => notes(),
        "panels" => panels(),
        "speed" => speed(),
        "dock" => dock(),
        "shelf" => shelf(),
        "shelf-client" => shelf_client(),
        "picker" => picker(),
        "swipes" => swipes(),
        "show-desktop" => {
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            show_desktop_check(HWND::default());
            finish();
        }
        _ => println!("hull selftest tray | keys [--edge] | launch | banner | notes | panels | swipes | dock | shelf | picker | speed"),
    }
}

// --- Tray ---------------------------------------------------------------------------------------------------------------

const CLIENT_MSG: u32 = WM_APP + 9;
const CLIENT_UID: u32 = 7;

/// The test program: owns one tray icon, reports clicks on stdout, removes the icon and exits.
fn tray_client() {
    use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW};
    static CLICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == CLIENT_MSG {
            // Version 4 puts the event in the low word of lParam; older versions put all of lParam.
            let ev = util::loword(l.0 as usize) as u32;
            println!("callback {ev:#x} wparam {:#x}", w.0);
            let _ = std::io::stdout().flush();
            if ev == WM_LBUTTONUP || ev == windows::Win32::UI::Shell::NIN_SELECT {
                CLICKED.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let hwnd = make_window(w!("HullTrayClient"), w!("Hull tray test"), Some(proc_), WS_OVERLAPPED, WS_EX_TOOLWINDOW, (0, 0, 0, 0));
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: CLIENT_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: CLIENT_MSG,
        hIcon: unsafe { LoadIconW(None, IDI_INFORMATION).unwrap_or_default() },
        ..Default::default()
    };
    for (i, c) in "Hull tray test".encode_utf16().enumerate() {
        nid.szTip[i] = c;
    }
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
    println!("added {added}");
    let _ = std::io::stdout().flush();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) && !CLICKED.load(std::sync::atomic::Ordering::SeqCst) {
        unsafe {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
        pump_for(300);
        // Said again, so the icon reaches whichever tray host is first in line now (another host may hold the front).
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
    pump_for(200);
    let deleted = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid).as_bool() };
    println!("deleted {deleted}");
    let _ = std::io::stdout().flush();
    pump_for(200);
}

const SILENT_UID: u32 = 9;

/// The other test program: adds its icon once and never hears that there is a new tray, as programs made with
/// native-windows-gui do (its window goes by their name, so that Hull knows how it takes clicks). Ends when clicked.
fn tray_silent() {
    use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
    static CLICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_USER + 102 {
            if l.0 as u32 == WM_LBUTTONUP {
                CLICKED.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let hwnd = make_window(w!("NativeWindowsGuiWindow"), w!("Hull silent tray test"), Some(proc_), WS_OVERLAPPED, WS_EX_TOOLWINDOW, (0, 0, 0, 0));
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: SILENT_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_USER + 102,
        hIcon: unsafe { LoadIconW(None, IDI_WARNING).unwrap_or_default() },
        ..Default::default()
    };
    for (i, c) in "Hull silent test".encode_utf16().enumerate() {
        nid.szTip[i] = c;
    }
    println!("added {}", unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() });
    let _ = std::io::stdout().flush();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) && !CLICKED.load(std::sync::atomic::Ordering::SeqCst) {
        pump_for(50);
    }
    if CLICKED.load(std::sync::atomic::Ordering::SeqCst) {
        println!("clicked");
        let _ = std::io::stdout().flush();
    }
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

/// The icon of a program that does not answer (`silent`, running since before Hull's tray) is found in Windows' tray, with
/// its picture, and takes a click.
fn tray_silent_found(silent: &mut Child, lines: &Arc<Mutex<Vec<String>>>) {
    use sys::tray::{Click, MODEL};
    let pid = silent.id();
    let place = || MODEL.with(|m| m.borrow().icons.iter().position(|i| util::window_pid(i.owner_hwnd()) == pid));
    let sent = place().is_some();
    let (icons, guids) = sys::tray::known();
    let (tx, rx) = std::sync::mpsc::channel();
    let t = Instant::now();
    std::thread::spawn(move || {
        let _ = tx.send(sys::tray_find::missing(&icons, &guids));
    });
    let mut found = None;
    while found.is_none() && t.elapsed() < Duration::from_secs(10) {
        pump_for(5);
        found = rx.try_recv().ok();
    }
    let took = t.elapsed().as_millis();
    let found = found.unwrap_or_default();
    let all = found.len();
    let ours = found.into_iter().find(|f| f.icon.is_some_and(|(h, _)| util::window_pid(HWND(sys::tray::widen(h) as *mut _)) == pid));
    let ok = ours.is_some_and(|f| {
        let (h, uid) = f.icon.unwrap_or_default();
        util::with_mta(|| MODEL.with(|m| m.borrow_mut().adopt(h, uid, f.callback, &f.tip, || sys::image::decode(&f.picture, 16).and_then(|i| sys::image::to_icon(&i)).map(sys::picture::Picture::icon))))
    });
    let picture = place().is_some_and(|i| MODEL.with(|m| m.borrow().icons[i].icon.is_some()));
    check("an icon its program does not send again is found", !sent && ok && picture, format!("{took} ms, {all} missing in all, picture {picture}, sent by itself {sent}"));
    if let Some(i) = place() {
        sys::tray::click(i, Click::Left, 100, 100);
        pump_for(500);
    }
    let heard = lines.lock().unwrap().iter().any(|l| l == "clicked");
    check("and takes a click, and goes when its program removes it", heard && place().is_none(), format!("clicked {heard}, gone {}", place().is_none()));
    let _ = silent.kill();
}

/// `alone`: answer programs without Explorer, as in Shell mode (Explorer misses the icons until the test ends and tells
/// programs to add them again).
fn tray(alone: bool) {
    use sys::tray::{Click, MODEL};
    let sink = make_window(w!("HullTraySink"), w!(""), Some(plain_proc), WS_POPUP, WS_EX_TOOLWINDOW, (0, 0, 0, 0));
    let (mut silent, silent_lines) = helper("tray-silent");
    pump_for(1500);
    let ours = match sys::tray::start(sink, WM_APP + 1, !alone) {
        Ok(h) => h,
        Err(e) => {
            check("tray host starts", false, e.to_string());
            finish();
        }
    };
    check("tray host starts", true, format!("Shell_TrayWnd created, TaskbarCreated broadcast, {}", if alone { "answering alone (Shell mode)" } else { "relaying to Explorer" }));
    // Another host (RustyFiles' dock) also keeps itself first; for the test, Hull raises its window every few ms.
    let raise = || unsafe {
        let _ = SetWindowPos(ours, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    };
    let (mut first, mut total) = (0u32, 0u32);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(4) {
        raise();
        pump_for(10);
        total += 1;
        if unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() } == ours {
            first += 1;
        }
    }
    let (n, owners) = MODEL.with(|m| {
        let m = m.borrow();
        let mut names: Vec<String> = m.icons.iter().map(|i| exe_of(i.owner_hwnd())).collect();
        names.sort();
        names.dedup();
        (m.icons.len(), names)
    });
    let seen = MODEL.with(|m| m.borrow().seen);
    check(
        "running programs re-add their icons to Hull's tray",
        n > 0,
        format!("{n} icons from {}; messages received: {} notify, {} appbar, {} icon-rect", owners.join(", "), seen[1], seen[0], seen[3]),
    );
    let with_icon = MODEL.with(|m| m.borrow().icons.iter().filter(|i| i.icon.is_some()).count());
    check("icon pictures are copied", with_icon > 0, format!("{with_icon} of {n} have a picture"));

    if alone {
        let _ = silent.kill();
    } else {
        tray_silent_found(&mut silent, &silent_lines);
    }

    let (mut child, lines) = helper("tray-client");
    let cpid = child.id();
    let start = Instant::now();
    let mut found: Option<(Duration, String, bool, u32, u32)> = None;
    let mut clicked = false;
    while start.elapsed() < Duration::from_secs(16) {
        raise();
        pump_for(10);
        let hit = MODEL.with(|m| {
            m.borrow().icons.iter().enumerate().find(|(_, i)| util::window_pid(i.owner_hwnd()) == cpid).map(|(k, i)| (k, i.tip.clone(), i.icon.is_some(), i.callback, i.version))
        });
        if let Some((k, tip, has_icon, cb, ver)) = hit {
            if found.is_none() {
                found = Some((start.elapsed(), tip, has_icon, cb, ver));
                pump_for(400); // let NIM_SETVERSION arrive too
            }
            if !clicked {
                sys::tray::click(k, Click::Left, 100, 100);
                clicked = true;
            }
        }
        if lines.lock().unwrap().iter().any(|l| l.starts_with("callback")) {
            break;
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
    }
    match &found {
        Some((t, tip, has_icon, cb, ver)) => check(
            "a program's Shell_NotifyIcon reaches Hull",
            tip == "Hull tray test" && *has_icon && *cb == CLIENT_MSG,
            format!("after {} ms: tip \"{tip}\", picture {has_icon}, callback {cb:#x}, version {ver}", t.as_millis()),
        ),
        None => check("a program's Shell_NotifyIcon reaches Hull", false, format!("not seen in 16 s; client said {:?}", lines.lock().unwrap())),
    };
    let cb: Vec<String> = lines.lock().unwrap().iter().filter(|l| l.starts_with("callback")).cloned().collect();
    check("a click on the icon reaches the program", !cb.is_empty(), cb.join("; "));
    // The program removes its icon and exits.
    let t1 = Instant::now();
    while t1.elapsed() < Duration::from_secs(6) {
        raise();
        pump_for(10);
        if let Ok(Some(_)) = child.try_wait() {
            pump_for(300);
            break;
        }
    }
    let _ = child.kill();
    let gone = MODEL.with(|m| !m.borrow().icons.iter().any(|i| util::window_pid(i.owner_hwnd()) == cpid));
    check("NIM_DELETE removes the icon", gone, format!("client said {:?}", lines.lock().unwrap().last()));
    let pct = if total > 0 { first * 100 / total } else { 0 };
    check("Hull's tray window holds the front", pct >= 50, format!("first in line {pct}% of the time (another host competes)"));
    sys::tray::stop();
    pump_for(300);
    finish();
}

// --- Keys -------------------------------------------------------------------------------------------------------------

/// The test app: a plain window from another process that prints every key it receives.
fn dummy() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match m {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                println!("key {:#x}", w.0);
                let _ = std::io::stdout().flush();
            }
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            _ => {}
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let h = make_window(w!("HullTestWindow"), w!("Hull test window"), Some(proc_), WS_OVERLAPPEDWINDOW | WS_VISIBLE, Default::default(), (300, 200, 900, 640));
    unsafe {
        let _ = SetForegroundWindow(h);
    }
    println!("ready");
    let _ = std::io::stdout().flush();
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn key(vk: u16, up: bool) {
    let ext = matches!(vk, 0x5B | 0x5C | 0x25..=0x28 | 0xAD..=0xAF);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let i = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() } },
    };
    let sent = unsafe { SendInput(&[i], std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        crate::log!("selftest: Windows refused the test input (a window running as administrator is in front: {})", exe_of(fg()));
    }
    std::thread::sleep(Duration::from_millis(40));
}

fn tap(vk: u16) {
    key(vk, false);
    key(vk, true);
}

fn chord(modifier: u16, vk: u16) {
    key(modifier, false);
    tap(vk);
    key(modifier, true);
}

const WIN: u16 = 0x5B;
const ALT: u16 = 0xA4;

/// Hull's own window of a class: this one's, when the installed Hull runs as well.
fn ours(class: PCWSTR) -> HWND {
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, Some(h), class, PCWSTR::null()).unwrap_or_default() };
        if h.is_invalid() || util::window_pid(h) == std::process::id() {
            return h;
        }
    }
}

fn visible(class: PCWSTR) -> bool {
    let h = ours(class);
    !h.is_invalid() && unsafe { IsWindowVisible(h).as_bool() }
}

fn fg() -> HWND {
    unsafe { GetForegroundWindow() }
}

fn focus(h: HWND) -> bool {
    unsafe {
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }
    sys::tasks::activate(h);
    wait_until(2000, || fg() == h)
}

fn frame(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
    }
    r
}

fn near(a: RECT, b: RECT) -> bool {
    (a.left - b.left).abs() <= 3 && (a.top - b.top).abs() <= 3 && (a.right - b.right).abs() <= 3 && (a.bottom - b.bottom).abs() <= 3
}

fn fmt(r: RECT) -> String {
    format!("({},{})-({},{})", r.left, r.top, r.right, r.bottom)
}

fn keys(edge: bool) {
    let (mut dummy_proc, dummy_out) = helper("dummy");
    sys::keys::accept_test_input(true);
    let driver = std::thread::spawn(move || {
        drive(edge, &dummy_out);
        let tb = ours(w!("HullTaskbar"));
        unsafe {
            let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { alt_tab: true, win_keys: true, edge_snap: edge, no_startup: true, quit_after: Some(180), ..Default::default() });
    let _ = driver.join();
    sys::keys::accept_test_input(false);
    let _ = dummy_proc.kill();
    finish();
}

fn drive(edge: bool, dummy_out: &Arc<Mutex<Vec<String>>>) {
    if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid()) || !wait_until(10_000, || dummy_out.lock().unwrap().iter().any(|l| l == "ready")) {
        check("setup", false, "Hull or the test window did not start");
        return;
    }
    std::thread::sleep(Duration::from_millis(2500)); // the search index and the task list
    let dummy = unsafe { FindWindowW(w!("HullTestWindow"), PCWSTR::null()).unwrap_or_default() };
    check("setup", focus(dummy), format!("test window in front: {}", fg() == dummy));

    // Win alone: Hull's launcher, not Start.
    focus(dummy);
    tap(WIN);
    let launcher = ours(w!("HullLauncher"));
    let opened = wait_until(2000, || visible(w!("HullLauncher")) && fg() == launcher);
    std::thread::sleep(Duration::from_millis(500));
    let front = exe_of(fg());
    check("Win opens Hull's launcher (and not Start)", opened && fg() == launcher, format!("in front: {front}"));
    tap(0x1B);
    check("Esc closes the launcher", wait_until(1500, || !visible(w!("HullLauncher"))), "");

    // Win+R, type, read the first result.
    focus(dummy);
    chord(WIN, 0x52);
    let ok = wait_until(2000, || visible(w!("HullLauncher")) && fg() == launcher);
    for vk in [0x43, 0x41, 0x4C, 0x43] {
        tap(vk);
    }
    std::thread::sleep(Duration::from_millis(400));
    let first = ui::launcher::FIRST_RESULT.lock().map(|s| s.clone()).unwrap_or_default();
    check("Win+R opens the launcher; typing searches", ok && first.starts_with("Calculator"), format!("first result for \"calc\": \"{first}\""));
    tap(0x1B);
    wait_until(1500, || !visible(w!("HullLauncher")));

    // Win+A and Win+N open and close their panels.
    for (vk, class, name) in [(0x41u16, w!("HullQuick"), "Win+A quick settings"), (0x4E, w!("HullNotifPanel"), "Win+N notifications")] {
        focus(dummy);
        chord(WIN, vk);
        let open = wait_until(2000, || visible(class));
        std::thread::sleep(Duration::from_millis(300));
        chord(WIN, vk);
        let closed = wait_until(2000, || !visible(class));
        check(&format!("{name} opens and closes"), open && closed, format!("opened {open}, closed {closed}"));
    }

    // Win+arrows.
    focus(dummy);
    let work = sys::snap::work_area(dummy);
    chord(WIN, 0x25);
    std::thread::sleep(Duration::from_millis(500));
    let want = sys::snap::zone_rect(work, sys::snap::Zone(0.0, 0.0, 0.5, 1.0));
    check("Win+Left snaps to the left half", near(frame(dummy), want), format!("window {} want {}", fmt(frame(dummy)), fmt(want)));
    chord(WIN, 0x27);
    std::thread::sleep(Duration::from_millis(500));
    let want = sys::snap::zone_rect(work, sys::snap::Zone(0.5, 0.0, 0.5, 1.0));
    check("Win+Right snaps to the right half", near(frame(dummy), want), format!("window {} want {}", fmt(frame(dummy)), fmt(want)));
    chord(WIN, 0x26);
    let max = wait_until(1500, || unsafe { IsZoomed(dummy).as_bool() });
    chord(WIN, 0x28);
    let restored = wait_until(1500, || unsafe { !IsZoomed(dummy).as_bool() });
    check("Win+Up maximizes, Win+Down restores", max && restored, format!("maximized {max}, restored {restored}"));

    // Win+Z, then 3: the first zone of the third layout.
    focus(dummy);
    chord(WIN, 0x5A);
    let snap = ours(w!("HullSnap"));
    let open = wait_until(2000, || visible(w!("HullSnap")) && fg() == snap);
    tap(0x33);
    let closed = wait_until(1500, || !visible(w!("HullSnap")));
    std::thread::sleep(Duration::from_millis(400));
    let want = sys::snap::zone_rect(work, sys::snap::LAYOUTS[2].zones[0]);
    check("Win+Z picker places the window", open && closed && near(frame(dummy), want), format!("picker {open}, window {} want {}", fmt(frame(dummy)), fmt(want)));

    // Alt+Tab: open, move, cancel; then switch and switch back.
    focus(dummy);
    key(ALT, false);
    tap(0x09);
    let open = wait_until(1500, || visible(w!("HullSwitcher")));
    tap(0x09);
    tap(0x1B);
    let closed = wait_until(1500, || !visible(w!("HullSwitcher")));
    key(ALT, true);
    std::thread::sleep(Duration::from_millis(400));
    check("Alt+Tab opens the switcher; Esc cancels", open && closed && fg() == dummy, format!("opened {open}, closed {closed}, still on test window {}", fg() == dummy));
    focus(dummy);
    key(ALT, false);
    tap(0x09);
    std::thread::sleep(Duration::from_millis(200));
    key(ALT, true);
    let switched = wait_until(2000, || fg() != dummy && !fg().is_invalid());
    let other = fg();
    check("Alt+Tab switches to the previous window", switched, format!("now in front: {}", exe_of(other)));
    std::thread::sleep(Duration::from_millis(300));
    key(ALT, false);
    tap(0x09);
    std::thread::sleep(Duration::from_millis(200));
    key(ALT, true);
    check("Alt+Tab again comes back (most recent first)", wait_until(2000, || fg() == dummy), format!("now in front: {}", exe_of(fg())));

    // Win+1: the first taskbar button.
    focus(dummy);
    std::thread::sleep(Duration::from_millis(300));
    let first = HWND(ui::taskbar::FIRST_TASK.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
    chord(WIN, 0x31);
    let ok = if first == dummy {
        wait_until(1500, || unsafe { IsIconic(dummy).as_bool() })
    } else {
        wait_until(1500, || fg() == first)
    };
    check("Win+1 activates the first taskbar app", ok, format!("first button: {}", exe_of(first)));

    // Win+D twice: everything minimized, then everything back.
    focus(dummy);
    show_desktop_check(dummy);
    if false {
    let open_windows: Vec<HWND> = sys::tasks::list().into_iter().filter(|t| !t.minimized).map(|t| t.hwnd).collect();
    chord(WIN, 0x44);
    let all_min = wait_until(3000, || open_windows.iter().all(|h| unsafe { IsIconic(*h).as_bool() || !IsWindow(Some(*h)).as_bool() }));
    let n_min = open_windows.iter().filter(|h| unsafe { IsIconic(**h).as_bool() }).count();
    std::thread::sleep(Duration::from_millis(300));
    chord(WIN, 0x44);
    let all_back = wait_until(3000, || open_windows.iter().all(|h| unsafe { !IsIconic(*h).as_bool() }));
    for h in &open_windows {
        if unsafe { IsIconic(*h).as_bool() } {
            unsafe {
                let _ = ShowWindowAsync(*h, SW_RESTORE);
            }
        }
    }
    check("Win+D shows the desktop and brings everything back", all_min && all_back, format!("{n_min} of {} minimized, all back {all_back}", open_windows.len()));
    }

    // Win+E: the home folder opens in the user's file manager: a new window (Explorer), or a new tab of a window already
    // open (RustyFiles), which then comes to the front. A new window is closed again; a tab is left.
    focus(dummy);
    let before: Vec<HWND> = sys::tasks::list().into_iter().map(|t| t.hwnd).collect();
    let home = std::env::var("USERPROFILE").ok().and_then(|p| std::path::Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned())).unwrap_or_default();
    chord(WIN, 0x45);
    let mut new: Vec<HWND> = Vec::new();
    let opened = wait_until(8000, || {
        new = sys::tasks::list().into_iter().map(|t| t.hwnd).filter(|h| !before.contains(h)).collect();
        !new.is_empty() || (fg() != dummy && !home.is_empty() && util::window_text(fg()).starts_with(&home))
    });
    let how = if new.is_empty() { format!("home folder in front, in {}", exe_of(fg())) } else { format!("new window from {}", new.iter().map(|h| exe_of(*h)).collect::<Vec<_>>().join(", ")) };
    check("Win+E opens the home folder in the file manager", opened, how);
    std::thread::sleep(Duration::from_millis(800));
    for h in new {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    if edge {
        drag_to_top(dummy);
    }

    // No key Hull took reached the app, and nothing is left held down.
    std::thread::sleep(Duration::from_millis(300));
    let taken = [0x09usize, 0x25, 0x26, 0x27, 0x28, 0x31, 0x41, 0x44, 0x45, 0x4E, 0x52, 0x5A];
    let got: Vec<usize> = dummy_out.lock().unwrap().iter().filter_map(|l| l.strip_prefix("key 0x")).filter_map(|h| usize::from_str_radix(h, 16).ok()).collect();
    let leaked: Vec<String> = got.iter().filter(|k| taken.contains(k)).map(|k| format!("{k:#x}")).collect();
    check("keys Hull takes never reach the app", leaked.is_empty(), if leaked.is_empty() { format!("the test window saw {} other key presses", got.len()) } else { format!("leaked {}", leaked.join(" ")) });
    let held: Vec<String> = [(0x5Bi32, "Win"), (0xA4, "Alt"), (0xA0, "Shift"), (0xA2, "Ctrl")]
        .iter()
        .filter(|(vk, _)| unsafe { GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
        .map(|(vk, n)| {
            key(*vk as u16, true);
            n.to_string()
        })
        .collect();
    check("no key is left held down", held.is_empty(), held.join(", "));
}

/// Win+D (or, from `selftest show-desktop`, the same calls without the keys): every open window minimized, then back.
fn show_desktop_check(dummy: HWND) {
    let all_open: Vec<HWND> = sys::tasks::list().into_iter().filter(|t| !t.minimized).map(|t| t.hwnd).collect();
    let (skipped, open_windows): (Vec<HWND>, Vec<HWND>) = all_open.into_iter().partition(|h| sys::tasks::out_of_reach(*h));
    let names = |hs: &[HWND]| hs.iter().map(|h| exe_of(*h)).collect::<Vec<_>>().join(", ");
    let press = |n: u32| {
        if dummy.is_invalid() {
            if n == 0 {
                let _ = sys::tasks::minimize_all();
            } else {
                for h in open_windows.iter().rev() {
                    unsafe {
                        let _ = ShowWindowAsync(*h, SW_RESTORE);
                    }
                }
            }
        } else {
            chord(WIN, 0x44);
        }
    };
    press(0);
    let iconic = |h: &HWND| unsafe { IsIconic(*h).as_bool() || !IsWindow(Some(*h)).as_bool() };
    let all_min = wait_until(3000, || open_windows.iter().all(iconic));
    let not_min: Vec<HWND> = open_windows.iter().filter(|h| !iconic(h)).copied().collect();
    std::thread::sleep(Duration::from_millis(400));
    let front = fg();
    crate::log!("selftest: in front after the first press: {} [{}]", exe_of(front), util::class_name(front));
    press(1);
    let all_back = wait_until(4000, || open_windows.iter().all(|h| !unsafe { IsIconic(*h).as_bool() }));
    let not_back: Vec<HWND> = open_windows.iter().filter(|h| unsafe { IsIconic(**h).as_bool() }).copied().collect();
    for h in &not_back {
        unsafe {
            let _ = ShowWindowAsync(*h, SW_RESTORE);
        }
    }
    check(
        "Win+D shows the desktop and brings everything back",
        all_min && all_back,
        format!(
            "{} windows; not minimized: [{}]; not brought back: [{}]; left alone (run as administrator): [{}]",
            open_windows.len(),
            names(&not_min),
            names(&not_back),
            names(&skipped)
        ),
    );
}

/// Drags the test window by its title bar to the top edge and lets go: Hull's edge snapping must maximize it.
fn drag_to_top(dummy: HWND) {
    focus(dummy);
    let r = frame(dummy);
    let mut saved = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut saved);
    }
    let before = sys::snap::EDGE_SNAPS.load(std::sync::atomic::Ordering::SeqCst);
    let x = (r.left + r.right) / 2;
    let mon_top = {
        let m = unsafe { windows::Win32::Graphics::Gdi::MonitorFromWindow(dummy, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST) };
        let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::GetMonitorInfoW(m, &mut mi);
        }
        mi.rcMonitor.top
    };
    let mouse = |flags: MOUSE_EVENT_FLAGS| {
        let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() } } };
        unsafe {
            SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
        }
    };
    let y0 = r.top + 12;
    unsafe {
        let _ = SetCursorPos(x, y0);
    }
    std::thread::sleep(Duration::from_millis(150));
    mouse(MOUSEEVENTF_LEFTDOWN);
    std::thread::sleep(Duration::from_millis(150));
    for i in 1..=12 {
        let y = y0 + (mon_top - y0) * i / 12;
        unsafe {
            let _ = SetCursorPos(x + i, y);
        }
        mouse(MOUSEEVENTF_MOVE);
        std::thread::sleep(Duration::from_millis(40));
    }
    std::thread::sleep(Duration::from_millis(300));
    mouse(MOUSEEVENTF_LEFTUP);
    let fired = wait_until(2000, || sys::snap::EDGE_SNAPS.load(std::sync::atomic::Ordering::SeqCst) > before);
    let max = wait_until(1500, || unsafe { IsZoomed(dummy).as_bool() });
    unsafe {
        let _ = SetCursorPos(saved.x, saved.y);
        let _ = ShowWindow(dummy, SW_RESTORE);
    }
    check("dragging a window to the top edge maximizes it (Hull's edge snap)", fired && max, format!("Hull's handler ran {fired}, maximized {max}"));
}

// --- Launch -------------------------------------------------------------------------------------------------------------

/// `with_ui`: Hull's UI runs meanwhile (in Shell mode it holds the shell window, so a program that starts explorer.exe, as
/// Control Panel does, gets a folder window and not a second shell).
fn launch(with_ui: bool) {
    if with_ui {
        let driver = std::thread::spawn(|| {
            wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid());
            std::thread::sleep(Duration::from_millis(1500));
            launch_checks();
            unsafe {
                let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        });
        ui::run(ui::Options { no_startup: true, quit_after: Some(120), ..Default::default() });
        let _ = driver.join();
    } else {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        launch_checks();
    }
    finish();
}

fn launch_checks() {
    use sys::apps::Target;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let apps = sys::apps::list_apps();
    check("app list", !apps.is_empty(), format!("{} apps", apps.len()));
    let store = apps.iter().find(|e| e.name == "Calculator" && matches!(e.target, Target::Packaged(_)));
    let desktop = ["Character Map", "System Information", "Remote Desktop Connection", "Windows Media Player Legacy"]
        .iter()
        .find_map(|n| apps.iter().find(|e| e.name == *n && e.link.is_some()));
    let shell_only = apps.iter().find(|e| e.name == "Control Panel");
    for (label, entry) in [("Store app (Calculator)", store), ("desktop app from its shortcut", desktop), ("Control Panel item", shell_only)] {
        let Some(e) = entry else {
            check(&format!("starts a {label}"), false, "no such entry on this PC");
            continue;
        };
        let before: Vec<HWND> = sys::tasks::list().into_iter().map(|t| t.hwnd).collect();
        let t = Instant::now();
        let r = sys::apps::launch_entry(e);
        let mut new: Vec<HWND> = Vec::new();
        let opened = r.is_ok()
            && wait_until(12_000, || {
                new = sys::tasks::list().into_iter().map(|t| t.hwnd).filter(|h| !before.contains(h)).collect();
                !new.is_empty()
            });
        let how = match &e.target {
            Target::Packaged(_) => "by AppUserModelID",
            Target::Path(_) => "by path",
            Target::Shell(_) if e.link.is_some() => "by its shortcut's program",
            Target::Shell(_) => "through the shell namespace",
        };
        let who: Vec<String> = new.iter().map(|h| format!("{} \"{}\"", exe_of(*h), util::window_text(*h))).collect();
        check(
            &format!("starts a {label}"),
            opened,
            format!("{} {how}: {} in {} ms ({:?})", e.name, who.join(", "), t.elapsed().as_millis(), r.err()),
        );
        std::thread::sleep(Duration::from_millis(1200));
        for h in new {
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        std::thread::sleep(Duration::from_millis(800));
    }
}

// --- Takeover: every part on, Explorer running hidden underneath ----------------------------------------------------------

fn any_visible(hs: &[HWND]) -> bool {
    hs.iter().any(|h| unsafe { IsWindowVisible(*h).as_bool() })
}

/// Hull with every part on beside Explorer (`--all`): Explorer stays the shell, so Store apps work, but none of its
/// surfaces show. Checks that Hull's are the only ones, that a Store app starts, that Win opens Hull's launcher, and that
/// Explorer's taskbar comes back when Hull stops.
fn takeover() {
    let bars_before = any_visible(&sys::appbar::explorer_taskbars());
    let (mut dummy_proc, dummy_out) = helper("dummy");
    sys::keys::accept_test_input(true);
    let driver = std::thread::spawn(move || {
        wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid());
        wait_until(10_000, || dummy_out.lock().unwrap().iter().any(|l| l == "ready"));
        std::thread::sleep(Duration::from_millis(2500));
        check("Explorer is still the shell underneath", explorer_is_shell(), format!("shell window: {}", sys::mode::shell_owner()));
        let bars = sys::appbar::explorer_taskbars();
        check("Explorer's taskbar is hidden", !bars.is_empty() && !any_visible(&bars), format!("{} Explorer taskbar window(s), any visible: {}", bars.len(), any_visible(&bars)));
        let tb = ours(w!("HullTaskbar"));
        check("Hull's taskbar shows", visible(w!("HullTaskbar")), String::new());
        let mut work = RECT::default();
        let mut tbr = RECT::default();
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let _ = GetWindowRect(tb, &mut tbr);
        }
        // An auto-hidden dock (from the settings) gives the whole height to windows.
        let auto = !ui::config::get().dock_reserves();
        let want = if auto { unsafe { GetSystemMetrics(SM_CYSCREEN) } } else { tbr.top };
        check(
            "maximized windows stop at Hull's taskbar",
            work.bottom == want,
            format!("work area bottom {}, want {want} (dock {}, top {})", work.bottom, if auto { "auto-hidden" } else { "shown" }, tbr.top),
        );
        // Hull keeps its tray in front of Explorer's but does not fight another dock's (two hosts fighting make icons hop).
        let tray_first = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() };
        let front = exe_of(tray_first);
        let ok = util::window_pid(tray_first) == std::process::id() || !front.eq_ignore_ascii_case("explorer.exe");
        check(
            "programs' tray icons go to Hull, not Explorer",
            ok,
            if util::window_pid(tray_first) == std::process::id() { "Hull's tray is first in line".to_string() } else { format!("another dock holds the front ({front}); Hull leaves it there") },
        );

        // Win alone: Hull's launcher, not Start.
        let dummy = unsafe { FindWindowW(w!("HullTestWindow"), PCWSTR::null()).unwrap_or_default() };
        focus(dummy);
        tap(WIN);
        let launcher = ours(w!("HullLauncher"));
        let opened = wait_until(2000, || visible(w!("HullLauncher")) && fg() == launcher);
        std::thread::sleep(Duration::from_millis(500));
        check("Win opens Hull's launcher, not Start", opened && fg() == launcher, format!("in front: {}", exe_of(fg())));
        tap(0x1B);
        wait_until(1500, || !visible(w!("HullLauncher")));

        // A Store app starts, because Explorer is still there.
        try_calculator("Store app with Explorer hidden underneath", 15_000, || sys::apps::activate_packaged(CALC));
        unsafe {
            let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options {
        hide_taskbar: true,
        tray_host: true,
        alt_tab: true,
        win_keys: true,
        osd: true,
        banners: true,
        no_startup: true,
        quit_after: Some(120),
        ..Default::default()
    });
    let _ = driver.join();
    sys::keys::accept_test_input(false);
    let _ = dummy_proc.kill();
    std::thread::sleep(Duration::from_millis(800));
    let bars = sys::appbar::explorer_taskbars();
    check(
        "Explorer's taskbar is as it was when Hull stops",
        any_visible(&bars) == bars_before,
        format!("visible before Hull: {bars_before}, after: {} (another dock may hide it too)", any_visible(&bars)),
    );
    finish();
}

// --- Store apps without Explorer ------------------------------------------------------------------------------------------

const CALC: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

fn explorer_pids() -> Vec<u32> {
    let out = Command::new("tasklist").args(["/fi", "imagename eq explorer.exe", "/fo", "csv", "/nh"]).output();
    out.map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| l.split(',').nth(1).and_then(|p| p.trim_matches('"').parse().ok()))
            .collect()
    })
    .unwrap_or_default()
}

fn calculator_windows() -> Vec<HWND> {
    sys::tasks::list().into_iter().filter(|t| t.title.contains("Calculator")).map(|t| t.hwnd).collect()
}

/// Tries one way of starting Calculator, giving up on a call that blocks after `ms`. Closes the window it opened.
fn try_calculator(label: &str, ms: u64, start: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let before = calculator_windows();
    let t = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(util::with_mta(start));
    });
    let call = match rx.recv_timeout(Duration::from_millis(ms)) {
        Ok(Ok(())) => "the call returned".to_string(),
        Ok(Err(e)) => format!("the call failed: {e}"),
        Err(_) => format!("the call still blocked after {} s", ms / 1000),
    };
    let left = Duration::from_millis(ms).saturating_sub(t.elapsed()).max(Duration::from_secs(3));
    let mut new = Vec::new();
    let opened = wait_until(left.as_millis() as u64, || {
        new = calculator_windows().into_iter().filter(|h| !before.contains(h)).collect();
        !new.is_empty()
    });
    let name = if label.contains("Explorer hidden") { label.to_string() } else { format!("Store app without Explorer: {label}") };
    check(&name, opened, format!("{call}; window {} after {} ms", if opened { "opened" } else { "none" }, t.elapsed().as_millis()));
    std::thread::sleep(Duration::from_millis(800));
    for h in new {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    std::thread::sleep(Duration::from_millis(1500));
}

/// With Hull as the shell: Calculator by its app ID, by its URI and through the Apps folder; then the same with an ordinary
/// (non-shell) explorer.exe running beside Hull.
fn store() {
    if sys::mode::detect() != sys::mode::Mode::Shell {
        check("Explorer is not running", false, format!("shell window: {}", sys::mode::shell_owner()));
        finish();
    }
    let driver = std::thread::spawn(|| {
        wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid());
        std::thread::sleep(Duration::from_millis(1500));
        try_calculator("activation manager", 15_000, || sys::apps::activate_packaged(CALC));
        try_calculator("ms-calculator: URI", 15_000, || sys::apps::open_uri("ms-calculator:"));
        try_calculator("shell:AppsFolder", 15_000, || sys::apps::shell_execute(&format!("shell:AppsFolder\\{CALC}"), None));
        // An ordinary Explorer: with Hull holding the shell window it starts as a plain process (and opens a folder window).
        let explorers_before = explorer_pids();
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let helper =Command::new(format!(r"{root}\explorer.exe")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        std::thread::sleep(Duration::from_secs(6));
        let still_ours = util::window_pid(unsafe { GetShellWindow() }) == std::process::id();
        check("a plain explorer.exe starts beside Hull without taking the shell", helper.is_ok() && still_ours, format!("shell window: {}", sys::mode::shell_owner()));
        try_calculator("activation manager, plain Explorer running", 20_000, || sys::apps::activate_packaged(CALC));
        // End only the Explorer processes this test started (not the shell; they must be gone before Explorer is restored,
        // or the new one would hand over to them). Older ones are left alone.
        let started: Vec<u32> = explorer_pids().into_iter().filter(|p| !explorers_before.contains(p)).collect();
        for pid in &started {
            let _ = Command::new("taskkill").args(["/f", "/pid", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        crate::log!("selftest: ended {} Explorer process(es) the test started", started.len());
        std::thread::sleep(Duration::from_secs(1));
        unsafe {
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(150), ..Default::default() });
    let _ = driver.join();
    finish();
}

// --- Shell mode -----------------------------------------------------------------------------------------------------------

fn explorer_is_shell() -> bool {
    let h = unsafe { GetShellWindow() };
    !h.is_invalid() && exe_of(h).eq_ignore_ascii_case("explorer.exe")
}

/// Ends Explorer the way its taskbar's hidden "Exit Explorer" does (it does not restart by itself then).
fn exit_explorer() {
    let Some(tray) = sys::tray::explorer_tray(None) else {
        check("Explorer exits", !explorer_is_shell(), format!("no Explorer taskbar; shell window: {}", sys::mode::shell_owner()));
        finish();
    };
    unsafe {
        let _ = PostMessageW(Some(tray), WM_USER + 436, WPARAM(0), LPARAM(0));
    }
    let pid = util::window_pid(tray);
    let ended = || sys::tray::explorer_tray(None).is_none() && !explorer_is_shell();
    let mut how = "its own Exit Explorer";
    let mut gone = wait_until(8_000, ended);
    if !gone {
        // An Explorer started by hand (as the last restore did) ignores that message: end it as Task Manager's End task does.
        how = "End task (it ignored Exit Explorer)";
        let _ = Command::new("taskkill").args(["/f", "/pid", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        gone = wait_until(5_000, ended);
        // Windows restarts a shell that ends abnormally only when it started that shell itself; check it stays gone.
        std::thread::sleep(Duration::from_secs(5));
        gone = gone && ended();
    }
    check("Explorer exits", gone, format!("by {how}; shell window now: {}", sys::mode::shell_owner()));
    finish();
}

/// Starts Explorer again as the shell (only when nobody holds the shell window: else it would open a folder window).
fn restore_explorer() {
    if explorer_is_shell() {
        check("Explorer is the shell", true, "it already was");
        finish();
    }
    let holder = unsafe { GetShellWindow() };
    if !holder.is_invalid() {
        check("Explorer is the shell", false, format!("{} still holds the shell window", sys::mode::shell_owner()));
        finish();
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    // No handles of ours: Explorer outlives this process and must not keep the caller's output pipe open.
    let started = Command::new(format!(r"{root}\explorer.exe")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok();
    let back = started && wait_until(30_000, || explorer_is_shell() && sys::tray::explorer_tray(None).is_some());
    check("Explorer is the shell again", back, format!("shell window: {}", sys::mode::shell_owner()));
    finish();
}

const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";

fn run_once_value(set: Option<&str>) -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, RRF_RT_REG_SZ};
    let key = windows::core::HSTRING::from(RUN_ONCE);
    let name = windows::core::HSTRING::from("HullSelfTest");
    unsafe {
        match set {
            Some(v) => {
                let w = util::wide(v);
                RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(w.as_ptr() as *const _), (w.len() * 2) as u32).is_ok()
            }
            None => {
                let present = RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, None, None).is_ok();
                if present {
                    let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name);
                }
                present
            }
        }
    }
}

/// With Explorer gone: Hull becomes the shell window, sets the work area, runs a startup entry of its own (and no other),
/// and answers the volume key itself.
fn shell() {
    if sys::mode::detect() != sys::mode::Mode::Shell {
        check("Explorer is not running", false, format!("shell window: {}", sys::mode::shell_owner()));
        finish();
    }
    check("Explorer is not running", true, format!("shell window: {}", sys::mode::shell_owner()));
    let marker = std::env::temp_dir().join("hull-selftest-startup.txt");
    let _ = std::fs::remove_file(&marker);
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    run_once_value(Some(&format!("\"{exe}\" selftest startup-mark \"{}\"", marker.display())));
    let (mut dummy_proc, dummy_out) = helper("dummy");
    let m2 = marker.clone();
    let driver = std::thread::spawn(move || {
        wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid());
        wait_until(10_000, || dummy_out.lock().unwrap().iter().any(|l| l == "ready"));
        std::thread::sleep(Duration::from_millis(2000));
        let tb = ours(w!("HullTaskbar"));
        let owner = unsafe { GetShellWindow() };
        check("Hull becomes the shell window", util::window_pid(owner) == std::process::id(), format!("shell window: {}", sys::mode::shell_owner()));
        let mut work = RECT::default();
        let mut tbr = RECT::default();
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let _ = GetWindowRect(tb, &mut tbr);
        }
        check("the work area ends at Hull's taskbar", work.bottom == tbr.top, format!("work area bottom {}, taskbar top {}", work.bottom, tbr.top));

        // The startup run, limited to the test's own RunOnce entry.
        let r = sys::startup::run_filtered(|i| i.name == "HullSelfTest");
        let ran = wait_until(8000, || m2.exists());
        let cleared = !run_once_value(None);
        check("startup programs are started (RunOnce entry run, then removed)", matches!(r, Ok(1)) && ran && cleared, format!("run: {r:?}, program ran {ran}, entry removed {cleared}"));

        // The volume key, typed into an app: with no Explorer, the shell hook's APPCOMMAND reaches Hull.
        let dummy = unsafe { FindWindowW(w!("HullTestWindow"), PCWSTR::null()).unwrap_or_default() };
        focus(dummy);
        let v0 = sys::audio::get();
        tap(0xAF);
        let up = wait_until(2000, || sys::audio::get().zip(v0).is_some_and(|(v, v0)| v.level > v0.level + 0.005 || (v0.level > 0.99)));
        let osd = wait_until(1500, || ui::island::MODE.load(std::sync::atomic::Ordering::SeqCst) == 1);
        let after = sys::audio::get();
        if let Some(v) = v0 {
            let _ = sys::audio::set_level(v.level);
        }
        check(
            "the volume key changes the volume and the island shows it",
            up && osd,
            format!("{:.0}% -> {:.0}%, pop-up {osd} (put back to {:.0}%)", v0.map_or(0.0, |v| v.level * 100.0), after.map_or(0.0, |v| v.level * 100.0), v0.map_or(0.0, |v| v.level * 100.0)),
        );
        unsafe {
            let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { osd: true, no_startup: true, quit_after: Some(90), ..Default::default() });
    let _ = driver.join();
    run_once_value(None);
    let _ = std::fs::remove_file(&marker);
    let _ = dummy_proc.kill();
    finish();
}

// --- Banner -------------------------------------------------------------------------------------------------------------

const PS_AUMID: &str = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

fn powershell(script: &str) -> bool {
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The Studio panels with real mouse input: the notifications panel scrolls with the wheel and "Clear all" empties it
/// (14 sample notifications, never real ones); the control centre and Settings open and close.
fn panels() {
    sys::keys::accept_test_input(true);
    let driver = std::thread::spawn(|| {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid()) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_millis(3000)); // the keyboard hook starts on its own thread
        let mouse = |flags: MOUSE_EVENT_FLAGS, data: i32| {
            let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, mouseData: data as u32, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() } } };
            unsafe {
                SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
            }
        };
        let mut saved = windows::Win32::Foundation::POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut saved);
        }
        chord(WIN, 0x4E);
        let open = wait_until(2000, || visible(w!("HullNotifPanel")));
        std::thread::sleep(Duration::from_millis(400));
        let count = ui::notif::ITEM_COUNT.load(std::sync::atomic::Ordering::SeqCst);
        check("Win+N opens the panel with the samples", open && count == 14, format!("open {open}, items {count}"));
        let panel = ours(w!("HullNotifPanel"));
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(panel, &mut r);
            let _ = SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        }
        std::thread::sleep(Duration::from_millis(150));
        for _ in 0..3 {
            mouse(MOUSEEVENTF_WHEEL, -120);
            std::thread::sleep(Duration::from_millis(80));
        }
        let scrolled = wait_until(1500, || ui::notif::SCROLL_Y.load(std::sync::atomic::Ordering::SeqCst) > 0);
        check(
            "the wheel scrolls the list",
            scrolled,
            format!("wheel messages {}, scrolled {} DIPs", ui::notif::SCROLLED.load(std::sync::atomic::Ordering::SeqCst), ui::notif::SCROLL_Y.load(std::sync::atomic::Ordering::SeqCst)),
        );
        let (cx, cy) = *ui::notif::CLEAR_AT.lock().unwrap();
        unsafe {
            let _ = SetCursorPos(cx, cy);
        }
        std::thread::sleep(Duration::from_millis(150));
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        std::thread::sleep(Duration::from_millis(60));
        mouse(MOUSEEVENTF_LEFTUP, 0);
        let cleared = count > 0 && wait_until(1500, || ui::notif::ITEM_COUNT.load(std::sync::atomic::Ordering::SeqCst) == 0);
        check("Clear all empties the panel", cleared, format!("items left {}", ui::notif::ITEM_COUNT.load(std::sync::atomic::Ordering::SeqCst)));
        tap(0x1B);
        wait_until(1500, || !visible(w!("HullNotifPanel")));

        chord(WIN, 0x41);
        let cc = wait_until(2000, || visible(w!("HullQuick")));
        tap(0x1B);
        let cc_closed = wait_until(1500, || !visible(w!("HullQuick")));
        check("Win+A opens and Esc closes the control centre", cc && cc_closed, format!("opened {cc}, closed {cc_closed}"));

        let tb = ours(w!("HullTaskbar"));
        unsafe {
            let _ = PostMessageW(Some(tb), ui::open_settings_message(), WPARAM(0), LPARAM(0));
        }
        let st = wait_until(2000, || visible(w!("HullSettings")));
        let listed = sys::tasks::list().iter().any(|t| util::class_name(t.hwnd) == "HullSettings");
        tap(0x1B);
        let st_closed = wait_until(1500, || !visible(w!("HullSettings")));
        check("Settings opens (and is listed as an app) and closes", st && listed && st_closed, format!("opened {st}, in the dock's list {listed}, closed {st_closed}"));
        unsafe {
            let _ = SetCursorPos(saved.x, saved.y);
            let _ = PostMessageW(Some(tb), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { win_keys: true, no_startup: true, quit_after: Some(60), sample_notes: 14, ..Default::default() });
    let _ = driver.join();
    sys::keys::accept_test_input(false);
    finish();
}

/// Page faults of this process so far: memory it touched that Windows had to bring back.
fn faults() -> u32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    let n = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    unsafe {
        let _ = GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), &mut m, n);
    }
    m.PageFaultCount
}

/// Runs `f` on the UI thread: how long it waited for its turn, how long it took (ms), and the page faults meanwhile.
fn timed(f: impl FnOnce() + Send + 'static) -> Option<(f64, f64, u32)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let asked = Instant::now();
    ui::ui_call(move || {
        let (start, before) = (Instant::now(), faults());
        f();
        let _ = tx.send(((start - asked).as_secs_f64() * 1000.0, start.elapsed().as_secs_f64() * 1000.0, faults() - before));
    });
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

fn speed() {
    let driver = std::thread::spawn(|| {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid()) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_secs(12)); // the index is ready and start-up has settled
        for id in ["search", "control", "notifications", "calendar", "power-menu"] {
            let open = |rest: u64| {
                std::thread::sleep(Duration::from_millis(rest));
                let t = timed(move || {
                    ui::commands::run(id);
                });
                std::thread::sleep(Duration::from_millis(600));
                // Pressed again, it closes.
                let _ = timed(move || {
                    if ui::commands::is_open(id) == Some(true) {
                        ui::commands::run(id);
                    }
                });
                t.unwrap_or_default()
            };
            let first = open(500);
            let warm: Vec<_> = (0..4).map(|_| open(700)).collect();
            let rested: Vec<_> = (0..3).map(|_| open(7000)).collect();
            let show = |v: &[(f64, f64, u32)]| v.iter().map(|t| format!("{:.1} ms ({} faults)", t.1, t.2)).collect::<Vec<_>>().join(", ");
            let mut used: Vec<f64> = warm.iter().map(|t| t.1).collect();
            used.sort_by(f64::total_cmp);
            let most = used[used.len() / 2] * 1.6 + 12.0;
            let cold = rested.iter().chain([&first]).map(|t| t.1).fold(0.0, f64::max);
            check(&format!("{id} opens as fast the first time and after a rest"), cold < most, format!("first {}; in use {}; after a rest {}", show(&[first]), show(&warm), show(&rested)));
        }
        // What is drawn again and again: scrolling, the pointer going along the dock. A frame of it has to be short.
        for (what, open, draw, most) in [
            ("Settings", (|| ui::settings::open_at("look")) as fn(), ui::settings::draw_now as fn(), 30.0),
            ("a window preview", ui::peek::shot_open, ui::peek::draw_now, 10.0),
            ("the dock", || (), ui::taskbar::draw_now, 10.0),
        ] {
            let _ = timed(open);
            std::thread::sleep(Duration::from_millis(700));
            let mut v: Vec<f64> = (0..15).filter_map(|_| timed(draw).map(|t| t.1)).collect();
            v.sort_by(f64::total_cmp);
            let mid = v.get(v.len() / 2).copied().unwrap_or(f64::MAX);
            if what == "Settings" {
                // A swipe on a trackpad: many small turns of the wheel, faster than the window is drawn.
                let h = ours(w!("HullSettings"));
                for _ in 0..100 {
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_MOUSEWHEEL, WPARAM(((-13i16 as u16 as usize) << 16) as usize), LPARAM(0));
                    }
                }
                let behind = timed(|| {}).map_or(f64::MAX, |t| t.0);
                check("scrolling Settings does not fall behind", behind < 100.0, format!("100 turns at once held Hull up {behind:.0} ms"));
            }
            check(&format!("{what} is drawn quickly"), mid < most, format!("{mid:.1} ms, at worst {:.1} ms", v.last().copied().unwrap_or(0.0)));
            let _ = timed(|| {
                ui::settings::close();
                ui::peek::close();
            });
        }
        // Nothing is asked of Hull now: whatever holds the UI thread would hold a click up too.
        let mut waits: Vec<f64> = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            waits.extend(timed(|| {}).map(|t| t.0));
            std::thread::sleep(Duration::from_millis(4));
        }
        waits.sort_by(|a, b| b.total_cmp(a));
        check("nothing holds the UI thread while idle", waits.first().is_some_and(|w| *w < 16.0), format!("longest waits of {}: {:?} ms", waits.len(), waits.iter().take(8).map(|w| (w * 10.0).round() / 10.0).collect::<Vec<_>>()));
        unsafe {
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(300), use_config: true, ..Default::default() });
    let _ = driver.join();
    finish();
}

/// The dock with the real mouse: a click on an app's tile minimizes its window and brings it back, an app started from
/// its pin or from search opens in front, and a window shows at full size while the pointer is on its preview.
/// Swipes of three and four fingers, from the moment Hull has understood them (there is no sending a trackpad's reports), and
/// Windows' own actions for them set aside and put back.
fn swipes() {
    use sys::touchpad::{self, Dir, Heard};
    let (mut dummy_proc, dummy_out) = helper("dummy");
    let (mut second_proc, second_out) = helper("dummy");
    let driver = std::thread::spawn(move || {
        let ready = |o: &Arc<Mutex<Vec<String>>>| o.lock().unwrap().iter().any(|l| l == "ready");
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid() && ready(&dummy_out) && ready(&second_out)) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_millis(3000));
        let pids = [dummy_proc.id(), second_proc.id()];
        let window = |pid: u32| sys::tasks::list().into_iter().find(|t| t.pid == pid).map(|t| t.hwnd).unwrap_or_default();
        let (a, b) = (window(pids[0]), window(pids[1]));
        let hear = |h: Heard| ui::ui_call(move || ui::on_trackpad(h));
        let rest = || std::thread::sleep(Duration::from_millis(500));
        let (switcher, view) = (w!("HullSwitcher"), w!("HullOverview"));

        focus(a);
        rest();
        focus(b);
        rest();
        hear(Heard::Swipe(3, Dir::Right));
        let open = wait_until(1500, || visible(switcher));
        rest();
        let held = visible(switcher) && fg() == b;
        hear(Heard::Lifted);
        let there = wait_until(1500, || fg() == a) && !visible(switcher);
        check("three fingers right hold the switcher open, and lifting them switches", open && held && there, format!("open {open}, held {held}, the window before is in front {there}"));
        rest();
        hear(Heard::Swipe(3, Dir::Right));
        hear(Heard::Step(1));
        hear(Heard::Step(-2));
        wait_until(1500, || visible(switcher));
        rest();
        hear(Heard::Lifted);
        rest();
        check("the swipe goes on and back, to where it began", fg() == a && !visible(switcher), format!("in front: the first window {}", fg() == a));

        hear(Heard::Swipe(3, Dir::Up));
        let up = wait_until(1500, || visible(view));
        rest();
        hear(Heard::Lifted);
        hear(Heard::Swipe(3, Dir::Up));
        rest();
        let stays = visible(view);
        hear(Heard::Swipe(3, Dir::Down));
        let down = wait_until(1500, || !visible(view));
        rest();
        let kept = unsafe { !IsIconic(a).as_bool() };
        check("three fingers up open Task View, down closes it", up && stays && down && kept, format!("open {up}, up again leaves it {stays}, closed {down}, no window minimized {kept}"));

        focus(a);
        rest();
        hear(Heard::Swipe(3, Dir::Down));
        let away = wait_until(2500, || unsafe { IsIconic(a).as_bool() && IsIconic(b).as_bool() });
        rest();
        hear(Heard::Swipe(3, Dir::Up));
        let back = wait_until(2500, || unsafe { !IsIconic(a).as_bool() && !IsIconic(b).as_bool() });
        check("three fingers down show the desktop, up brings the windows back", away && back && !visible(view), format!("minimized {away}, back {back}"));
        rest();

        let (n, at) = sys::desktops::read();
        if n > 1 {
            // To the left is the desktop on the right; from the last one, the other way about.
            let (go, home, want) = if at + 1 < n { (Dir::Left, Dir::Right, at + 1) } else { (Dir::Right, Dir::Left, at - 1) };
            hear(Heard::Swipe(4, go));
            let went = wait_until(2500, || sys::desktops::read().1 == want);
            std::thread::sleep(Duration::from_millis(800));
            hear(Heard::Swipe(4, home));
            let came = wait_until(2500, || sys::desktops::read().1 == at);
            check("four fingers move between the desktops", went && came, format!("{n} desktops; there {went}, back {came}"));
        } else {
            println!("one desktop: moving between them is not tried");
        }

        // Windows' own. What a Hull already running set aside stays so.
        println!("Hull can read the trackpad: {}", touchpad::readable());
        let was = touchpad::aside();
        util::with_mta(move || {
            let before = touchpad::explorer(false);
            touchpad::quiet([was[0], was[1], true, true]);
            let during = touchpad::explorer(false);
            touchpad::quiet(was);
            let after = touchpad::explorer(false);
            let ok = match (&before, &during, &after) {
                (Ok(b), Ok(d), Ok(a)) => d[2..] == [0, 0] && a == b && (was[2] || b[2] != 0),
                _ => false,
            };
            check("Windows' own swipes are set aside and put back", ok, format!("taps of 3, 4, swipes of 3, 4: {before:?}, then {during:?}, then {after:?}"));
        });
        let _ = dummy_proc.kill();
        let _ = second_proc.kill();
        std::thread::sleep(Duration::from_millis(300));
        unsafe {
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(120), use_config: true, ..Default::default() });
    let _ = driver.join();
    finish();
}

/// Moves the real pointer to a place on the main screen, pressing or letting go there.
fn point(x: i32, y: i32, flags: MOUSE_EVENT_FLAGS) {
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let mi = MOUSEINPUT { dx: (x * 65536 + w / 2) / w, dy: (y * 65536 + h / 2) / h, dwFlags: flags | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() };
        SendInput(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }], std::mem::size_of::<INPUT>() as i32);
    }
}

/// Where the other program's window is, and the height of each of its parts: files, promised files, another file, the place
/// to drop.
const CLIENT: (i32, i32, i32) = (900, 300, 120);

/// Files of the test's own, away from the temporary folder (what is there is copied).
fn shelf_files() -> Vec<String> {
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("hull-shelf-test"))).unwrap_or_default();
    let _ = std::fs::create_dir_all(dir.join("folder"));
    ["one.txt", "two words.txt", "three.txt"]
        .iter()
        .map(|n| {
            let _ = std::fs::write(dir.join(n), n);
            dir.join(n)
        })
        .chain([dir.join("folder")])
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// The other program: a window to drag out of, and to drop on.
fn shelf_client() {
    use windows::Win32::Foundation::{DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, HGLOBAL, OLE_E_ADVISENOTSUPPORTED, POINTL, S_OK};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::*;
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::core::{BOOL, HRESULT, Ref, implement};

    /// Two files that are nowhere on the disk, as a browser or a mail program has them: one in memory, one in a stream.
    #[implement(IDataObject)]
    struct Promises;
    const BODIES: [&[u8]; 2] = [b"in memory", b"in a stream"];

    fn memory(b: &[u8]) -> HGLOBAL {
        unsafe {
            let g = GlobalAlloc(GMEM_MOVEABLE, b.len()).expect("memory");
            std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(g) as *mut u8, b.len());
            let _ = GlobalUnlock(g);
            g
        }
    }

    impl Promises_Impl {
        fn format(f: &FORMATETC) -> (bool, bool) {
            let is = |n| f.cfFormat as u32 == unsafe { RegisterClipboardFormatW(n) };
            (is(w!("FileGroupDescriptorW")), is(w!("FileContents")))
        }
    }

    impl IDataObject_Impl for Promises_Impl {
        fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            let f = unsafe { &*f };
            let mut m = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
            match Self::format(f) {
                (true, _) => {
                    let mut b = 2u32.to_le_bytes().to_vec();
                    for (name, body) in ["web picture.png", "letter.pdf"].iter().zip(BODIES) {
                        let mut one = vec![0u8; 592];
                        one[0] = 0x40;
                        one[68] = body.len() as u8;
                        for (i, c) in name.encode_utf16().enumerate() {
                            one[72 + i * 2..74 + i * 2].copy_from_slice(&c.to_le_bytes());
                        }
                        b.extend(one);
                    }
                    m.u.hGlobal = memory(&b);
                }
                (_, true) if f.lindex == 0 => m.u.hGlobal = memory(BODIES[0]),
                (_, true) => {
                    m.tymed = TYMED_ISTREAM.0 as u32;
                    m.u.pstm = std::mem::ManuallyDrop::new(unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(BODIES[1])) });
                }
                _ => return Err(DV_E_FORMATETC.into()),
            }
            Ok(m)
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
            if Self::format(unsafe { &*f }) == (false, false) { DV_E_FORMATETC } else { S_OK }
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            DATA_S_SAMEFORMATETC
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
        fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
    }

    #[implement(IDropSource)]
    struct Source;
    impl IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
            if esc.as_bool() { DRAGDROP_S_CANCEL } else if keys.0 & MK_LBUTTON.0 == 0 { DRAGDROP_S_DROP } else { S_OK }
        }
        fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    #[implement(IDropTarget)]
    struct Here;
    impl IDropTarget_Impl for Here_Impl {
        fn DragEnter(&self, _: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
            self.DragOver(k, p, e)
        }
        fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
            unsafe {
                *e = if p.y > CLIENT.1 + CLIENT.2 * 3 { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
            Ok(())
        }
        fn DragLeave(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn Drop(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
            for f in d.as_ref().map(sys::files::files_of).unwrap_or_default() {
                println!("got {f}");
            }
            println!("dropped");
            let _ = std::io::stdout().flush();
            unsafe {
                *e = DROPEFFECT_COPY;
            }
            Ok(())
        }
    }

    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_LBUTTONDOWN {
            let files = shelf_files();
            match util::lparam_point(l).1 / CLIENT.2 {
                // From two places at once: a file and a folder.
                0 => _ = sys::files::drag(h, &[files[0].clone(), files[3].clone()]),
                1 => {
                    let (d, s): (IDataObject, IDropSource) = (Promises.into(), Source.into());
                    let mut e = DROPEFFECT_NONE;
                    let r = unsafe { DoDragDrop(&d, &s, DROPEFFECT_COPY, &mut e) };
                    println!("promised: {r:?} {}", e.0);
                }
                _ => _ = sys::files::drag(h, &files[1..3]),
            }
            return LRESULT(0);
        }
        if m == WM_DESTROY {
            unsafe { PostQuitMessage(0) }
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = OleInitialize(None);
        let h = make_window(w!("HullShelfClient"), w!("Hull shelf test"), Some(proc_), WS_POPUP | WS_VISIBLE, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, (CLIENT.0, CLIENT.1, 360, CLIENT.2 * 4));
        let t: IDropTarget = Here.into();
        RegisterDragDrop(h, &t).expect("a place to drop");
        println!("ready");
        let _ = std::io::stdout().flush();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Asks the UI thread.
fn ask<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    ui::ui_call(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(5)).ok()
}

/// The clipboard's text, when that is all there is: plain, not marked private. Nothing on it is no text.
fn only_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, EnumClipboardFormats, GetClipboardFormatNameW, OpenClipboard};
    let plain = unsafe {
        OpenClipboard(None).map_err(|e| crate::log!("selftest: the clipboard does not open: {e}")).ok()?;
        let mut f = EnumClipboardFormats(0);
        let (mut plain, empty) = (true, f == 0);
        while f != 0 {
            // Text in its three encodings, and the language it is in.
            // Beside them, what browsers and Windows note about where it is from; nobody pastes that.
            plain &= matches!(f, 1 | 7 | 13 | 16) || {
                let mut b = [0u16; 64];
                let n = GetClipboardFormatNameW(f, &mut b).max(0) as usize;
                let name = String::from_utf16_lossy(&b[..n]);
                name.starts_with("Chromium internal source") || ["CanIncludeInClipboardHistory", "DataObject", "Ole Private Data"].contains(&name.as_str())
            };
            f = EnumClipboardFormats(f);
        }
        let _ = CloseClipboard();
        if empty {
            return Some(String::new());
        }
        plain
    };
    match sys::clip::read() {
        Some(sys::clip::Copied::Text { text, .. }) if plain => Some(text),
        _ => None,
    }
}

/// A colour picked off the screen, with the real mouse.
fn picker() {
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect, GetDC, ReleaseDC};
    const COLOURS: [u32; 2] = [0x2dd4bf, 0xb4340f];
    const AT: (i32, i32, i32) = (700, 300, 200);
    /// Two squares side by side, each of one colour.
    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_ERASEBKGND {
            unsafe {
                let dc = GetDC(Some(h));
                for (i, c) in COLOURS.iter().enumerate() {
                    let bgr = (c & 0xFF) << 16 | (c & 0xFF00) | c >> 16;
                    let x = AT.2 * i as i32;
                    FillRect(dc, &RECT { left: x, top: 0, right: x + AT.2, bottom: AT.2 }, CreateSolidBrush(COLORREF(bgr)));
                }
                ReleaseDC(Some(h), dc);
            }
            return LRESULT(1);
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let driver = std::thread::spawn(|| {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid()) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_millis(2500));
        let mut saved = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut saved);
        }
        ask(|| {
            make_window(w!("HullPickerTest"), w!("Hull picker test"), Some(proc_), WS_POPUP | WS_VISIBLE, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, (AT.0, AT.1, AT.2 * 2, AT.2));
        });
        std::thread::sleep(Duration::from_millis(300));
        let shown = |h: HWND| ui::gdi::visible(h);
        let windows = || ask(|| ui::picker::windows().map(|w| [w.0.0 as isize, w.1.0 as isize, w.2.0 as isize])).flatten().unwrap_or_default().map(|h| HWND(h as *mut _));
        let [stage, lens, panel] = windows();
        let press = |x: i32, y: i32, right: bool| {
            let (down, up) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
            point(x, y, Default::default());
            std::thread::sleep(Duration::from_millis(80));
            point(x, y, down);
            std::thread::sleep(Duration::from_millis(50));
            point(x, y, up);
        };
        let click = |x: i32, y: i32| press(x, y, false);
        let clicks = |left: &'static str, right: &'static str| {
            ask(move || {
                let c = ui::config::Config { picker_format: "oklch".into(), picker_left: left.into(), picker_right: right.into(), ..Default::default() };
                ui::config::preview(&c);
            });
        };
        clicks("values", "values");
        let begin = || {
            ask(|| ui::commands::run("color-picker"));
            wait_until(2000, || shown(stage) && shown(lens))
        };
        for (i, want) in COLOURS.into_iter().enumerate() {
            let began = begin();
            std::thread::sleep(Duration::from_millis(200));
            if i == 0 {
                point(AT.0 + 40, AT.1 + 40, Default::default());
                std::thread::sleep(Duration::from_millis(200));
                let mut now = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
                let mut about = ICONINFO::default();
                unsafe {
                    let _ = GetCursorInfo(&mut now);
                    let _ = GetIconInfo(now.hCursor.into(), &mut about);
                }
                let ours = ask(ui::picker::dropper).unwrap_or(0);
                // It points with its middle.
                let r = ui::gdi::window_rect(lens);
                let near = r.right > AT.0 && r.left < AT.0 + 120;
                check("the pointer is the dropper, with the glass beside it", ours != 0 && now.hCursor.0 as isize == ours && about.xHotspot > 0 && about.xHotspot == about.yHotspot && near, format!("the dropper {}, points at {}, {}", now.hCursor.0 as isize == ours, about.xHotspot, about.yHotspot));
            }
            if i == 0 {
                let seen = ask(ui::picker::glass_seen).unwrap_or(0.0);
                check("the glass is on the screen, over everything", seen > 0.98, format!("{:.1}% of it", seen * 100.0));
            }
            // The last pixel of one square, or the first of the other.
            press(AT.0 + AT.2 - 1 + i as i32, AT.1 + 50, i == 1);
            let opened = wait_until(2000, || shown(panel) && !shown(stage) && !shown(lens));
            let got = ask(ui::picker::picked_last).unwrap_or_default();
            check(&format!("#{want:06x} is picked to the pixel with the {} button", ["left", "right"][i]), began && opened && got == want, format!("began {began}, values shown {opened}, picked #{got:06x}"));
            std::thread::sleep(Duration::from_millis(300));
        }

        // The values, copied with a click on each.
        let plain = ask(only_text).flatten();
        match plain {
            Some(before) => {
                let r = ui::gdi::window_rect(panel);
                let mut good = Vec::new();
                for (k, (name, v)) in ui::picker::values(COLOURS[1]).into_iter().enumerate() {
                    let (x, y) = ask(move || ui::picker::place_of(k)).flatten().unwrap_or_default();
                    click(r.left + x, r.top + y);
                    std::thread::sleep(Duration::from_millis(250));
                    let now = ask(only_text).flatten().unwrap_or_default();
                    good.push((now == v, format!("{name}: {now}")));
                }
                // Straight from the screen: nothing opens.
                clicks("copy", "cancel");
                begin();
                std::thread::sleep(Duration::from_millis(200));
                click(AT.0 + 20, AT.1 + 50);
                std::thread::sleep(Duration::from_millis(400));
                let now = ask(only_text).flatten().unwrap_or_default();
                let none = !shown(panel) && !shown(stage) && !shown(lens);
                check("a click on the colour copies it in the preferred format", none && now == ui::picker::values(COLOURS[0])[2].1, format!("{now}, nothing open {none}"));
                check("a click on a value copies it", good.iter().all(|g| g.0), good.iter().map(|g| g.1.as_str()).collect::<Vec<_>>().join(", "));
                ask(move || sys::clip::write(ours(w!("HullTaskbar")), &before));
            }
            None => println!("copying was not tried: the clipboard holds more than plain text"),
        }

        // Two kept with Shift: the pointer stays a dropper between them.
        clicks("values", "values");
        begin();
        std::thread::sleep(Duration::from_millis(200));
        key(0x10, false);
        click(AT.0 + 20, AT.1 + 50);
        std::thread::sleep(Duration::from_millis(250));
        let on = shown(stage) && shown(lens) && !shown(panel);
        key(0x10, true);
        for (zoom, to) in [(1, 3), (-1, 2)] {
            let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_WHEEL, mouseData: (zoom * 120) as u32, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() } } };
            unsafe { SendInput(&[i], std::mem::size_of::<INPUT>() as i32) };
            std::thread::sleep(Duration::from_millis(200));
            let now = ask(ui::picker::zoomed).unwrap_or_default();
            let seen = ask(ui::picker::glass_seen).unwrap_or(0.0);
            check(if zoom > 0 { "the wheel shows pixels bigger" } else { "and smaller again" }, now == to && seen > 0.98, format!("step {now}, {:.1}% of the glass seen", seen * 100.0));
        }
        click(AT.0 + AT.2 + 20, AT.1 + 50);
        let opened = wait_until(2000, || shown(panel) && !shown(stage));
        let got = ask(ui::picker::picked_all).unwrap_or_default();
        check("colours clicked with Shift are kept", on && opened && got == COLOURS, format!("went on {on}, {got:06x?}"));
        std::thread::sleep(Duration::from_millis(300));

        clicks("values", "cancel");
        let began = begin();
        press(AT.0 + 20, AT.1 + 50, true);
        let gone = wait_until(2000, || !shown(stage) && !shown(lens) && !shown(panel));
        check("the right button cancels when it is to", began && gone, format!("began {began}, gone {gone}"));

        let began = begin();
        key(0x1B, false);
        key(0x1B, true);
        let gone = wait_until(2000, || !shown(stage) && !shown(lens) && !shown(panel));
        check("Esc stops picking", began && gone, format!("began {began}, gone {gone}"));

        unsafe {
            let _ = SetCursorPos(saved.x, saved.y);
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(60), ..Default::default() });
    let _ = driver.join();
    finish();
}

/// Things dragged onto the shelf and out of it, with the real mouse. The dock is on the left edge, clear of a Hull that is
/// running.
fn shelf() {
    let (mut client, out) = helper("shelf-client");
    fn look(hide: bool, shelf: &'static str) {
        ask(move || {
            let mut c = ui::config::Config { dock_auto_hide: hide, dock_reserve: false, bar_reserve: false, dock_shelf: shelf.into(), dock_hide_delay: 0, ..Default::default() };
            c.set_edge(true, ui::config::Edge::Left);
            c.set_edge(false, ui::config::Edge::Right);
            ui::config::preview(&c);
        });
        std::thread::sleep(Duration::from_millis(900));
    }
    let middle = |item: &'static str| {
        let r = ask(move || ui::taskbar::item_rect(item, &ui::gdi::screen()).map(|r| r.1)).flatten()?;
        Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    };
    let glide = |from: (i32, i32), to: (i32, i32)| {
        for k in 1..=20 {
            point(from.0 + (to.0 - from.0) * k / 20, from.1 + (to.1 - from.1) * k / 20, Default::default());
            std::thread::sleep(Duration::from_millis(12));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let held = || ask(ui::shelf::held).unwrap_or_default();
    let driver = std::thread::spawn(move || {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid() && out.lock().unwrap().iter().any(|l| l == "ready")) {
            check("setup", false, "Hull or the other program did not start");
            return;
        }
        std::thread::sleep(Duration::from_millis(2500));
        let mut saved = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut saved);
        }
        let part = |k: i32| (CLIENT.0 + 180, CLIENT.1 + CLIENT.2 * k + CLIENT.2 / 2);
        // Picks up part `k` of the other program, and takes it to the dock, by way of `by`; returns where the shelf came out.
        let carry = |k: i32, by: (i32, i32)| {
            let from = part(k);
            point(from.0, from.1, Default::default());
            std::thread::sleep(Duration::from_millis(80));
            point(from.0, from.1, MOUSEEVENTF_LEFTDOWN);
            std::thread::sleep(Duration::from_millis(120));
            glide(from, by);
            std::thread::sleep(Duration::from_millis(600));
            (by, middle("shelf"))
        };
        let drop_there = |(by, to): ((i32, i32), Option<(i32, i32)>)| {
            let at = to.unwrap_or(by);
            glide(by, at);
            point(at.0, at.1, MOUSEEVENTF_LEFTUP);
            std::thread::sleep(Duration::from_millis(700));
            to.is_some()
        };

        look(false, "auto");
        let start = middle("start").unwrap_or((30, 500));
        let before = middle("shelf").is_none();
        let came = drop_there(carry(0, start));
        let h = held();
        check("files dragged to the dock find the shelf, and wait there", before && came && h.len() == 2 && h[0].ends_with("one.txt") && h[1].ends_with("folder"), format!("not there before {before}, came out {came}, holds {h:?}"));

        drop_there(carry(1, start));
        let h = held();
        let read = |n: &str| h.iter().find(|p| p.ends_with(n)).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        check("what is no file yet becomes one", h.len() == 4 && read("web picture.png") == "in memory" && read("letter.pdf") == "in a stream", format!("{:?}", &h[h.len().min(2)..]));

        look(true, "auto");
        point(CLIENT.0 - 100, CLIENT.1, Default::default());
        std::thread::sleep(Duration::from_millis(1200));
        let hidden = ask(|| ui::with_app(|a| a.dock_reveal.value())).flatten().unwrap_or(1.0) < 0.1;
        // Along the edge, beside the start button.
        let came = drop_there(carry(2, (0, start.1)));
        let h = held();
        check("a hidden dock comes out for a drag", hidden && came && h.len() == 6, format!("hidden before {hidden}, holds {}", h.len()));

        look(false, "auto");
        let all = held();
        if let Some(at) = middle("shelf") {
            point(at.0, at.1, Default::default());
            std::thread::sleep(Duration::from_millis(150));
            point(at.0, at.1, MOUSEEVENTF_LEFTDOWN);
            std::thread::sleep(Duration::from_millis(80));
            glide(at, part(3));
            let to = part(3);
            point(to.0, to.1, MOUSEEVENTF_LEFTUP);
        }
        wait_until(3000, || out.lock().unwrap().iter().any(|l| l == "dropped"));
        std::thread::sleep(Duration::from_millis(300));
        let got: Vec<String> = out.lock().unwrap().iter().filter_map(|l| l.strip_prefix("got ").map(str::to_string)).collect();
        let left = held().len();
        let still = all.iter().all(|p| std::path::Path::new(p).exists());
        check("the tile drags everything out, and is empty then", got.len() == 6 && got == all && left == 0 && still, format!("arrived {}, left {left}, every file still where it was {still}", got.len()));

        look(false, "off");
        let (by, to) = carry(0, start);
        point(by.0, by.1, MOUSEEVENTF_LEFTUP);
        std::thread::sleep(Duration::from_millis(400));
        check("switched off, it stays away", to.is_none() && held().is_empty(), format!("came out {}", to.is_some()));

        unsafe {
            let _ = SetCursorPos(saved.x, saved.y);
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(90), ..Default::default() });
    let _ = driver.join();
    let _ = client.kill();
    if let Some(d) = shelf_files().first().and_then(|f| std::path::Path::new(f).parent()) {
        let _ = std::fs::remove_dir_all(d);
    }
    let _ = std::fs::remove_dir_all(sys::files::folder());
    finish();
}

fn dock() {
    let (mut dummy_proc, dummy_out) = helper("dummy");
    let driver = std::thread::spawn(move || {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid() && dummy_out.lock().unwrap().iter().any(|l| l == "ready")) {
            check("setup", false, "Hull did not start");
            return;
        }
        // The user's dock, kept in sight: its tiles are clicked where they are.
        ask(|| {
            let c = ui::config::Config { dock_auto_hide: false, ..(*ui::config::get()).clone() };
            ui::config::preview(&c);
        });
        std::thread::sleep(Duration::from_millis(3000));
        let dummy = unsafe { FindWindowW(w!("HullTestWindow"), None) }.unwrap_or_default();
        let mut saved = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut saved);
        }
        let tile = |exe: &str| -> Option<(i32, i32)> {
            let exe = exe.to_string();
            let (tx, rx) = std::sync::mpsc::channel();
            ui::ui_call(move || {
                let _ = tx.send(ui::taskbar::tile_of(&exe));
            });
            rx.recv_timeout(Duration::from_secs(5)).ok().flatten()
        };
        let click = |at: (i32, i32)| {
            point(at.0, at.1, Default::default());
            std::thread::sleep(Duration::from_millis(60));
            point(at.0, at.1, MOUSEEVENTF_LEFTDOWN);
            std::thread::sleep(Duration::from_millis(40));
            point(at.0, at.1, MOUSEEVENTF_LEFTUP);
        };
        let iconic = |h: HWND| unsafe { IsIconic(h).as_bool() };
        let me = ui::pins::own_exe();

        // One window: away, and back.
        focus(dummy);
        std::thread::sleep(Duration::from_millis(400));
        match tile(&me) {
            Some(at) => {
                let before = if fg() == dummy { "the test window".to_string() } else { exe_of(fg()) };
                click(at);
                let away = wait_until(1500, || iconic(dummy));
                std::thread::sleep(Duration::from_millis(600));
                click(at);
                let back = wait_until(1500, || !iconic(dummy) && fg() == dummy);
                std::thread::sleep(Duration::from_millis(600));
                click(at);
                let again = wait_until(1500, || iconic(dummy));
                check("a click on an open app's tile minimizes it, the next brings it back", away && back && again, format!("in front before: {before}; minimized {away}, back in front {back}, minimized again {again}"));
            }
            None => _ = check("a click on an open app's tile", false, "no tile for the test window"),
        }

        // A second window of the app, in front of the first.
        sys::tasks::activate(dummy);
        wait_until(1500, || fg() == dummy);
        let (mut second_proc, _) = helper("dummy");
        let pid = second_proc.id();
        let find = || sys::tasks::list().into_iter().find(|t| t.pid == pid).map(|t| t.hwnd);
        wait_until(3000, || find().is_some());
        let second = find().unwrap_or_default();
        unsafe {
            let _ = SetWindowPos(second, None, 340, 260, 900, 640, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        focus(second);
        point(700, 100, Default::default());
        std::thread::sleep(Duration::from_millis(1000));
        if let Some(at) = tile(&me) {
            point(at.0, at.1, Default::default());
            let card = wait_until(1500, || visible(w!("HullPeek")));
            std::thread::sleep(Duration::from_millis(400));
            let r = frame(ours(w!("HullPeek")));
            // The first window's picture, at the card's start.
            let (cx, cy) = (r.left + (r.right - r.left) / 4, r.top + (r.bottom - r.top) / 4);
            // As a hand does: there in steps.
            for k in 1..=12 {
                point(at.0 + (cx - at.0) * k / 12, at.1 + (cy - at.1) * k / 12, Default::default());
                std::thread::sleep(Duration::from_millis(12));
            }
            // Over the window in front, where the first one is.
            let over = || {
                let mut h = ours(w!("HullGlance"));
                let here = near(frame(h), frame(dummy));
                while let Ok(next) = unsafe { GetWindow(h, GW_HWNDNEXT) } {
                    if next == second {
                        return here && visible(w!("HullGlance"));
                    }
                    h = next;
                }
                false
            };
            let glance = wait_until(1500, over);
            std::thread::sleep(Duration::from_millis(2500));
            let stays = visible(w!("HullPeek")) && over();
            let in_front = fg() == second;
            if std::env::args().any(|a| a == "--keep") {
                println!("look now");
                let _ = std::io::stdout().flush();
                std::thread::sleep(Duration::from_secs(6));
            }
            point(700, 100, Default::default());
            let gone = wait_until(1500, || !visible(w!("HullPeek")) && !visible(w!("HullGlance")));
            check("a preview stays while the pointer is on it, and shows its window", card && glance && stays && in_front && gone, format!("card {card}, window shown {glance}, both stay {stays}, nothing took the focus {in_front}, gone with the pointer {gone}"));
        }
        if let Some(at) = tile(&me) {
            focus(second);
            std::thread::sleep(Duration::from_millis(300));
            let before = exe_of(fg());
            click(at);
            let one = wait_until(1500, || iconic(second)) && !iconic(dummy);
            std::thread::sleep(Duration::from_millis(500));
            check("with two windows, a click minimizes the one in front", one, format!("{one}, the other is left {}; in front before: {before}", !iconic(dummy)));
        }
        let _ = second_proc.kill();

        // Started from the dock and from search.
        let charmap = format!("{}\\System32\\charmap.exe", std::env::var("SystemRoot").unwrap_or_default());
        let calc = CALC.to_string();
        for (what, from, name) in [(charmap.clone(), "pin", "Character Map"), (calc.clone(), "pin", "Calculator"), (charmap, "search", "Character Map"), (calc, "search", "Calculator")] {
            let window = || sys::tasks::list().into_iter().find(|t| t.title == name).map(|t| t.hwnd);
            if window().is_some() {
                check(&format!("{name} from {from}"), false, "it is open already: left alone");
                continue;
            }
            focus(dummy);
            std::thread::sleep(Duration::from_millis(400));
            let held = timed(move || {
                if from == "pin" {
                    ui::pins::launch(&what, &[]);
                } else {
                    ui::launcher::open_with(name);
                }
            });
            if from == "search" {
                std::thread::sleep(Duration::from_millis(500));
                tap(0x0D);
            }
            let front = wait_until(8000, || window().is_some_and(|h| fg() == h));
            std::thread::sleep(Duration::from_millis(1200));
            let stays = window().is_some_and(|h| fg() == h);
            check(&format!("{name} from {from} opens in front"), front && stays, format!("came to the front {front}, stayed {stays}; the dock was held up {:.1} ms; in front: {}", held.map_or(0.0, |h| h.1), exe_of(fg())));
            if let Some(h) = window() {
                sys::tasks::close(h);
                wait_until(3000, || window().is_none());
            }
        }
        unsafe {
            let _ = SetCursorPos(saved.x, saved.y);
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { no_startup: true, quit_after: Some(120), use_config: true, ..Default::default() });
    let _ = driver.join();
    let _ = dummy_proc.kill();
    finish();
}

/// A click on a notification, wherever it shows (the card in the corner, the island, the panel), brings its app to the
/// front with the keyboard: a window behind another, a minimized one, and an app that has to start.
fn notes() {
    let (mut dummy_proc, dummy_out) = helper("dummy");
    let driver = std::thread::spawn(move || {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid() && dummy_out.lock().unwrap().iter().any(|l| l == "ready")) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_millis(3000)); // the list of apps is read
        ui::notif::SAMPLES.store(true, std::sync::atomic::Ordering::SeqCst);
        let dummy = unsafe { FindWindowW(w!("HullTestWindow"), None) }.unwrap_or_default();
        let mut saved = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut saved);
        }
        let click = |x: i32, y: i32, right: bool| {
            for flags in if right { [MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP] } else { [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] } {
                unsafe {
                    let _ = SetCursorPos(x, y);
                    let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, dwExtraInfo: sys::keys::TEST_MARK, ..Default::default() } } };
                    SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        };
        for (app, app_id, exe) in [("Character Map", "", "charmap.exe"), ("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "ApplicationFrameHost.exe")] {
            let window = || sys::tasks::list().into_iter().find(|t| if app == "Calculator" { t.title == app } else { t.exe.as_deref().is_some_and(|e| util::file_name(e).eq_ignore_ascii_case(exe)) }).map(|t| t.hwnd);
            if window().is_some() {
                check(&format!("{app} is closed to begin with"), false, "it is open: left alone");
                continue;
            }
            for place in ["card", "island", "panel"] {
                for state in ["not running", "behind", "minimized"] {
                    if state == "minimized" && let Some(h) = window() {
                        sys::tasks::minimize(h);
                        wait_until(1500, || unsafe { IsIconic(h).as_bool() });
                    }
                    focus(dummy);
                    std::thread::sleep(Duration::from_millis(1300)); // the dock's list is read every second
                    let item = ui::notif::Item { id: 9100, app: app.into(), title: "Hull self-test".into(), body: "A click opens its app.".into(), app_id: app_id.into(), ..Default::default() };
                    let (class, show): (_, Box<dyn FnOnce() + Send>) = match place {
                        "card" => (w!("HullToast"), Box::new(move || ui::popup::note(item))),
                        "island" => (w!("HullIsland"), Box::new(move || ui::island::note(item))),
                        _ => (
                            w!("HullNotifPanel"),
                            Box::new(move || {
                                ui::with_app(|a| a.notif.items = vec![item]);
                                ui::notif::toggle_panel();
                            }),
                        ),
                    };
                    let _ = timed(show);
                    let shown = wait_until(2000, || visible(class));
                    std::thread::sleep(Duration::from_millis(500));
                    let r = frame(ours(class));
                    // The island hangs from the top of its window.
                    let y = if place == "island" { r.top + (r.bottom - r.top) / 4 } else { (r.top + r.bottom) / 2 };
                    click((r.left + r.right) / 2, y, false);
                    let front = wait_until(6000, || window().is_some_and(|h| fg() == h && !unsafe { IsIconic(h).as_bool() }));
                    std::thread::sleep(Duration::from_millis(900));
                    let stays = window().is_some_and(|h| fg() == h);
                    check(&format!("{place}: {app} {state}"), shown && front && stays, format!("shown {shown}, came to the front {front}, stayed {stays}; in front: {} ({})", exe_of(fg()), util::class_name(fg())));
                }
                if let Some(h) = window() {
                    sys::tasks::close(h);
                    wait_until(3000, || window().is_none());
                }
            }
        }
        // A right click on a screenshot's notification: the latest one saved here opens in Snipping Tool's editor.
        let snips = || sys::tasks::list().into_iter().filter(|t| t.exe.as_deref().is_some_and(|e| util::file_name(e).eq_ignore_ascii_case("SnippingTool.exe"))).map(|t| t.hwnd).collect::<Vec<_>>();
        match ui::notif::latest_screenshot() {
            Some(when) if snips().is_empty() => {
                focus(dummy);
                let item = ui::notif::Item { id: 9100, app: "Snipping Tool".into(), title: "Hull self-test".into(), body: "A right click opens the editor.".into(), app_id: "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into(), when, ..Default::default() };
                let _ = timed(move || ui::popup::note(item));
                wait_until(2000, || visible(w!("HullToast")));
                std::thread::sleep(Duration::from_millis(500));
                let r = frame(ours(w!("HullToast")));
                click((r.left + r.right) / 2, (r.top + r.bottom) / 2, true);
                let front = wait_until(12_000, || snips().contains(&fg()));
                std::thread::sleep(Duration::from_millis(1500));
                check("a right click on a screenshot's notification opens Snipping Tool in front", front && snips().contains(&fg()), format!("came to the front {front}; in front: {} ({})", exe_of(fg()), util::class_name(fg())));
                if std::env::args().any(|a| a == "--keep") {
                    std::thread::sleep(Duration::from_secs(15)); // to look at it
                }
                for h in snips() {
                    sys::tasks::close(h);
                }
            }
            Some(_) => _ = check("Snipping Tool is closed to begin with", false, "it is open: left alone"),
            None => println!("no saved screenshot here: the editor is not tried"),
        }
        unsafe {
            let _ = SetCursorPos(saved.x, saved.y);
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { banners: true, no_startup: true, quit_after: Some(180), ..Default::default() });
    let _ = driver.join();
    let _ = dummy_proc.kill();
    finish();
}

fn banner() {
    let driver = std::thread::spawn(|| {
        if !wait_until(10_000, || !ours(w!("HullTaskbar")).is_invalid()) {
            check("setup", false, "Hull did not start");
            return;
        }
        std::thread::sleep(Duration::from_secs(5)); // the first poll of Windows' list is the baseline
        let before = ui::notif::BANNERS_SHOWN.load(std::sync::atomic::Ordering::SeqCst);
        let show = format!(
            "$m=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime];\
             $x=$m::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02);\
             $t=$x.GetElementsByTagName('text');\
             [void]$t.Item(0).AppendChild($x.CreateTextNode('Hull self-test'));\
             [void]$t.Item(1).AppendChild($x.CreateTextNode('A test notification. It is removed again in a few seconds.'));\
             $n=[Windows.UI.Notifications.ToastNotification]::new($x); $n.Tag='hull-selftest'; $n.Group='hull';\
             $m::CreateToastNotifier('{PS_AUMID}').Show($n)"
        );
        let posted = powershell(&show);
        check("a test notification is posted through Windows", posted, "from Windows PowerShell's app ID");
        let shown = wait_until(12_000, || ui::notif::BANNERS_SHOWN.load(std::sync::atomic::Ordering::SeqCst) > before && ui::island::MODE.load(std::sync::atomic::Ordering::SeqCst) == 2);
        let what = ui::notif::LAST_BANNER.lock().map(|s| s.clone()).unwrap_or_default();
        // Only whether it matched: a real notification arriving at the same moment must not end up in the output.
        check("the island shows it", shown && what == "Hull self-test", format!("banner showed the test notification: {}", what == "Hull self-test"));
        let logo = sys::notify::list().ok().and_then(|l| l.into_iter().find(|t| t.title == "Hull self-test")).and_then(|t| t.logo).map(|i| (i.w, i.h));
        check("it carries the app's logo", logo.is_some(), format!("logo {logo:?}"));
        let removed = powershell(&format!(
            "$m=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime];\
             $m::History.Remove('hull-selftest','hull','{PS_AUMID}')"
        ));
        check("the test notification is removed again", removed, "");
        std::thread::sleep(Duration::from_secs(1));
        unsafe {
            let _ = PostMessageW(Some(ours(w!("HullTaskbar"))), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
    ui::run(ui::Options { banners: true, no_startup: true, quit_after: Some(60), ..Default::default() });
    let _ = driver.join();
    finish();
}
