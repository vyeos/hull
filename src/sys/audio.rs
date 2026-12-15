//! Volume and mute of the default output, through Core Audio (`IAudioEndpointVolume`).
//!
//! Each call opens the default endpoint again, so a changed default device (headphones plugged in) is followed without an
//! event. Reading costs well under a millisecond, which is why the OSD can poll it on a short timer while Hull runs; the
//! event interface (`IAudioEndpointVolumeCallback`) is the later refinement.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::GUID;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0.0 ..= 1.0
    pub level: f32,
    pub muted: bool,
}

fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
    }
}

/// The default output's volume, when there is an output. COM must be initialised on the calling thread.
pub fn get() -> Option<Volume> {
    let ep = endpoint().ok()?;
    unsafe {
        let level = ep.GetMasterVolumeLevelScalar().ok()?;
        let muted = ep.GetMute().ok()?.as_bool();
        Some(Volume { level, muted })
    }
}

pub fn set_level(level: f32) -> windows::core::Result<()> {
    let ep = endpoint()?;
    unsafe { ep.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), &GUID::zeroed()) }
}

pub fn set_muted(muted: bool) -> windows::core::Result<()> {
    let ep = endpoint()?;
    unsafe { ep.SetMute(muted, &GUID::zeroed()) }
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
use windows::Win32::Media::Audio::AUDIO_VOLUME_NOTIFICATION_DATA;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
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
/// (A change of the default device itself is not followed yet: that needs `IMMNotificationClient`.)
pub fn follow(hwnd: HWND, msg: u32) -> windows::core::Result<Subscription> {
    let ep = endpoint()?;
    let cb: IAudioEndpointVolumeCallback = Follower { hwnd: hwnd.0 as isize, msg }.into();
    unsafe { ep.RegisterControlChangeNotify(&cb)? };
    Ok(Subscription { ep, cb })
}
