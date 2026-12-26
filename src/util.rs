//! Small helpers shared by every module: wide strings, logging, a few window facts.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};
use windows::core::PWSTR;

/// A string as a NUL-terminated UTF-16 buffer for Win32.
pub fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// UTF-16 up to the first NUL (or the end) as a Rust string.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()
}

/// A `PWSTR` that Windows allocated, as a Rust string (the caller frees it).
pub unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}

pub fn window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        from_wide(&buf[..n.max(0) as usize])
    }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    from_wide(&buf[..n.max(0) as usize])
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The full path of a process's program, when it can be read (not for elevated processes of other users).
pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        ok.then(|| from_wide(&buf[..len as usize]))
    }
}

/// Whether a window belongs to an explorer.exe process (not to another shell or tray host, such as RustyFiles' dock).
pub fn is_explorer_window(hwnd: HWND) -> bool {
    process_path(window_pid(hwnd)).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("explorer.exe"))
}

/// The file name of a path, without folders.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn loword(v: usize) -> u16 {
    (v & 0xFFFF) as u16
}

pub fn hiword(v: usize) -> u16 {
    ((v >> 16) & 0xFFFF) as u16
}

pub fn makelong(lo: u16, hi: u16) -> u32 {
    (lo as u32) | ((hi as u32) << 16)
}

/// Mouse position packed in an `LPARAM` (signed: multi-monitor setups have negative coordinates).
pub fn lparam_point(l: LPARAM) -> (i32, i32) {
    let x = (l.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((l.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

/// Log line to stderr with the time since start. Release builds have no console, so this is for dev builds.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {{
        if !$crate::util::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!("[hull {:>8.3}] {}", $crate::util::uptime(), format!($($arg)*));
        }
    }};
}

/// No log lines: this run is a command typed in a terminal.
pub static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub fn uptime() -> f64 {
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// Runs `f` with COM initialised on this thread (multithreaded apartment), for worker threads.
pub fn with_mta<R>(f: impl FnOnce() -> R) -> R {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let r = f();
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    r
}

/// Waits up to `ms` for process `pid` to end (returns at once when it is not running).
pub fn wait_for_exit(pid: u32, ms: u32) -> bool {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let gone = WaitForSingleObject(h, ms) == windows::Win32::Foundation::WAIT_OBJECT_0;
        let _ = windows::Win32::Foundation::CloseHandle(h);
        gone
    }
}

/// Ends Hull at once. An ordinary return first lets go of every object other programs lent us, and one that does not answer
/// would keep a Hull without windows running for good, its files in use.
pub fn end_process(code: u32) -> ! {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}
/// Wakes a thread that waits: what a worker sleeps on instead of for a fixed time.
pub struct Bell(std::sync::Mutex<bool>, std::sync::Condvar);

impl Bell {
    pub const fn new() -> Bell {
        Bell(std::sync::Mutex::new(false), std::sync::Condvar::new())
    }

    pub fn ring(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.1.notify_one();
    }

    /// Waits for a ring (one that came while nobody waited counts), at most this long. Returns whether there was one.
    pub fn wait(&self, most: std::time::Duration) -> bool {
        let rung = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (mut rung, _) = self.1.wait_timeout_while(rung, most, |r| !*r).unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *rung)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bell_wakes_and_is_not_missed() {
        use std::time::{Duration, Instant};
        static B: Bell = Bell::new();
        assert!(!B.wait(Duration::from_millis(5)));
        B.ring();
        B.ring();
        assert!(B.wait(Duration::from_secs(20)), "rung before");
        assert!(!B.wait(Duration::from_millis(5)), "once");
        let t = Instant::now();
        let h = std::thread::spawn(|| B.wait(Duration::from_secs(20)));
        B.ring();
        assert!(h.join().unwrap() && t.elapsed() < Duration::from_secs(10));
    }
}
