//! Wi-Fi networks in reach, through the native Wi-Fi API (wlanapi): list, scan, join, leave, forget.
//!
//! Windows treats the list of networks as location: with location off for desktop apps, the list answers "access denied".
//! `Why::Location` says so, and the control centre then offers Windows' location settings instead of an empty list.
//!
//! Joining a network Windows does not know writes a profile with the password (as Windows' own flyout does), and takes it
//! away again when the network does not accept it. The password is never logged or kept by Hull. Networks that sign in with
//! a user name (802.1X) are left to Windows Settings.
//!
//! All of it can block: worker threads only.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::util;

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u8,
    pub secured: bool,
    /// Windows' saved profile for it, when there is one.
    pub profile: Option<String>,
    pub connected: bool,
    /// Can be joined from here (open, or a password).
    pub simple: bool,
    auth: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// No Wi-Fi adapter, or the service is off.
    None,
    /// Windows' location setting is off for desktop apps.
    Location,
    Failed(u32),
}

struct Client(HANDLE);

impl Client {
    fn open() -> Result<Client, Why> {
        let mut v = 0u32;
        let mut h = HANDLE::default();
        match unsafe { WlanOpenHandle(2, None, &mut v, &mut h) } {
            0 => Ok(Client(h)),
            _ => Err(Why::None),
        }
    }

    /// The first adapter.
    fn adapter(&self) -> Result<GUID, Why> {
        unsafe {
            let mut list = std::ptr::null_mut();
            if WlanEnumInterfaces(self.0, None, &mut list) != 0 || list.is_null() {
                return Err(Why::None);
            }
            let out = if (*list).dwNumberOfItems > 0 { Ok((*list).InterfaceInfo[0].InterfaceGuid) } else { Err(Why::None) };
            WlanFreeMemory(list as *const _);
            out
        }
    }

    /// (state, profile) of the adapter's connection now.
    fn state(&self, g: &GUID) -> Option<(WLAN_INTERFACE_STATE, String)> {
        unsafe {
            let (mut size, mut data) = (0u32, std::ptr::null_mut());
            if WlanQueryInterface(self.0, g, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None) != 0 || data.is_null() {
                return None;
            }
            let c = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
            let out = (c.isState, util::from_wide(&c.strProfileName));
            WlanFreeMemory(data);
            Some(out)
        }
    }
}

/// What Windows tells of a scan or a connection: which (see below), why, and the profile.
struct Event {
    code: u32,
    reason: u32,
    profile: String,
}

const SCAN_DONE: u32 = 7;
const SCAN_FAILED: u32 = 8;
const CONNECTED: u32 = 10;
const ATTEMPT_FAILED: u32 = 11;

/// A connection to the Wi-Fi service that hears what happens.
struct Ears {
    client: Client,
    rx: std::sync::mpsc::Receiver<Event>,
    /// Windows calls back with this until the client is closed.
    tx: *mut std::sync::mpsc::Sender<Event>,
}

unsafe extern "system" fn heard(d: *mut L2_NOTIFICATION_DATA, ctx: *mut core::ffi::c_void) {
    if d.is_null() || ctx.is_null() {
        return;
    }
    let (d, tx) = unsafe { (&*d, &*(ctx as *const std::sync::mpsc::Sender<Event>)) };
    let mut e = Event { code: d.NotificationCode, reason: 0, profile: String::new() };
    if matches!(e.code, CONNECTED | ATTEMPT_FAILED) && !d.pData.is_null() && d.dwDataSize as usize >= std::mem::offset_of!(WLAN_CONNECTION_NOTIFICATION_DATA, dwFlags) {
        let c = unsafe { &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA) };
        e.reason = c.wlanReasonCode;
        e.profile = util::from_wide(&c.strProfileName);
    }
    let _ = tx.send(e);
}

