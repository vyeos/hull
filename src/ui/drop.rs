//! Files dragged onto the dock. Held over a window's tile for a moment, that window comes forward (so they can be dropped into
//! it); let go on a tile, the files open in that app; let go on the shelf (`shelf`), they wait there.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, Ref, implement};

use super::taskbar::Hit;
use super::with_app;
use crate::sys::files;

/// How long something rests over a tile before its window comes forward.
const RAISE_MS: u128 = 600;

#[implement(IDropTarget)]
struct Target {
    /// The dock's `HWND`, as a number: the object may hold nothing that belongs to one thread.
    dock: isize,
}

// What is dragged over the dock. There is one drag at a time, and OLE calls a target on the thread that registered it.
thread_local! {
    /// The tile under what is dragged, and since when.
    static OVER: Cell<Option<(Hit, Instant, bool)>> = const { Cell::new(None) };
    /// Files are dragged (an app can open them), not something else.
    static FILES: Cell<bool> = const { Cell::new(false) };
    /// It can wait on the shelf.
    static SHELF: Cell<bool> = const { Cell::new(false) };
    /// What draws the picture of the dragged thing while it is over the dock.
    static HELPER: RefCell<Option<IDropTargetHelper>> = const { RefCell::new(None) };
}

/// Makes the dock a place to drop files (call once on the UI thread).
pub fn register(dock: HWND) {
    unsafe {
        let _ = OleInitialize(None);
        let t: IDropTarget = Target { dock: dock.0 as isize }.into();
        match RegisterDragDrop(dock, &t) {
            Ok(()) => crate::log!("dock: files can be dropped on its tiles"),
            Err(e) => crate::log!("dock: file drops not available: {e}"),
        }
    }
}

impl Target {
    fn dock(&self) -> HWND {
        HWND(self.dock as _)
    }

    /// The app tile (a window's or a pinned app's) or the shelf under the screen point.
    fn tile_at(&self, pt: &POINTL) -> Option<Hit> {
        let mut p = POINT { x: pt.x, y: pt.y };
        unsafe {
            let _ = ScreenToClient(self.dock(), &mut p);
        }
        super::taskbar::drop_at(self.dock(), p.x, p.y).filter(|t| *t != Hit::Shelf || SHELF.get())
    }

    /// What a drop on a tile would do, from what the program allows.
    fn effect(&self, tile: Option<Hit>, allowed: DROPEFFECT) -> DROPEFFECT {
        match tile {
            Some(Hit::Shelf) => files::answer(allowed),
            Some(_) if FILES.get() => DROPEFFECT_COPY,
            // A picture or a text is for the window, not for its tile: that comes forward to take it.
            _ => DROPEFFECT_NONE,
        }
    }

    fn over(&self, pt: &POINTL) -> Option<Hit> {
        let tile = self.tile_at(pt);
        let now = Instant::now();
        let next = match (OVER.get(), tile) {
            (Some((h, since, raised)), Some(t)) if h == t => {
                let raise = !raised && since.elapsed().as_millis() >= RAISE_MS;
                if let (true, Hit::Task(w)) = (raise, t) {
                    crate::sys::tasks::activate(super::taskbar::latest_of(w));
                }
                Some((h, since, raised || raise))
            }
            (_, Some(t)) => Some((t, now, false)),
            _ => None,
        };
        OVER.set(next);
        super::taskbar::drop_hover(self.dock(), tile);
        tile
    }

    fn gone(&self) {
        OVER.set(None);
        super::taskbar::drop_hover(self.dock(), None);
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let d = data.as_ref();
        FILES.set(d.is_some_and(files::has_files));
        // What comes from the shelf does not go back on it: let go there, it just stays.
        SHELF.set(super::shelf::on() && !super::shelf::dragging_out() && d.is_some_and(files::can_take));
        OVER.set(None);
        super::autohide::wake();
        if SHELF.get() {
            super::shelf::offer();
        }
        let tile = self.over(pt);
        unsafe {
            *effect = self.effect(tile, *effect);
            let h: Option<IDropTargetHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
            if let (Some(h), Some(d)) = (&h, d) {
                let _ = h.DragEnter(self.dock(), d, &POINT { x: pt.x, y: pt.y }, *effect);
            }
            HELPER.set(h);
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let tile = self.over(pt);
        let helper = HELPER.with_borrow(Clone::clone);
        unsafe {
            *effect = self.effect(tile, *effect);
            if let Some(h) = helper {
                let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, *effect);
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.gone();
        if let Some(h) = HELPER.take() {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let tile = self.tile_at(pt);
        let would = self.effect(tile, unsafe { *effect });
        self.gone();
        super::shelf::offer_ends();
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        let Some(d) = data.as_ref() else { return Ok(()) };
        if let Some(h) = HELPER.take() {
            unsafe {
                let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, would);
            }
        }
        if would == DROPEFFECT_NONE {
            return Ok(());
        }
        let done = match tile {
            Some(Hit::Shelf) => super::shelf::take(files::take(d)),
            Some(t) => open_in(t, &files::files_of(d)),
            None => false,
        };
        if done {
            unsafe {
                *effect = would;
            }
        }
        Ok(())
    }
}

/// Opens files in a tile's app.
fn open_in(tile: Hit, files: &[String]) -> bool {
    if files.is_empty() {
        return false;
    }
    let win = match tile {
        Hit::Task(w) => w,
        // A pinned app not running: it starts with them.
        Hit::Pin(i) => {
            super::taskbar::launch_pin(i, files);
            return true;
        }
        _ => return false,
    };
    let exe = with_app(|a| a.taskbar.tasks.iter().find(|t| t.hwnd == win).and_then(|t| t.exe.clone())).flatten();
    let Some(exe) = exe else { return false };
    // The app opens them as it would from a command line: each path quoted.
    let args = files.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(" ");
    unsafe {
        ShellExecuteW(None, PCWSTR::null(), &HSTRING::from(exe.as_str()), &HSTRING::from(args.as_str()), PCWSTR::null(), SW_SHOWNORMAL);
    }
    crate::log!("dock: {} file(s) opened in {}", files.len(), crate::util::file_name(&exe));
    true
}

/// The strip along a hidden dock's edge: something dragged there brings the dock out, as the pointer alone does. (While
/// something is dragged, a window hears of the pointer only as a place to drop it.)
#[implement(IDropTarget)]
struct Strip;

pub fn register_strip(h: HWND) {
    unsafe {
        let _ = OleInitialize(None);
        let t: IDropTarget = Strip.into();
        if let Err(e) = RegisterDragDrop(h, &t) {
            crate::log!("dock: dragging to its edge does not bring it out: {e}");
        }
    }
}

impl IDropTarget_Impl for Strip_Impl {
    fn DragEnter(&self, _: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.DragOver(keys, pt, effect)
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        super::autohide::dragged_to(pt.x, pt.y);
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn Drop(&self, _: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        Ok(())
    }
}
