//! Three- and four-finger clicks, taps and swipes on a precision trackpad.
//!
//! The trackpad is read as raw input (HID usage page 0x0D, usage 0x05), which every window may ask for in the background: it
//! sees the fingers (how many, where) beside Windows' own handling and changes nothing. A press of the pad, or a quick tap,
//! with three or four fingers that hardly moved is a click; fingers that went some way together are a swipe, which goes on
//! (a step at a time) until they lift.
//!
//! Windows has actions of its own for the same fingers (search, Task View, its Alt+Tab), which would happen too. While Hull
//! uses a finger count, `quiet` sets Windows' action for it to "nothing" and remembers what it was; `restore` puts that back
//! when Hull stops (or, after a crash, the guard does). Explorer, which acts on them, keeps these settings in memory and does
//! not watch the registry: it is told to read them again (`tell`), as Windows' Settings does.

use std::collections::HashMap;

use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::*;
use windows::core::{PCWSTR, w};

/// What is known of one trackpad.
struct Pad {
    /// What Windows needs to read its reports.
    prep: Vec<u64>,
    /// The link collections with a finger each (X and Y, "tip"), and the one with the count.
    fingers: Vec<u16>,
    /// X's range: distances are parts of the pad's width.
    width: f32,
    /// One step of Y in steps of X (a pad may count them differently).
    tall: f32,
}

#[derive(Default)]
pub struct Touchpad {
    pads: HashMap<isize, Option<Pad>>,
    g: Gesture,
    buf: Vec<u64>,
}

/// Which way a swipe went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn opposite(self) -> Dir {
        match self {
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
        }
    }
}

/// What the fingers did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// The third finger came down.
    Landed,
    /// A click or a tap of this many.
    Click(usize),
    /// This many went this way: once a touch.
    Swipe(usize, Dir),
    /// The swipe goes on, this many steps farther (negative: back).
    Step(i32),
    /// The swipe's fingers lifted.
    Lifted,
}

/// The touch in progress. Pure: fed with (fingers down, where, button, time).
#[derive(Default, Debug)]
pub struct Gesture {
    start: Option<u64>,
    most: usize,
    /// When the last finger joined.
    joined: u64,
    /// Where each finger was first seen with the most down, and the farthest any went (a part of the pad's width).
    at: Vec<(f32, f32)>,
    moved: f32,
    pressed: bool,
    /// Told already, for this touch.
    done: bool,
    /// Fingers while the button went down.
    press_count: usize,
    /// The middle of the fingers last time, with how many it was of; and how far it went since the last one joined.
    middle: Option<(usize, f32, f32)>,
    gone: (f32, f32),
    swipe: Option<Swiping>,
}

#[derive(Clone, Copy, Debug)]
struct Swiping {
    dir: Dir,
    /// How far the fingers were at the last step.
    from: f32,
    /// How far each is from the next.
    step: f32,
    lifted: bool,
}

/// Longer than this is not a tap.
const TAP_MS: u64 = 280;
/// A finger that went farther than this part of the pad's width was swiping.
const STILL: f32 = 0.035;
/// The fingers together went this far: a swipe.
const SWIPE: f32 = 0.07;
/// And every this far after it, one step more.
const STEP: f32 = 0.09;
/// Both for three fingers going sideways: through the windows, a small move is enough.
const SIDE_SWIPE: f32 = 0.04;
const SIDE_STEP: f32 = 0.055;
/// A fourth finger may come this much after the third.
const JOIN_MS: u64 = 50;

/// How far this many fingers go this way for a swipe, and for each step after it. Pure.
fn reach(fingers: usize, sideways: bool) -> (f32, f32) {
    if fingers == 3 && sideways { (SIDE_SWIPE, SIDE_STEP) } else { (SWIPE, STEP) }
}

/// How far `gone` is towards `dir`. Pure.
fn towards(dir: Dir, gone: (f32, f32)) -> f32 {
    match dir {
        Dir::Left => -gone.0,
        Dir::Right => gone.0,
        Dir::Up => -gone.1,
        Dir::Down => gone.1,
    }
}

