//! komorebi's workspaces. It is asked over its Unix socket, and writes to a named pipe of Hull's whenever something changes:
//! a line of JSON with all it knows, the first one as soon as it was asked to.
//!
//! It writes while everything else in it waits, so a pipe that nobody reads would stop the user's windows from being
//! arranged: `follow` does nothing slow between two reads.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinSock::*;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{HRESULT, HSTRING};

use super::{Go, Screen, Space, called};
use crate::cli::json::J;

/// No state of komorebi's is anywhere near this long.
const MOST: usize = 4 << 20;
/// How long komorebi gets to answer, in milliseconds. While it is paused it does not.
const PATIENCE: u32 = 2000;

/// Its folder, where its socket is while it runs.
pub fn home() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_default().join("komorebi")
}

/// A new name each time. While it starts, komorebi keeps requests for later: it may open the pipe of one Hull has given up
/// by then. If a later try had that name too, komorebi would wait for it for 20 seconds, and nothing else of it would work.
fn pipe_name() -> String {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    format!("hull-workspaces-{}-{}", std::process::id(), TRIES.fetch_add(1, Ordering::Relaxed))
}

/// Tells what komorebi's workspaces are, now and whenever they change, until it ends or `told` says that it is enough. False:
/// it could not be asked. Waits: on a thread of its own.
pub fn follow(mut told: impl FnMut(Vec<Screen>) -> bool) -> bool {
    let name = pipe_name();
    let Some(mut pipe) = Pipe::new(&name) else { return false };
    if !ask("AddSubscriberPipe", J::s(&name)) || !pipe.joined(PATIENCE) {
        return false;
    }
    let mut lines = Lines::default();
    while let Some(part) = pipe.read() {
        match lines.push(part) {
            Ok(Some(l)) => {
                if let Some(v) = J::parse(&l).and_then(|said| read(said.get("state")?))
                    && !told(v)
                {
                    break;
                }
            }
            Ok(None) => {}
            Err(TooLong) => break,
        }
    }
    true
}

/// Goes to a workspace: the screen's place and its own on it. Waits: on a worker thread.
pub fn go(monitor: usize, workspace: usize) {
    ask("FocusMonitorWorkspaceNumber", J::A(vec![J::N(monitor as f64), J::N(workspace as f64)]));
}

/// The list under a name, which komorebi keeps in "elements".
fn all<'a>(v: &'a J, name: &str) -> &'a [J] {
    v.get(name).and_then(|x| x.get("elements")).map_or(&[], J::list)
}

/// What it says of itself, as screens. None: this is something else. Pure.
fn read(state: &J) -> Option<Vec<Screen>> {
    let screen = |(m, s): (usize, &J)| {
        // Its other two sides are a width and a height.
        let size = s.get("size")?;
        let at = (size.get("left")?.num()? as i32, size.get("top")?.num()? as i32);
        let here = s.get("workspaces")?.get("focused")?.num()? as usize;
        let space = |(i, w): (usize, &J)| Space {
            name: called(w.get("name").and_then(J::str), i),
            here: i == here,
            filled: !all(w, "containers").is_empty() || !all(w, "floating_windows").is_empty() || w.get("monocle_container").is_some() || w.get("maximized_window").is_some(),
            go: Go::Komorebi(m, i),
        };
        Some(Screen { at: Some(at), spaces: all(s, "workspaces").iter().enumerate().map(space).collect() })
    };
    let v: Vec<Screen> = all(state, "monitors").iter().enumerate().filter_map(screen).filter(|s| !s.spaces.is_empty()).collect();
    (!v.is_empty()).then_some(v)
}

// ----------------------------------------------------------------------------------------------------------------- lines

/// Puts lines back together that arrive in pieces.
#[derive(Default)]
struct Lines(Vec<u8>);

#[derive(Debug, PartialEq)]
struct TooLong;

impl Lines {
    /// Takes the next piece. The last line that is whole now: each says everything, so the ones before it are old.
    fn push(&mut self, part: &[u8]) -> Result<Option<String>, TooLong> {
        let had = self.0.len();
        self.0.extend_from_slice(part);
        let Some(end) = part.iter().rposition(|b| *b == b'\n').map(|i| had + i) else {
            return if self.0.len() > MOST { Err(TooLong) } else { Ok(None) };
        };
        let rest = self.0.split_off(end + 1);
        let whole = std::mem::replace(&mut self.0, rest);
        let from = whole[..end].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        Ok(Some(String::from_utf8_lossy(&whole[from..end]).into_owned()))
    }
}

