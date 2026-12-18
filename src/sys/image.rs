//! Pictures from bytes or files (video thumbnails, notification app logos, a custom start-button image), decoded with WIC
//! into premultiplied BGRA that Direct2D draws directly. Works on any thread with COM ready.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

#[derive(Debug)]
pub struct Image {
    /// Unique per decoded picture: the drawing side caches its bitmap by this.
    pub id: u64,
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA, rows top-down, `w * 4` bytes each.
    pub px: Vec<u8>,
    /// All black or all white on nothing: only its shape matters, and it is drawn in a colour of ours (see [`tidy`]).
    pub symbol: bool,
}

impl PartialEq for Image {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn from_source(wic: &IWICImagingFactory, frame: &IWICBitmapSource, max: u32) -> Option<Arc<Image>> {
    unsafe {
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let k = (max as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some(Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), w: tw, h: th, px, symbol: false }))
    }
}

/// A picture made in memory (premultiplied BGRA, top-down rows).
pub fn new(w: u32, h: u32, px: Vec<u8>) -> Arc<Image> {
    Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), w, h, px, symbol: false })
}

/// A logo made ready for a tile. Windows' own senders mostly have a plain white or black shape for one, which cannot be
/// seen on a card of the same colour: those are marked as symbols and cut to their shape. Of a logo in colours, only wide
/// empty margins go.
pub fn tidy(img: Arc<Image>) -> Arc<Image> {
    let (w, h) = (img.w as usize, img.h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let (mut empty, mut solid, mut black, mut white) = (0usize, 0usize, 0usize, 0usize);
    for (i, p) in img.px.chunks_exact(4).enumerate() {
        let a = p[3] as u32;
        if a < 24 {
            empty += 1;
            continue;
        }
        let (x, y) = (i % w, i / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        if a >= 128 {
            solid += 1;
            let c = |v: u8| v as u32 * 255 / a;
            black += p[..3].iter().all(|v| c(*v) <= 32) as usize;
            white += p[..3].iter().all(|v| c(*v) >= 223) as usize;
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return img;
    }
    // A few odd pixels at the edges do not make it a picture in colours; one without see-through parts has no shape.
    let symbol = solid > 0 && black.max(white) * 100 >= solid * 99 && empty * 10 >= w * h;
    let ink = (x1 - x0).max(y1 - y0);
    let side = match symbol {
        true => ink,
        false if ink * 10 < w.max(h) * 8 => ink * 100 / 86,
        false => return img,
    };
    // A square around the middle of what is drawn; it may reach past the picture's edge.
    let (left, top) = (((x0 + x1) as isize - side as isize) / 2, ((y0 + y1) as isize - side as isize) / 2);
    let mut px = vec![0u8; side * side * 4];
    for y in y0..y1 {
        for x in x0..x1 {
            let (tx, ty) = (x as isize - left, y as isize - top);
            if tx < 0 || ty < 0 || tx >= side as isize || ty >= side as isize {
                continue;
            }
            let (from, to) = ((y * w + x) * 4, (ty as usize * side + tx as usize) * 4);
            px[to..to + 4].copy_from_slice(&img.px[from..from + 4]);
        }
    }
    Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), w: side as u32, h: side as u32, px, symbol })
}

/// The first picture of a file's bytes.
unsafe fn frame_of(wic: &IWICImagingFactory, bytes: &[u8]) -> Option<IWICBitmapFrameDecode> {
    unsafe {
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes))?;
        wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()
    }
}

/// Decodes PNG, JPEG, BMP, GIF, ICO... bytes, scaled down to fit `max` pixels.
pub fn decode(bytes: &[u8], max: u32) -> Option<Arc<Image>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let frame = frame_of(&wic, bytes)?;
        from_source(&wic, &frame.into(), max)
    }
}

/// How big a picture file's picture is, without decoding it.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame_of(&wic, bytes)?.GetSize(&mut w, &mut h).ok()?;
        (w > 0 && h > 0).then_some((w, h))
    }
}

/// A picture file's bytes as PNG, its size and colours as they are.
pub fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::System::Com::{STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let from = frame_of(&wic, bytes)?;
        let out = windows::Win32::UI::Shell::SHCreateMemStream(None)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        enc.Initialize(&out, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        // As many colours as it has, or the nearest PNG has; `WriteSource` converts.
        let (mut w, mut h) = (0u32, 0u32);
        from.GetSize(&mut w, &mut h).ok()?;
        frame.SetSize(w, h).ok()?;
        let mut format = from.GetPixelFormat().ok()?;
        frame.SetPixelFormat(&mut format).ok()?;
        frame.WriteSource(&from, std::ptr::null()).ok()?;
        frame.Commit().ok()?;
        enc.Commit().ok()?;
        let mut st = STATSTG::default();
        out.Stat(&mut st, STATFLAG_NONAME).ok()?;
        let mut v = vec![0u8; st.cbSize as usize];
        out.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut n = 0u32;
        out.Read(v.as_mut_ptr() as *mut _, v.len() as u32, Some(&mut n)).ok().ok()?;
        (n as usize == v.len()).then_some(v)
    }
}

