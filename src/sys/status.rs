//! The rest of quick settings: Wi-Fi and Bluetooth radios, the network, the battery, dark mode.
//!
//! Radios and the network are WinRT (`Windows.Devices.Radios`, `Windows.Networking.Connectivity`), which works from an
//! unpackaged program. WinRT calls block on their async results here: worker threads only (MTA).

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::w;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioOn {
    On,
    Off,
    /// The radio exists but is switched off in hardware or by airplane mode.
    Unavailable,
    /// There is no such radio.
    Missing,
}

fn radio(kind: RadioKind) -> windows::core::Result<Option<Radio>> {
    let radios = Radio::GetRadiosAsync()?.join()?;
    for r in radios {
        if r.Kind()? == kind {
            return Ok(Some(r));
        }
    }
    Ok(None)
}

pub fn radio_state(kind: RadioKind) -> RadioOn {
    match radio(kind) {
        Ok(Some(r)) => match r.State() {
            Ok(s) if s == RadioState::On => RadioOn::On,
            Ok(s) if s == RadioState::Off => RadioOn::Off,
            Ok(_) => RadioOn::Unavailable,
            Err(_) => RadioOn::Unavailable,
        },
        _ => RadioOn::Missing,
    }
}

/// Switches a radio. Windows asks the user once per app the first time (the access request is part of the call).
pub fn set_radio(kind: RadioKind, on: bool) -> Result<(), String> {
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    let r = radio(kind).map_err(|e| e.to_string())?.ok_or("no such radio")?;
    let state = if on { RadioState::On } else { RadioState::Off };
    let res = r.SetStateAsync(state).and_then(|a| a.join()).map_err(|e| e.to_string())?;
    crate::log!("radio {:?} -> {on}: {:?}", kind, res);
    Ok(())
}

pub fn wifi() -> RadioOn {
    radio_state(RadioKind::WiFi)
}

pub fn bluetooth() -> RadioOn {
    radio_state(RadioKind::Bluetooth)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    pub internet: bool,
    pub wifi: bool,
}

pub fn network() -> Option<Network> {
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let name = p.ProfileName().map(|s| s.to_string_lossy()).unwrap_or_default();
    let level = p.GetNetworkConnectivityLevel().ok()?;
    let wifi = p.IsWlanConnectionProfile().unwrap_or(false);
    Some(Network { name, internet: level == NetworkConnectivityLevel::InternetAccess, wifi })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub charging: bool,
    pub on_ac: bool,
}

pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128: no system battery.
    if s.BatteryFlag & 128 != 0 {
        return None;
    }
    Some(Battery {
        percent: (s.BatteryLifePercent != 255).then_some(s.BatteryLifePercent),
        charging: s.BatteryFlag & 8 != 0,
        on_ac: s.ACLineStatus == 1,
    })
}

const PERSONALIZE: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// Where it is kept, for who follows it.
pub const LOOK: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// A switch of Windows' look; on when it was never set.
fn look(name: windows::core::PCWSTR) -> bool {
    let mut v: u32 = 1;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut size));
    }
    v != 0
}

pub fn dark_mode() -> bool {
    !look(w!("AppsUseLightTheme"))
}

/// Windows' "Transparency effects": without them it blurs nothing (nor while it saves energy).
pub fn transparency() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    let saving = unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.SystemStatusFlag == 1;
    look(w!("EnableTransparency")) && !saving
}

/// Switches apps and the system between light and dark, then tells running programs (as Settings does).
pub fn set_dark_mode(dark: bool) {
    let light: u32 = if dark { 0 } else { 1 };
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, name, REG_DWORD.0, Some(&light as *const _ as *const _), 4);
        }
        let s = crate::util::wide("ImmersiveColorSet");
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(s.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, Some(&mut res));
    }
}