// ------------------------------------------------------------------------------------------------------------------ pipe

/// A pipe of Hull's that another program on this PC writes to.
struct Pipe {
    handle: HANDLE,
    event: HANDLE,
    // Windows writes to both while it waits: they stay where they are.
    over: Box<OVERLAPPED>,
    buf: Vec<u8>,
}

impl Pipe {
    /// None: the name is taken.
    fn new(name: &str) -> Option<Pipe> {
        // komorebi opens it to read and to write.
        let open = PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED;
        let kind = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        unsafe {
            let event = CreateEventW(None, true, false, None).ok()?;
            let handle = CreateNamedPipeW(&HSTRING::from(format!(r"\\.\pipe\{name}")), open, kind, 1, 4096, 64 << 10, 0, None);
            if handle == INVALID_HANDLE_VALUE {
                let _ = CloseHandle(event);
                return None;
            }
            Some(Pipe { handle, event, over: Box::default(), buf: vec![0; 64 << 10] })
        }
    }

    /// Whether the other program opened it, within this many milliseconds.
    fn joined(&mut self, ms: u32) -> bool {
        *self.over = OVERLAPPED { hEvent: self.event, ..Default::default() };
        match unsafe { ConnectNamedPipe(self.handle, Some(&mut *self.over)) } {
            Err(e) if e.code() == HRESULT::from(ERROR_PIPE_CONNECTED) => true,
            Err(e) if e.code() == HRESULT::from(ERROR_IO_PENDING) => self.done(ms).is_some(),
            r => r.is_ok(),
        }
    }

    /// What was written next. None: the other program closed it.
    fn read(&mut self) -> Option<&[u8]> {
        *self.over = OVERLAPPED { hEvent: self.event, ..Default::default() };
        match unsafe { ReadFile(self.handle, Some(&mut self.buf), None, Some(&mut *self.over)) } {
            Err(e) if e.code() != HRESULT::from(ERROR_IO_PENDING) => None,
            _ => self.done(INFINITE).map(|n| &self.buf[..n]),
        }
    }

