//! The rest of sound: each program's own volume, the outputs and which one is used, and the microphone's mute.
//!
//! Programs are Core Audio's sessions on the default output; one program's sessions (a browser has several) move together.
//! Choosing an output goes through `IPolicyConfig`, which Windows' own sound settings use and Microsoft does not document:
//! if a Windows update changes it, choosing fails and the rest goes on.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface};

use crate::util;

#[derive(Clone, Debug, PartialEq)]
pub struct AppVolume {
    /// The program's path ("" = Windows' own sounds).
    pub path: String,
    /// What the shell has its picture under.
    pub picture: String,
    pub name: String,
    pub level: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub apps: Vec<AppVolume>,
    pub outputs: Vec<Output>,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Every session that plays or may: its program's path and process.
fn sessions() -> windows::core::Result<Vec<(String, u32, IAudioSessionControl2)>> {
    let mut out = Vec::new();
    unsafe {
        let m: IAudioSessionManager2 = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let list = m.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(c) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if c.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            // S_OK: the session of Windows' own sounds.
            let pid = c.GetProcessId().unwrap_or(0);
            let path = if c.IsSystemSoundsSession() == HRESULT(0) { String::new() } else { util::process_path(pid).unwrap_or_default() };
            if path.is_empty() && c.IsSystemSoundsSession() != HRESULT(0) {
                continue; // a program that ended, or one Hull may not look at
            }
            out.push((path, pid, c));
        }
    }
    Ok(out)
}

/// Programs with sound now, and the outputs. A few milliseconds; a worker thread.
pub fn read() -> Sound {
    let mut apps: Vec<AppVolume> = Vec::new();
    for (path, pid, c) in sessions().unwrap_or_default() {
        let Ok(v) = c.cast::<ISimpleAudioVolume>() else { continue };
        let (level, muted) = unsafe { (v.GetMasterVolume().unwrap_or(1.0), v.GetMute().is_ok_and(|b| b.as_bool())) };
        match apps.iter_mut().find(|a| a.path.eq_ignore_ascii_case(&path)) {
            Some(a) => {
                a.level = a.level.max(level);
                a.muted &= muted;
            }
            None => apps.push(AppVolume { name: if path.is_empty() { "System sounds".into() } else { program_name(&path) }, picture: super::tasks::program_picture_source(pid, &path), path, level, muted }),
        }
    }
    // Windows' own sounds last, as in its mixer.
    apps.sort_by(|a, b| a.path.is_empty().cmp(&b.path.is_empty()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Sound { apps, outputs: outputs().unwrap_or_default() }
}

/// A program's name as it gives it (its file's description), else its file name.
pub fn program_name(path: &str) -> String {
    describe(path).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| util::file_name(path).trim_end_matches(".exe").to_string())
}

fn describe(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::core::w;
    unsafe {
        let p = HSTRING::from(path);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as *mut _).ok()?;
        let (mut v, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(buf.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut v, &mut len).as_bool() || len < 4 {
            return None;
        }
        let t = std::slice::from_raw_parts(v as *const u16, 2);
        let key = HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", t[0], t[1]));
        if !VerQueryValueW(buf.as_ptr() as *const _, &key, &mut v, &mut len).as_bool() || len == 0 {
            return None;
        }
        Some(util::from_wide(std::slice::from_raw_parts(v as *const u16, len as usize)))
    }
}

/// Sets a program's volume (its sessions together).
pub fn set_app(path: &str, level: f32) {
    for (p, _, c) in sessions().unwrap_or_default() {
        if p.eq_ignore_ascii_case(path) {
            if let Ok(v) = c.cast::<ISimpleAudioVolume>() {
                unsafe {
                    let _ = v.SetMasterVolume(level.clamp(0.0, 1.0), &GUID::zeroed());
                    if level > 0.0 {
                        let _ = v.SetMute(false, &GUID::zeroed());
                    }
                }
            }
        }
    }
}

pub fn mute_app(path: &str, muted: bool) {
    for (p, _, c) in sessions().unwrap_or_default() {
        if p.eq_ignore_ascii_case(path) {
            if let Ok(v) = c.cast::<ISimpleAudioVolume>() {
                unsafe {
                    let _ = v.SetMute(muted, &GUID::zeroed());
                }
            }
        }
    }
}

unsafe fn id_of(d: &IMMDevice) -> String {
    unsafe {
        let Ok(p) = d.GetId() else { return String::new() };
        let s = util::pwstr_to_string(p);
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The default output's id, to notice that it changed.
pub fn default_output() -> Option<String> {
    unsafe { enumerator().ok()?.GetDefaultAudioEndpoint(eRender, eConsole).ok().map(|d| id_of(&d)) }
}

pub fn outputs() -> windows::core::Result<Vec<Output>> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    let mut out = Vec::new();
    unsafe {
        let en = enumerator()?;
        let cur = en.GetDefaultAudioEndpoint(eRender, eConsole).map(|d| id_of(&d)).unwrap_or_default();
        let all = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..all.GetCount()? {
            let d = all.Item(i)?;
            let id = id_of(&d);
            let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName).map(|v| v.to_string()).unwrap_or_default();
            out.push(Output { current: id == cur, id, name });
        }
    }
    Ok(out)
}

/// CPolicyConfigClient and IPolicyConfig (Windows 7 and later).
const POLICY_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// Plays sound on this output from now on, for every kind of sound.
pub fn set_output(id: &str) -> Result<(), String> {
    let run = || -> windows::core::Result<()> {
        unsafe {
            let unk: IUnknown = CoCreateInstance(&POLICY_CLIENT, None, CLSCTX_ALL)?;
            let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
            unk.query(&POLICY, &mut p).ok()?;
            if p.is_null() {
                return Err(windows::core::Error::from(HRESULT(0x80004002u32 as i32)));
            }
            // Its vtable: IUnknown's three, then ten for formats, periods and properties, then SetDefaultEndpoint.
            let vtbl = *(p as *const *const usize);
            let set: unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, ERole) -> HRESULT = std::mem::transmute(*vtbl.add(13));
            let wide = util::wide(id);
            let mut r = HRESULT(0);
            for role in [eConsole, eMultimedia, eCommunications] {
                r = set(p, wide.as_ptr(), role);
            }
            let _ = IUnknown::from_raw(p);
            r.ok()
        }
    };
    run().map_err(|e| {
        crate::log!("output: {e}");
        "Windows did not change the output".to_string()
    })
}

// --- The microphone -----------------------------------------------------------------------------------------------------

fn mic() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe { enumerator()?.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None) }
}

/// Whether the default microphone is muted (None: there is none).
pub fn mic_muted() -> Option<bool> {
    unsafe { mic().ok()?.GetMute().ok().map(|b| b.as_bool()) }
}

pub fn set_mic_muted(m: bool) -> bool {
    mic().and_then(|v| unsafe { v.SetMute(m, &GUID::zeroed()) }).is_ok()
}
