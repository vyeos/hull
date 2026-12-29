//! Bluetooth devices: the paired ones and, while looking, the ones nearby; pair, connect, disconnect, remove.
//!
//! The list is WinRT's device enumeration (`AssociationEndpoint`s of the two Bluetooth protocols). Windows has no public
//! "connect" for a paired device: mice, keyboards and pens connect by themselves when they are used. Headphones and
//! speakers do take a request, through their audio driver (`KSPROPERTY_ONESHOT_RECONNECT`, what Windows' own sound flyout
//! sends), found by matching the sound device's container to the Bluetooth device's.
//!
//! Pairing that shows a number asks the user, in the control centre, whether the device shows the same one.

use std::sync::Mutex;

use windows::Devices::Enumeration::*;
use windows::Foundation::{Deferral, IPropertyValue, TypedEventHandler};
use windows::Win32::Media::Audio::{DEVICE_STATE, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eAll};
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0};
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HSTRING, Interface};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Phone,
    Keyboard,
    Mouse,
    Gamepad,
    Computer,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub connected: bool,
    /// The same device over the other protocol, where Windows lists it twice.
    pub twins: Vec<String>,
    container: GUID,
}

impl Device {
    /// Windows can be asked to connect it (it plays sound); the rest connect by themselves.
    pub fn can_connect(&self) -> bool {
        self.paired && self.kind == Kind::Audio
    }

    /// Made up, for pictures and tests.
    pub fn sample(name: &str, kind: Kind, paired: bool, connected: bool) -> Device {
        Device { id: name.into(), name: name.into(), kind, paired, connected, twins: Vec::new(), container: GUID::zeroed() }
    }
}

const CLASSIC: &str = "System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\"";
const LE: &str = "System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\"";
const PROPS: [&str; 4] = ["System.Devices.Aep.IsConnected", "System.Devices.Aep.IsPaired", "System.Devices.Aep.Category", "System.Devices.Aep.ContainerId"];

fn props() -> windows_collections::IIterable<HSTRING> {
    let v: Vec<HSTRING> = PROPS.iter().map(|s| HSTRING::from(*s)).collect();
    v.into()
}

fn read(d: &DeviceInformation) -> Option<Device> {
    let name = d.Name().ok()?.to_string_lossy();
    if name.trim().is_empty() {
        return None;
    }
    let p = d.Properties().ok()?;
    let get = |k: &str| p.Lookup(&HSTRING::from(k)).ok().and_then(|v| v.cast::<IPropertyValue>().ok());
    let flag = |k: &str| get(k).and_then(|v| v.GetBoolean().ok()).unwrap_or(false);
    let mut cats = windows::core::Array::<HSTRING>::new();
    if let Some(v) = get(PROPS[2]) {
        let _ = v.GetStringArray(&mut cats);
    }
    let cats: Vec<String> = cats.iter().map(|s| s.to_string_lossy()).collect();
    Some(Device {
        id: d.Id().ok()?.to_string_lossy(),
        kind: kind_of(&cats, &name),
        name,
        paired: flag(PROPS[1]),
        connected: flag(PROPS[0]),
        twins: Vec::new(),
        container: get(PROPS[3]).and_then(|v| v.GetGuid().ok()).unwrap_or(GUID::zeroed()),
    })
}

/// What a device is, from Windows' categories ("Audio.Headphone", "Input.Mouse", …), else its name. Pure.
fn kind_of(cats: &[String], name: &str) -> Kind {
    let all = format!("{} {}", cats.join(" "), name).to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| all.contains(w));
    if has(&["audio", "head", "speaker", "buds", "pods", "earphone", "soundbar"]) {
        Kind::Audio
    } else if has(&["gaming", "gamepad", "controller", "joystick"]) {
        Kind::Gamepad
    } else if has(&["mouse", "trackpad", "trackball"]) {
        Kind::Mouse
    } else if has(&["keyboard"]) {
        Kind::Keyboard
    } else if has(&["phone", "communication"]) {
        Kind::Phone
    } else if has(&["computer", "laptop", "tablet"]) {
        Kind::Computer
    } else {
        Kind::Other
    }
}

/// Connected first, then by name; the same thing over both protocols once. Pure.
pub fn tidy(v: &mut Vec<Device>) {
    v.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.paired.cmp(&a.paired)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let mut out: Vec<Device> = Vec::new();
    for d in v.drain(..) {
        match out.iter_mut().find(|o| o.name == d.name) {
            Some(o) => {
                if o.id != d.id {
                    o.twins.push(d.id);
                }
            }
            None => out.push(d),
        }
    }
    *v = out;
}

