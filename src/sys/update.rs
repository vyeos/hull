//! Updating Hull from its GitHub releases: which version is the latest, its installer downloaded and checked, and run.
//!
//! The only network requests Hull makes, and only when asked to (Settings > System). They say nothing but "Hull". The
//! installer does what `scripts/install.ps1` has it do: it stops Hull, replaces it and starts it again.
//!
//! The checksum comes from the same release as the installer, so it proves the download is whole, not who made it; that it
//! is the project's own release rests on HTTPS to GitHub.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};

use crate::cli::json::J;

const REPO: &str = "vyeos/hull";
const SETUP: &str = "hull-windows-x64-setup.exe";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{F26EF57E-FAF4-4658-A169-3370183CFA95}_is1";
/// No release of Hull is anywhere near this big.
const MOST: usize = 64 << 20;

pub type Version = (u32, u32, u32);

/// "v1.2.3" or "1.2.3"; None for anything else, such as a version still being tried out ("1.2.3-beta"). Pure.
pub fn parse(s: &str) -> Option<Version> {
    let mut p = s.trim().trim_start_matches('v').split('.').map(|n| n.parse::<u32>().ok());
    let v = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(v)
}

pub fn name(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// Whether the installer put this Hull where it is. One built from source or unpacked from the zip is not its to replace.
pub fn installed() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| {
        let dir = |p: &str| p.trim_end_matches('\\').to_lowercase();
        let here = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| dir(&d.to_string_lossy())));
        here.is_some() && here == install_location().map(|p| dir(&p))
    })
}

fn install_location() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL), w!("InstallLocation"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut n)) }.is_ok().then(|| crate::util::from_wide(&buf))
}

/// The latest released version when it is newer than this Hull.
pub fn newer() -> Result<Option<Version>, String> {
    let said = get("api.github.com", &format!("/repos/{REPO}/releases/latest"))?;
    let latest = tag(&String::from_utf8_lossy(&said)).ok_or("GitHub's answer was not understood")?;
    Ok(Some(latest).filter(|l| Some(*l) > parse(env!("CARGO_PKG_VERSION"))))
}

/// The version in GitHub's description of a release. Pure.
fn tag(json: &str) -> Option<Version> {
    let J::O(all) = J::parse(json)? else { return None };
    all.into_iter().find(|(k, _)| k == "tag_name").and_then(|(_, v)| if let J::S(s) = v { parse(&s) } else { None })
}

/// Downloads a version's installer and checks it: where it is.
pub fn fetch(v: Version) -> Result<PathBuf, String> {
    let at = format!("/{REPO}/releases/download/v{}", name(v));
    let sums = get("github.com", &format!("{at}/SHA256SUMS"))?;
    let want = sum_of(&String::from_utf8_lossy(&sums), SETUP).ok_or("the release has no checksum for its installer")?;
    let setup = get("github.com", &format!("{at}/{SETUP}"))?;
    if sha256(&setup)? != want {
        return Err("the download does not match its checksum".into());
    }
    clean();
    std::fs::create_dir_all(folder()).map_err(|e| e.to_string())?;
    let path = folder().join(SETUP);
    std::fs::write(&path, setup).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Runs the installer, silently. It stops this Hull, so this returns only when it failed. `sign_in`: whether Hull starts at
/// sign-in, which the installer would otherwise set as it was when Hull was first installed.
pub fn install(setup: &Path, sign_in: bool) -> String {
    let tasks = if sign_in { "/TASKS=signin" } else { "/TASKS=" };
    match std::process::Command::new(setup).args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/KEEPPATH=1", tasks]).status() {
        Ok(s) => format!("the installer stopped ({})", s.code().unwrap_or(-1)),
        Err(e) => format!("the installer did not start: {e}"),
    }
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("hull").join("update")
}

/// Removes the last update's installer.
pub fn clean() {
    let _ = std::fs::remove_dir_all(folder());
}

/// When GitHub was last asked is the time of an empty file, so that starting Hull again does not ask again.
fn marker() -> PathBuf {
    std::env::temp_dir().join("hull").join("update-checked")
}

pub fn mark_checked() {
    let m = marker();
    let _ = m.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(m, b"");
}

pub fn checked_within(secs: u64) -> bool {
    // A time still to come (the clock was set back) does not count.
    std::fs::metadata(marker()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < secs)
}

/// Seconds since the last key or movement of the pointer.
pub fn untouched_for() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { if GetLastInputInfo(&mut i).as_bool() { GetTickCount().wrapping_sub(i.dwTime) as u64 / 1000 } else { 0 } }
}

/// A file's line in `SHA256SUMS`: "<hex>  <name>", the name with a * before it in some. Pure.
fn sum_of(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (sum, name) = l.split_once(' ')?;
        (name.trim().trim_start_matches('*') == file && sum.len() == 64).then(|| sum.to_lowercase())
    })
}

fn sha256(data: &[u8]) -> Result<String, String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.ok().map_err(|e| e.message())?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Closes what WinHTTP opened.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Handle, String> {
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

fn went_wrong(e: windows::core::Error) -> String {
    format!("GitHub could not be reached ({:#x})", e.code().0)
}

/// GETs `https://host/path`, following redirects (WinHTTP never follows one away from HTTPS). Waits: on a worker thread.
fn get(host: &str, path: &str) -> Result<Vec<u8>, String> {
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
            return Err(format!("GitHub answered with error {status}"));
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
            if body.len() > MOST {
                return Err("the download is too big to be Hull".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse("v1.10.2"), Some((1, 10, 2)));
        assert!(parse("1.10.0") > parse("1.9.9"), "by number, not by letter");
        for bad in ["", "1.2", "1.2.3.4", "1.2.3-beta", "latest"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(parse(env!("CARGO_PKG_VERSION")).is_some(), "Hull knows its own");
        assert_eq!(tag(r#"{"id": 1, "tag_name": "v1.2.3", "assets": [{"name": "a"}]}"#), Some((1, 2, 3)));
        assert_eq!(tag(r#"{"message": "Not Found"}"#), None);
    }

    #[test]
    fn checksums() {
        let a = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc").unwrap(), a);
        let sums = format!("{}  hull-windows-x64.zip\n{a}  {SETUP}\n", "0".repeat(64));
        assert_eq!(sum_of(&sums, SETUP).as_deref(), Some(a));
        assert_eq!(sum_of(&sums, "other.exe"), None);
        assert_eq!(sum_of(&format!("abc  {SETUP}"), SETUP), None, "not a checksum");
    }
}
