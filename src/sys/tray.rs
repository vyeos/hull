//! The tray host: Hull's own `Shell_TrayWnd`, which programs' `Shell_NotifyIcon` calls reach.
//!
//! shell32 sends `WM_COPYDATA` to the first top-level window of class `Shell_TrayWnd` (z-order). Hull creates one, keeps it
//! topmost, and broadcasts `TaskbarCreated` so every program adds its icons again. Beside Explorer EVERY message is passed on
//! unchanged to Explorer's own `Shell_TrayWnd` and Explorer's answer is returned (RustyFiles' approach), so Explorer's tray keeps
//! working exactly as before; Hull only keeps a copy of what went by. On exit our window goes first, then `TaskbarCreated` again,
//! so programs re-add their icons to Explorer.
//!
//! Wire format (ManagedShell's `NativeMethods.Shell32.cs`, RustyFiles' `tray_wire`): `dwData = 1` is a `u32` signature
//! `0x34753423`, a `u32` NIM_* message, then `NOTIFYICONDATAW` with 32-bit handles (956 bytes). `dwData = 0` is an appbar message,
//! `dwData = 3` asks where an icon is. A block that does not parse is never dropped: it is relayed as it came.

use std::cell::RefCell;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::picture::Picture;
use crate::util;

pub const NOTIFY_SIGNATURE: u32 = 0x3475_3423;
pub const NID_SIZE: usize = 956;

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETVERSION: u32 = 4;

pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;
pub const NIF_STATE: u32 = 0x08;
pub const NIF_INFO: u32 = 0x10;
pub const NIF_GUID: u32 = 0x20;

pub const NIS_HIDDEN: u32 = 0x01;
const NIN_SELECT: u32 = WM_USER;

/// One notify-icon message, parsed from the bytes a program sent. Handles stay 32-bit as sent.
#[derive(Clone, Debug, PartialEq)]
pub struct NotifyMsg {
    pub message: u32,
    pub hwnd: u32,
    pub uid: u32,
    pub flags: u32,
    pub callback: u32,
    pub hicon: u32,
    pub tip: String,
    pub state: u32,
    pub state_mask: u32,
    pub info: String,
    pub version_or_timeout: u32,
    pub info_title: String,
    pub guid: [u8; 16],
}

