//! The built-in screen's brightness through WMI (`root\wmi`): `WmiMonitorBrightness.CurrentBrightness` to read,
//! `WmiMonitorBrightnessMethods.WmiSetBrightness(Timeout, Brightness)` to write. Laptops and tablets only; external monitors
//! answer over DDC/CI instead (a later module, as RustyFiles' `sysstatus/brightness.rs`).
//!
//! WMI calls take tens of milliseconds: never on the UI thread. COM must be initialised on the calling thread (MTA).

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VT_UI1, VT_UI4};
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, w};

fn services() -> windows::core::Result<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(svc)
    }
}

fn first(svc: &IWbemServices, query: &str) -> windows::core::Result<Option<IWbemClassObject>> {
    unsafe {
        let en = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut n = 0u32;
        let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
        Ok(if n == 0 { None } else { objs[0].take() })
    }
}

/// The current brightness in percent, when the screen supports it.
pub fn get() -> Option<u8> {
    let svc = services().ok()?;
    let obj = first(&svc, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE").ok()??;
    unsafe {
        let mut v = VARIANT::default();
        obj.Get(w!("CurrentBrightness"), 0, &mut v, None, None).ok()?;
        let vt = v.Anonymous.Anonymous.vt;
        if vt == VT_UI1 {
            Some(v.Anonymous.Anonymous.Anonymous.bVal)
        } else if vt == VT_UI4 {
            Some(v.Anonymous.Anonymous.Anonymous.ulVal.min(100) as u8)
        } else {
            i32::try_from(&v).ok().map(|b| b.clamp(0, 100) as u8)
        }
    }
}

/// Sets the brightness (0..=100).
pub fn set(percent: u8) -> Result<(), String> {
    let svc = services().map_err(|e| format!("WMI: {e}"))?;
    let inst = first(&svc, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE")
        .map_err(|e| format!("WMI query: {e}"))?
        .ok_or("this screen has no brightness control through WMI")?;
    unsafe {
        let mut path = VARIANT::default();
        inst.Get(w!("__PATH"), 0, &mut path, None, None).map_err(|e| e.to_string())?;
        let path = BSTR::try_from(&path).map_err(|e| e.to_string())?;
        let mut class: Option<IWbemClassObject> = None;
        svc.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), Default::default(), None, Some(&mut class), None)
            .map_err(|e| e.to_string())?;
        let class = class.ok_or("no class")?;
        let mut in_def: Option<IWbemClassObject> = None;
        class.GetMethod(w!("WmiSetBrightness"), 0, &mut in_def, std::ptr::null_mut()).map_err(|e| e.to_string())?;
        let params = in_def.ok_or("no parameters")?.SpawnInstance(0).map_err(|e| e.to_string())?;
        let timeout = VARIANT::from(1i32);
        let level = VARIANT::from(percent.min(100) as i32);
        params.Put(w!("Timeout"), 0, &timeout, 0).map_err(|e| e.to_string())?;
        params.Put(w!("Brightness"), 0, &level, 0).map_err(|e| e.to_string())?;
        svc.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), Default::default(), None, &params, None, None)
            .map_err(|e| format!("WmiSetBrightness: {e}"))?;
    }
    Ok(())
}


/// Calls `changed(percent)` on every brightness change of the built-in screen (keys, Settings, Hull), from a thread of its
/// own that waits on WMI's `WmiMonitorBrightnessEvent` (a blocking wait for the next event, not a poll). Ends when the
/// process does, or at once when this screen has no such events. Does not wait: at sign-in WMI can take seconds to answer.
pub fn follow(changed: impl Fn(u8) + Send + 'static) {
    let said = |on: bool| crate::log!("brightness events: {}", if on { "on" } else { "not available" });
    let _ = std::thread::Builder::new()
        .name("hull-brightness".into())
        .spawn(move || {
            crate::util::with_mta(|| {
                let Ok(svc) = services() else {
                    said(false);
                    return;
                };
                let en = unsafe {
                    svc.ExecNotificationQuery(
                        &BSTR::from("WQL"),
                        &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"),
                        WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                        None,
                    )
                };
                let Ok(en) = en else {
                    said(false);
                    return;
                };
                said(true);
                FOLLOWED.store(true, Ordering::Relaxed);
                loop {
                    let mut objs: [Option<IWbemClassObject>; 1] = [None];
                    let mut n = 0u32;
                    if unsafe { en.Next(WBEM_INFINITE, &mut objs, &mut n) }.is_err() || n == 0 {
                        break;
                    }
                    if let Some(obj) = objs[0].take() {
                        let mut v = VARIANT::default();
                        if unsafe { obj.Get(w!("Brightness"), 0, &mut v, None, None) }.is_ok() {
                            if let Ok(b) = i32::try_from(&v) {
                                changed(b.clamp(0, 100) as u8);
                            }
                        }
                    }
                }
                FOLLOWED.store(false, Ordering::Relaxed);
            })
        });
}

/// Whether Windows tells of every change of the brightness: then nobody needs to ask for it.
pub fn followed() -> bool {
    FOLLOWED.load(Ordering::Relaxed)
}

static FOLLOWED: AtomicBool = AtomicBool::new(false);
