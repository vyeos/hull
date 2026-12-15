//! music <out.wav>: the launch video's music, worked out note by note. 120 beats a minute, so a beat is 30 frames.
use std::f32::consts::TAU;

const RATE: f32 = 48000.0;
const LENGTH: f32 = 1720.0 / 60.0;
/// Where things happen, in seconds (see launch.js): the desktop arrives, the numbers, the name.
const DROP: f32 = 4.0;
const NUMBERS: f32 = 23.5;
const NAME: f32 = 25.5;

struct Mix {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Mix {
    fn add(&mut self, at: f32, len: f32, pan: f32, mut f: impl FnMut(f32) -> f32) {
        let start = (at * RATE) as usize;
        for i in 0..(len * RATE) as usize {
            let Some(l) = self.l.get_mut(start + i) else { break };
            let v = f(i as f32 / RATE);
            *l += v * (1.0 - pan).min(1.0);
            self.r[start + i] += v * (1.0 + pan).min(1.0);
        }
    }
}

struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn hz(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

/// A low-pass filter of two poles.
#[derive(Default)]
struct Low(f32, f32);
impl Low {
    fn run(&mut self, x: f32, cut: f32) -> f32 {
        let k = 1.0 - (-TAU * cut.min(18000.0) / RATE).exp();
        self.0 += k * (x - self.0);
        self.1 += k * (self.0 - self.1);
        self.1
    }
}

fn saw(p: f32) -> f32 {
    2.0 * (p - p.floor()) - 1.0
}

fn kick(m: &mut Mix, at: f32, g: f32) {
    m.add(at, 0.42, 0.0, |t| {
        let p = 48.0 * t + 105.0 / 32.0 * (1.0 - (-32.0 * t).exp());
        g * (TAU * p).sin() * (-7.5 * t).exp() * (t * 900.0).min(1.0) + g * 0.25 * (1.0 - t * 300.0).max(0.0)
    });
}

fn clap(m: &mut Mix, at: f32, g: f32, n: &mut Noise) {
    let (mut a, mut b) = (Low::default(), Low::default());
    m.add(at, 0.3, 0.0, |t| {
        let x = n.next();
        let band = a.run(x, 5200.0) - b.run(x, 900.0);
        let e = (-18.0 * t).exp() + if t < 0.03 { ((t * 100.0).fract() * -5.0).exp() * 0.8 } else { 0.0 };
        g * band * e
    });
}

fn hat(m: &mut Mix, at: f32, g: f32, open: bool, n: &mut Noise) {
    let mut lo = Low::default();
    m.add(at, if open { 0.2 } else { 0.06 }, 0.15, |t| {
        let x = n.next();
        g * (x - lo.run(x, 7500.0)) * (-t * if open { 18.0 } else { 70.0 }).exp()
    });
}

/// A chord of soft saws.
fn stab(m: &mut Mix, at: f32, len: f32, notes: &[f32], g: f32, bright: f32) {
    for (i, n) in notes.iter().enumerate() {
        for (d, pan) in [(-0.09, -0.5), (0.0, 0.0), (0.09, 0.5)] {
            let (f, mut lo) = (hz(n + d), Low::default());
            m.add(at, len, pan, |t| {
                let e = (t * 200.0).min(1.0) * (-t * 3.2 / len).exp() * ((len - t) * 30.0).min(1.0);
                g * lo.run(saw(f * t + i as f32 * 0.31 + d), 300.0 + bright * (-t * 5.0 / len).exp()) * e
            });
        }
    }
}

fn pluck(m: &mut Mix, at: f32, note: f32, g: f32, pan: f32) {
    let f = hz(note);
    // With two echoes, each on the other side.
    for (k, (d, v)) in [(0.0, 1.0), (0.375, 0.38), (0.75, 0.16)].into_iter().enumerate() {
        let p = if k % 2 == 0 { pan } else { -pan };
        m.add(at + d, 0.5, p, |t| g * v * ((TAU * f * t).sin() + 0.35 * (TAU * f * 2.0 * t).sin() * (-14.0 * t).exp() + 0.12 * (TAU * f * 3.0 * t).sin() * (-22.0 * t).exp()) * (-7.0 * t).exp() * (t * 600.0).min(1.0));
    }
}

fn boom(m: &mut Mix, at: f32, g: f32) {
    m.add(at, 2.6, 0.0, |t| g * (TAU * (41.0 * t + 1.6 * (1.0 - (-14.0 * t).exp()))).sin() * (-1.9 * t).exp() * (t * 400.0).min(1.0));
}

fn main() {
    let n = (LENGTH * RATE) as usize;
    let mut drums = Mix { l: vec![0.0; n], r: vec![0.0; n] };
    let mut tune = Mix { l: vec![0.0; n], r: vec![0.0; n] };
    let mut noise = Noise(0x1234_5678);
    let beat = 0.5;
    // A minor, F, C, G: two seconds each.
    let chords = [[57.0, 60.0, 64.0, 67.0], [53.0, 57.0, 60.0, 64.0], [55.0, 60.0, 64.0, 67.0], [55.0, 59.0, 62.0, 66.0]];
    let roots = [33.0, 29.0, 36.0, 31.0];

    // The three lines: a low hit each, a drone under them, and a rise into the drop.
    for (at, root) in [(0.2, 33.0), (1.25, 31.0), (2.25, 29.0)] {
        boom(&mut drums, at, 0.5);
        stab(&mut tune, at, 0.9, &[root + 24.0, root + 31.0, root + 36.0], 0.05, 1800.0);
    }
    for (i, k) in (0..16).map(|i| (i, i as f32 * 0.25)) {
        hat(&mut drums, k, if i % 2 == 0 { 0.05 } else { 0.1 }, false, &mut noise);
    }
    let mut lo = Low::default();
    drums.add(2.6, 1.4, 0.0, |t| {
        let u = t / 1.4;
        0.24 * u * u * lo.run(noise.next(), 300.0 + 9000.0 * u * u)
    });
    for i in 0..8 {
        clap(&mut drums, 3.0 + i as f32 * 0.125, 0.05 + i as f32 * 0.025, &mut noise);
    }

    boom(&mut drums, DROP, 0.75);
    let mut crash = Low::default();
    drums.add(DROP, 2.2, 0.0, |t| {
        let x = noise.next();
        0.13 * (x - crash.run(x, 3800.0)) * (-2.6 * t).exp()
    });
    let beats = ((NUMBERS - DROP) / beat) as usize;
    for i in 0..beats {
        let at = DROP + i as f32 * beat;
        let bar = (i / 4) % 4;
        // Held back under the first scene, and for a beat before the dock's and the numbers'.
        let full = i >= 4 && i != beats - 1;
        if full || i % 4 == 0 {
            kick(&mut drums, at, 0.85);
        }
        if full && i % 2 == 1 {
            clap(&mut drums, at, 0.34, &mut noise);
        }
        hat(&mut drums, at + 0.25, 0.16, true, &mut noise);
        if i >= 8 {
            hat(&mut drums, at + 0.125, 0.07, false, &mut noise);
            hat(&mut drums, at + 0.375, 0.09, false, &mut noise);
        }
        // Bass between the kicks.
        for (o, v) in [(0.125, 0.7), (0.25, 1.0), (0.375, 0.8)] {
            let (f, mut lo) = (hz(roots[bar]), Low::default());
            tune.add(at + o, 0.15, 0.0, |t| 0.3 * v * lo.run(saw(f * t) + 0.8 * (TAU * f * t).sin(), 520.0 * (-6.0 * t).exp() + 180.0) * (t * 300.0).min(1.0) * ((0.15 - t) * 60.0).min(1.0));
        }
        if i % 4 == 0 {
            stab(&mut tune, at, 1.9, &chords[bar], 0.042, 2300.0);
        }
        if matches!(i % 8, 3 | 6) {
            stab(&mut tune, at + 0.25, 0.35, &chords[bar], 0.05, 4200.0);
        }
        // The tune: the chord's notes up and down.
        if i >= 4 {
            let order = [0, 2, 1, 3, 2, 3, 1, 2];
            for k in 0..2 {
                let note = chords[bar][order[(i * 2 + k) % 8]] + 12.0 + if (i / 16) % 2 == 1 && k == 1 { 12.0 } else { 0.0 };
                pluck(&mut tune, at + k as f32 * 0.25, note, 0.085, if k == 0 { -0.35 } else { 0.35 });
            }
        }
    }
    // Four numbers, four hits; then the name.
    for (i, c) in chords.iter().enumerate() {
        let at = NUMBERS + i as f32 * beat;
        kick(&mut drums, at, 0.95);
        clap(&mut drums, at, 0.3, &mut noise);
        stab(&mut tune, at, 0.42, c, 0.075, 5200.0);
    }
    boom(&mut drums, NAME, 0.8);
    stab(&mut tune, NAME, 3.1, &[45.0, 57.0, 60.0, 64.0, 71.0], 0.06, 3000.0);
    let mut lo = Low::default();
    drums.add(NAME, 2.4, 0.0, |t| {
        let x = noise.next();
        0.12 * (x - lo.run(x, 4200.0)) * (-2.4 * t).exp()
    });
    for (i, k) in [69.0, 72.0, 76.0, 79.0, 83.0].iter().enumerate() {
        pluck(&mut tune, NAME + 0.25 * i as f32, *k, 0.08, if i % 2 == 0 { -0.4 } else { 0.4 });
    }

    // The tune makes room for each kick.
    let duck = |t: f32| {
        if !(DROP + 2.0..NUMBERS).contains(&t) {
            return 1.0;
        }
        let p = (t / beat).fract() * beat;
        0.35 + 0.65 * (p / 0.22).min(1.0)
    };
    let mut out = Vec::with_capacity(44 + n * 4);
    let size = (n * 4) as u32;
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(48000u32.to_le_bytes());
    out.extend(192000u32.to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    let (mut peak, mut sum) = (0f32, 0f64);
    for i in 0..n {
        let t = i as f32 / RATE;
        let end = ((LENGTH - t) / 0.5).min(1.0);
        for (d, m) in [(&drums.l, &tune.l), (&drums.r, &tune.r)] {
            // Soft at the top, so nothing clips.
            let v = ((d[i] + m[i] * duck(t)) * 1.25).tanh() * 0.89 * end;
            peak = peak.max(v.abs());
            sum += (v * v) as f64;
            out.extend(((v * 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(std::env::args().nth(1).expect("where to"), out).expect("written");
    println!("music: peak {peak:.2}, loudness {:.1} dB", 10.0 * (sum / (n * 2) as f64).log10());
}