impl Ears {
    fn open() -> Result<Ears, Why> {
        let client = Client::open()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Box::into_raw(Box::new(tx));
        unsafe {
            WlanRegisterNotification(client.0, WLAN_NOTIFICATION_SOURCE_ACM, false, Some(heard), Some(tx as *const _), None, None);
        }
        Ok(Ears { client, rx, tx })
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        unsafe {
            // Waits for a call that is under way; after it there are none.
            WlanRegisterNotification(self.client.0, WLAN_NOTIFICATION_SOURCE_NONE, false, None, None, None, None);
            drop(Box::from_raw(self.tx));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

/// The networks in reach: the connected one first, then known ones, then by signal.
pub fn list() -> Result<Vec<Net>, Why> {
    let c = Client::open()?;
    let g = c.adapter()?;
    let mut nets: Vec<Net> = Vec::new();
    unsafe {
        let mut p = std::ptr::null_mut();
        match WlanGetAvailableNetworkList(c.0, &g, 0, None, &mut p) {
            0 if !p.is_null() => {}
            5 => return Err(Why::Location),
            e => return Err(Why::Failed(e)),
        }
        let items = std::slice::from_raw_parts((*p).Network.as_ptr(), (*p).dwNumberOfItems as usize);
        for n in items {
            let len = (n.dot11Ssid.uSSIDLength as usize).min(32);
            let ssid = String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..len]).to_string();
            if ssid.trim().is_empty() {
                continue; // hidden: nothing to show
            }
            let profile = util::from_wide(&n.strProfileName);
            let auth = match n.dot11DefaultAuthAlgorithm {
                DOT11_AUTH_ALGO_80211_OPEN => "open",
                DOT11_AUTH_ALGO_OWE => "OWE",
                DOT11_AUTH_ALGO_RSNA_PSK => "WPA2PSK",
                DOT11_AUTH_ALGO_WPA3_SAE => "WPA3SAE",
                DOT11_AUTH_ALGO_WPA_PSK => "WPAPSK",
                _ => "",
            };
            let secured = n.bSecurityEnabled.as_bool() && auth != "OWE";
            let net = Net {
                ssid,
                signal: n.wlanSignalQuality.min(100) as u8,
                secured,
                profile: (!profile.is_empty()).then_some(profile),
                connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                // "Open" but secured is WEP: not worth writing a profile for.
                simple: !auth.is_empty() && !(auth == "open" && secured),
                auth,
            };
            merge(&mut nets, net);
        }
        WlanFreeMemory(p as *const _);
    }
    sort(&mut nets);
    Ok(nets)
}

/// The same network is listed once per profile and once without: kept once, as the best of them. Pure.
fn merge(nets: &mut Vec<Net>, n: Net) {
    match nets.iter_mut().find(|x| x.ssid == n.ssid) {
        Some(x) => {
            x.connected |= n.connected;
            x.signal = x.signal.max(n.signal);
            if x.profile.is_none() {
                x.profile = n.profile;
            }
        }
        None => nets.push(n),
    }
}

fn sort(nets: &mut [Net]) {
    nets.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.profile.is_some().cmp(&a.profile.is_some())).then(b.signal.cmp(&a.signal)));
}

/// Looks for networks, and returns when Windows is done (about 4 s; 10 at most).
pub fn scan() {
    let Ok(e) = Ears::open() else { return };
    let Ok(g) = e.client.adapter() else { return };
    if unsafe { WlanScan(e.client.0, &g, None, None, None) } != 0 {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while let Ok(x) = e.rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
        if matches!(x.code, SCAN_DONE | SCAN_FAILED) {
            break;
        }
    }
}

/// Why a connection failed, in a few words. Pure but for Windows' own words.
fn why_not(reason: u32, typed: bool) -> String {
    // Windows' security part (0x48000..): in practice the password.
    if (0x48000..0x50000).contains(&reason) {
        return if typed { "Wrong password?".into() } else { "Its password has changed: type the new one".into() };
    }
    if reason != 0 {
        let mut b = [0u16; 256];
        unsafe {
            WlanReasonCodeToString(reason, &mut b, None);
        }
        let s = util::from_wide(&b);
        let first = s.split('.').next().unwrap_or("").trim();
        if !first.is_empty() && first.chars().count() < 56 {
            return first.to_string();
        }
    }
    "Could not connect".into()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The profile Windows keeps for a network with this password. Pure.
fn profile_xml(ssid: &str, auth: &str, key: &str) -> String {
    let hex: String = ssid.bytes().map(|b| format!("{b:02X}")).collect();
    let name = escape(ssid);
    let (enc, shared) = match auth {
        "open" => ("none", String::new()),
        "OWE" => ("AES", String::new()),
        _ => ("AES", format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", escape(key))),
    };
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>{shared}</security></MSM></WLANProfile>"
    )
}

/// Keeps the order the networks had, so none moves under the pointer: the connected one first, then those there before, then
/// new ones. Pure.
pub fn keep_order(before: &[Net], now: &mut [Net]) {
    now.sort_by_key(|n| (!n.connected, before.iter().position(|b| b.ssid == n.ssid).unwrap_or(usize::MAX)));
}

/// Joins a network and waits for Windows' answer (up to 30 s). `key`: the password of one Windows does not know yet.
pub fn connect(net: &Net, key: Option<&str>) -> Result<(), String> {
    let e = Ears::open().map_err(|_| "Wi-Fi is off")?;
    let c = &e.client;
    let g = c.adapter().map_err(|_| "No Wi-Fi adapter")?;
    let fresh = key.is_some() || net.profile.is_none();
    let profile = if fresh {
        if !net.simple {
            return Err("This network needs a sign-in: join it in Windows Settings".into());
        }
        if net.secured && key.is_none_or(|k| k.chars().count() < 8) {
            return Err("The password has at least 8 characters".into());
        }
        let xml = HSTRING::from(profile_xml(&net.ssid, net.auth, key.unwrap_or("")));
        let mut reason = 0u32;
        // 0: for everyone on this PC, as Windows' own flyout does; where that is not allowed, 2: for this user.
        let mut set = |scope: u32| unsafe { WlanSetProfile(c.0, &g, scope, &xml, PCWSTR::null(), true, None, &mut reason) };
        let mut r = set(0);
        if r == 5 {
            r = set(2);
        }
        if r != 0 {
            return Err(if reason != 0 { "Windows did not accept that password".into() } else { format!("Windows said no (error {r})") });
        }
        net.ssid.clone()
    } else {
        net.profile.clone().unwrap_or_default()
    };
    let name = util::wide(&profile);
    let params = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(name.as_ptr()), dot11BssType: dot11_BSS_type_infrastructure, ..Default::default() };
    let r = unsafe { WlanConnect(c.0, &g, &params, None) };
    if r != 0 {
        crate::log!("wi-fi: connect refused: {r}");
        if fresh && net.profile.is_none() {
            let _ = delete(c, &g, &profile);
        }
        return Err(format!("Windows could not start connecting (error {r})"));
    }
    // Windows may try more than once; "connected" comes once, at the end, with how it went.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut reason = 0;
    let mut over = false;
    while let Ok(x) = e.rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
        if !x.profile.eq_ignore_ascii_case(&profile) {
            continue;
        }
        if x.reason != 0 {
            reason = x.reason;
        }
        if x.code == CONNECTED {
            over = true;
            if x.reason == 0 {
                return Ok(());
            }
            break;
        }
    }
    if c.state(&g).is_some_and(|(s, p)| s == wlan_interface_state_connected && p.eq_ignore_ascii_case(&profile)) {
        return Ok(());
    }
    crate::log!("wi-fi: not connected: reason {reason:#x}, {}", if over { "told by Windows" } else { "no answer" });
    // A password that did not work is not kept; one still being tried is.
    if fresh && net.profile.is_none() && over {
        let _ = delete(c, &g, &profile);
    }
    Err(if over || reason != 0 { why_not(reason, key.is_some()) } else { "No answer from the network yet".into() })
}

