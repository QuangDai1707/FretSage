//! A plucked-string sound, so learners can hear a tab before playing it: clean, or
//! through a distorted amp.

use crate::amp;
use crate::phrase::{self, Track};
use crate::tab::{Tab, Technique};
use crate::tuner::midi_to_hz;
use std::f64::consts::TAU;

/// Renders the whole tab as clean mono sound. Sample 0 is beat 0.
pub fn render(tab: &Tab, sample_rate: f64) -> Vec<f32> {
    let mut out = strings(tab, sample_rate, false, |_| true);
    // Big chords add up. Turn everything down together so that nothing is cut off.
    let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    if peak > 0.95 {
        out.iter_mut().for_each(|s| *s *= 0.95 / peak);
    }
    out
}

/// The same, as a distorted electric guitar.
pub fn render_metal(tab: &Tab, sample_rate: f64) -> Vec<f32> {
    render_metal_where(tab, sample_rate, |_| true)
}

/// Only the notes whose place in the tab passes `play`. The rest stay silent.
pub(crate) fn render_metal_where(tab: &Tab, sample_rate: f64, play: impl Fn(usize) -> bool) -> Vec<f32> {
    let mut out = strings(tab, sample_rate, true, play);
    if out.iter().any(|&s| s != 0.0) {
        amp::metal(&mut out, sample_rate);
    }
    out
}

/// `damped`: distortion makes quiet sounds loud, so muted notes have to die away faster.
fn strings(tab: &Tab, sample_rate: f64, damped: bool, play: impl Fn(usize) -> bool) -> Vec<f32> {
    let per_beat = 60.0 / tab.bpm * sample_rate;
    let tail = sample_rate * 0.5;
    let mut out = vec![0.0f32; (tab.beats() * per_beat + tail) as usize];
    let mut done = vec![false; tab.notes.len()];
    for i in 0..tab.notes.len() {
        if done[i] || !play(i) {
            continue;
        }
        let chain: Vec<usize> = phrase::follow(tab, i).into_iter().take_while(|&k| play(k)).collect();
        chain.iter().for_each(|&k| done[k] = true);
        let start = (tab.notes[i].beat * per_beat) as usize;
        let sound = voice(tab, i, &Track::new(tab, &chain), sample_rate, damped);
        // The pick or the hand touches the string just before the next stroke.
        let fade = (sample_rate * 0.025).min(sound.len() as f64 / 3.0) as f32;
        for (k, s) in sound.iter().enumerate() {
            let release = ((sound.len() - k) as f32 / fade).min(1.0);
            out[start + k] += s * release * 0.3;
        }
    }
    out
}

/// One pick, with everything the string does until it stops.
fn voice(tab: &Tab, i: usize, track: &Track, sample_rate: f64, damped: bool) -> Vec<f32> {
    let note = &tab.notes[i];
    let hz = midi_to_hz(tab.midi(note) as f64);
    let plain = Pluck { hz, ring: 14.0 * (82.0 / hz).powf(0.3), bright: 1.0, noise: 0.35, volume: 1.0, seed: i };
    let ring = |pluck: Pluck| pluck.play(track, sample_rate);
    let (mut sound, volume, fade) = match note.technique {
        Technique::PalmMute if damped => (ring(plain), 1.5, 16.0),
        Technique::PalmMute => (ring(plain), 1.2, 7.0),
        // Skin on the string: a scratch and a thump.
        Technique::Dead => (ring(Pluck { ring: 0.2, noise: 1.0, ..plain }), 1.1, 70.0),
        Technique::Harmonic => (ring(Pluck { ring: 10.0, bright: 0.4, noise: 0.1, ..plain }), 0.9, 0.0),
        Technique::Pinch => {
            // The thumb takes most of the note away and leaves one high overtone to scream.
            let times = [6.0, 5.0, 4.0, 3.0].into_iter().find(|t| t * hz < 1_300.0).unwrap_or(3.0);
            let mut low = ring(Pluck { volume: 0.4, ..plain });
            let high = ring(Pluck { hz: hz * times, ring: 8.0, bright: 0.6, noise: 0.2, volume: 0.9, seed: i + 1 });
            low.iter_mut().zip(high).for_each(|(l, h)| *l += h);
            (low, 1.0, 0.0)
        }
        t if t.unpicked() => (ring(Pluck { bright: 0.5, noise: 0.1, volume: 0.7, ..plain }), 1.0, 0.0),
        _ => (ring(plain), 1.0, 0.0),
    };
    if damped && note.technique == Technique::PalmMute {
        // The hand takes the brightness out of the string.
        let keep = (-TAU * 900.0 / sample_rate).exp() as f32;
        let mut dull = 0.0;
        for s in &mut sound {
            dull = *s + keep * (dull - *s);
            *s = dull;
        }
    }
    // No two picks are equally hard.
    let volume = volume * (1.0 + 0.06 * phrase::vary(i));
    // A string is loud for a moment and then rings on more quietly.
    let shape = |(k, s): (usize, f32)| {
        let t = k as f64 / sample_rate;
        s * volume * ((-t * fade).exp() * (0.5 + 0.6 * (-t / 0.12).exp())) as f32
    };
    sound.into_iter().enumerate().map(shape).collect()
}

