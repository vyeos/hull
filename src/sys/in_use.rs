//! Which programs use the microphone or the camera now. Windows writes it down in the user's registry for its own privacy
//! page: when each program last began, and when it stopped (0: it has not).

use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::util;

pub const WHERE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

/// The names of the programs.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct InUse {
    pub mic: Vec<String>,
    pub camera: Vec<String>,
}

impl InUse {
    pub fn any(&self) -> bool {
        !self.mic.is_empty() || !self.camera.is_empty()
    }
}

struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Option<Key> {
        let mut k = HKEY::default();
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut k) }.is_ok().then_some(Key(k))
    }

    fn below(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 512];
        loop {
            let mut n = buf.len() as u32;
            if unsafe { RegEnumKeyExW(self.0, out.len() as u32, Some(PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None) }.is_err() {
                return out;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
    }

    fn time(&self, name: PCWSTR) -> Option<u64> {
        let (mut v, mut n) = (0u64, 8u32);
        unsafe { RegGetValueW(self.0, None, name, RRF_RT_REG_QWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)) }.is_ok().then_some(v)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// "Microsoft.WindowsCamera_8wekyb3d8bbwe" → "Windows Camera". Pure.
fn package_name(p: &str) -> String {
    let last = p.split('_').next().unwrap_or(p).rsplit('.').next().unwrap_or(p);
    let mut out = String::new();
    let mut before = ' ';
    for c in last.chars() {
        if c.is_uppercase() && before.is_lowercase() {
            out.push(' ');
        }
        out.push(c);
        before = c;
    }
    out
}

/// A program that crashed never wrote that it stopped: only those that still run count.
fn runs(path: &str) -> bool {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut ids = vec![0u32; 4096];
    let mut n = 0u32;
    if unsafe { EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut n) }.is_err() {
        return true;
    }
    ids[..n as usize / 4].iter().filter(|p| **p != 0).any(|p| util::process_path(*p).is_some_and(|x| x.eq_ignore_ascii_case(path)))
}

fn users_of(what: &str) -> Vec<String> {
    let root = format!("{WHERE}\\{what}");
    let on = |path: &str| Key::open(path).is_some_and(|k| k.time(w!("LastUsedTimeStart")).is_some_and(|t| t != 0) && k.time(w!("LastUsedTimeStop")) == Some(0));
    let mut out = Vec::new();
    for p in Key::open(&root).map(|k| k.below()).unwrap_or_default() {
        if p == "NonPackaged" {
            let dir = format!("{root}\\{p}");
            for x in Key::open(&dir).map(|k| k.below()).unwrap_or_default() {
                // The path, its backslashes written as #.
                let path = x.replace('#', "\\");
                if on(&format!("{dir}\\{x}")) && runs(&path) {
                    out.push(super::mixer::program_name(&path));
                }
            }
        } else if on(&format!("{root}\\{p}")) {
            out.push(package_name(&p));
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn read() -> InUse {
    InUse { mic: users_of("microphone"), camera: users_of("webcam") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_have_names() {
        assert_eq!(package_name("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "Windows Camera");
        assert_eq!(package_name("Zoom"), "Zoom");
        assert_eq!(package_name("MSTeams_8wekyb3d8bbwe"), "MSTeams");
    }
}
