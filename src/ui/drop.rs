//! Files dragged onto the dock. Held over a window's tile for a moment, that window comes forward (so the files can be
//! dropped into it); let go on a tile, the files open in that app.

use std::cell::Cell;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, Ref, implement};

use super::with_app;

/// How long files rest over a tile before its window comes forward.
const RAISE_MS: u128 = 600;

#[implement(IDropTarget)]
struct Target {
    dock: HWND,
    /// The tile under the files, and since when.
    over: Cell<Option<(super::taskbar::Hit, Instant, bool)>>,
    files: Cell<bool>,
}

/// Makes the dock a place to drop files (call once on the UI thread).
pub fn register(dock: HWND) {
    unsafe {
        let _ = OleInitialize(None);
        let t: IDropTarget = Target { dock, over: Cell::new(None), files: Cell::new(false) }.into();
        match RegisterDragDrop(dock, &t) {
            Ok(()) => crate::log!("dock: files can be dropped on its tiles"),
            Err(e) => crate::log!("dock: file drops not available: {e}"),
        }
    }
}

impl Target {
    /// The app tile (a window's or a pinned app's) under the screen point.
    fn tile_at(&self, pt: &POINTL) -> Option<super::taskbar::Hit> {
        let mut p = POINT { x: pt.x, y: pt.y };
        unsafe {
            let _ = ScreenToClient(self.dock, &mut p);
        }
        super::taskbar::tile_at(self.dock, p.x, p.y)
    }

    fn over(&self, pt: &POINTL, effect: *mut DROPEFFECT) {
        let tile = if self.files.get() { self.tile_at(pt) } else { None };
        let now = Instant::now();
        let next = match (self.over.get(), tile) {
            (Some((h, since, raised)), Some(t)) if h == t => {
                if !raised && since.elapsed().as_millis() >= RAISE_MS {
                    if let super::taskbar::Hit::Task(w) = t {
                        crate::sys::tasks::activate(super::taskbar::latest_of(w));
                    }
                    Some((h, since, true))
                } else {
                    Some((h, since, raised))
                }
            }
            (_, Some(t)) => Some((t, now, false)),
            _ => None,
        };
        self.over.set(next);
        super::taskbar::drop_hover(self.dock, tile);
        unsafe {
            *effect = if tile.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.files.set(data.ok().is_ok_and(|d| has_files(d)));
        self.over.set(None);
        super::autohide::wake();
        self.over(pt, effect);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.over(pt, effect);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.over.set(None);
        super::taskbar::drop_hover(self.dock, None);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let tile = self.tile_at(pt);
        self.over.set(None);
        super::taskbar::drop_hover(self.dock, None);
        let files = data.ok().map(files_of).unwrap_or_default();
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        let Some(tile) = tile else { return Ok(()) };
        if files.is_empty() {
            return Ok(());
        }
        let win = match tile {
            super::taskbar::Hit::Task(w) => w,
            // A pinned app not running: it starts with them.
            super::taskbar::Hit::Pin(i) => {
                super::taskbar::launch_pin(i, &files);
                unsafe {
                    *effect = DROPEFFECT_COPY;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        let exe = with_app(|a| a.taskbar.tasks.iter().find(|t| t.hwnd == win).and_then(|t| t.exe.clone())).flatten();
        let Some(exe) = exe else { return Ok(()) };
        // The app opens them as it would from a command line: each path quoted.
        let args = files.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(" ");
        unsafe {
            ShellExecuteW(None, PCWSTR::null(), &HSTRING::from(exe.as_str()), &HSTRING::from(args.as_str()), PCWSTR::null(), SW_SHOWNORMAL);
            *effect = DROPEFFECT_COPY;
        }
        crate::log!("dock: {} file(s) opened in {}", files.len(), crate::util::file_name(&exe));
        Ok(())
    }
}

fn format() -> FORMATETC {
    FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

fn has_files(d: &IDataObject) -> bool {
    unsafe { d.QueryGetData(&format()) }.is_ok()
}

fn files_of(d: &IDataObject) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mut m) = d.GetData(&format()) else { return out };
        let drop = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            out.push(String::from_utf16_lossy(&buf[..len]));
        }
        ReleaseStgMedium(&mut m);
    }
    out
}
