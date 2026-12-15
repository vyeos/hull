//! Live window previews: DWM thumbnails, which the compositor draws into one of our windows and keeps up to date (what
//! Windows' own Alt+Tab and Task View use). They are drawn above the window's own picture, at a rectangle in its pixels.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;

/// The thumbnails one window of ours shows, by source window.
#[derive(Default)]
pub struct Thumbs {
    live: Vec<(isize, isize)>,
}

impl Thumbs {
    fn get(&mut self, dest: HWND, src: HWND) -> Option<isize> {
        let k = src.0 as isize;
        if let Some((_, t)) = self.live.iter().find(|(s, _)| *s == k) {
            return Some(*t);
        }
        let t = unsafe { DwmRegisterThumbnail(dest, src) }.ok()?;
        self.live.push((k, t));
        Some(t)
    }

    /// The source window's size in pixels, as DWM will draw it (registers the thumbnail, hidden until `sync`).
    pub fn source_size(&mut self, dest: HWND, src: HWND) -> Option<(i32, i32)> {
        if crate::ui::film::on() {
            let r = crate::ui::gdi::window_rect(src);
            return Some((r.right - r.left, r.bottom - r.top));
        }
        let t = self.get(dest, src)?;
        let s = unsafe { DwmQueryThumbnailSourceSize(t) }.ok()?;
        (s.cx > 0 && s.cy > 0).then_some((s.cx, s.cy))
    }

    /// Shows exactly these previews, each at its rectangle (pixels in `dest`); any other is removed.
    pub fn sync(&mut self, dest: HWND, want: &[(HWND, RECT)]) {
        if crate::ui::film::on() {
            return crate::ui::film::previews(dest, want);
        }
        let keep: Vec<isize> = want.iter().map(|(h, _)| h.0 as isize).collect();
        self.live.retain(|(s, t)| {
            let k = keep.contains(s);
            if !k {
                unsafe {
                    let _ = DwmUnregisterThumbnail(*t);
                }
            }
            k
        });
        for (src, r) in want {
            let Some(t) = self.get(dest, *src) else { continue };
            let p = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: *r,
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(t, &p);
            }
        }
    }

    pub fn clear(&mut self) {
        for (_, t) in self.live.drain(..) {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}

/// `src` (w x h) scaled to fit inside `box_` and centred in it. Pure.
pub fn fit(w: f32, h: f32, bx: f32, by: f32, bw: f32, bh: f32) -> (f32, f32, f32, f32) {
    if w <= 0.0 || h <= 0.0 {
        return (bx, by, bw, bh);
    }
    let k = (bw / w).min(bh / h);
    let (fw, fh) = (w * k, h * k);
    (bx + (bw - fw) / 2.0, by + (bh - fh) / 2.0, fw, fh)
}

#[cfg(test)]
mod tests {
    #[test]
    fn fits_and_centres() {
        assert_eq!(super::fit(200.0, 100.0, 0.0, 0.0, 100.0, 100.0), (0.0, 25.0, 100.0, 50.0));
        assert_eq!(super::fit(100.0, 200.0, 10.0, 0.0, 100.0, 100.0), (35.0, 0.0, 50.0, 100.0));
    }
}