fn rd_u32(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rd_wstr(b: &[u8], off: usize, chars: usize) -> String {
    let Some(s) = b.get(off..off + chars * 2) else { return String::new() };
    let units: Vec<u16> = s.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    util::from_wide(&units)
}

/// Parses a `dwData = 1` block. Pure: bytes in, value out, never panics. `None` when it is not one.
pub fn parse_notify(block: &[u8]) -> Option<NotifyMsg> {
    if rd_u32(block, 0)? != NOTIFY_SIGNATURE {
        return None;
    }
    let message = rd_u32(block, 4)?;
    let n = block.get(8..)?;
    // The fields up to hIcon are in every version of the structure; the rest only when the block is long enough.
    let hwnd = rd_u32(n, 4)?;
    let uid = rd_u32(n, 8)?;
    let flags = rd_u32(n, 12)?;
    let callback = rd_u32(n, 16)?;
    let hicon = rd_u32(n, 20)?;
    let tip = rd_wstr(n, 24, 128);
    let state = rd_u32(n, 280).unwrap_or(0);
    let state_mask = rd_u32(n, 284).unwrap_or(0);
    let info = rd_wstr(n, 288, 256);
    let version_or_timeout = rd_u32(n, 800).unwrap_or(0);
    let info_title = rd_wstr(n, 804, 64);
    let mut guid = [0u8; 16];
    if let Some(g) = n.get(936..952) {
        guid.copy_from_slice(g);
    }
    Some(NotifyMsg { message, hwnd, uid, flags, callback, hicon, tip, state, state_mask, info, version_or_timeout, info_title, guid })
}

/// A 32-bit handle from another process widened as Windows does (sign extension).
pub fn widen(h: u32) -> isize {
    h as i32 as isize
}

/// One icon in the tray.
#[derive(Debug)]
pub struct TrayIcon {
    pub owner: u32,
    pub uid: u32,
    pub guid: Option<[u8; 16]>,
    pub callback: u32,
    pub icon: Option<Picture>,
    pub tip: String,
    pub version: u32,
    pub hidden: bool,
}

impl TrayIcon {
    fn matches(&self, m: &NotifyMsg) -> bool {
        if m.flags & NIF_GUID != 0 && m.guid != [0; 16] {
            return self.guid == Some(m.guid);
        }
        self.owner == m.hwnd && self.uid == m.uid
    }

    /// One of Windows' own: Explorer adds these again when a tray starts, and Windows' taskbar leaves them out, since it
    /// shows them in its own way (as Hull does).
    pub fn is_windows_own(&self) -> bool {
        self.guid.is_some_and(|g| is_windows_own(&g))
    }

    pub fn owner_hwnd(&self) -> HWND {
        HWND(widen(self.owner) as *mut _)
    }
}

/// Volume, network, battery, health, the action centre and Meet now: {7820AE73..} to {..76}, {..82} and {..85}
/// -23E3-4229-82C1-E41CB67D5B9C. (Safely remove hardware, {..78}, and Windows Update, {..81}, do show.) Pure.
pub fn is_windows_own(g: &[u8; 16]) -> bool {
    const REST: [u8; 15] = [0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C];
    g[1..] == REST && matches!(g[0], 0x73..=0x76 | 0x82 | 0x85)
}

/// A balloon a program asked for (`NIF_INFO`), shown by Hull as a notification.
#[derive(Clone, Debug)]
pub struct Balloon {
    pub title: String,
    pub text: String,
    pub app: String,
}

#[derive(Default)]
pub struct TrayModel {
    pub icons: Vec<TrayIcon>,
    pub balloons: Vec<Balloon>,
    /// Counters for the probe: messages seen, by `dwData`, and blocks whose size we did not expect.
    pub seen: [u32; 4],
    pub odd_sizes: Vec<u32>,
    pub generation: u64,
}

impl TrayModel {
    /// Applies one message. Returns whether the model changed. The icon handle is copied here: the owner may destroy its
    /// own at any time.
    pub fn apply(&mut self, m: &NotifyMsg, copy_icon: impl Fn(u32) -> Option<Picture>) -> bool {
        let pos = self.icons.iter().position(|i| i.matches(m));
        match m.message {
            NIM_ADD | NIM_MODIFY => {
                let idx = match pos {
                    Some(i) => i,
                    None => {
                        self.icons.push(TrayIcon {
                            owner: m.hwnd,
                            uid: m.uid,
                            guid: (m.flags & NIF_GUID != 0).then_some(m.guid),
                            callback: 0,
                            icon: None,
                            tip: String::new(),
                            version: 0,
                            hidden: false,
                        });
                        self.icons.len() - 1
                    }
                };
                let it = &mut self.icons[idx];
                if m.flags & NIF_MESSAGE != 0 {
                    it.callback = m.callback;
                }
                if m.flags & NIF_ICON != 0 {
                    it.icon = copy_icon(m.hicon);
                }
                if m.flags & NIF_TIP != 0 {
                    it.tip = m.tip.clone();
                }
                if m.flags & NIF_STATE != 0 && m.state_mask & NIS_HIDDEN != 0 {
                    it.hidden = m.state & NIS_HIDDEN != 0;
                }
                if m.flags & NIF_INFO != 0 && !(m.info.is_empty() && m.info_title.is_empty()) {
                    let app = it.tip.lines().next().unwrap_or_default().to_string();
                    self.balloons.push(Balloon { title: m.info_title.clone(), text: m.info.clone(), app });
                    if self.balloons.len() > 50 {
                        self.balloons.remove(0);
                    }
                }
            }
            NIM_DELETE => {
                if let Some(i) = pos {
                    self.icons.remove(i);
                }
            }
            NIM_SETVERSION => {
                if let Some(i) = pos {
                    self.icons[i].version = m.version_or_timeout;
                }
            }
            _ => return false,
        }
        self.generation += 1;
        true
    }

    /// Fills in an icon its program did not send (or sent in part), from what Windows keeps about it. Returns whether that
    /// changed anything.
    pub fn adopt(&mut self, owner: u32, uid: u32, callback: u32, tip: &str, picture: impl FnOnce() -> Option<Picture>) -> bool {
        let pos = self.icons.iter().position(|i| i.owner == owner && i.uid == uid);
        let mut changed = pos.is_none();
        let at = pos.unwrap_or_else(|| {
            self.icons.push(TrayIcon { owner, uid, guid: None, callback: 0, icon: None, tip: String::new(), version: 0, hidden: false });
            self.icons.len() - 1
        });
        let it = &mut self.icons[at];
        if it.icon.is_none() {
            it.icon = picture();
            changed |= it.icon.is_some();
        }
        if it.callback == 0 && callback != 0 {
            it.callback = callback;
            changed = true;
        }
        if it.tip.is_empty() {
            it.tip = tip.to_string();
        }
        self.generation += changed as u64;
        changed
    }

    /// What can be seen of the icons, in order: whose it is and which picture. The rest (a tip, where clicks go) changes
    /// nothing on the screen.
    pub fn seen(&self) -> Vec<(u32, u32, Option<u64>, bool)> {
        self.icons.iter().map(|i| (i.owner, i.uid, i.icon.as_ref().map(Picture::id), i.hidden)).collect()
    }

    /// Icons whose owner window is gone (the program crashed without removing them).
    pub fn drop_dead(&mut self) -> bool {
        let before = self.icons.len();
        self.icons.retain(|i| unsafe { IsWindow(Some(i.owner_hwnd())).as_bool() });
        let changed = self.icons.len() != before;
        if changed {
            self.generation += 1;
        }
        changed
    }
}

thread_local! {
    pub static MODEL: RefCell<TrayModel> = RefCell::new(TrayModel::default());
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// Where an icon is on the screen (its place in the model), from whoever draws it.
    static RECT_OF: std::cell::Cell<Option<fn(usize) -> Option<windows::Win32::Foundation::RECT>>> = const { std::cell::Cell::new(None) };
}

struct Host {
    hwnd: HWND,
    /// Where changes are announced (the taskbar window), as `notify_msg`.
    notify: HWND,
    notify_msg: u32,
    /// Whether to relay to Explorer (Beside) or answer alone (Shell).
    relay: bool,
}

fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

/// Explorer's own tray window: the `Shell_TrayWnd` of an explorer.exe process. Another tray host (RustyFiles' dock runs one)
/// is never the target: two hosts relaying to "the other tray" would send each message round in a loop.
pub fn explorer_tray(ours: Option<HWND>) -> Option<HWND> {
    let mut after: Option<HWND> = None;
    loop {
        let h = unsafe { FindWindowExW(None, after, w!("Shell_TrayWnd"), PCWSTR::null()).ok()? };
        if Some(h) != ours && util::is_explorer_window(h) {
            return Some(h);
        }
        after = Some(h);
    }
}

pub fn taskbar_created_msg() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

fn broadcast_taskbar_created() {
    unsafe {
        let _ = SendNotifyMessageW(HWND_BROADCAST, taskbar_created_msg(), WPARAM(0), LPARAM(0));
    }
}

/// `TaskbarCreated` to every top-level window except those of other tray hosts. Told too, another host (RustyFiles' dock)
/// takes it for an Explorer restart and moves its own tray window to the front, and the icons go to it instead of Hull.
fn announce_to_programs(ours: HWND) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let ctx = unsafe { &*(l.0 as *const (u32, Vec<u32>)) };
        if !ctx.1.contains(&util::window_pid(h)) {
            unsafe {
                let _ = SendNotifyMessageW(h, ctx.0, WPARAM(0), LPARAM(0));
            }
        }
        windows::core::BOOL(1)
    }
    let mut hosts = Vec::new();
    let mut after: Option<HWND> = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if h != ours {
            hosts.push(util::window_pid(h));
        }
        after = Some(h);
    }
    // Explorer is a tray host too, but it does not react to the message; only hosts that are not Explorer are skipped.
    let hosts: Vec<u32> = hosts.into_iter().filter(|p| util::process_path(*p).is_none_or(|x| !util::file_name(&x).eq_ignore_ascii_case("explorer.exe"))).collect();
    let ctx = (taskbar_created_msg(), hosts);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&ctx as *const _ as isize));
    }
}