/// The icon Windows shows for a shell item (`shell:AppsFolder\<AppUserModelID>`, a file...), from its image factory.
pub fn shell_item(parse_name: &str, max: u32) -> Option<Arc<Image>> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&windows::core::HSTRING::from(parse_name), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: max as i32, cy: max as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bmp = wic.CreateBitmapFromHBITMAP(hbm, Default::default(), WICBitmapUseAlpha);
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm.into());
        from_source(&wic, &bmp.ok()?.into(), max)
    }
}

/// What a file looks like: its own picture (a photo, a video, a page) and true, else its program's icon.
pub fn thumbnail(path: &str, max: u32) -> Option<(Arc<Image>, bool)> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY};
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&windows::core::HSTRING::from(path), None).ok()?;
        let size = SIZE { cx: max as i32, cy: max as i32 };
        let (hbm, own) = match f.GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK) {
            Ok(h) => (h, true),
            Err(_) => (f.GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?, false),
        };
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let read = |alpha| from_source(&wic, &wic.CreateBitmapFromHBITMAP(hbm, Default::default(), alpha).ok()?.into(), max);
        // Some say nothing of how see-through they are: not at all.
        let img = read(WICBitmapUseAlpha).filter(|i| i.px.chunks_exact(4).any(|p| p[3] != 0)).or_else(|| read(WICBitmapIgnoreAlpha));
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm.into());
        // One with see-through parts (a folder, a logo) has a shape of its own, as an icon has.
        img.map(|i| (own && i.px.chunks_exact(4).all(|p| p[3] == 255), i)).map(|(own, i)| (i, own))
    }
}

/// A picture as an icon, which the caller owns.
pub fn to_icon(i: &Image) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    // Icons keep their colours whole, not multiplied by how see-through they are.
    let mut px = i.px.clone();
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            for c in &mut p[..3] {
                *c = (*c as u32 * 255 / a).min(255) as u8;
            }
        }
    }
    // All of it shows, as far as its own transparency goes (rows of a mask end on 16 bits).
    let mask = vec![0u8; (i.w.div_ceil(16) * 2 * i.h) as usize];
    unsafe {
        let colour = CreateBitmap(i.w as i32, i.h as i32, 1, 32, Some(px.as_ptr() as *const _));
        let mask = CreateBitmap(i.w as i32, i.h as i32, 1, 1, Some(mask.as_ptr() as *const _));
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmColor: colour, hbmMask: mask, ..Default::default() });
        let _ = DeleteObject(colour.into());
        let _ = DeleteObject(mask.into());
        icon.ok()
    }
}

/// A picture file, scaled down to fit `max` pixels.
pub fn from_file(path: &str, max: u32) -> Option<Arc<Image>> {
    decode(&std::fs::read(path).ok()?, max)
}

/// The bytes behind a WinRT stream reference (a thumbnail, a logo).
pub fn read_stream(r: &windows::Storage::Streams::IRandomAccessStreamReference) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let s = r.OpenReadAsync().ok()?.join().ok()?;
    let size = s.Size().ok()? as u32;
    if size == 0 || size > 16 << 20 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    let got = reader.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; got as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of `side` pixels with a filled box `ink` pixels wide in one colour, `at` pixels from its top left.
    fn boxed(side: u32, at: u32, ink: u32, c: [u8; 4]) -> Arc<Image> {
        let mut px = vec![0u8; (side * side * 4) as usize];
        for y in at..at + ink {
            for x in at..at + ink {
                let i = ((y * side + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&c);
            }
        }
        new(side, side, px)
    }

    #[test]
    fn plain_shapes_become_symbols_cut_to_size() {
        for c in [[255, 255, 255, 255], [0, 0, 0, 255], [128, 128, 128, 128]] {
            let t = tidy(boxed(64, 10, 20, c));
            assert!(t.symbol, "{c:?}");
            assert_eq!((t.w, t.h), (20, 20));
            assert!(t.px.chunks_exact(4).all(|p| p == c));
        }
    }

    #[test]
    fn colours_stay_and_lose_wide_margins() {
        let blue = [200, 80, 0, 255];
        let t = tidy(boxed(100, 5, 43, blue));
        assert!(!t.symbol);
        assert_eq!((t.w, t.h), (50, 50));
        assert_eq!(t.px.chunks_exact(4).filter(|p| *p == blue).count(), 43 * 43);
        // One that fills its picture is left alone.
        let full = boxed(64, 3, 58, blue);
        assert_eq!(tidy(full.clone()).id, full.id);
    }

    #[test]
    fn a_full_square_or_nothing_is_no_symbol() {
        assert!(!tidy(boxed(32, 0, 32, [0, 0, 0, 255])).symbol);
        assert!(!tidy(boxed(32, 0, 0, [0; 4])).symbol);
    }
}