impl Gesture {
    /// Returns what was made of it, once each: that three fingers are down, a click, a swipe, its steps and its end.
    pub fn feed(&mut self, count: usize, pos: &[(f32, f32)], button: bool, ms: u64) -> Vec<Heard> {
        let mut out = Vec::new();
        if count == 0 {
            // A flick can be over before a fourth finger was waited for.
            self.judge(&mut out);
            let tap = self.start.is_some_and(|s| ms.saturating_sub(s) <= TAP_MS) && !self.done && self.moved < STILL && (3..=4).contains(&self.most);
            if tap {
                out.push(Heard::Click(self.most));
            }
            self.lift(&mut out);
            *self = Gesture::default();
            return out;
        }
        if self.start.is_none() {
            self.start = Some(ms);
        }
        // The middle of the fingers, followed only while they are the same ones: one that lands or lifts moves nothing.
        let n = pos.len().max(1) as f32;
        let (x, y) = pos.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        if let Some((c, px, py)) = self.middle.replace((count, x, y))
            && c == count
            && count >= 3
        {
            self.gone = (self.gone.0 + x - px, self.gone.1 + y - py);
        }
        if count > self.most {
            if self.most < 3 && count >= 3 {
                out.push(Heard::Landed);
            }
            self.most = count;
            self.at = pos.to_vec();
            self.moved = 0.0;
            self.joined = ms;
            if self.swipe.is_none() {
                self.gone = (0.0, 0.0);
            }
        } else if count == self.most {
            for (a, b) in self.at.iter().zip(pos) {
                self.moved = self.moved.max((a.0 - b.0).abs().max((a.1 - b.1).abs()));
            }
        }
        // The pad pressed down: told when it comes up again, so a press that turns into a drag is not a click.
        if button && !self.pressed {
            self.pressed = true;
            self.press_count = count;
        } else if !button && self.pressed {
            self.pressed = false;
            if !self.done && self.moved < STILL * 1.6 && (3..=4).contains(&self.most) && self.press_count >= 3 {
                out.push(Heard::Click(self.most));
            }
            self.done = true;
        }
        if count < 3 {
            self.judge(&mut out);
            self.lift(&mut out);
        } else if ms.saturating_sub(self.joined) >= JOIN_MS {
            self.judge(&mut out);
        }
        out
    }

    /// Whether the fingers have gone far enough: to be a swipe, or for its next step.
    fn judge(&mut self, out: &mut Vec<Heard>) {
        if let Some(s) = self.swipe.as_mut() {
            let steps = ((towards(s.dir, self.gone) - s.from) / s.step) as i32;
            if steps != 0 && !s.lifted {
                s.from += steps as f32 * s.step;
                out.push(Heard::Step(steps));
            }
            return;
        }
        let (x, y) = self.gone;
        let sideways = x.abs() >= y.abs();
        let (start, step) = reach(self.most, sideways);
        if self.done || self.pressed || !(3..=4).contains(&self.most) || x.abs().max(y.abs()) < start {
            return;
        }
        let dir = match (sideways, x > 0.0, y > 0.0) {
            (true, true, _) => Dir::Right,
            (true, false, _) => Dir::Left,
            (false, _, true) => Dir::Down,
            (false, _, false) => Dir::Up,
        };
        self.done = true;
        self.swipe = Some(Swiping { dir, from: towards(dir, self.gone), step, lifted: false });
        out.push(Heard::Swipe(self.most, dir));
    }

    fn lift(&mut self, out: &mut Vec<Heard>) {
        if let Some(s) = self.swipe.as_mut().filter(|s| !s.lifted) {
            s.lifted = true;
            out.push(Heard::Lifted);
        }
    }
}

/// Starts (or stops) hearing the trackpads, on `hwnd` as WM_INPUT.
pub fn listen(hwnd: HWND, on: bool) -> bool {
    let d = RAWINPUTDEVICE { usUsagePage: 0x0D, usUsage: 0x05, dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE }, hwndTarget: if on { hwnd } else { HWND::default() } };
    let ok = unsafe { RegisterRawInputDevices(&[d], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }.is_ok();
    crate::log!("trackpad: {} ({})", if on { "listening" } else { "not listening" }, if ok { "ok" } else { "refused" });
    ok
}