pub fn disconnect() -> Result<(), String> {
    let c = Client::open().map_err(|_| "Wi-Fi is off")?;
    let g = c.adapter().map_err(|_| "No Wi-Fi adapter")?;
    match unsafe { WlanDisconnect(c.0, &g, None) } {
        0 => Ok(()),
        e => Err(format!("Could not disconnect (error {e})")),
    }
}

fn delete(c: &Client, g: &GUID, profile: &str) -> u32 {
    let name = util::wide(profile);
    unsafe { WlanDeleteProfile(c.0, g, PCWSTR(name.as_ptr()), None) }
}

/// Windows forgets the network and its password.
pub fn forget(profile: &str) -> Result<(), String> {
    let c = Client::open().map_err(|_| "Wi-Fi is off")?;
    let g = c.adapter().map_err(|_| "No Wi-Fi adapter")?;
    match delete(&c, &g, profile) {
        0 => Ok(()),
        5 => Err("Only an administrator can forget this network".into()),
        e => Err(format!("Could not forget it (error {e})")),
    }
}

impl Net {
    /// Made up, for pictures and tests.
    pub fn sample(ssid: &str, signal: u8, secured: bool, known: bool, connected: bool) -> Net {
        Net { ssid: ssid.into(), signal, secured, profile: known.then(|| ssid.to_string()), connected, simple: true, auth: if secured { "WPA2PSK" } else { "open" } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_are_listed_once() {
        let mut v = Vec::new();
        merge(&mut v, Net::sample("Home", 70, true, false, false));
        merge(&mut v, Net::sample("Home", 80, true, true, true));
        merge(&mut v, Net::sample("Cafe", 95, false, false, false));
        merge(&mut v, Net::sample("Work", 30, true, true, false));
        sort(&mut v);
        assert_eq!(v.iter().map(|n| n.ssid.as_str()).collect::<Vec<_>>(), ["Home", "Work", "Cafe"]);
        assert!(v[0].connected && v[0].signal == 80 && v[0].profile.is_some());
    }

    #[test]
    fn networks_stay_where_they_were() {
        let n = |s: &str, sig: u8, on: bool| Net::sample(s, sig, true, false, on);
        let before = [n("A", 90, true), n("B", 50, false), n("C", 40, false)];
        let mut now = [n("D", 99, false), n("C", 80, true), n("B", 60, false), n("A", 70, false)];
        keep_order(&before, &mut now);
        assert_eq!(now.iter().map(|n| n.ssid.as_str()).collect::<Vec<_>>(), ["C", "A", "B", "D"]);
    }

    #[test]
    fn a_failed_password_is_told_as_one() {
        assert_eq!(why_not(0x48014, true), "Wrong password?");
        assert!(why_not(0x48014, false).contains("changed"));
        assert_eq!(why_not(0, true), "Could not connect");
    }

    #[test]
    fn a_profile_escapes_names_and_passwords() {
        let x = profile_xml("A&B <x>", "WPA2PSK", "p\"w'<&>");
        assert!(x.contains("<name>A&amp;B &lt;x&gt;</name>"));
        assert!(x.contains("<hex>412642203C783E</hex>"));
        assert!(x.contains("<keyMaterial>p&quot;w&apos;&lt;&amp;&gt;</keyMaterial>"));
        assert!(!profile_xml("Open", "open", "").contains("sharedKey"));
    }
}