/// Whether Hull hosts the tray beside Explorer's.
pub fn relaying() -> bool {
    HOST.with(|h| h.borrow().as_ref().is_some_and(|h| h.relay))
}

/// The icons Hull has in full (a picture, and a way to click them): their windows and numbers, and the GUIDs of those that
/// go by one.
pub fn known() -> (Vec<(u32, u32)>, Vec<[u8; 16]>) {
    MODEL.with(|m| {
        let m = m.borrow();
        let full = || m.icons.iter().filter(|i| i.icon.is_some() && i.callback != 0);
        (full().map(|i| (i.owner, i.uid)).collect(), full().filter_map(|i| i.guid).collect())
    })
}

/// Starts the tray host on this thread (it must pump messages). `notify` receives `notify_msg` whenever the icons change.
pub fn start(notify: HWND, notify_msg: u32, relay: bool) -> windows::core::Result<HWND> {
    unsafe {
        let hinst = hinstance();
        let wc = WNDCLASSW { lpfnWndProc: Some(tray_proc), hInstance: hinst, lpszClassName: w!("Shell_TrayWnd"), style: CS_DBLCLKS, ..Default::default() };
        RegisterClassW(&wc);
        let wc2 = WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst, lpszClassName: w!("TrayNotifyWnd"), ..Default::default() };
        RegisterClassW(&wc2);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("Shell_TrayWnd"),
            w!(""),
            WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0, 0, 0, 0,
            None, None, Some(hinst), None,
        )?;
        // Some programs look for the notification area inside the tray window to place their pop-ups.
        let _ = CreateWindowExW(Default::default(), w!("TrayNotifyWnd"), w!(""), WS_CHILD, 0, 0, 0, 0, Some(hwnd), None, Some(hinst), None);
        HOST.with(|h| *h.borrow_mut() = Some(Host { hwnd, notify, notify_msg, relay }));
        if relay {
            lend_task_list(hwnd);
        }
        crate::log!("tray: host window created, relay to Explorer: {relay}");
        announce_to_programs(hwnd);
        Ok(hwnd)
    }
}

