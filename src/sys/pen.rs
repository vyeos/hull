//! What is drawn on a screenshot, put into its pixels: lines with round ends, smooth at the edges. Pure.

use super::image::Image;

/// What a stroke is: a line drawn by hand, a see-through one as wide as a word, an arrow, or a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Marker,
    Arrow,
    Box,
}

/// One stroke, in the picture's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub tool: Tool,
    /// 0xRRGGBB.
    pub colour: u32,
    pub width: f32,
    pub points: Vec<(f32, f32)>,
}

/// How much of what is under a marker shows no more.
pub const MARKER: f32 = 0.42;

impl Stroke {
    /// The lines it is made of. An arrow and a box have two points: where they begin and end.
    pub fn lines(&self) -> Vec<Vec<(f32, f32)>> {
        let (Some(&a), Some(&b)) = (self.points.first(), self.points.last()) else { return Vec::new() };
        match self.tool {
            Tool::Pen | Tool::Marker => vec![self.points.clone()],
            Tool::Box => vec![vec![a, (b.0, a.1), b, (a.0, b.1), a]],
            Tool::Arrow => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy);
                if len < 1.0 {
                    return vec![vec![a, b]];
                }
                // The head, no longer than the arrow.
                let h = (self.width * 4.5).min(len * 0.6);
                let side = |s: f32| {
                    let (sin, cos) = (s * 0.55f32).sin_cos();
                    let (ux, uy) = (-dx / len, -dy / len);
                    (b.0 + h * (ux * cos - uy * sin), b.1 + h * (ux * sin + uy * cos))
                };
                vec![vec![a, b], vec![side(1.0), b, side(-1.0)]]
            }
        }
    }

    pub fn opacity(&self) -> f32 {
        if self.tool == Tool::Marker { MARKER } else { 1.0 }
    }
}

/// How far a point is from a line between two others.
fn distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0.0, 1.0) };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// The picture with the strokes on it.
pub fn draw(img: &Image, strokes: &[Stroke]) -> Vec<u8> {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut px = img.px.clone();
    // What of each pixel one stroke covers: where it crosses itself it is no darker.
    let mut cover = vec![0u8; w * h];
    for s in strokes {
        let r = (s.width / 2.0).max(0.5);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for line in s.lines() {
            let mut segments: Vec<_> = line.windows(2).map(|p| (p[0], p[1])).collect();
            if let [one] = line[..] {
                segments.push((one, one));
            }
            for (a, b) in segments {
                let low = |v: f32| (v - r - 1.0).floor().max(0.0) as usize;
                let high = |v: f32, most: usize| ((v + r + 2.0).ceil().max(0.0) as usize).min(most);
                let (sx0, sx1) = (low(a.0.min(b.0)), high(a.0.max(b.0), w));
                let (sy0, sy1) = (low(a.1.min(b.1)), high(a.1.max(b.1), h));
                for y in sy0..sy1 {
                    for x in sx0..sx1 {
                        let c = (r + 0.5 - distance((x as f32 + 0.5, y as f32 + 0.5), a, b)).clamp(0.0, 1.0);
                        let at = &mut cover[y * w + x];
                        *at = (*at).max((c * 255.0) as u8);
                    }
                }
                if sx0 < sx1 && sy0 < sy1 {
                    (x0, y0, x1, y1) = (x0.min(sx0), y0.min(sy0), x1.max(sx1), y1.max(sy1));
                }
            }
        }
        let bgr = [s.colour & 0xff, s.colour >> 8 & 0xff, s.colour >> 16 & 0xff];
        for y in y0..y1 {
            for x in x0..x1 {
                let c = std::mem::take(&mut cover[y * w + x]);
                if c == 0 {
                    continue;
                }
                let a = (c as f32 * s.opacity()) as u32;
                let p = &mut px[(y * w + x) * 4..][..4];
                for i in 0..3 {
                    p[i] = ((bgr[i] * a + p[i] as u32 * (255 - a)) / 255) as u8;
                }
                p[3] = (a + p[3] as u32 * (255 - a) / 255) as u8;
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white(w: u32, h: u32) -> std::sync::Arc<Image> {
        super::super::image::new(w, h, vec![255; (w * h * 4) as usize])
    }

    fn at(px: &[u8], w: usize, x: usize, y: usize) -> u32 {
        let p = &px[(y * w + x) * 4..];
        (p[2] as u32) << 16 | (p[1] as u32) << 8 | p[0] as u32
    }

    #[test]
    fn strokes_are_put_into_the_picture() {
        let img = white(40, 20);
        let pen = Stroke { tool: Tool::Pen, colour: 0xff0000, width: 4.0, points: vec![(5.0, 10.0), (35.0, 10.0)] };
        let px = draw(&img, &[pen.clone()]);
        assert_eq!((at(&px, 40, 20, 10), at(&px, 40, 20, 2)), (0xff0000, 0xffffff));
        // A see-through one that crosses itself is no darker there.
        let m = Stroke { tool: Tool::Marker, points: vec![(5.0, 10.0), (35.0, 10.0), (5.0, 10.0)], ..pen.clone() };
        let one = Stroke { points: m.points[..2].to_vec(), ..m.clone() };
        assert_eq!(draw(&img, &[m]), draw(&img, &[one]));
        // Off the picture, and a single dot: neither breaks anything.
        let off = Stroke { points: vec![(-50.0, -50.0), (90.0, 90.0)], ..pen.clone() };
        let dot = Stroke { points: vec![(20.0, 10.0)], ..pen };
        assert_eq!(at(&draw(&img, &[off, dot]), 40, 20, 10), 0xff0000);
    }

    #[test]
    fn arrows_and_boxes_have_their_lines() {
        let s = |tool| Stroke { tool, colour: 0, width: 4.0, points: vec![(0.0, 0.0), (7.0, 3.0), (100.0, 0.0)] };
        let a = s(Tool::Arrow).lines();
        assert_eq!((a.len(), a[0].len(), a[1][1]), (2, 2, (100.0, 0.0)));
        assert!(a[1][0].0 < 100.0 && (a[1][0].1 + a[1][2].1).abs() < 0.01, "the head points along it");
        assert_eq!(s(Tool::Box).lines()[0].len(), 5);
    }
}
