//! Starting an app, so that it opens in front and has the keyboard.
//!
//! Windows lets a new program come forward only when the one in front started it. Hull's dock never takes the focus, so it
//! is not: programs would open behind the window in use. Hull therefore hands its right on, and watches for the app's
//! window for a while and brings it forward itself when Windows did not. A window the user has gone to meanwhile is left in
//! front.
//!
//! Starting happens on a thread of its own: Windows can take its time over it, and the dock has to answer meanwhile.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HWND};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::with_app;
use crate::sys::{self, apps::{self, Entry, Target}, tasks::Task};
use crate::util;

pub const TIMER_OPENING: usize = 46;
/// How often the windows are looked at meanwhile.
const EVERY_MS: u32 = 120;
/// How long a program may take to show its window, and how long its later ones (after a splash screen) are still brought
/// forward.
const PATIENCE: Duration = Duration::from_secs(20);
const AFTER: Duration = Duration::from_secs(3);

/// What is known of the app that was started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    pub exe: Option<String>,
    pub id: Option<String>,
}

impl Want {
    pub fn of(target: &Target) -> Want {
        match target {
            Target::Packaged(id) => Want { id: Some(id.clone()), exe: None },
            // A document opens in some other program.
            Target::Path(p) if p.to_ascii_lowercase().ends_with(".exe") => Want { exe: Some(p.clone()), id: None },
            _ => Want::default(),
        }
    }

    /// Whether a window's program (and app ID) is the app's: the same, or one beside or below it, as a starter's is. With
    /// nothing known, any is. Pure.
    fn fits(&self, exe: Option<&str>, id: Option<&str>) -> bool {
        if self.exe.is_none() && self.id.is_none() {
            return true;
        }
        if self.id.as_deref().is_some_and(|w| id.is_some_and(|i| i.eq_ignore_ascii_case(w))) {
            return true;
        }
        let (Some(want), Some(exe)) = (&self.exe, exe) else { return false };
        let (want, exe) = (want.to_lowercase(), exe.to_lowercase());
        let folder = want.rsplit_once('\\').map(|f| f.0).unwrap_or("");
        // Windows' own folder holds programs that have nothing to do with each other.
        want == exe || (folder.matches('\\').count() > 1 && !folder.contains("\\windows\\") && exe.starts_with(&format!("{folder}\\")))
    }
}

struct Opening {
    want: Want,
    until: Instant,
    /// When it was asked for, to tell the programs started since.
    since: u64,
    /// The window in front then, and those that were open.
    front: isize,
    known: HashSet<isize>,
    /// Seen in front: not touched again.
    came: HashSet<isize>,
}

thread_local! {
    static OPENING: RefCell<Option<Opening>> = const { RefCell::new(None) };
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// Whether the program of a window was started after `since`.
fn started_since(pid: u32, since: u64) -> bool {
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let (mut c, mut e, mut k, mut u) = Default::default();
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        ok && ticks(c) >= since
    }
}

/// Starts something (`f`, on a thread of its own) whose window is to come to the front.
pub fn start(name: &str, want: Want, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let front = sys::tasks::front();
    let known = sys::tasks::list().iter().map(|t| t.hwnd.0 as isize).collect();
    let since = ticks(unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() });
    OPENING.with(|o| *o.borrow_mut() = Some(Opening { want, until: Instant::now() + PATIENCE, since, front: front.0 as isize, known, came: HashSet::new() }));
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if let Some(h) = with_app(|a| a.taskbar.hwnd) {
            let _ = SetTimer(Some(h), TIMER_OPENING, EVERY_MS, None);
        }
    }
    let name = name.to_string();
    let _ = std::thread::Builder::new().name("hull-launch".into()).spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let r = f();
        if let Err(e) = &r {
            super::ui_call(stop);
            if !refused_by_user(e) {
                let text = format!("Could not open {name}");
                super::ui_call(move || super::island::hint(super::draw::icon::WARN, text));
            }
        }
        super::post_mail(super::Mail::Log(match r {
            Ok(()) => format!("started {name}"),
            Err(e) => format!("not started: {e}"),
        }));
    });
}

/// Whether nothing went wrong: somebody said no when Windows asked whether the program may make changes
/// (`ERROR_CANCELLED`). Pure.
fn refused_by_user(e: &str) -> bool {
    e.contains("0x800704C7")
}

/// Starts an app or opens a file that search listed.
pub fn entry(e: Entry) {
    let want = match &e.link {
        Some((program, _)) => Want::of(&Target::Path(program.clone())),
        None => Want::of(&e.target),
    };
    start(&e.name.clone(), want, move || apps::launch_entry(&e));
}