impl Touchpad {
    /// WM_INPUT: returns what the fingers did, in order (mostly nothing).
    pub fn input(&mut self, l: LPARAM) -> Vec<Heard> {
        self.read(l).unwrap_or_default()
    }

    fn read(&mut self, l: LPARAM) -> Option<Vec<Heard>> {
        let h = HRAWINPUT(l.0 as *mut _);
        let head = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        let (dev, data, size, count) = unsafe {
            let mut n = 0u32;
            GetRawInputData(h, RID_INPUT, None, &mut n, head);
            if n == 0 || n > 65_536 {
                return None;
            }
            self.buf.resize(n as usize / 8 + 1, 0);
            if GetRawInputData(h, RID_INPUT, Some(self.buf.as_mut_ptr() as *mut _), &mut n, head) != n {
                return None;
            }
            let ri = &*(self.buf.as_ptr() as *const RAWINPUT);
            if ri.header.dwType != RIM_TYPEHID.0 {
                return None;
            }
            let hid = &ri.data.hid;
            (ri.header.hDevice, hid.bRawData.as_ptr(), hid.dwSizeHid as usize, hid.dwCount as usize)
        };
        let pad = self.pads.entry(dev.0 as isize).or_insert_with(|| describe(dev)).as_ref()?;
        let prep = PHIDP_PREPARSED_DATA(pad.prep.as_ptr() as isize);
        let mut out = Vec::new();
        let ms = crate::util::uptime() * 1000.0;
        for i in 0..count {
            // The report, copied: one HID call takes it as writable.
            let mut rep = unsafe { std::slice::from_raw_parts(data.add(i * size), size) }.to_vec();
            let mut pos = Vec::new();
            for &f in &pad.fingers {
                let (mut x, mut y) = (0u32, 0u32);
                unsafe {
                    // Usage 0x42 on the digitizer page: the finger touches.
                    let (mut us, mut n) = ([0u16; 8], 8u32);
                    if HidP_GetUsages(HidP_Input, 0x0D, Some(f), us.as_mut_ptr(), &mut n, prep, &mut rep) != HIDP_STATUS_SUCCESS || !us[..n as usize].contains(&0x42) {
                        continue;
                    }
                    let _ = HidP_GetUsageValue(HidP_Input, 0x01, Some(f), 0x30, &mut x, prep, &rep);
                    let _ = HidP_GetUsageValue(HidP_Input, 0x01, Some(f), 0x31, &mut y, prep, &rep);
                }
                pos.push((x as f32 / pad.width, y as f32 * pad.tall / pad.width));
            }
            let button = unsafe {
                let (mut us, mut n) = ([0u16; 8], 8u32);
                HidP_GetUsages(HidP_Input, 0x09, None, us.as_mut_ptr(), &mut n, prep, &mut rep) == HIDP_STATUS_SUCCESS && n > 0
            };
            out.extend(self.g.feed(pos.len(), &pos, button, ms as u64));
        }
        Some(out)
    }
}

/// Whether Hull can read the trackpads here. Where it cannot, Windows' own actions had better stay. (None plugged in: yes, one
/// that comes will do.)
pub fn readable() -> bool {
    let size = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut pads = Vec::new();
    unsafe {
        let mut n = 0u32;
        GetRawInputDeviceList(None, &mut n, size);
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize + 4];
        n = list.len() as u32;
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, size);
        if got == u32::MAX {
            return true;
        }
        for d in list[..got as usize].iter().filter(|d| d.dwType == RIM_TYPEHID) {
            let mut info = RID_DEVICE_INFO { cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
            let mut n = info.cbSize;
            let ok = GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICEINFO, Some(&mut info as *mut _ as *mut _), &mut n) != u32::MAX;
            if ok && (info.Anonymous.hid.usUsagePage, info.Anonymous.hid.usUsage) == (0x0D, 0x05) {
                pads.push(describe(d.hDevice).is_some());
            }
        }
    }
    pads.is_empty() || pads.contains(&true)
}