#[derive(Clone, Copy)]
struct Pluck {
    hz: f64,
    /// Seconds until the sound is a thousand times quieter.
    ring: f64,
    /// 1 is a hard pick, less is a soft finger.
    bright: f32,
    /// How much of the pick is scratch.
    noise: f32,
    volume: f32,
    seed: usize,
}

impl Pluck {
    /// A wave that runs round a loop as long as the string, and loses its edge on the way.
    fn play(&self, track: &Track, sample_rate: f64) -> Vec<f32> {
        // How much of the sample before is mixed in on every round: the loss of brightness.
        let soft = (0.5 * (110.0 / self.hz).powf(0.4)).clamp(0.2, 0.5) as f32;
        let delay = |frets: f32| sample_rate / (self.hz * 2f64.powf(frets as f64 / 12.0)) - soft as f64;
        let count = (track.seconds * sample_rate) as usize;
        let mut line = vec![0.0f32; (delay(-30.0) as usize + 8).next_power_of_two()];
        let mask = line.len() - 1;
        let keep = 10f64.powf(-3.0 / (self.ring * self.hz)) as f32;

        // Where the pick and the fingers push: (first sample, shape).
        let mut pushes = vec![(0usize, self.push(delay(0.0), self.bright, self.noise, self.volume, 0.2, 0))];
        for (k, &(at, technique)) in track.joins.iter().enumerate() {
            let (bright, noise, volume, place) = match technique {
                // The finger drops on the fret.
                Technique::Hammer => (0.35, 0.15, 0.3, 0.4),
                // The finger pulls the string sideways a little, like a soft pick.
                Technique::PullOff => (0.7, 0.1, 0.38, 0.25),
                Technique::Tap => (0.6, 0.2, 0.5, 0.45),
                _ => continue,
            };
            let length = delay(track.at(at + 0.01));
            pushes.push(((at * sample_rate) as usize, self.push(length, bright, noise, volume * self.volume, place, k + 1)));
        }
        let mut scrape = Noise::new(self.seed + 77);
        let (mut push, mut before) = (0, 0.0f32);
        // The pickup hears the string at one place, where some overtones are missing.
        let pickup = 0.22;
        let block = (sample_rate / phrase::STEPS) as usize;
        let mut now = delay(track.at(0.0));
        let mut turn = 0.0;
        (0..count)
            .map(|n| {
                if n % block == 0 {
                    let next = delay(track.at((n + block) as f64 / sample_rate));
                    turn = (next - now) / block as f64;
                }
                now += turn;
                let read = |delay: f64| {
                    let whole = delay as usize - 1;
                    let f = (delay - whole as f64) as f32;
                    let s = |k: usize| line[n.wrapping_sub(whole + k) & mask];
                    // A curve through four points, so that the pitch is exact and the edge stays.
                    s(0) * (f - 1.0) * (f - 2.0) * (f - 3.0) / -6.0
                        + s(1) * f * (f - 2.0) * (f - 3.0) / 2.0
                        + s(2) * f * (f - 1.0) * (f - 3.0) / -2.0
                        + s(3) * f * (f - 1.0) * (f - 2.0) / 6.0
                };
                let back = read(now);
                let mut value = keep * ((1.0 - soft) * back + soft * before);
                before = back;
                while push + 1 < pushes.len() && n >= pushes[push + 1].0 {
                    push += 1;
                }
                value += pushes[push].1.get(n - pushes[push].0).copied().unwrap_or(0.0);
                let t = n as f64 / sample_rate;
                if track.slides.iter().any(|s| t >= s.0 && t < s.1) {
                    value += 0.02 * scrape.next();
                }
                let heard = value - 0.25 * read((now * pickup).max(2.0));
                line[n & mask] = value;
                heard
            })
            .collect()
    }

    /// One round of the string, as it looks when it is let go at `place` along its length.
    fn push(&self, length: f64, bright: f32, noise: f32, volume: f32, place: f64, k: usize) -> Vec<f32> {
        let n = length.round().max(4.0) as usize;
        let corner = ((n as f64 * place) as usize).max(1);
        let mut scratch = Noise::new(self.seed * 31 + k);
        let mut shape = |smooth: f32, noisy: bool| -> Vec<f32> {
            let raw: Vec<f32> = (0..n)
                .map(|i| match (noisy, i < corner) {
                    (true, _) => scratch.next(),
                    (false, true) => 1.0,
                    (false, false) => -(corner as f32) / (n - corner) as f32,
                })
                .collect();
            // Twice round, so that the start and the end fit together.
            let mut s = 0.0;
            let mut out: Vec<f32> = raw.iter().chain(&raw).map(|x| { s += smooth * (x - s); s }).skip(n).collect();
            let mean = out.iter().sum::<f32>() / n as f32;
            let size = (out.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n as f32).sqrt().max(1e-6);
            out.iter_mut().for_each(|x| *x = (*x - mean) / size);
            out
        };
        let pick = shape(0.6 * bright, false);
        let scratch = shape(0.5 * bright, true);
        pick.iter().zip(&scratch).map(|(p, s)| 0.45 * volume * (p * (1.0 - noise) + s * noise)).collect()
    }
}