/// Starts what an app ID or a path stands for.
pub fn target(t: Target) {
    start("the app", Want::of(&t), move || apps::launch(&t));
}

/// Starts a program by its path.
pub fn program(path: String, args: String) {
    let name = util::file_name(&path).to_string();
    start(name.strip_suffix(".exe").unwrap_or(&name), Want { exe: Some(path.clone()), id: None }, move || apps::run_program(&path, &args));
}

/// Opens a Settings page or any other address.
pub fn uri(uri: impl Into<String>) {
    let uri = uri.into();
    start("the page", Want::default(), move || apps::open_uri(&uri));
}

fn stop() {
    OPENING.with(|o| o.borrow_mut().take());
    if let Some(h) = with_app(|a| a.taskbar.hwnd) {
        unsafe {
            let _ = KillTimer(Some(h), TIMER_OPENING);
        }
    }
}

/// Whether the app's window may take the front from this one: the one that was there when it was asked for, one of Hull's,
/// the desktop, or nothing. Any other the user went to.
fn may_take(o: &Opening, fg: HWND) -> bool {
    fg.is_invalid()
        || fg.0 as isize == o.front
        || util::window_pid(fg) == std::process::id()
        || matches!(util::class_name(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
        // A window of the app itself, such as its splash screen.
        || !o.known.contains(&(fg.0 as isize)) && started_since(util::window_pid(fg), o.since)
}

/// The timer, or a window that flashes: one Windows did not let come forward.
pub fn look(flashes: Option<HWND>) {
    if OPENING.with(|o| o.borrow().is_none()) {
        return;
    }
    if flashes.is_none() {
        super::taskbar::refresh_tasks();
    }
    let open: Vec<(Task, Option<String>)> =
        with_app(|a| a.taskbar.tasks.iter().map(|t| (t.clone(), a.taskbar.app_ids.get(&(t.hwnd.0 as isize)).cloned().flatten())).collect()).unwrap_or_default();
    let fg = sys::tasks::front();
    let (bring, over) = OPENING.with(|o| {
        let mut o = o.borrow_mut();
        let Some(o) = o.as_mut() else { return (None, false) };
        let mut bring = None;
        for (t, id) in &open {
            let k = t.hwnd.0 as isize;
            let new = !o.known.contains(&k);
            // Hull's own are not what was started.
            if o.came.contains(&k) || !(new && !t.minimized || flashes == Some(t.hwnd)) || t.pid == std::process::id() {
                continue;
            }
            if !(o.want.fits(t.exe.as_deref(), id.as_deref()) || new && started_since(t.pid, o.since)) {
                continue;
            }
            if sys::tasks::in_front(t.hwnd) {
                o.came.insert(k);
                o.until = o.until.min(Instant::now() + AFTER);
            } else if may_take(o, fg) {
                bring = Some(t.hwnd);
            }
        }
        (bring, Instant::now() > o.until)
    });
    if let Some(h) = bring {
        crate::log!("opening: brought to the front");
        sys::tasks::activate(h);
    }
    if over {
        stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_no_to_windows_is_no_failure() {
        let said = |code: i32| format!("could not open taskmgr.exe: {}", windows::core::Error::from_hresult(windows::core::HRESULT(code)));
        assert!(refused_by_user(&said(0x800704C7u32 as i32)));
        assert!(!refused_by_user(&said(0x80070002u32 as i32)));
    }

    #[test]
    fn whose_window_it_is() {
        let exe = |p: &str| Want { exe: Some(p.into()), id: None };
        assert!(exe(r"C:\Apps\Discord\Update.exe").fits(Some(r"c:\apps\discord\app-1.0\Discord.exe"), None), "a starter's app");
        assert!(!exe(r"C:\Apps\Discord\Update.exe").fits(Some(r"C:\Apps\Other\other.exe"), None));
        assert!(!exe(r"C:\Windows\System32\charmap.exe").fits(Some(r"C:\Windows\System32\notepad.exe"), None));
        assert!(!exe(r"C:\tool.exe").fits(Some(r"C:\Apps\Other\other.exe"), None), "not everything on the disk");
        let id = Want { id: Some("Calc_8!App".into()), exe: None };
        assert!(id.fits(Some("ApplicationFrameHost.exe"), Some("calc_8!app")) && !id.fits(None, None));
        assert!(Want::default().fits(None, None), "a page opens in any program");
        assert_eq!(Want::of(&Target::Path(r"C:\a.pdf".into())), Want::default());
    }
}
