//! The brightness of the screens that are not a laptop's own: over DDC/CI, the wire a monitor's own buttons work through
//! (`SetMonitorBrightness`), and for a screen that shows HDR the brightness Windows gives ordinary content, the slider under
//! Settings > Display > HDR (monitors do not take DDC/CI's brightness then).
//!
//! DDC/CI is slow (tens of milliseconds a question, more on some monitors) and some monitors do not answer at all. Worker
//! threads only, and one question at a time (`ONE`): two at once get wrong answers.
//!
//! The HDR brightness is read by a documented call; the one that sets it is not in Microsoft's documentation. It is what
//! Windows' own slider sends, unchanged since Windows 10 1809. Where it is refused, the screen is left out.

use std::sync::Mutex;

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
use windows::core::BOOL;

use crate::util;

/// How a screen's brightness is changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// A laptop's own screen (`brightness`).
    BuiltIn,
    /// The monitor's own backlight.
    Ddc,
    /// How bright ordinary content is on an HDR screen.
    Hdr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Windows' name for where it is connected (`\\.\DISPLAY1`).
    pub id: String,
    /// The monitor's own name.
    pub name: String,
    pub percent: u8,
    pub way: Way,
    /// The main screen.
    pub main: bool,
}

static ONE: Mutex<()> = Mutex::new(());

/// Ordinary content on an HDR screen, in nits: what 0 % and 100 % of Windows' slider stand for. The unit of the calls is a
/// thousandth of 80 nits.
const NITS: (f32, f32) = (80.0, 480.0);

fn percent_of_level(level: u32) -> u8 {
    let nits = level as f32 * 80.0 / 1000.0;
    ((nits - NITS.0) / (NITS.1 - NITS.0) * 100.0).round().clamp(0.0, 100.0) as u8
}

fn level_of_percent(p: u8) -> u32 {
    let nits = NITS.0 + (NITS.1 - NITS.0) * p.min(100) as f32 / 100.0;
    (nits / 80.0 * 1000.0).round() as u32
}

/// A monitor counts in steps of its own, from `lo` to `hi`. Pure.
fn percent_in(lo: u32, now: u32, hi: u32) -> u8 {
    if hi <= lo { 0 } else { ((now.clamp(lo, hi) - lo) as f32 / (hi - lo) as f32 * 100.0).round() as u8 }
}

fn step_in(lo: u32, hi: u32, percent: u8) -> u32 {
    lo + ((hi.saturating_sub(lo)) as f32 * percent.min(100) as f32 / 100.0).round() as u32
}

struct Found {
    handle: HMONITOR,
    id: String,
    main: bool,
}

fn all() -> Vec<Found> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<Found>) };
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut i as *mut _ as *mut MONITORINFO) }.as_bool() {
            out.push(Found { handle: m, id: util::from_wide(&i.szDevice), main: i.monitorInfo.dwFlags & 1 != 0 });
        }
        BOOL(1)
    }
    let mut v: Vec<Found> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.sort_by_key(|f| !f.main);
    v
}

/// One screen as the display configuration has it: its place (`\\.\DISPLAY1`), its path, its name, whether it is a
/// laptop's own, and whether it shows HDR.
struct Path {
    id: String,
    path: DISPLAYCONFIG_PATH_INFO,
    name: String,
    internal: bool,
    hdr: bool,
}

fn paths() -> Vec<Path> {
    let mut out = Vec::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut p = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut m = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, p.as_mut_ptr(), &mut nm, m.as_mut_ptr(), None).is_err() {
            return out;
        }
        for path in p.into_iter().take(np as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header = header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0, path.sourceInfo.adapterId, path.sourceInfo.id);
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut dst = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            dst.header = target::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME.0, &path);
            let named = DisplayConfigGetDeviceInfo(&mut dst.header) == 0;
            let internal = path.targetInfo.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                || path.targetInfo.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED;
            let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            c.header = target::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0, &path);
            let hdr = DisplayConfigGetDeviceInfo(&mut c.header) == 0 && is_hdr(c.Anonymous.value);
            out.push(Path { id: util::from_wide(&src.viewGdiDeviceName), name: if named { util::from_wide(&dst.monitorFriendlyDeviceName) } else { String::new() }, internal, hdr, path });
        }
    }
    out
}

/// Advanced colour is on (bit 1), and not only for a wide range of colours on an ordinary screen (bit 2). Pure.
fn is_hdr(bits: u32) -> bool {
    bits & 0b010 != 0 && bits & 0b100 == 0
}

fn header<T>(what: i32, adapter: windows::Win32::Foundation::LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(what), size: std::mem::size_of::<T>() as u32, adapterId: adapter, id }
}