    /// Waits for what was begun: how many bytes. None: it failed, or took too long and was called off.
    fn done(&mut self, ms: u32) -> Option<usize> {
        let mut n = 0u32;
        unsafe {
            if WaitForSingleObject(self.event, ms) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.handle, Some(&*self.over));
            }
            // Called off or not, Windows must be done with the buffer before it goes.
            GetOverlappedResult(self.handle, &*self.over, &mut n, true).ok()?;
        }
        Some(n as usize)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Only closed, not disconnected: komorebi forgets a pipe by the error it gets from a closed one.
        unsafe {
            let _ = CloseHandle(self.handle);
            let _ = CloseHandle(self.event);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- socket

/// Sends komorebi a message. False: it does not run, or does not listen.
fn ask(kind: &str, content: J) -> bool {
    let line = J::obj([("type", J::s(kind)), ("content", content)]).to_string() + "\n";
    home().join("komorebi.sock").to_str().and_then(|p| send_to(p, line.as_bytes())).is_some()
}

/// Writes to a Unix socket (Rust's own are not ready on Windows).
fn send_to(path: &str, what: &[u8]) -> Option<()> {
    struct Socket(SOCKET);
    impl Drop for Socket {
        fn drop(&mut self) {
            unsafe {
                closesocket(self.0);
            }
        }
    }
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*READY.get_or_init(|| unsafe { WSAStartup(0x202, &mut WSADATA::default()) == 0 }) {
        return None;
    }
    let mut to = SOCKADDR_UN { sun_family: ADDRESS_FAMILY(AF_UNIX), ..Default::default() };
    // One stays zero: the end of the path.
    if path.len() >= to.sun_path.len() {
        return None;
    }
    to.sun_path.iter_mut().zip(path.bytes()).for_each(|(t, b)| *t = b as i8);
    unsafe {
        let s = Socket(socket(AF_UNIX as i32, SOCK_STREAM, 0).ok()?);
        setsockopt(s.0, SOL_SOCKET, SO_SNDTIMEO, Some(&PATIENCE.to_ne_bytes()));
        if connect(s.0, &to as *const _ as *const SOCKADDR, size_of::<SOCKADDR_UN>() as i32) != 0 {
            return None;
        }
        let mut left = what;
        while !left.is_empty() {
            let n = send(s.0, left, SEND_RECV_FLAGS(0));
            left = left.get(usize::try_from(n).ok().filter(|n| *n > 0)?..)?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const STATE: &str = r#"{"monitors":{"elements":[
        {"size":{"left":0,"top":0,"right":1920,"bottom":1080},"workspaces":{"focused":1,"elements":[
            {"name":"1","containers":{"elements":[]},"floating_windows":{"elements":[]},"monocle_container":null,"maximized_window":null},
            {"name":"2","containers":{"elements":[{"id":"a"}]},"floating_windows":{"elements":[]},"monocle_container":null,"maximized_window":null},
            {"name":null,"containers":{"elements":[]},"floating_windows":{"elements":[{"hwnd":1}]},"monocle_container":null,"maximized_window":null}]}},
        {"size":{"left":-1920,"top":0,"right":1920,"bottom":1080},"workspaces":{"focused":0,"elements":[
            {"name":"Laptop","containers":{"elements":[]},"floating_windows":{"elements":[]},"monocle_container":{"id":"b"},"maximized_window":null}]}},
        {"size":{"left":1920,"top":0,"right":1920,"bottom":1080}}
    ],"focused":0}}"#;

    #[test]
    fn its_state_becomes_screens() {
        let v = read(&J::parse(STATE).unwrap()).unwrap();
        assert_eq!(v.iter().map(|s| s.at).collect::<Vec<_>>(), [Some((0, 0)), Some((-1920, 0))], "one without workspaces is left out");
        let a = &v[0].spaces;
        assert_eq!(a.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(a.iter().map(|s| s.here).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!(a.iter().map(|s| s.filled).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(a[2].go, Go::Komorebi(0, 2));
        assert!(v[1].spaces[0].here && v[1].spaces[0].filled, "a monocle is a window too");
        assert_eq!(v[1].spaces[0].go, Go::Komorebi(1, 0));
    }

    #[test]
    fn something_else_is_not_a_state() {
        for s in ["{}", "[]", "3", r#"{"monitors":{}}"#, r#"{"monitors":{"elements":[{"size":{}}]}}"#] {
            assert_eq!(read(&J::parse(s).unwrap()), None, "{s}");
        }
    }

    #[test]
    fn lines_come_in_pieces() {
        let mut l = Lines::default();
        let whole = "{\"a\":\"ş\"}\n".as_bytes();
        for b in &whole[..whole.len() - 1] {
            assert_eq!(l.push(&[*b]), Ok(None));
        }
        assert_eq!(l.push(b"\n"), Ok(Some("{\"a\":\"ş\"}".into())));
        assert_eq!(l.push(b"1\n2\n3"), Ok(Some("2".into())), "only the last whole one counts");
        assert_eq!(l.push(b"\n"), Ok(Some("3".into())));
        assert_eq!(l.push(&vec![b'x'; 5 << 20]), Err(TooLong));
    }

    fn name(what: &str) -> String {
        format!("hull-test-{what}-{}", std::process::id())
    }

    #[test]
    fn a_pipe_nobody_joins_is_given_up() {
        let t = std::time::Instant::now();
        let mut p = Pipe::new(&name("alone")).unwrap();
        assert!(!p.joined(300));
        assert!(t.elapsed().as_millis() < 3000);
        assert!(Pipe::new(&name("alone")).is_none(), "the name is taken while it is there");
        drop(p);
        assert!(Pipe::new(&name("alone")).is_some());
    }

    #[test]
    fn each_try_has_a_pipe_of_its_own() {
        // komorebi may answer an old request late. It would wait for a pipe of that name that is taken, for 20 seconds, and
        // nothing else of it works meanwhile.
        assert_ne!(pipe_name(), pipe_name());
    }

    #[test]
    fn a_pipe_is_read_to_its_end() {
        let mut p = Pipe::new(&name("read")).unwrap();
        let path = format!(r"\\.\pipe\{}", name("read"));
        let other = std::thread::spawn(move || {
            // As komorebi opens it: to read and to write.
            let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path).unwrap();
            f.write_all(b"one\n").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            // More than the pipe holds at once.
            f.write_all(&vec![b'y'; 300_000]).unwrap();
            f.write_all(b"\n").unwrap();
        });
        assert!(p.joined(2000));
        let (mut l, mut got) = (Lines::default(), Vec::new());
        while let Some(b) = p.read() {
            got.extend(l.push(b).unwrap());
        }
        other.join().unwrap();
        assert_eq!(got.iter().map(String::len).collect::<Vec<_>>(), [3, 300_000]);
    }
}