unsafe extern "system" fn plain_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// The property of the taskbar's window that names the window which keeps the list of tasks.
const TASKBAND: PCWSTR = w!("TaskbandHWND");

/// `ITaskbarList` (progress, badges and buttons on a program's taskbar button) finds the list of tasks through a property of the
/// first `Shell_TrayWnd`. Ours is first and had none, so it answered "not implemented", and programs that take that for a
/// failure (WPF ones, such as SourceTree) ended as they started. Explorer's own list is still there: ours names it, too.
/// Asked again with every tick, as a new Explorer has a new one.
fn lend_task_list(ours: HWND) {
    unsafe {
        let real = explorer_tray(Some(ours)).map(|e| GetPropW(e, TASKBAND)).unwrap_or_default();
        if real == GetPropW(ours, TASKBAND) {
            return;
        }
        if real.is_invalid() {
            let _ = RemovePropW(ours, TASKBAND);
        } else if let Err(e) = SetPropW(ours, TASKBAND, Some(real)) {
            crate::log!("tray: the list of tasks was not passed on: {e}");
        }
    }
}

/// Keeps our window first in line (Explorer restarting puts a new `Shell_TrayWnd` in front) and drops icons of dead programs.
/// Call about once a second. True when Explorer's had been in front: icons may have gone to it meanwhile.
pub fn tick() -> bool {
    let Some((ours, relay)) = HOST.with(|h| h.borrow().as_ref().map(|h| (h.hwnd, h.relay))) else { return false };
    if relay {
        lend_task_list(ours);
    }
    let mut behind = false;
    unsafe {
        // Raise ours again only when Explorer's new tray got in front (Explorer restarted). Another host in front (RustyFiles'
        // dock) is left there: both relay to Explorer, and two hosts fighting for the front would make icons hop between them.
        let first = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
        if first != ours && util::is_explorer_window(first) {
            let _ = SetWindowPos(ours, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            behind = true;
        }
    }
    if MODEL.with(|m| m.borrow_mut().drop_dead()) {
        announce();
    }
    behind
}

/// Stops the host: our window first, then the broadcast, so programs re-add their icons to whoever is the tray now.
pub fn stop() {
    let Some(host) = HOST.with(|h| h.borrow_mut().take()) else { return };
    unsafe {
        // What a window was given has to be taken from it before it goes.
        let _ = RemovePropW(host.hwnd, TASKBAND);
        let _ = DestroyWindow(host.hwnd);
        let hinst = hinstance();
        let _ = UnregisterClassW(w!("TrayNotifyWnd"), Some(hinst));
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(hinst));
    }
    broadcast_taskbar_created();
    crate::log!("tray: host stopped, programs told to re-add their icons");
}