/// The paired devices. Blocks: a worker thread.
pub fn paired() -> Vec<Device> {
    let mut out = Vec::new();
    for proto in [CLASSIC, LE] {
        // Windows' own query for paired devices. Without its last part the answer waits for a 30 s radio search (3 ms with it).
        let q = HSTRING::from(format!("{proto} AND (System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True OR System.Devices.Aep.Bluetooth.IssueInquiry:=System.StructuredQueryType.Boolean#False)"));
        let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&q, &props(), DeviceInformationKind::AssociationEndpoint).and_then(|o| o.join());
        match found {
            Ok(list) => out.extend((0..list.Size().unwrap_or(0)).filter_map(|i| list.GetAt(i).ok()).filter_map(|d| read(&d)).filter(|d| d.paired)),
            Err(e) => crate::log!("bluetooth: list: {e}"),
        }
    }
    tidy(&mut out);
    out
}

/// Looks for devices in pairing mode for `secs`, handing each on as it is found. Blocks: a worker thread.
pub fn look(secs: u64, found: impl Fn(Device) + Send + Sync + 'static) {
    let q = HSTRING::from(format!("({CLASSIC}) OR ({LE})"));
    let run = || -> windows::core::Result<()> {
        let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&q, &props(), DeviceInformationKind::AssociationEndpoint)?;
        w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
            if let Some(d) = d.as_ref().and_then(read) {
                if !d.paired {
                    found(d);
                }
            }
            Ok(())
        }))?;
        // Windows wants a handler for these too before it keeps reporting new devices.
        w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, _| Ok(())))?;
        w.Start()?;
        std::thread::sleep(std::time::Duration::from_secs(secs));
        w.Stop()
    };
    if let Err(e) = run() {
        crate::log!("bluetooth: looking: {e}");
    }
}

/// A pairing waiting for the user to say whether the numbers match.
static WAITING: Mutex<Option<(DevicePairingRequestedEventArgs, Deferral)>> = Mutex::new(None);

/// The user's answer to "does it show this number?".
pub fn answer(yes: bool) {
    let w = WAITING.lock().ok().and_then(|mut w| w.take());
    if let Some((args, deferral)) = w {
        if yes {
            let _ = args.Accept();
        }
        let _ = deferral.Complete();
    }
}

/// Pairs with a device. `ask` is called with a number to compare (then `answer` decides), or to type on the device (then
/// `ask`'s second argument is true and nothing is asked). Blocks: a worker thread.
pub fn pair(id: &str, ask: impl Fn(String, bool) + Send + Sync + 'static) -> Result<(), String> {
    let run = || -> windows::core::Result<DevicePairingResultStatus> {
        let d = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?;
        let custom = d.Pairing()?.Custom()?;
        custom.PairingRequested(&TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(move |_, args| {
            let Some(args) = args.as_ref() else { return Ok(()) };
            match args.PairingKind()? {
                DevicePairingKinds::ConfirmPinMatch => {
                    let deferral = args.GetDeferral()?;
                    if let Ok(mut w) = WAITING.lock() {
                        *w = Some((args.clone(), deferral));
                    }
                    ask(args.Pin()?.to_string_lossy(), false);
                }
                DevicePairingKinds::DisplayPin => {
                    ask(args.Pin()?.to_string_lossy(), true);
                    args.Accept()?;
                }
                _ => args.Accept()?,
            }
            Ok(())
        }))?;
        let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::DisplayPin;
        custom.PairAsync(kinds)?.join()?.Status()
    };
    let res = run();
    if let Ok(mut w) = WAITING.lock() {
        *w = None;
    }
    match res {
        Ok(s) if s == DevicePairingResultStatus::Paired || s == DevicePairingResultStatus::AlreadyPaired => Ok(()),
        Ok(s) if s == DevicePairingResultStatus::PairingCanceled || s == DevicePairingResultStatus::RejectedByHandler => Err("Pairing was cancelled".into()),
        Ok(s) if s == DevicePairingResultStatus::RequiredHandlerNotRegistered => Err("It needs a PIN: pair it in Windows Settings".into()),
        Ok(s) if s == DevicePairingResultStatus::NotReadyToPair => Err("It is not in pairing mode".into()),
        Ok(s) => {
            crate::log!("bluetooth: pairing ended with {}", s.0);
            Err("Could not pair. Put it in pairing mode and try again".into())
        }
        Err(e) => {
            crate::log!("bluetooth: pairing: {e}");
            Err("Could not pair".into())
        }
    }
}

