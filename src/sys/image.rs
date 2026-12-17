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
        Some(Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), w: tw, h: th, px }))
    }
}

/// A picture made in memory (premultiplied BGRA, top-down rows).
pub fn new(w: u32, h: u32, px: Vec<u8>) -> Arc<Image> {
    Arc::new(Image { id: NEXT.fetch_add(1, Ordering::Relaxed), w, h, px })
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
