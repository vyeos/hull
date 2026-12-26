//! Using as little as possible while nothing happens: no drawing while the screen is off, and memory that is free again
//! handed back to Windows once the big windows (Task View, Settings) have closed and things have settled.
//!
//! What Hull does use stays in memory (`keep_resident`). Windows takes the memory of a program that has been quiet for a
//! while and may write it to the disk; a shell is quiet most of the time, and then has to answer a click at once.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Memory::{GetProcessHeap, HeapCompact, HEAP_FLAGS, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MIN_ENABLE, SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx};
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;

/// GUID_CONSOLE_DISPLAY_STATE: the screen went off (0), on (1) or dimmed (2).
const DISPLAY_STATE: windows::core::GUID = windows::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
pub const PBT_POWERSETTINGCHANGE: usize = 0x8013;

static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
/// Seconds until free memory is handed back (0: nothing to do).
static TRIM_IN: AtomicU32 = AtomicU32::new(0);

pub fn screen_off() -> bool {
    SCREEN_OFF.load(Ordering::Relaxed)
}

/// Asks Windows to tell `hwnd` when the screen goes off and on (WM_POWERBROADCAST).
pub fn follow_screen(hwnd: HWND) {
    let ok = unsafe { RegisterPowerSettingNotification(HANDLE(hwnd.0), &DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE) }.is_ok();
    crate::log!("screen on/off events: {}", if ok { "on" } else { "not available" });
}

/// Asks Windows to tell `hwnd` when it is locked and unlocked (WM_WTSSESSION_CHANGE).
pub fn follow_lock(hwnd: HWND) {
    use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
    if let Err(e) = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } {
        crate::log!("lock and unlock events: {e}");
    }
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

/// Hands free memory back a few seconds from now (after a big window closes), once things have settled.
pub fn trim_soon() {
    TRIM_IN.store(4, Ordering::Relaxed);
}

/// Once a second.
pub fn tick() {
    if !super::shots::active() && !super::film::on() {
        super::with_app(|a| {
            a.taskbar.views.iter_mut().for_each(|v| v.surf.rest_when_still());
            a.topbar.views.iter_mut().for_each(|v| v.surf.rest_when_still());
            a.island.rest_when_still();
        });
    }
    let n = TRIM_IN.load(Ordering::Relaxed);
    if n > 0 {
        TRIM_IN.store(n - 1, Ordering::Relaxed);
        if n == 1 {
            trim_now();
        }
    }
}

/// Gives back what is free. Not the pages in use: each would have to be fetched again for the next click, from the disk when
/// that comes much later.
pub fn trim_now() {
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

/// Takes everything out of Hull's memory that it is not about to use again: once, when starting up is over. What it does
/// use comes back as it is touched, which costs little this soon.
pub fn let_go() {
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0));
    }
}

/// No more than this is kept in memory for good, whatever Hull uses.
const KEEP_MOST: usize = 96 << 20;

/// Windows leaves Hull at least the memory it uses now, however long it is idle.
pub fn keep_resident() {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    let n = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe {
        let me = GetCurrentProcess();
        // Windows asks for this right; every user has it, switched off until it is asked for.
        allow_working_set();
        GetProcessMemoryInfo(me, &mut m, n).and_then(|_| {
            let keep = m.WorkingSetSize.min(KEEP_MOST);
            SetProcessWorkingSetSizeEx(me, keep, KEEP_MOST * 4, QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE)
        })
    };
    crate::log!("memory: {} MB in use, {}", m.WorkingSetSize >> 20, match ok {
        Ok(()) => "kept while idle".to_string(),
        Err(e) => format!("not kept: {e}"),
    });
}

fn allow_working_set() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_INC_WORKING_SET_NAME, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES};
    use windows::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
            return;
        }
        let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Attributes: SE_PRIVILEGE_ENABLED, ..Default::default() }] };
        if LookupPrivilegeValueW(None, SE_INC_WORKING_SET_NAME, &mut p.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(token, false, Some(&p), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}