/// Windows forgets the device, over both protocols. Blocks: a worker thread.
pub fn forget(d: &Device) -> Result<(), String> {
    let r: Vec<_> = std::iter::once(&d.id).chain(&d.twins).map(|id| unpair(id)).collect();
    r.into_iter().collect()
}

fn unpair(id: &str) -> Result<(), String> {
    let run = || -> windows::core::Result<DeviceUnpairingResultStatus> { DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?.Pairing()?.UnpairAsync()?.join()?.Status() };
    match run() {
        Ok(s) if s == DeviceUnpairingResultStatus::Unpaired || s == DeviceUnpairingResultStatus::AlreadyUnpaired => Ok(()),
        _ => Err("Could not remove it".into()),
    }
}

// --- Sound devices: connect and disconnect ------------------------------------------------------------------------------

/// KSPROPSETID_BtAudio: 0 asks the driver to reconnect, 1 to disconnect.
const BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
/// PKEY_Device_ContainerId.
const CONTAINER: windows::Win32::Foundation::PROPERTYKEY = windows::Win32::Foundation::PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };

/// Connects (or disconnects) headphones or a speaker. Blocks: a worker thread.
pub fn connect(d: &Device, on: bool) -> Result<(), String> {
    let mut asked = 0;
    let run = || -> windows::core::Result<usize> {
        let mut n = 0;
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            // Unplugged ones too: a disconnected headset is exactly that. Output and microphone are asked each.
            let all = en.EnumAudioEndpoints(eAll, DEVICE_STATE(0xF))?;
            for i in 0..all.GetCount()? {
                let dev = all.Item(i)?;
                if container(&dev) != Some(d.container) {
                    continue;
                }
                match ask(&en, &dev, on) {
                    Ok(()) => n += 1,
                    Err(e) => crate::log!("bluetooth: sound device: {e}"),
                }
            }
        }
        Ok(n)
    };
    match run() {
        Ok(n) => asked = n,
        Err(e) => crate::log!("bluetooth: sound devices: {e}"),
    }
    if asked == 0 {
        return Err("Windows has no sound device for it: turn it on and try again".into());
    }
    // The driver answers at once and connects in the background: the list says how it went.
    for _ in 0..24 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if paired().iter().any(|x| x.id == d.id && x.connected == on) {
            return Ok(());
        }
    }
    Err(if on { "It did not answer. Is it on and nearby?".into() } else { "It is still connected".into() })
}

unsafe fn container(dev: &IMMDevice) -> Option<GUID> {
    unsafe {
        let v = dev.OpenPropertyStore(STGM_READ).ok()?.GetValue(&CONTAINER).ok()?;
        PropVariantToGUID(&v).ok()
    }
}

unsafe fn ask(en: &IMMDeviceEnumerator, dev: &IMMDevice, on: bool) -> windows::core::Result<()> {
    unsafe {
        let topo: IDeviceTopology = dev.Activate(CLSCTX_ALL, None)?;
        let id = topo.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        let filter = en.GetDevice(windows::core::PCWSTR(id.0));
        CoTaskMemFree(Some(id.0 as *const _));
        let ks: IKsControl = filter?.Activate(CLSCTX_ALL, None)?;
        // 1: KSPROPERTY_TYPE_GET.
        let p = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: BT_AUDIO, Id: if on { 0 } else { 1 }, Flags: 1 } } };
        let mut got = 0u32;
        ks.KsProperty(&p, std::mem::size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_told_apart_and_listed_once() {
        assert_eq!(kind_of(&["Audio.Headphone".into()], "X"), Kind::Audio);
        assert_eq!(kind_of(&["Input.Mouse".into()], "X"), Kind::Mouse);
        assert_eq!(kind_of(&[], "Some Keyboard"), Kind::Keyboard);
        assert_eq!(kind_of(&[], "Thing"), Kind::Other);
        let mut v = vec![Device::sample("Mouse", Kind::Mouse, true, false), Device::sample("Buds", Kind::Audio, true, true), Device::sample("Mouse", Kind::Mouse, true, false)];
        v[2].id = "Mouse over LE".into();
        tidy(&mut v);
        assert_eq!(v[1].twins, ["Mouse over LE"], "forgotten together");
        assert_eq!(v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Buds", "Mouse"]);
        assert!(v[0].can_connect() && !v[1].can_connect());
    }
}
