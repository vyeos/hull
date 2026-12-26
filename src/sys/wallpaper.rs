//! The wallpaper: its colours, for a look that goes with it, and a small blurred copy of it, which stands behind Hull's panels
//! as frosted glass (see `draw::Canvas::ground`). Both are made from one small picture, so a wallpaper of any size costs a few
//! kilobytes once it is read. On a worker: reading a big one takes a moment.

use std::sync::Arc;

use windows::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

use super::image::{self, Image};
use crate::util;

/// Windows notes here that the wallpaper changed.
pub const WHERE: &str = r"Control Panel\Desktop";

/// The three colours a look is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colours {
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
}

pub struct Wallpaper {
    pub dark: Colours,
    pub light: Colours,
    /// Blurred, for the glass.
    pub blurred: Arc<Image>,
}

/// The file it is in: the one chosen, or the copy Windows made of it.
fn file() -> Option<String> {
    let mut b = [0u16; 1024];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok();
    let chosen = util::from_wide(&b);
    if ok && !chosen.is_empty() && std::path::Path::new(&chosen).exists() {
        return Some(chosen);
    }
    let copy = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    (!chosen.is_empty() && copy.exists()).then(|| copy.to_string_lossy().into_owned())
}

/// None: a plain colour, or a picture that cannot be read.
pub fn read() -> Option<Wallpaper> {
    of(&*image::from_file(&file()?, 160)?)
}

/// What is taken from a picture, given small.
pub fn of(small: &image::Image) -> Option<Wallpaper> {
    let (dark, light) = colours(&small.px)?;
    Some(Wallpaper { dark, light, blurred: image::new(small.w, small.h, blur(&small.px, small.w as usize, small.h as usize, small.w as usize / 26)) })
}

/// A made-up one, for pictures of Hull: hills at dusk. Pure.
pub fn sample() -> image::Image {
    let (w, h) = (480u32, 270u32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let px = (0..w * h)
        .flat_map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            let mut c = mix([44.0, 52.0, 110.0], [240.0, 150.0, 120.0], (y * 1.3).min(1.0));
            let sun = ((x - 0.72) * 1.78).hypot(y - 0.5);
            c = mix(c, [255.0, 214.0, 150.0], (1.0 - sun * 3.2).clamp(0.0, 1.0));
            for (k, (base, col)) in [(0.62, [104.0, 78.0, 128.0]), (0.74, [62.0, 56.0, 104.0]), (0.87, [30.0, 34.0, 66.0])].into_iter().enumerate() {
                if y > base - (x * (5.0 + k as f32 * 3.0) + k as f32 * 2.0).sin() * 0.07 {
                    c = col;
                }
            }
            [c[2] as u8, c[1] as u8, c[0] as u8, 255]
        })
        .collect();
    image::Image { id: 0, w, h, px, symbol: false }
}

// ---------------------------------------------------------------------------------------------------------------- colours (pure)

/// Hue (0 to 360), saturation and lightness of a colour.
fn hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((hi + lo) / 2.0, hi - lo);
    if d < 1e-4 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
    let h = if hi == r { ((g - b) / d).rem_euclid(6.0) } else if hi == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0, s.min(1.0), l)
}

