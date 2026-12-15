//! Colours as the picker shows them: hue, how strong and how bright. Pure.

/// Hue 0..360, saturation and value 0..1.
pub type Hsv = (f32, f32, f32);

pub fn to_hsv(c: u32) -> Hsv {
    let ch = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    let (r, g, b) = (ch(16), ch(8), ch(0));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max <= 0.0 { 0.0 } else { d / max }, max)
}

pub fn from_hsv((h, s, v): Hsv) -> u32 {
    let f = |n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
    };
    (f(5.0) << 16) | (f(3.0) << 8) | f(1.0)
}

/// `c` in the picker, keeping the hue (and strength) it was at where the colour itself has none: a grey, or black.
pub fn follow(was: Hsv, c: u32) -> Hsv {
    let n = to_hsv(c);
    if n.2 <= 0.0 {
        (was.0, was.1, 0.0)
    } else if n.1 <= 0.0 {
        (was.0, 0.0, n.2)
    } else {
        n
    }
}

/// How well one colour reads on the other: 1 (not at all) to 21. Text needs 4.5.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for c in [0x000000, 0xffffff, 0xb4340f, 0x7c8cff, 0x1c1c1e, 0x2dd4bf, 0xff0000, 0x00ff00, 0x0000ff, 0xe879f9] {
            assert_eq!(from_hsv(to_hsv(c)), c, "{c:06x}");
        }
    }

    #[test]
    fn a_grey_keeps_the_hue() {
        let was = to_hsv(0x2dd4bf);
        assert_eq!(follow(was, 0x808080).0, was.0);
        assert_eq!(follow(was, 0).1, was.1);
    }

    #[test]
    fn contrast_is_the_usual_one() {
        assert!((contrast(0, 0xffffff) - 21.0).abs() < 0.01);
        assert!(contrast(0x777777, 0xffffff) < 4.5);
    }
}