/// Who answers programs asking where their icon is.
pub fn set_rect_of(f: fn(usize) -> Option<windows::Win32::Foundation::RECT>) {
    RECT_OF.with(|r| r.set(Some(f)));
}

/// A program asks where its icon is (`Shell_NotifyIconGetRect`), to open its own panel there: what it wants (1: the top
/// left corner, 2: the width and height), packed as the answer. The block: the signature, which of the two, the size, padding, then the
/// owner's window, the icon's id and its GUID.
fn where_is(b: &[u8]) -> Option<isize> {
    if rd_u32(b, 0)? != NOTIFY_SIGNATURE {
        return None;
    }
    let want = rd_u32(b, 4)?;
    let (hwnd, uid) = (rd_u32(b, 16)?, rd_u32(b, 20)?);
    let guid: Option<[u8; 16]> = b.get(24..40).and_then(|g| g.try_into().ok()).filter(|g| *g != [0; 16]);
    let i = MODEL.with(|m| m.borrow().icons.iter().position(|i| if guid.is_some() { i.guid == guid } else { i.owner == hwnd && i.uid == uid }))?;
    let r = RECT_OF.with(|f| f.get())?(i)?;
    let (x, y) = if want == 1 { (r.left, r.top) } else { (r.right - r.left, r.bottom - r.top) };
    Some(util::makelong(x as u16, y as u16) as i32 as isize)
}

fn announce() {
    HOST.with(|h| {
        if let Some(h) = h.borrow().as_ref() {
            unsafe {
                let _ = PostMessageW(Some(h.notify), h.notify_msg, WPARAM(0), LPARAM(0));
            }
        }
    });
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let relay = HOST.with(|h| h.borrow().as_ref().map(|h| h.relay)).unwrap_or(false);
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
        let bytes: &[u8] = if cds.lpData.is_null() || cds.cbData == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
        };
        let kind = cds.dwData;
        MODEL.with(|m| {
            let mut m = m.borrow_mut();
            if kind < 4 {
                m.seen[kind] += 1;
            }
            if kind == 1 && bytes.len() != NID_SIZE + 8 && !m.odd_sizes.contains(&cds.cbData) {
                m.odd_sizes.push(cds.cbData);
            }
        });
        if std::env::var_os("HULL_TRAY_DUMP").is_some() {
            // Numbers only: the fields that identify a message, never the tip or balloon text.
            let words: Vec<String> = (0..8).filter_map(|i| rd_u32(bytes, i * 4)).map(|v| format!("{v:#x}")).collect();
            let first = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() };
            crate::log!("tray: dwData {kind} cb {} head [{}] parsed {:?} we-are-first {}", cds.cbData, words.join(" "),
                parse_notify(bytes).map(|n| (n.message, n.flags)), first == hwnd);
        }
        if kind == 1 {
            if let Some(n) = parse_notify(bytes) {
                let changed = MODEL.with(|m| {
                    m.borrow_mut().apply(&n, |h| {
                        if h == 0 {
                            return None;
                        }
                        unsafe { CopyIcon(HICON(widen(h) as *mut _)).ok().map(Picture::icon) }
                    })
                });
                if changed {
                    announce();
                }
            }
        }
        if kind == 3 {
            if let Some(r) = where_is(bytes) {
                return LRESULT(r);
            }
        }
        if relay {
            return relay_to_explorer(hwnd, msg, wparam, lparam);
        }
        // Shell mode: we are the only tray. A notify message is accepted; appbar and icon-rect questions get "no".
        return LRESULT(if kind == 1 { 1 } else { 0 });
    }
    if relay && (msg >= WM_USER || msg == WM_COMMAND || msg == WM_ACTIVATEAPP) {
        return relay_to_explorer(hwnd, msg, wparam, lparam);
    }
    if msg == WM_WINDOWPOSCHANGED {
        // Never let the host window be shown: it is a mailbox, not a surface.
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            if style & WS_VISIBLE.0 as i32 != 0 {
                SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_VISIBLE.0 as i32));
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Sends the message on to Explorer's tray, untouched, and returns its answer. Never waits on a hung Explorer for long.
fn relay_to_explorer(ours: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(target) = explorer_tray(Some(ours)) else {
        return LRESULT(if msg == WM_COPYDATA { 1 } else { 0 });
    };
    let mut res: usize = 0;
    unsafe {
        let ok = SendMessageTimeoutW(target, msg, wparam, lparam, SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, Some(&mut res));
        if ok.0 == 0 {
            return LRESULT(0);
        }
    }
    LRESULT(res as isize)
}