struct Noise(u32);

impl Noise {
    fn new(seed: usize) -> Self {
        Self((seed as u32).wrapping_mul(0x9E37_79B9) ^ 0x2545_F491 | 1)
    }

    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listen::detect_pitch;
    use crate::tab::{Note, STANDARD_TUNING};
    use crate::tuner::hz_to_midi;

    #[test]
    fn plays_in_tune() {
        for (string, open) in STANDARD_TUNING.into_iter().enumerate() {
            for fret in [0, 5, 12] {
                let tab = Tab::new("t", 60.0, vec![Note::new(0.0, 1.0, string, fret)]);
                let sound = render(&tab, 48_000.0);
                let hz = detect_pitch(&sound[4_800..9_600], 48_000.0).expect("a pitch");
                let cents = (hz_to_midi(hz) - (open + fret) as f64) * 100.0;
                assert!(cents.abs() < 8.0, "string {string} fret {fret}: {cents} cents");
            }
        }
    }

    #[test]
    fn never_clips() {
        for tab in crate::exercises::all() {
            assert!(render(&tab, 48_000.0).iter().all(|s| s.abs() < 1.0));
            assert!(render_metal(&tab, 48_000.0).iter().all(|s| s.abs() < 0.6));
        }
    }

    #[test]
    fn techniques_reach_their_pitch_without_a_new_pick() {
        use Technique::*;
        // (technique, frets above the first note when it has arrived)
        for (technique, to) in [(Hammer, 4), (PullOff, -3), (Tap, 7), (Slide, 5), (Bend, 1), (FullBend, 2)] {
            for string in [1, 2, 3, 4, 5] {
                let first = Note::new(0.0, 1.0, string, 5);
                let fret = if technique.unpicked() { (5 + to) as u8 } else { 5 };
                let second = Note { technique, ..Note::new(1.0, 1.0, string, fret) };
                let tab = Tab::new("t", 60.0, vec![first, second]);
                for sound in [render(&tab, 48_000.0), render_metal(&tab, 48_000.0)] {
                    let hz = detect_pitch(&sound[72_000..76_800], 48_000.0)
                        .unwrap_or_else(|| panic!("{technique:?} on string {string}: {}", level(&sound[72_000..76_800])));
                    let off = (hz_to_midi(hz) - (STANDARD_TUNING[string] + 5) as f64 - to as f64) * 100.0;
                    assert!(off.abs() < 12.0, "{technique:?} on string {string}: {off} cents");
                }
                if technique.unpicked() {
                    // The same two notes, both picked, jump much more.
                    let picked = Tab::new("t", 60.0, vec![first, Note { technique: Plain, ..second }]);
                    let jump = |tab| { let s = render(tab, 48_000.0); level(&s[48_100..50_000]) / level(&s[45_000..47_000]) };
                    assert!(jump(&tab) < jump(&picked), "{technique:?} on string {string}");
                }
            }
        }
    }

    fn level(sound: &[f32]) -> f32 {
        (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
    }

    #[test]
    fn metal_is_in_tune_and_sustains() {
        for (string, open) in STANDARD_TUNING.into_iter().enumerate() {
            let tab = Tab::new("t", 60.0, vec![Note::new(0.0, 2.0, string, 3)]);
            let (clean, metal) = (render(&tab, 48_000.0), render_metal(&tab, 48_000.0));
            let hz = detect_pitch(&metal[9_600..14_400], 48_000.0).expect("a pitch");
            let cents = (hz_to_midi(hz) - (open + 3) as f64) * 100.0;
            assert!(cents.abs() < 10.0, "string {string}: {cents} cents");
            let kept = |s: &[f32]| level(&s[48_000..52_800]) / level(&s[2_400..7_200]);
            assert!(kept(&metal) > kept(&clean), "string {string}: distortion holds a note longer");
        }
    }

    #[test]
    fn metal_mutes_and_rests_stay_tight() {
        let mut mute = Note::new(0.0, 1.0, 5, 0);
        mute.technique = Technique::PalmMute;
        let open = Note::new(2.0, 1.0, 5, 0);
        let sound = render_metal(&Tab::new("t", 60.0, vec![mute, open]), 48_000.0);
        let at = |seconds: f64| level(&sound[(seconds * 48_000.0) as usize..][..4_800]);
        assert!(at(0.02) > 0.05, "a mute is still heard: {}", at(0.02));
        assert!(at(0.4) < at(0.02) * 0.2, "a mute is short: {} then {}", at(0.02), at(0.4));
        assert!(at(2.4) > at(2.02) * 0.4, "an open note rings: {} then {}", at(2.02), at(2.4));
        assert!(at(1.5) < 0.002, "a rest is quiet: {}", at(1.5));
    }
}
