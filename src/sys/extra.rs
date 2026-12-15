//! Smaller controls: where the picture goes (Win+P), keyboard layouts, and the mobile hotspot.

use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{NetworkOperatorTetheringManager, TetheringOperationalState};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDLANGUAGENAME};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_INPUTLANGCHANGEREQUEST};
use windows::core::{HSTRING, w};

use crate::util;

// --- Project ------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    PcOnly,
    Duplicate,
    Extend,
    SecondOnly,
}

pub const PROJECTIONS: [(Projection, &str, &str); 4] = [
    (Projection::PcOnly, "pc", "PC screen only"),
    (Projection::Duplicate, "duplicate", "Duplicate"),
    (Projection::Extend, "extend", "Extend"),
    (Projection::SecondOnly, "second", "Second screen only"),
];

/// How the screens are used now.
pub fn projection() -> Option<Projection> {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut np, &mut nm).ok().ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        let mut t = DISPLAYCONFIG_TOPOLOGY_ID(0);
        QueryDisplayConfig(QDC_DATABASE_CURRENT, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), Some(&mut t)).ok().ok()?;
        match t.0 {
            1 => Some(Projection::PcOnly),
            2 => Some(Projection::Duplicate),
            4 => Some(Projection::Extend),
            8 => Some(Projection::SecondOnly),
            _ => None,
        }
    }
}

/// How many screens are plugged in.
pub fn screens() -> u32 {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut np, &mut nm).is_err() {
            return 1;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ALL_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return 1;
        }
        let mut ids: Vec<(u32, i32, u32)> = paths[..np as usize].iter().filter(|p| p.targetInfo.targetAvailable.as_bool()).map(|p| (p.targetInfo.adapterId.LowPart, p.targetInfo.adapterId.HighPart, p.targetInfo.id)).collect();
        ids.sort();
        ids.dedup();
        ids.len().max(1) as u32
    }
}

/// What Win+P does, without its flyout.
pub fn project(p: Projection) -> Result<(), String> {
    let t = match p {
        Projection::PcOnly => SDC_TOPOLOGY_INTERNAL,
        Projection::Duplicate => SDC_TOPOLOGY_CLONE,
        Projection::Extend => SDC_TOPOLOGY_EXTEND,
        Projection::SecondOnly => SDC_TOPOLOGY_EXTERNAL,
    };
    // Without a second screen Windows would refuse (and "second only" must never leave no picture).
    if p != Projection::PcOnly && screens() < 2 {
        return Err("No second screen is connected".into());
    }
    match unsafe { SetDisplayConfig(None, None, SDC_APPLY | t) } {
        0 => Ok(()),
        e => Err(format!("Windows did not change the screens (error {e})")),
    }
}

// --- Keyboard layouts ---------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub hkl: isize,
    /// "English (India)".
    pub language: String,
    /// "US", "QWERTZ", …
    pub layout: String,
    /// "EN".
    pub short: String,
}

fn locale(lang: u32, what: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoW(lang, what, Some(&mut buf)) };
    if n <= 1 { String::new() } else { util::from_wide(&buf) }
}

/// "Layout Text" of a layout (the HKL's high word; a variant's id starts with F and is looked up by the language's own).
fn layout_name(hkl: isize) -> String {
    let (lang, dev) = ((hkl as u32) & 0xFFFF, (hkl as u32) >> 16);
    let id = if dev & 0xF000 == 0xF000 || dev == 0 { lang } else { dev };
    let key = HSTRING::from(format!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\{id:08x}"));
    let mut buf = [0u16; 128];
    let mut n = 256u32;
    let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, w!("Layout Text"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut n)) };
    if ok.is_ok() { util::from_wide(&buf) } else { String::new() }
}

fn describe(h: HKL) -> Layout {
    let hkl = h.0 as isize;
    let lang = (hkl as u32) & 0xFFFF;
    Layout { hkl, language: locale(lang, LOCALE_SLOCALIZEDLANGUAGENAME), layout: layout_name(hkl), short: locale(lang, LOCALE_SISO639LANGNAME).to_uppercase() }
}

/// The layouts added in Windows.
pub fn layouts() -> Vec<Layout> {
    unsafe {
        let n = GetKeyboardLayoutList(None).max(0) as usize;
        let mut v = vec![HKL::default(); n];
        let n = GetKeyboardLayoutList(Some(&mut v)).max(0) as usize;
        v.truncate(n);
        v.into_iter().map(describe).collect()
    }
}

/// The layout a window types with.
pub fn layout_of(hwnd: HWND) -> Layout {
    unsafe { describe(GetKeyboardLayout(GetWindowThreadProcessId(hwnd, None))) }
}

/// Asks a window's program to type with another layout (what Windows' own switcher sends).
pub fn set_layout(hwnd: HWND, hkl: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
    }
}

// --- Mobile hotspot -----------------------------------------------------------------------------------------------------

fn tethering() -> windows::core::Result<NetworkOperatorTetheringManager> {
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&NetworkInformation::GetInternetConnectionProfile()?)
}

/// Whether the hotspot is on (None: this PC, or its connection now, cannot share). Blocks: a worker thread.
pub fn hotspot() -> Option<bool> {
    let s = tethering().ok()?.TetheringOperationalState().ok()?;
    Some(s == TetheringOperationalState::On || s == TetheringOperationalState::InTransition)
}

pub fn set_hotspot(on: bool) -> Result<(), String> {
    let t = tethering().map_err(|_| "There is no connection to share")?;
    let r = if on { t.StartTetheringAsync() } else { t.StopTetheringAsync() };
    let s = r.and_then(|o| o.join()).and_then(|r| r.Status()).map_err(|e| e.message().to_string())?;
    if s.0 == 0 {
        Ok(())
    } else {
        crate::log!("hotspot: status {}", s.0);
        Err(if on { "Windows could not start the hotspot".into() } else { "Windows could not stop the hotspot".into() })
    }
}
