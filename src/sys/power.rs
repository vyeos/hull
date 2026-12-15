//! Windows' power mode (Settings > System > Power: Best power efficiency, Balanced, Best performance) and keeping the PC
//! awake.
//!
//! The power mode is the "overlay scheme" on top of the power plan, set with `PowerSetActiveOverlayScheme` from powrprof.dll
//! (exported and used by Settings itself, though not in the SDK headers, so it is looked up at run time). Keeping awake is
//! `SetThreadExecutionState` on the UI thread, held while Hull runs.

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::core::{GUID, s, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}

const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

type GetFn = unsafe extern "system" fn(*mut GUID) -> u32;
type SetFn = unsafe extern "system" fn(GUID) -> u32;

fn proc_addr(name: windows::core::PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let lib = LoadLibraryW(w!("powrprof.dll")).ok()?;
        GetProcAddress(lib, name)
    }
}

pub fn get() -> Option<Mode> {
    let f: GetFn = unsafe { std::mem::transmute(proc_addr(s!("PowerGetEffectiveOverlayScheme"))?) };
    let mut g = GUID::zeroed();
    if unsafe { f(&mut g) } != 0 {
        return None;
    }
    Some(if g == EFFICIENCY {
        Mode::Efficiency
    } else if g == PERFORMANCE {
        Mode::Performance
    } else {
        Mode::Balanced
    })
}

pub fn set(m: Mode) -> bool {
    let Some(p) = proc_addr(s!("PowerSetActiveOverlayScheme")) else { return false };
    let f: SetFn = unsafe { std::mem::transmute(p) };
    let g = match m {
        Mode::Efficiency => EFFICIENCY,
        Mode::Balanced => GUID::zeroed(),
        Mode::Performance => PERFORMANCE,
    };
    unsafe { f(g) == 0 }
}

/// Keeps the PC and screen awake (`true`) or lets them sleep as usual again.
pub fn keep_awake(on: bool) {
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS });
    }
}
