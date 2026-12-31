//! GlazeWM's workspaces. It is asked over a WebSocket on this PC, and says there when something happened; what it looks like
//! now has to be asked for again each time.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

use super::{Go, Screen, Space, called};
use crate::cli::json::J;

pub const PORT: u16 = 6123;

/// No answer of GlazeWM's is anywhere near this long.
const MOST: usize = 4 << 20;
/// How long it gets for each step until it is connected, and for the answer to a command, in milliseconds.
const PATIENCE: i32 = 3000;

const EVENTS: &str = "sub --events focus_changed focused_container_moved workspace_activated workspace_deactivated workspace_updated window_managed window_unmanaged monitor_added monitor_updated monitor_removed user_config_changed";
const ASK: &str = "query monitors";

/// Tells what GlazeWM's workspaces are, now and whenever they change, until it ends or `told` says that it is enough. False:
/// it could not be asked. Waits: on a thread of its own.
pub fn follow(port: u16, mut told: impl FnMut(Vec<Screen>) -> bool) -> bool {
    let Some(c) = Connection::new(port) else { return false };
    if !c.command(EVENTS) || !c.send(ASK) {
        return false;
    }
    // From here on it may be quiet for as long as it likes.
    c.wait_at_most(0);
    // What happens while an answer is on its way costs one more question, not one each.
    let (mut asked, mut again) = (true, false);
    while let Some(m) = c.next() {
        if is_answer(&m) {
            if let Some(v) = read(&m)
                && !told(v)
            {
                break;
            }
            asked = false;
        } else {
            again = true;
        }
        if again && !asked {
            if !c.send(ASK) {
                break;
            }
            (asked, again) = (true, false);
        }
    }
    true
}

/// Sends these commands, each after the answer to the one before, until one fails. Waits: on a worker thread.
pub fn go(port: u16, messages: &[String]) {
    if let Some(c) = Connection::new(port) {
        let _ = messages.iter().all(|m| c.command(m));
        c.goodbye();
    }
}

/// An answer to something Hull sent, not news.
fn is_answer(m: &J) -> bool {
    m.get("messageType").and_then(J::str) == Some("client_response")
}

/// What it answered about its screens. None: it could not, or this is something else. Pure.
fn read(answer: &J) -> Option<Vec<Screen>> {
    if answer.get("success") != Some(&J::B(true)) {
        return None;
    }
    let space = |(i, w): (usize, &J)| {
        let text = |k: &str| w.get(k).and_then(J::str).filter(|s| !s.trim().is_empty());
        let name = text("name").unwrap_or_default();
        // It takes a message apart at white space, so a name with some in it cannot be sent. By its id a workspace only
        // becomes the one in view; the windows are shown and hidden by the second command.
        let go = if name.is_empty() || name.contains(char::is_whitespace) {
            vec![format!("command focus --container-id={}", text("id")?), "command wm-redraw".to_string()]
        } else {
            vec![format!("command focus --workspace={name}")]
        };
        Some(Space {
            name: called(text("displayName").or(text("name")), i),
            here: w.get("isDisplayed") == Some(&J::B(true)),
            filled: w.get("children").is_some_and(|c| !c.list().is_empty()),
            go: Go::Glaze(go),
        })
    };
    let screen = |m: &J| {
        let at = (m.get("x")?.num()? as i32, m.get("y")?.num()? as i32);
        let all = m.get("children")?.list().iter().filter(|c| c.get("type").and_then(J::str) == Some("workspace"));
        Some(Screen { at: Some(at), spaces: all.enumerate().filter_map(space).collect() })
    };
    let v: Vec<Screen> = answer.get("data")?.get("monitors")?.list().iter().filter_map(screen).filter(|s| !s.spaces.is_empty()).collect();
    (!v.is_empty()).then_some(v)
}