fn describe(dev: HANDLE) -> Option<Pad> {
    unsafe {
        let mut n = 0u32;
        GetRawInputDeviceInfoW(Some(dev), RIDI_PREPARSEDDATA, None, &mut n);
        if n == 0 {
            return None;
        }
        let mut prep = vec![0u64; n as usize / 8 + 1];
        if GetRawInputDeviceInfoW(Some(dev), RIDI_PREPARSEDDATA, Some(prep.as_mut_ptr() as *mut _), &mut n) == u32::MAX {
            return None;
        }
        let p = PHIDP_PREPARSED_DATA(prep.as_ptr() as isize);
        let mut caps = HIDP_CAPS::default();
        if HidP_GetCaps(p, &mut caps) != HIDP_STATUS_SUCCESS {
            return None;
        }
        let mut k = caps.NumberInputValueCaps;
        let mut vals = vec![HIDP_VALUE_CAPS::default(); k as usize];
        if HidP_GetValueCaps(HidP_Input, vals.as_mut_ptr(), &mut k, p) != HIDP_STATUS_SUCCESS {
            return None;
        }
        let (mut fingers, mut width) = (Vec::new(), 1.0f32);
        // Millimetres (or whatever it measures in) a step, along and down.
        let (mut along, mut down) = (0.0f32, 0.0f32);
        let pitch = |v: &HIDP_VALUE_CAPS| (v.PhysicalMax - v.PhysicalMin) as f32 / (v.LogicalMax - v.LogicalMin).max(1) as f32;
        for v in &vals[..k as usize] {
            let u = if v.IsRange != 0 { v.Anonymous.Range.UsageMin } else { v.Anonymous.NotRange.Usage };
            if v.UsagePage == 0x01 && u == 0x30 && v.LinkCollection != 0 {
                fingers.push(v.LinkCollection);
                width = width.max(v.LogicalMax as f32);
                along = pitch(v);
            }
            if v.UsagePage == 0x01 && u == 0x31 && v.LinkCollection != 0 {
                down = pitch(v);
            }
        }
        // A pad that reports each finger on its own (its buffer holds fewer than a frame's fingers) would need frames put
        // together; precision trackpads send five at once.
        crate::log!("trackpad: reads {} fingers at once", fingers.len());
        let tall = if along > 0.0 && down > 0.0 { (down / along).clamp(0.25, 4.0) } else { 1.0 };
        (fingers.len() >= 3).then_some(Pad { prep, fingers, width, tall })
    }
}

// --- Windows' own action for the same fingers ---------------------------------------------------------------------------

const PTP: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad");
const KEPT: PCWSTR = w!("Software\\Hull\\Trackpad");
/// What three and four fingers tapping do, then swiping (all four ways at once): 0 is nothing. With each, its number in
/// Explorer's own copy.
const THEIRS: [(PCWSTR, i32); 4] = [(w!("ThreeFingerTapEnabled"), 15), (w!("FourFingerTapEnabled"), 16), (w!("ThreeFingerSlideEnabled"), 17), (w!("FourFingerSlideEnabled"), 18)];

fn get(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)) }.is_ok().then_some(v)
}

fn set(key: PCWSTR, name: PCWSTR, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&v as *const _ as *const _), 4);
    }
}

fn unset(key: PCWSTR, name: PCWSTR) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
    }
}

/// What Windows had where there was no value.
const NONE: u32 = u32::MAX;

/// Which of Windows' own actions Hull sets aside: in the order of `THEIRS`.
pub type Ours = [bool; 4];

/// Windows does nothing for these while Hull does; the others get their own action back.
pub fn quiet(ours: Ours) {
    let mut changed = false;
    for ((name, _), want) in THEIRS.into_iter().zip(ours) {
        match (want, get(KEPT, name)) {
            (true, None) => {
                set(KEPT, name, get(PTP, name).unwrap_or(NONE));
                set(PTP, name, 0);
                changed = true;
            }
            (false, Some(was)) => {
                if was == NONE { unset(PTP, name) } else { set(PTP, name, was) }
                unset(KEPT, name);
                changed = true;
            }
            _ => {}
        }
    }
    let any = ours.contains(&true);
    if changed {
        crate::log!("trackpad: Windows' own actions set aside (taps of 3, 4, swipes of 3, 4): {ours:?}");
    }
    // Also when the registry was right already: Explorer may still have what was there before.
    if changed || any {
        tell(any);
    }
}

