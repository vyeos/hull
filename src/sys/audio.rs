//! Volume and mute of the default output, through Core Audio (`IAudioEndpointVolume`).
//!
//! The thread that follows the default output (Hull's own, `follow_output`) opens it once and keeps it until Windows says
//! that another one is used (headphones plugged in). Elsewhere (the command line) each call opens it.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{GUID, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0.0 ..= 1.0
    pub level: f32,
    pub muted: bool,
}

thread_local! {
    /// The default output, where it is kept: which change of outputs it is from.
    static KEPT: RefCell<Option<(u32, IAudioEndpointVolume)>> = const { RefCell::new(None) };
    /// Alive while Windows tells this thread of other outputs.
    static OUTPUTS: RefCell<Option<(IMMDeviceEnumerator, IMMNotificationClient)>> = const { RefCell::new(None) };
}

/// Goes up with each change of the default output.
static CHANGES: AtomicU32 = AtomicU32::new(0);

fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    if !OUTPUTS.with(|o| o.borrow().is_some()) {
        return open();
    }
    let now = CHANGES.load(Ordering::Acquire);
    if let Some(ep) = KEPT.with(|k| k.borrow().as_ref().filter(|(n, _)| *n == now).map(|(_, ep)| ep.clone())) {
        return Ok(ep);
    }
    let ep = open()?;
    KEPT.with(|k| *k.borrow_mut() = Some((now, ep.clone())));
    Ok(ep)
}

/// Asks the default output for something; once more of a newly opened one when the kept one fails (its device just went).
fn ask<T>(f: impl Fn(&IAudioEndpointVolume) -> windows::core::Result<T>) -> windows::core::Result<T> {
    let ep = endpoint()?;
    f(&ep).or_else(|e| if KEPT.with(|k| k.borrow_mut().take()).is_some() { f(&endpoint()?) } else { Err(e) })
}

fn open() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
    }
}

/// The default output's volume, when there is an output. COM must be initialised on the calling thread.
pub fn get() -> Option<Volume> {
    ask(|ep| unsafe { Ok(Volume { level: ep.GetMasterVolumeLevelScalar()?, muted: ep.GetMute()?.as_bool() }) }).ok()
}

pub fn set_level(level: f32) -> windows::core::Result<()> {
    ask(|ep| unsafe { ep.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), &GUID::zeroed()) })
}

pub fn set_muted(muted: bool) -> windows::core::Result<()> {
    ask(|ep| unsafe { ep.SetMute(muted, &GUID::zeroed()) })
}

/// Steps the volume by `delta` (e.g. 0.02 for a key press, as Windows does) and unmutes when going up.
pub fn step(delta: f32) -> Option<Volume> {
    let v = get()?;
    let level = ((v.level + delta) * 50.0).round() / 50.0;
    let _ = set_level(level);
    if delta > 0.0 && v.muted {
        let _ = set_muted(false);
    }
    get()
}

pub fn toggle_mute() -> Option<Volume> {
    let v = get()?;
    let _ = set_muted(!v.muted);
    get()
}

// --- Following changes (for the OSD) ------------------------------------------------------------------------------------

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[windows::core::implement(IAudioEndpointVolumeCallback)]
struct Follower {
    hwnd: isize,
    msg: u32,
}

impl IAudioEndpointVolumeCallback_Impl for Follower_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        // Called on an audio thread: post the new values (level in thousandths, mute flag) and return at once.
        if let Some(d) = unsafe { data.as_ref() } {
            let level = (d.fMasterVolume * 1000.0).round() as usize;
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), self.msg, WPARAM(level), LPARAM(d.bMuted.0 as isize));
            }
        }
        Ok(())
    }
}

/// Keeps a subscription alive; dropping it unsubscribes.
pub struct Subscription {
    ep: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        unsafe {
            let _ = self.ep.UnregisterControlChangeNotify(&self.cb);
        }
    }
}

/// Posts `msg` to `hwnd` with (level x 1000, muted) on every volume change of the default output, whoever made it.
/// A change of the output itself comes from `follow_output`; then this is asked for again.
pub fn follow(hwnd: HWND, msg: u32) -> windows::core::Result<Subscription> {
    let ep = endpoint()?;
    let cb: IAudioEndpointVolumeCallback = Follower { hwnd: hwnd.0 as isize, msg }.into();
    unsafe { ep.RegisterControlChangeNotify(&cb)? };
    Ok(Subscription { ep, cb })
}

/// Hears which output Windows uses.
#[windows::core::implement(IMMNotificationClient)]
struct Outputs {
    hwnd: isize,
    msg: u32,
}

impl IMMNotificationClient_Impl for Outputs_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> windows::core::Result<()> {
        // On a thread of Windows' that must not wait: only said.
        if flow == eRender && role == eConsole {
            CHANGES.fetch_add(1, Ordering::Release);
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), self.msg, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Posts `msg` to `hwnd` whenever Windows uses another output, or none. From here on this thread keeps the output open.
pub fn follow_output(hwnd: HWND, msg: u32) -> windows::core::Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let cb: IMMNotificationClient = Outputs { hwnd: hwnd.0 as isize, msg }.into();
        en.RegisterEndpointNotificationCallback(&cb)?;
        OUTPUTS.with(|o| *o.borrow_mut() = Some((en, cb)));
    }
    Ok(())
}

/// Hears no more of other outputs, and lets go of the one kept.
pub fn unfollow_output() {
    if let Some((en, cb)) = OUTPUTS.with(|o| o.borrow_mut().take()) {
        unsafe {
            let _ = en.UnregisterEndpointNotificationCallback(&cb);
        }
    }
    KEPT.with(|k| k.borrow_mut().take());
}
