//! Fetching something over HTTPS: the updates, the weather and calendars, each only once the user asked for it. A request says
//! "Hull" and what is asked for, nothing about the user or the PC.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The server's answer was not "200 OK".
    Status(u32),
    TooBig,
    /// No connection: Windows' own error.
    Unreachable(i32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Status(n) => write!(f, "the server answered with error {n}"),
            Error::TooBig => write!(f, "the answer is too big"),
            Error::Unreachable(c) => write!(f, "the server could not be reached ({c:#x})"),
        }
    }
}

/// Closes what WinHTTP opened.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Handle, Error> {
        if h.is_null() { Err(went_wrong(windows::core::Error::from_thread())) } else { Ok(Handle(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn went_wrong(e: windows::core::Error) -> Error {
    Error::Unreachable(e.code().0)
}

/// GETs `https://host/path`, following redirects (WinHTTP never follows one away from HTTPS). Waits: on a worker thread.
pub fn get(host: &str, path: &str, most: usize) -> Result<Vec<u8>, Error> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Hull"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 30_000).map_err(went_wrong)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(went_wrong)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(went_wrong)?;
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as *mut _), &mut n, std::ptr::null_mut()).map_err(went_wrong)?;
        if status != 200 {
            return Err(Error::Status(status));
        }
        let mut body = Vec::new();
        let mut part = vec![0u8; 64 << 10];
        loop {
            let mut got = 0u32;
            WinHttpReadData(request.0, part.as_mut_ptr() as *mut _, part.len() as u32, &mut got).map_err(went_wrong)?;
            if got == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&part[..got as usize]);
            if body.len() > most {
                return Err(Error::TooBig);
            }
        }
    }
}

/// `https://host/path?query` in two: the server and what is asked of it. None: another kind of address. Pure.
pub fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("webcal://"))?;
    let at = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    // A port or a name with a password in front of it is not something Hull asks for.
    (!host.is_empty() && !host.contains([':', '@'])).then_some((host, if path.is_empty() { "/" } else { path }))
}

/// Text made safe for an address. Pure.
pub fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_come_apart() {
        assert_eq!(split("https://a.example/b/c.ics?x=1"), Some(("a.example", "/b/c.ics?x=1")));
        assert_eq!(split("webcal://a.example"), Some(("a.example", "/")));
        for bad in ["http://a.example/x", "file:///c:/x", "https://me:secret@a.example/", "https://", "x"] {
            assert_eq!(split(bad), None, "{bad}");
        }
        assert_eq!(escape("São Paulo&x"), "S%C3%A3o%20Paulo%26x");
    }
}