fn target<T>(what: i32, p: &DISPLAYCONFIG_PATH_INFO) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    header::<T>(what, p.targetInfo.adapterId, p.targetInfo.id)
}

fn hdr_level(p: &DISPLAYCONFIG_PATH_INFO) -> Option<u32> {
    let mut l = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
    l.header = target::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0, p);
    (unsafe { DisplayConfigGetDeviceInfo(&mut l.header) } == 0).then_some(l.SDRWhiteLevel)
}

/// Not in the documentation (see the top).
const SET_SDR_WHITE_LEVEL: i32 = 0xFFFF_FFEE_u32 as i32;

#[repr(C)]
struct SetWhiteLevel {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    level: u32,
    last: u8,
}

fn set_hdr_level(p: &DISPLAYCONFIG_PATH_INFO, level: u32) -> bool {
    let s = SetWhiteLevel { header: target::<SetWhiteLevel>(SET_SDR_WHITE_LEVEL, p), level, last: 1 };
    unsafe { DisplayConfigSetDeviceInfo(&s.header) == 0 }
}

/// Asks the monitors behind a screen (two that show the same are one screen); each is given back.
fn with_monitors<R>(m: HMONITOR, mut f: impl FnMut(&PHYSICAL_MONITOR) -> Option<R>) -> Option<R> {
    unsafe {
        let mut n = 0u32;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
        let mut v = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut v).ok()?;
        let mut out = None;
        for p in &v {
            if let Some(r) = f(p) {
                out = out.or(Some(r));
            }
        }
        let _ = DestroyPhysicalMonitors(&v);
        out
    }
}

fn ddc(p: &PHYSICAL_MONITOR) -> Option<(u32, u32, u32)> {
    let (mut lo, mut now, mut hi) = (0u32, 0u32, 0u32);
    let ok = unsafe { GetMonitorBrightness({ p.hPhysicalMonitor }, &mut lo, &mut now, &mut hi) } != 0;
    (ok && hi > lo).then_some((lo, now, hi))
}

/// Every screen whose brightness can be changed, the main one first; not a laptop's own (`brightness::get` knows that one).
pub fn list() -> Vec<Screen> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let paths = paths();
    all()
        .into_iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let p = paths.iter().find(|p| p.id == f.id);
            if p.is_some_and(|p| p.internal) {
                return None;
            }
            let name = p.map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Screen {}", i + 1));
            let made = |percent, way| Screen { id: f.id.clone(), name, percent, way, main: f.main };
            if let Some(p) = p.filter(|p| p.hdr) {
                return hdr_level(&p.path).map(|l| made(percent_of_level(l), Way::Hdr));
            }
            with_monitors(f.handle, ddc).map(|(lo, now, hi)| made(percent_in(lo, now, hi), Way::Ddc))
        })
        .collect()
}

/// The built-in screen as one of them: where it is, its name and whether it is the main one (None: there is none on).
pub fn built_in(percent: u8) -> Option<Screen> {
    let p = paths().into_iter().find(|p| p.internal)?;
    let main = all().iter().any(|f| f.main && f.id == p.id);
    Some(Screen { id: p.id, name: "This screen".into(), percent, way: Way::BuiltIn, main })
}

pub fn set(id: &str, percent: u8) -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = paths().into_iter().find(|p| p.id == id && p.hdr) {
        return if set_hdr_level(&p.path, level_of_percent(percent)) { Ok(()) } else { Err("Windows did not take the HDR brightness".into()) };
    }
    let f = all().into_iter().find(|f| f.id == id).ok_or("the screen is gone")?;
    with_monitors(f.handle, |p| {
        let (lo, _, hi) = ddc(p)?;
        (unsafe { SetMonitorBrightness({ p.hPhysicalMonitor }, step_in(lo, hi, percent)) } != 0).then_some(())
    })
    .ok_or_else(|| "the monitor did not answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_and_steps_agree() {
        assert_eq!((percent_in(0, 50, 100), percent_in(20, 60, 100), percent_in(0, 5, 0)), (50, 50, 0));
        for p in [0u8, 1, 37, 50, 99, 100] {
            assert_eq!(percent_in(0, step_in(0, 100, p), 100), p);
            assert_eq!(percent_of_level(level_of_percent(p)), p, "HDR, there and back");
        }
        assert_eq!((level_of_percent(0), level_of_percent(100)), (1000, 6000), "80 and 480 nits");
    }

    #[test]
    fn a_wide_range_of_colours_is_not_hdr() {
        assert!(is_hdr(0b011));
        assert!(!is_hdr(0b111), "only a wide range of colours");
        assert!(!is_hdr(0b001), "could, but does not");
    }
}
