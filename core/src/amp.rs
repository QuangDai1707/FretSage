//! A high-gain guitar amp and its speaker, for the example sound.
//!
//! The order matters as much as the parts: thin out the bass, distort, then let the
//! speaker take away the fizz.

use std::f64::consts::TAU;

/// How hard the sound is pushed into the two distortion stages.
const GAIN: f32 = 14.0;
const SECOND_GAIN: f32 = 4.0;
/// The distortion works on this many points per sample. Otherwise the overtones that
/// are too high to store would come back as wrong, harsh notes.
const FINER: usize = 4;
const LOUDEST: f32 = 0.5;

/// A standard two-pole filter. Low pitches at a high rate need the precision of f64.
#[derive(Clone)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

enum Shape {
    LowPass,
    HighPass,
    /// Lifts or lowers the sound around one pitch, in decibels.
    Peak(f64),
}

impl Filter {
    fn new(shape: Shape, hz: f64, q: f64, sample_rate: f64) -> Self {
        let w = TAU * hz / sample_rate;
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * q));
        let (b, a) = match shape {
            Shape::LowPass => ([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
            Shape::HighPass => ([(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
            Shape::Peak(db) => {
                let g = 10f64.powf(db / 40.0);
                ([1.0 + alpha * g, -2.0 * cos, 1.0 - alpha * g], [1.0 + alpha / g, -2.0 * cos, 1.0 - alpha / g])
            }
        };
        Self { b: b.map(|x| x / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [0.0; 2] }
    }

    fn next(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y as f32
    }
}

/// Soft clipping, a little uneven like a tube.
fn tube(x: f32) -> f32 {
    let x = x + 0.15;
    // Close to tanh, but much faster.
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// Plays a clean guitar through the amp.
pub fn metal(sound: &mut [f32], sample_rate: f64) {
    let parts = std::thread::available_parallelism().map_or(2, |n| n.get());
    in_parts(sound, sample_rate, parts);
    let peak = sound.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    if peak > 0.0 {
        sound.iter_mut().for_each(|s| *s *= LOUDEST / peak);
    }
}

/// Works on several parts at once, so that a long song starts without a wait. Each part
/// begins a little early, and by its real start the filters have settled.
fn in_parts(sound: &mut [f32], sample_rate: f64, parts: usize) {
    let clean = sound.to_vec();
    let early = (sample_rate * 0.25) as usize;
    let size = sound.len().div_ceil(parts).max(early);
    std::thread::scope(|s| {
        for (i, out) in sound.chunks_mut(size).enumerate() {
            let clean = &clean;
            s.spawn(move || {
                let start = i * size;
                let from = start.saturating_sub(early);
                let mut part = clean[from..start + out.len()].to_vec();
                distort(&mut part, sample_rate);
                out.copy_from_slice(&part[start - from..]);
            });
        }
    });
}

fn distort(sound: &mut [f32], sample_rate: f64) {
    use Shape::{HighPass, LowPass, Peak};
    let filter = |shape, hz, q| Filter::new(shape, hz, q, sample_rate);
    let mut before = [filter(HighPass, 110.0, 0.7), filter(Peak(7.0), 800.0, 0.7), filter(LowPass, 6_500.0, 0.7)];
    let fine_rate = sample_rate * FINER as f64;
    let mut between = Filter::new(HighPass, 90.0, 0.7, fine_rate);
    let smooth = Filter::new(LowPass, sample_rate * 0.4, 0.7, fine_rate);
    let mut smooth = [smooth.clone(), smooth];
    // The speaker: a thump, less boxiness, some bite, and almost nothing above 5 kHz.
    let mut speaker = [
        filter(HighPass, 75.0, 0.8),
        filter(Peak(4.0), 120.0, 1.0),
        filter(Peak(-5.0), 450.0, 0.8),
        filter(Peak(5.0), 2_400.0, 1.0),
        filter(LowPass, 4_800.0, 0.9),
        filter(LowPass, 5_200.0, 0.6),
    ];
    let mut last = 0.0f32;
    for s in sound.iter_mut() {
        let x = before.iter_mut().fold(*s, |x, f| f.next(x));
        let mut out = 0.0;
        for k in 1..=FINER {
            let fine = last + (x - last) * k as f32 / FINER as f32;
            let first = between.next(tube(fine * GAIN));
            out = smooth.iter_mut().fold(tube(first * SECOND_GAIN), |x, f| f.next(x));
        }
        last = x;
        *s = speaker.iter_mut().fold(out, |x, f| f.next(x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_join_without_a_seam() {
        let tone = |i: usize| (i as f64 * 110.0 * TAU / 48_000.0).sin() as f32 * 0.2;
        let mut whole: Vec<f32> = (0..96_000).map(tone).collect();
        let mut split = whole.clone();
        in_parts(&mut whole, 48_000.0, 1);
        in_parts(&mut split, 48_000.0, 5);
        let worst = whole.iter().zip(&split).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 0.001, "{worst}");
        in_parts(&mut [], 48_000.0, 4);
    }
}