/// Everything `quiet` changed, put back.
pub fn restore() {
    quiet([false; 4]);
}

/// Explorer's own copy of its settings (undocumented; the interface Windows' Settings uses to have one read again).
#[windows::core::interface("4214f6fa-eb36-4e2f-9ca2-23fdc1832df7")]
unsafe trait ISettingsCache: windows::core::IUnknown {
    unsafe fn refresh(&self, id: i32) -> windows::core::HRESULT;
    unsafe fn unused(&self) -> windows::core::HRESULT;
    unsafe fn get(&self, id: i32, v: *mut u32) -> windows::core::HRESULT;
}

/// Which of `THEIRS` are set aside now, by any Hull.
pub fn aside() -> Ours {
    THEIRS.map(|(name, _)| get(KEPT, name).is_some())
}

/// What Explorer has for `THEIRS`; `again`: read from the registry once more. COM must be ready.
pub fn explorer(again: bool) -> windows::core::Result<[u32; 4]> {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider};
    const SHELL: windows::core::GUID = windows::core::GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const SETTINGS: windows::core::GUID = windows::core::GUID::from_u128(0x53660488_8855_460b_a9ab_5cfc6b5012ca);
    unsafe {
        let shell: IServiceProvider = CoCreateInstance(&SHELL, None, CLSCTX_LOCAL_SERVER)?;
        let cache: ISettingsCache = shell.QueryService(&SETTINGS)?;
        let mut now = [0u32; 4];
        for ((_, id), v) in THEIRS.into_iter().zip(&mut now) {
            if again {
                cache.refresh(id).ok()?;
            }
            cache.get(id, v).ok()?;
        }
        Ok(now)
    }
}