/// Which mouse action reached an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Left,
    Right,
    /// The second press of a double click, and its release.
    Double,
}

/// Tells an icon's owner about a click, as Windows' tray does. `x`, `y`: screen point of the icon (for its menu).
pub fn click(index: usize, what: Click, x: i32, y: i32) {
    let info = MODEL.with(|m| {
        m.borrow().icons.get(index).map(|i| (i.owner_hwnd(), i.uid, i.callback, i.version))
    });
    let Some((owner, uid, callback, version)) = info else { return };
    if callback == 0 {
        return;
    }
    unsafe {
        let pid = util::window_pid(owner);
        let _ = AllowSetForegroundWindow(pid);
    }
    let msgs: &[u32] = match (what, version >= 4) {
        (Click::Left, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        (Click::Left, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
        (Click::Right, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        (Click::Right, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        (Click::Double, _) => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
    };
    for &m in msgs {
        let (w, l) = if version >= 4 {
            (util::makelong(x as u16, y as u16) as usize, util::makelong(m as u16, uid as u16) as isize)
        } else {
            (uid as usize, m as isize)
        };
        unsafe {
            let _ = PostMessageW(Some(owner), callback, WPARAM(w), LPARAM(l));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(message: u32, hwnd: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + NID_SIZE];
        b[0..4].copy_from_slice(&NOTIFY_SIGNATURE.to_le_bytes());
        b[4..8].copy_from_slice(&message.to_le_bytes());
        let n = &mut b[8..];
        n[0..4].copy_from_slice(&(NID_SIZE as u32).to_le_bytes());
        n[4..8].copy_from_slice(&hwnd.to_le_bytes());
        n[8..12].copy_from_slice(&uid.to_le_bytes());
        n[12..16].copy_from_slice(&flags.to_le_bytes());
        n[16..20].copy_from_slice(&0x8001u32.to_le_bytes());
        n[20..24].copy_from_slice(&0x1234u32.to_le_bytes());
        for (i, c) in tip.encode_utf16().enumerate() {
            n[24 + i * 2..26 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    #[test]
    fn parses_a_notify_block() {
        let b = block(NIM_ADD, 0xABCD, 7, NIF_MESSAGE | NIF_ICON | NIF_TIP, "Volume");
        let m = parse_notify(&b).unwrap();
        assert_eq!((m.message, m.hwnd, m.uid, m.callback, m.hicon), (NIM_ADD, 0xABCD, 7, 0x8001, 0x1234));
        assert_eq!(m.tip, "Volume");
    }

    #[test]
    fn rejects_garbage_without_panicking() {
        assert!(parse_notify(&[]).is_none());
        assert!(parse_notify(&[1, 2, 3]).is_none());
        let mut b = block(NIM_ADD, 1, 1, 0, "");
        b[0] = 0;
        assert!(parse_notify(&b).is_none());
        // A short block still gives the fields it has.
        let b = block(NIM_ADD, 1, 2, 0, "");
        assert!(parse_notify(&b[..40]).is_some());
    }

    #[test]
    fn model_add_modify_delete() {
        let mut model = TrayModel::default();
        let add = parse_notify(&block(NIM_ADD, 5, 1, NIF_MESSAGE | NIF_TIP, "A")).unwrap();
        assert!(model.apply(&add, |_| None));
        let modify = parse_notify(&block(NIM_MODIFY, 5, 1, NIF_TIP, "B")).unwrap();
        model.apply(&modify, |_| None);
        assert_eq!(model.icons.len(), 1);
        assert_eq!(model.icons[0].tip, "B");
        // A tip is not seen on the bar; one that hides is.
        let seen = model.seen();
        model.apply(&parse_notify(&block(NIM_MODIFY, 5, 1, NIF_TIP, "C")).unwrap(), |_| None);
        assert_eq!(model.seen(), seen);
        model.icons[0].hidden = true;
        assert_ne!(model.seen(), seen);
        assert_eq!(model.icons[0].callback, 0x8001);
        let del = parse_notify(&block(NIM_DELETE, 5, 1, 0, "")).unwrap();
        model.apply(&del, |_| None);
        assert!(model.icons.is_empty());
    }

    #[test]
    fn an_icon_nobody_sent_is_filled_in_once() {
        let mut model = TrayModel::default();
        assert!(model.adopt(5, 1, 0x466, "A", || None));
        assert_eq!((model.icons.len(), model.icons[0].callback, model.icons[0].tip.as_str()), (1, 0x466, "A"));
        assert!(!model.adopt(5, 1, 0x9, "B", || None), "nothing new");
        // Its program says something about it after all.
        let modify = parse_notify(&block(NIM_MODIFY, 5, 1, NIF_MESSAGE | NIF_TIP, "B")).unwrap();
        model.apply(&modify, |_| None);
        assert_eq!((model.icons.len(), model.icons[0].tip.as_str()), (1, "B"));
        assert_ne!(model.icons[0].callback, 0x466, "the program's own word counts");
    }

    #[test]
    fn windows_own_icons_are_known() {
        let g = |first: u8| [first, 0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C];
        assert!(is_windows_own(&g(0x75)), "the battery");
        assert!(!is_windows_own(&g(0x78)), "safely remove hardware shows");
        assert!(!is_windows_own(&[0x75; 16]));
    }

    #[test]
    fn handles_are_sign_extended() {
        assert_eq!(widen(0x0001_0000), 0x1_0000);
        assert_eq!(widen(0xFFFF_FFFE), -2);
    }
}

/// The programs whose tray icons Windows shows on its taskbar rather than in the overflow (Settings > Personalization >
/// Taskbar > Other system tray icons), as lower-case file names. Windows keeps one key per icon under
/// `HKCU\Control Panel\NotifyIconSettings` with `ExecutablePath` and `IsPromoted`.
pub const PROMOTED: &str = r"Control Panel\NotifyIconSettings";

pub fn promoted_programs() -> Vec<String> {
    use windows::Win32::System::Registry::*;
    use windows::core::{HSTRING, PWSTR};
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(PROMOTED), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            i += 1;
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            let mut promoted: u32 = 0;
            let mut size = 4u32;
            let _ = RegGetValueW(key, &HSTRING::from(sub.as_str()), &HSTRING::from("IsPromoted"), RRF_RT_REG_DWORD, None, Some(&mut promoted as *mut _ as *mut _), Some(&mut size));
            if promoted == 0 {
                continue;
            }
            let mut buf = [0u16; 520];
            let mut size = (buf.len() * 2) as u32;
            if RegGetValueW(key, &HSTRING::from(sub.as_str()), &HSTRING::from("ExecutablePath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)).is_ok() {
                let path = util::from_wide(&buf);
                out.push(util::file_name(&path).to_lowercase());
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}