pub fn rgb(h: f32, s: f32, l: f32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h / 60.0).rem_euclid(6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let v = |x: f32| ((x + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    v(r) << 16 | v(g) << 8 | v(b)
}

/// How well one colour can be read on another (WCAG's contrast).
pub fn contrast(a: u32, b: u32) -> f32 {
    let lum = |c: u32| {
        let ch = |s: u32| {
            let v = ((c >> s) & 255) as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The looks, dark and light, that go with a picture (BGRA): its strongest colour as the accent, and a hint of the colour there
/// is most of in the background.
fn colours(px: &[u8]) -> Option<(Colours, Colours)> {
    const N: usize = 36;
    // For each part of the circle of hues: how much there is, how vivid; and its colours, added up.
    let mut much = [0.0f32; N];
    let mut vivid = [0.0f32; N];
    let mut sat = [0.0f32; N];
    let mut all = 0.0f32;
    for p in px.chunks_exact(4) {
        let (h, s, l) = hsl(p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0);
        let i = (h / 360.0 * N as f32) as usize % N;
        // Near black and near white, a hue is not seen.
        let seen = s * (1.0 - (2.0 * l - 1.0).abs()).min(0.8);
        much[i] += seen;
        vivid[i] += seen * s;
        sat[i] += seen * s;
        all += 1.0;
    }
    if all == 0.0 {
        return None;
    }
    // Neighbours count too: a sky is not one hue.
    let round = |v: &[f32; N], i: usize| v[(i + N - 1) % N] * 0.6 + v[i] + v[(i + 1) % N] * 0.6;
    let most = |v: &[f32; N]| (0..N).max_by(|a, b| round(v, *a).total_cmp(&round(v, *b))).unwrap_or(0);
    let (main, strong) = (most(&much), most(&vivid));
    let share = much.iter().sum::<f32>() / all;
    let hue = |i: usize| (i as f32 + 0.5) * 360.0 / N as f32;
    // A picture without colours gets a look without any.
    let grey = share < 0.02;
    let tint = if grey { 0.0 } else { (share * 1.6).clamp(0.10, 0.34) };
    let s = if grey { 0.0 } else { (sat[strong] / much[strong].max(1e-4)).clamp(0.55, 0.92) };
    let made = |background: u32, foreground: u32, mut l: f32, way: f32| {
        // As light (or dark) as it takes to be read.
        let mut accent = rgb(hue(strong), s, l);
        while contrast(accent, background) < 4.6 && (0.05..0.95).contains(&l) {
            l += way;
            accent = rgb(hue(strong), s, l);
        }
        Colours { background, foreground, accent }
    };
    Some((
        made(rgb(hue(main), tint, 0.085), rgb(hue(main), tint.min(0.25), 0.96), 0.66, 0.02),
        made(rgb(hue(main), tint.max(if grey { 0.0 } else { 0.2 }), 0.955), rgb(hue(main), tint, 0.12), 0.42, -0.02),
    ))
}

/// Blurs a picture (BGRA) by `r` pixels each way, three times over, which is as good as a real blur.
pub fn blur(px: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let mut a = px.to_vec();
    if w == 0 || h == 0 || r == 0 {
        return a;
    }
    let mut b = a.clone();
    let line = |from: &[u8], to: &mut [u8], start: usize, step: usize, n: usize| {
        for c in 0..4 {
            let at = |i: isize| from[start + (i.clamp(0, n as isize - 1) as usize) * step + c] as u32;
            let r = r as isize;
            let mut sum: u32 = (-r..=r).map(at).sum();
            for i in 0..n as isize {
                to[start + i as usize * step + c] = (sum / (2 * r as u32 + 1)) as u8;
                sum = sum + at(i + r + 1) - at(i - r);
            }
        }
    };
    for _ in 0..3 {
        for y in 0..h {
            line(&a, &mut b, y * w * 4, 4, w);
        }
        for x in 0..w {
            line(&b, &mut a, x * 4, w * 4, h);
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(parts: &[(u32, usize)]) -> Vec<u8> {
        parts.iter().flat_map(|(c, n)| std::iter::repeat_n([*c as u8, (*c >> 8) as u8, (*c >> 16) as u8, 255], *n)).flatten().collect()
    }

    #[test]
    fn colours_can_be_read_whatever_the_picture() {
        for p in [
            picture(&[(0x1d3b6f, 900), (0xff8a4c, 60), (0x000000, 200)]),
            picture(&[(0xffffff, 100)]),
            picture(&[(0x000000, 100)]),
            picture(&[(0x808080, 100)]),
            picture(&[(0xffee00, 100)]),
            picture(&[(0x00ff00, 50), (0x0000ff, 50)]),
        ] {
            let (d, l) = colours(&p).unwrap();
            for c in [d, l] {
                assert!(contrast(c.background, c.foreground) > 10.0, "{c:x?}");
                assert!(contrast(c.background, c.accent) > 4.5, "{c:x?}");
            }
            assert!(contrast(d.background, 0xffffff) > 12.0 && contrast(l.background, 0) > 12.0, "one dark, one light");
        }
        let (d, _) = colours(&picture(&[(0x808080, 100)])).unwrap();
        assert_eq!((d.accent >> 16, d.accent >> 8 & 255), (d.accent & 255, d.accent & 255), "grey stays grey");
        assert!(colours(&[]).is_none());
    }

    #[test]
    fn a_blur_keeps_what_is_even() {
        let p = picture(&[(0x336699, 64)]);
        assert_eq!(blur(&p, 8, 8, 2), p);
        let mut q = p.clone();
        q[0..4].copy_from_slice(&[0, 0, 0, 255]);
        let b = blur(&q, 8, 8, 2);
        assert!(b[0] > 0 && b[4] < p[4], "it spreads");
        assert_eq!(blur(&p, 8, 8, 20), p, "wider than the picture");
    }

    #[test]
    fn hues_go_round() {
        for c in [0xff0000u32, 0x00ff00, 0x0000ff, 0x7c8cff, 0x123456, 0xabcdef] {
            let (h, s, l) = hsl(((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
            let r = rgb(h, s, l);
            for s in [0, 8, 16] {
                assert!(((c >> s) & 255).abs_diff((r >> s) & 255) <= 2, "{c:x} {r:x}");
            }
        }
    }
}
