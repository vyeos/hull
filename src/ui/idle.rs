//! Using as little as possible while nothing happens: no drawing while the screen is off, and memory handed back to
//! Windows once the big windows (Task View, Settings) have closed and things have settled.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Memory::{GetProcessHeap, HeapCompact, HEAP_FLAGS, SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx};
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;

/// GUID_CONSOLE_DISPLAY_STATE: the screen went off (0), on (1) or dimmed (2).
const DISPLAY_STATE: windows::core::GUID = windows::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
pub const PBT_POWERSETTINGCHANGE: usize = 0x8013;

static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
/// Seconds until memory is handed back (0: nothing to do).
static TRIM_IN: AtomicU32 = AtomicU32::new(0);

pub fn screen_off() -> bool {
    SCREEN_OFF.load(Ordering::Relaxed)
}

/// Asks Windows to tell `hwnd` when the screen goes off and on (WM_POWERBROADCAST).
pub fn follow_screen(hwnd: HWND) {
    let ok = unsafe { RegisterPowerSettingNotification(HANDLE(hwnd.0), &DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE) }.is_ok();
    crate::log!("screen on/off events: {}", if ok { "on" } else { "not available" });
}

/// WM_POWERBROADCAST: returns Some(true) when the screen came back on, Some(false) when it went off.
pub fn on_power(wparam: usize, lparam: LPARAM) -> Option<bool> {
    if wparam != PBT_POWERSETTINGCHANGE || lparam.0 == 0 {
        return None;
    }
    let s = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
    if s.PowerSetting != DISPLAY_STATE || s.DataLength < 4 {
        return None;
    }
    let state = unsafe { *(s.Data.as_ptr() as *const u32) };
    let off = state == 0;
    if SCREEN_OFF.swap(off, Ordering::Relaxed) == off {
        return None;
    }
    crate::log!("screen {}", if off { "off: drawing paused" } else { "on" });
    if off {
        trim_now();
    }
    Some(!off)
}

/// Hands memory back a few seconds from now (after a big window closes), once things have settled.
pub fn trim_soon() {
    TRIM_IN.store(4, Ordering::Relaxed);
}

/// Once a second.
pub fn tick() {
    let n = TRIM_IN.load(Ordering::Relaxed);
    if n > 0 {
        TRIM_IN.store(n - 1, Ordering::Relaxed);
        if n == 1 {
            trim_now();
        }
    }
}

/// Gives back the pages Hull is not using now; what it needs again comes back as it is touched.
pub fn trim_now() {
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
        }
        let _ = SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0));
    }
}