// ------------------------------------------------------------------------------------------------------------ connection

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Option<Handle> {
        (!h.is_null()).then_some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// A WebSocket to a program on this PC. Closed from the first to the last.
struct Connection {
    socket: Handle,
    _server: Handle,
    _session: Handle,
}

impl Connection {
    /// None: nobody listens there, or somebody else.
    fn new(port: u16) -> Option<Connection> {
        unsafe {
            let session = Handle::new(WinHttpOpen(w!("Hull"), WINHTTP_ACCESS_TYPE_NO_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, PATIENCE, PATIENCE, PATIENCE, PATIENCE).ok()?;
            let server = Handle::new(WinHttpConnect(session.0, w!("127.0.0.1"), port, 0))?;
            let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), w!("/"), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_OPEN_REQUEST_FLAGS(0)))?;
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None).ok()?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
            let socket = Handle::new(WinHttpWebSocketCompleteUpgrade(request.0, None))?;
            let c = Connection { socket, _server: server, _session: session };
            c.wait_at_most(PATIENCE);
            Some(c)
        }
    }

    /// How long `next` waits, in milliseconds. 0: for ever.
    fn wait_at_most(&self, ms: i32) {
        unsafe {
            let _ = WinHttpSetOption(Some(self.socket.0), WINHTTP_OPTION_RECEIVE_TIMEOUT, Some(&ms.to_ne_bytes()));
        }
    }

    fn send(&self, text: &str) -> bool {
        unsafe { WinHttpWebSocketSend(self.socket.0, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, Some(text.as_bytes())) == 0 }
    }

    /// Sends something and waits for the answer: whether it was done.
    fn command(&self, text: &str) -> bool {
        self.send(text) && std::iter::from_fn(|| self.next()).find(is_answer).is_some_and(|m| m.get("success") == Some(&J::B(true)))
    }

    /// The next message. None: the connection ended, or took too long.
    fn next(&self) -> Option<J> {
        let mut whole = Vec::new();
        let mut part = vec![0u8; 64 << 10];
        loop {
            let (mut n, mut kind) = (0u32, WINHTTP_WEB_SOCKET_BUFFER_TYPE::default());
            if unsafe { WinHttpWebSocketReceive(self.socket.0, part.as_mut_ptr() as *mut _, part.len() as u32, &mut n, &mut kind) } != 0 || kind == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
                return None;
            }
            whole.extend_from_slice(&part[..n as usize]);
            if whole.len() > MOST {
                return None;
            }
            if kind != WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE && kind != WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE {
                break;
            }
        }
        // Something that is not JSON is news like any other: it is asked again.
        Some(J::parse(&String::from_utf8_lossy(&whole)).unwrap_or(J::Null))
    }

    /// Says that this was all, without waiting for an answer.
    fn goodbye(&self) {
        unsafe {
            WinHttpWebSocketShutdown(self.socket.0, 1000, None, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    /// What GlazeWM answers: the first screen's workspace `here` is in view.
    fn monitors(here: usize) -> String {
        let on = |i: usize| if i == here { "true" } else { "false" };
        format!(
            r#"{{"messageType":"client_response","clientMessage":"query monitors","data":{{"monitors":[
            {{"type":"monitor","id":"m1","x":0,"y":0,"width":1920,"height":1080,"children":[
                {{"type":"workspace","id":"w1","name":"1","displayName":"My web","isDisplayed":{},"children":[{{"type":"window","id":"a"}}]}},
                {{"type":"workspace","id":"w2","name":"2","displayName":null,"isDisplayed":{},"children":[]}},
                {{"type":"split","id":"s"}}]}},
            {{"type":"monitor","id":"m2","x":-1920,"y":0,"width":1920,"height":1080,"children":[
                {{"type":"workspace","id":"ab-1","name":"my space","displayName":null,"isDisplayed":true,"children":[]}}]}}]}},"error":null,"success":true}}"#,
            on(0),
            on(1)
        )
    }

    #[test]
    fn its_answer_becomes_screens() {
        let v = read(&J::parse(&monitors(0)).unwrap()).unwrap();
        assert_eq!(v.iter().map(|s| s.at).collect::<Vec<_>>(), [Some((0, 0)), Some((-1920, 0))]);
        let a = &v[0].spaces;
        assert_eq!(a.iter().map(|s| (s.name.as_str(), s.here, s.filled)).collect::<Vec<_>>(), [("My web", true, true), ("2", false, false)]);
        assert_eq!(a[0].go, Go::Glaze(vec!["command focus --workspace=1".into()]));
        assert_eq!(v[1].spaces[0].name, "my space");
        assert_eq!(v[1].spaces[0].go, Go::Glaze(vec!["command focus --container-id=ab-1".into(), "command wm-redraw".into()]), "a name with a space cannot be sent");
    }

    #[test]
    fn something_else_is_not_an_answer() {
        for s in ["{}", "[1]", r#"{"success":true}"#, r#"{"success":false,"data":{"monitors":[]},"error":"no"}"#] {
            assert_eq!(read(&J::parse(s).unwrap()), None, "{s}");
        }
    }

    // A stand-in for GlazeWM: a WebSocket server that says what the test tells it to.

    fn base64(b: &[u8]) -> String {
        const C: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        b.chunks(3)
            .flat_map(|c| {
                let n = c.iter().fold(0u32, |n, x| n << 8 | *x as u32) << (8 * (3 - c.len()));
                (0..4).map(move |i| if i <= c.len() { C[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
            })
            .collect()
    }

    fn welcome(s: &mut TcpStream) {
        use windows::Win32::Security::Cryptography::{BCRYPT_SHA1_ALG_HANDLE, BCryptHash};
        let mut asked = Vec::new();
        let mut b = [0u8; 1];
        while !asked.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).unwrap();
            asked.push(b[0]);
        }
        let asked = String::from_utf8(asked).unwrap();
        let key = asked.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key"))).unwrap().1.trim().to_string();
        let mut hash = [0u8; 20];
        unsafe { BCryptHash(BCRYPT_SHA1_ALG_HANDLE, None, format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(), &mut hash) }.ok().unwrap();
        write!(s, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", base64(&hash)).unwrap();
    }

    /// The next text Hull sent. None: it closed.
    fn heard(s: &mut TcpStream) -> Option<String> {
        loop {
            let mut h = [0u8; 2];
            s.read_exact(&mut h).ok()?;
            let mut len = (h[1] & 127) as usize;
            if len == 126 {
                let mut l = [0u8; 2];
                s.read_exact(&mut l).ok()?;
                len = u16::from_be_bytes(l) as usize;
            }
            let mut mask = [0u8; 4];
            s.read_exact(&mut mask).ok()?;
            let mut b = vec![0u8; len];
            s.read_exact(&mut b).ok()?;
            b.iter_mut().enumerate().for_each(|(i, x)| *x ^= mask[i % 4]);
            match h[0] & 15 {
                1 => return Some(String::from_utf8(b).unwrap()),
                8 => return None,
                _ => {}
            }
        }
    }

    /// Says a text, in as many frames as asked.
    fn say(s: &mut TcpStream, text: &str, frames: usize) {
        let parts: Vec<&[u8]> = text.as_bytes().chunks(text.len().div_ceil(frames)).collect();
        for (i, p) in parts.iter().enumerate() {
            let first = if i == 0 { 1u8 } else { 0 } | if i + 1 == parts.len() { 128 } else { 0 };
            let mut f = vec![first];
            if p.len() < 126 {
                f.push(p.len() as u8);
            } else {
                f.push(126);
                f.extend((p.len() as u16).to_be_bytes());
            }
            f.extend(*p);
            s.write_all(&f).unwrap();
        }
    }

    fn stand_in(f: impl FnOnce(TcpStream) + Send + 'static) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || f(l.accept().unwrap().0));
        port
    }

    /// Follows on a thread: what it told, and what it returned.
    fn following(port: u16) -> (Receiver<Vec<Screen>>, Receiver<bool>) {
        let ((tell, told), (end, ended)) = (channel(), channel());
        std::thread::spawn(move || {
            let _ = end.send(follow(port, |v| tell.send(v).is_ok()));
        });
        (told, ended)
    }

    const SOON: Duration = Duration::from_secs(8);

    #[test]
    fn it_is_followed_until_it_ends() {
        let (go_on, wait) = channel::<()>();
        let port = stand_in(move |mut s| {
            welcome(&mut s);
            let sub = heard(&mut s).unwrap();
            assert!(sub.starts_with("sub --events ") && sub.contains(" workspace_activated") && sub.contains(" focus_changed"), "{sub}");
            say(&mut s, r#"{"messageType":"client_response","clientMessage":"sub","data":{"subscriptionId":"x"},"error":null,"success":true}"#, 1);
            assert_eq!(heard(&mut s).unwrap(), "query monitors");
            say(&mut s, &monitors(0), 3);
            wait.recv().unwrap();
            say(&mut s, r#"{"messageType":"event_subscription","data":{"eventType":"focus_changed"},"error":null,"subscriptionId":"x","success":true}"#, 1);
            assert_eq!(heard(&mut s).unwrap(), "query monitors");
            say(&mut s, &monitors(1), 1);
            wait.recv().unwrap();
        });
        let (told, ended) = following(port);
        assert!(told.recv_timeout(SOON).unwrap()[0].spaces[0].here);
        go_on.send(()).unwrap();
        assert!(told.recv_timeout(SOON).unwrap()[0].spaces[1].here);
        go_on.send(()).unwrap();
        assert!(ended.recv_timeout(SOON).unwrap(), "it was connected");
    }

    #[test]
    fn it_is_left_when_nobody_wants_to_know() {
        let port = stand_in(|mut s| {
            welcome(&mut s);
            heard(&mut s);
            say(&mut s, r#"{"messageType":"client_response","clientMessage":"sub","data":{"subscriptionId":"x"},"error":null,"success":true}"#, 1);
            heard(&mut s);
            say(&mut s, &monitors(0), 1);
            // It stays; Hull goes.
            while heard(&mut s).is_some() {}
        });
        let mut times = 0;
        assert!(follow(port, |_| {
            times += 1;
            false
        }));
        assert_eq!(times, 1);
    }

    #[test]
    fn something_else_on_the_port_is_left_alone() {
        let port = stand_in(|mut s| {
            let _ = s.read(&mut [0u8; 1024]);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
        });
        let t = Instant::now();
        assert!(!following(port).1.recv_timeout(SOON).unwrap());
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn one_that_says_nothing_is_given_up() {
        let port = stand_in(|s| {
            std::thread::sleep(Duration::from_secs(20));
            drop(s);
        });
        assert!(!following(port).1.recv_timeout(SOON).unwrap());
    }

    #[test]
    fn going_sends_one_after_the_other() {
        let (tell, told) = channel();
        let port = stand_in(move |mut s| {
            welcome(&mut s);
            while let Some(m) = heard(&mut s) {
                say(&mut s, &format!(r#"{{"messageType":"client_response","clientMessage":"{m}","data":null,"error":null,"success":{}}}"#, m != "bad"), 1);
                tell.send(m).unwrap();
            }
        });
        go(port, &["a b".into(), "bad".into(), "never".into()]);
        assert_eq!(told.iter().collect::<Vec<_>>(), ["a b", "bad"], "it stops at one that fails");
    }

    /// Run by hand: it takes 40 seconds.
    #[test]
    #[ignore]
    fn silence_does_not_end_it() {
        let port = stand_in(|mut s| {
            welcome(&mut s);
            heard(&mut s);
            say(&mut s, r#"{"messageType":"client_response","clientMessage":"sub","data":{"subscriptionId":"x"},"error":null,"success":true}"#, 1);
            heard(&mut s);
            say(&mut s, &monitors(0), 1);
            std::thread::sleep(Duration::from_secs(40));
            say(&mut s, r#"{"messageType":"event_subscription","data":{"eventType":"focus_changed"},"error":null,"subscriptionId":"x","success":true}"#, 1);
            heard(&mut s);
            say(&mut s, &monitors(1), 1);
        });
        let (told, _ended) = following(port);
        told.recv_timeout(SOON).unwrap();
        assert!(told.recv_timeout(Duration::from_secs(50)).unwrap()[0].spaces[1].here);
    }
}
