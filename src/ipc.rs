//! How the `hull` command line talks to the Hull that is running: a named pipe of this Windows session, one question and
//! one answer at a time. A thread waits on the pipe (nothing runs while nobody asks); what is asked is done on the UI
//! thread.
//!
//! The pipe takes no connections from other computers, and Windows lets only this user, administrators and the system
//! write to it. Notification texts never go through it: only how many there are.

use std::io::{Read, Write};
use std::os::windows::io::{FromRawHandle, RawHandle};

use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::*;
use windows::core::{HRESULT, HSTRING};

use crate::ui;

/// Between the words of a question, and at its end.
const SEP: char = '\u{1f}';
const END: u8 = 0;

fn name() -> String {
    let mut session = 0u32;
    unsafe {
        let _ = windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut session);
    }
    format!(r"\\.\pipe\hull-{session}")
}

/// Starts answering (in Hull itself). A second Hull finds the name taken and goes without.
pub fn serve() {
    let _ = std::thread::Builder::new().name("hull-ipc".into()).spawn(|| {
        let path = HSTRING::from(name());
        let mut first = FILE_FLAG_FIRST_PIPE_INSTANCE;
        loop {
            let h = unsafe { CreateNamedPipeW(&path, PIPE_ACCESS_DUPLEX | first, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, None) };
            if h == INVALID_HANDLE_VALUE {
                crate::log!("command line: no pipe ({})", windows::core::Error::from_thread().message());
                return;
            }
            first = Default::default();
            let ok = unsafe { ConnectNamedPipe(h, None) };
            if ok.is_err_and(|e| e.code() != HRESULT::from(ERROR_PIPE_CONNECTED)) {
                unsafe {
                    let _ = CloseHandle(h);
                }
                continue;
            }
            // Each asker on a thread of its own: one that says nothing holds nobody up.
            let h = h.0 as isize;
            let _ = std::thread::Builder::new().name("hull-ipc-answer".into()).spawn(move || answer(h));
        }
    });
}

fn answer(h: isize) {
    let mut f = unsafe { std::fs::File::from_raw_handle(h as RawHandle) };
    let mut asked = Vec::new();
    let mut b = [0u8; 1024];
    while !asked.contains(&END) && asked.len() < 64 * 1024 {
        match f.read(&mut b) {
            Ok(n) if n > 0 => asked.extend_from_slice(&b[..n]),
            _ => return,
        }
    }
    let end = asked.iter().position(|c| *c == END).unwrap_or(asked.len());
    let args: Vec<String> = String::from_utf8_lossy(&asked[..end]).split(SEP).map(str::to_string).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    ui::ui_call(move || {
        let _ = tx.send(ui::remote::handle(&args));
    });
    let r = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or_else(|_| Err("Hull did not answer in time".into()));
    let (mark, text) = match r {
        Ok(t) => ('0', t),
        Err(t) => ('1', t),
    };
    let _ = f.write_all(format!("{mark}{text}").as_bytes());
    // Read by the other side before the pipe goes.
    unsafe {
        let _ = FlushFileBuffers(HANDLE(h as *mut _));
        let _ = DisconnectNamedPipe(HANDLE(h as *mut _));
    }
}

/// Asks the running Hull (from the command line). `None`: no Hull is running.
pub fn ask(args: &[&str]) -> Option<Result<String, String>> {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    let path = name();
    let mut f = None;
    for _ in 0..20 {
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(x) => {
                f = Some(x);
                break;
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => std::thread::sleep(std::time::Duration::from_millis(25)),
            // Between two askers the pipe is away for an instant.
            Err(_) if f.is_none() && std::path::Path::new(&path).exists() => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => return None,
        }
    }
    let mut f = f?;
    // Hull may bring a panel to the front on this program's behalf.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let mut q = args.join(&SEP.to_string()).into_bytes();
    q.push(END);
    f.write_all(&q).ok()?;
    let mut r = Vec::new();
    // The other end closing ends the answer (as an error on some Windows versions).
    let _ = f.read_to_end(&mut r);
    let r = String::from_utf8_lossy(&r).into_owned();
    Some(match r.chars().next() {
        Some('0') => Ok(r[1..].to_string()),
        Some(_) => Err(r[1..].to_string()),
        None => Err("Hull closed the connection".into()),
    })
}