/// Explorer reads what the fingers do again. `retry`: it may only just be starting.
fn tell(retry: bool) {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    // The caller may have COM already, in either mode.
    let own = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    for i in 0..if retry { 5 } else { 1 } {
        match explorer(true) {
            Ok(now) => {
                crate::log!("trackpad: Explorer has {now:?} for taps of 3 and 4 fingers, then swipes");
                break;
            }
            Err(e) => crate::log!("trackpad: Explorer was not told: {e}"),
        }
        if retry && i < 4 {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    }
    if own {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(n: usize, dx: f32) -> Vec<(f32, f32)> {
        (0..n).map(|i| (0.2 + i as f32 * 0.15 + dx, 0.5)).collect()
    }

    #[test]
    fn taps_and_clicks_count_their_fingers() {
        // Fingers land one after another, and lift: a tap.
        let mut g = Gesture::default();
        assert_eq!(g.feed(1, &at(1, 0.0), false, 0), []);
        assert_eq!(g.feed(3, &at(3, 0.0), false, 30), [Heard::Landed]);
        assert_eq!(g.feed(2, &at(2, 0.0), false, 110), []);
        assert_eq!(g.feed(0, &[], false, 130), [Heard::Click(3)]);
        // Resting fingers are not a tap; pressing the pad is a click, however long they rested.
        assert_eq!(g.feed(4, &at(4, 0.0), false, 1000), [Heard::Landed]);
        assert_eq!(g.feed(4, &at(4, 0.0), true, 2000), []);
        assert_eq!(g.feed(4, &at(4, 0.0), false, 2100), [Heard::Click(4)]);
        assert_eq!(g.feed(0, &[], false, 2150), [], "told once");
        g.feed(3, &at(3, 0.0), false, 3000);
        assert_eq!(g.feed(0, &[], false, 3600), [], "resting, not tapping");
    }

    /// A touch of `n` fingers along these middles, 10 ms apart, then lifted.
    fn swipe(n: usize, path: &[(f32, f32)]) -> Vec<Heard> {
        let mut g = Gesture::default();
        let mut out = Vec::new();
        for (i, p) in path.iter().enumerate() {
            let pos: Vec<_> = (0..n).map(|f| (0.2 + f as f32 * 0.15 + p.0, 0.5 + p.1)).collect();
            out.extend(g.feed(n, &pos, false, i as u64 * 10));
        }
        out.extend(g.feed(0, &[], false, path.len() as u64 * 10));
        out
    }

    fn line(x: f32, y: f32) -> Vec<(f32, f32)> {
        (0..=10).map(|i| (x * i as f32 / 10.0, y * i as f32 / 10.0)).collect()
    }

    #[test]
    fn swipes_tell_their_way_once() {
        use Dir::*;
        for (n, x, y, dir) in [(3, -0.1, 0.02, Left), (3, 0.1, -0.03, Right), (4, 0.02, -0.1, Up), (4, 0.0, 0.1, Down)] {
            assert_eq!(swipe(n, &line(x, y)), [Heard::Landed, Heard::Swipe(n, dir), Heard::Lifted], "{dir:?}");
            // Over before a fourth finger was waited for.
            assert_eq!(swipe(n, &[(0.0, 0.0), (x / 2.0, y / 2.0), (x, y)]), [Heard::Landed, Heard::Swipe(n, dir), Heard::Lifted], "a flick {dir:?}");
        }
        assert_eq!(swipe(2, &line(0.3, 0.0)), [], "two fingers scroll");
        assert_eq!(swipe(5, &line(0.3, 0.0)), [Heard::Landed], "five are nobody's");
        assert_eq!(swipe(3, &line(0.038, 0.0)), [Heard::Landed], "neither a tap nor a swipe");
        // Sideways, three fingers need to go less far than any others.
        assert_eq!(swipe(3, &line(0.05, 0.0)), [Heard::Landed, Heard::Swipe(3, Right), Heard::Lifted]);
        assert_eq!(swipe(3, &line(0.0, 0.05)), [Heard::Landed]);
        assert_eq!(swipe(4, &line(0.05, 0.0)), [Heard::Landed]);
    }

    #[test]
    fn a_swipe_goes_on_in_steps_and_back() {
        let of = |n: usize, p: &[(f32, f32)]| swipe(n, p).iter().map(|h| if let Heard::Step(n) = h { *n } else { 0 }).sum::<i32>();
        // A slow one: the swipe, then a step for every part of the pad.
        let slow: Vec<_> = (0..=40).map(|i| (i as f32 * 0.01, 0.0)).collect();
        assert_eq!((of(3, &slow), of(4, &slow)), (6, 3));
        let mut back = slow.clone();
        back.extend(slow.iter().rev());
        assert!(of(3, &back) <= 0 && of(4, &back) <= 0);
    }

    #[test]
    fn fingers_that_land_or_lift_move_nothing() {
        let mut g = Gesture::default();
        g.feed(3, &at(3, 0.0), false, 0);
        // The fourth lands while the others are moving: a swipe of four.
        g.feed(3, &at(3, 0.06), false, 20);
        assert_eq!(g.feed(4, &at(4, 0.08), false, 40), []);
        g.feed(4, &at(4, 0.12), false, 80);
        assert_eq!(g.feed(4, &at(4, 0.16), false, 100), [Heard::Swipe(4, Dir::Right)]);
        // One lifts: the middle of the rest is elsewhere, and that is no step. Then all do.
        assert_eq!(g.feed(3, &at(3, 0.16), false, 110), []);
        assert_eq!(g.feed(2, &at(2, 0.16), false, 120), [Heard::Lifted]);
        assert_eq!(g.feed(1, &at(1, 0.30), false, 130), []);
        assert_eq!(g.feed(0, &[], false, 140), [], "lifted once");
    }

    #[test]
    fn a_drag_with_the_pad_pressed_is_no_swipe() {
        let mut g = Gesture::default();
        g.feed(3, &at(3, 0.0), false, 0);
        g.feed(3, &at(3, 0.0), true, 100);
        assert_eq!(g.feed(3, &at(3, 0.2), true, 200), []);
        assert_eq!(g.feed(3, &at(3, 0.2), false, 300), []);
        assert_eq!(g.feed(0, &[], false, 310), []);
    }
}
