//! Hears single notes in microphone or guitar-cable sound.

use crate::tuner::hz_to_midi;

const WINDOW: usize = 1024;
const HOP: usize = 512;
/// Below this loudness we treat the input as silence.
pub const GATE: f32 = 0.006;
/// An octave below the low E string: a power chord's combined wave repeats at half
/// the speed of its root, so this is where an open E power chord shows up.
const LOWEST_HZ: f64 = 38.0;
const HIGHEST_HZ: f64 = 1400.0;

/// Finds the pitch of a sound with the YIN method. Needs roughly 40 ms of audio.
pub fn detect_pitch(samples: &[f32], sample_rate: f64) -> Option<f64> {
    let max_lag = (sample_rate / LOWEST_HZ) as usize;
    let min_lag = (sample_rate / HIGHEST_HZ) as usize;
    if min_lag < 2 || samples.len() < WINDOW + max_lag + 1 || rms(samples) < GATE {
        return None;
    }
    // How different is the sound from itself, shifted by each lag?
    let mut sum = 0.0f64;
    let mut diff = vec![1.0f64; max_lag + 1];
    for lag in 1..=max_lag {
        let d = difference(&samples[..WINDOW], &samples[lag..lag + WINDOW]);
        sum += d as f64;
        diff[lag] = if sum > 0.0 { d as f64 * lag as f64 / sum } else { 1.0 };
    }
    // First clear dip, followed down to its lowest point.
    let mut lag = (min_lag..max_lag).find(|&l| diff[l] < 0.15)?;
    while lag + 1 < max_lag && diff[lag + 1] < diff[lag] {
        lag += 1;
    }
    let (a, b, c) = (diff[lag - 1], diff[lag], diff[lag + 1]);
    let bend = a - 2.0 * b + c;
    let shift = if bend.abs() > 1e-12 { (0.5 * (a - c) / bend).clamp(-1.0, 1.0) } else { 0.0 };
    Some(sample_rate / (lag as f64 + shift))
}

/// Sum of squared differences. Adding in eight lanes lets the processor do eight at a time.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            lanes[i] += (a[i] - b[i]) * (a[i] - b[i]);
        }
    }
    lanes.iter().sum()
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    /// Seconds since listening started, at the moment the string was picked.
    pub time: f64,
    /// The note, if the sound had one clear pitch.
    pub midi: Option<u8>,
    /// For every pick, a second report follows once the sound has settled: how strong
    /// each of the twelve note names is in it, C first. They add up to 1.
    pub mix: Option<[f32; 12]>,
}

impl Heard {
    pub fn note(time: f64, midi: u8) -> Self {
        Self { time, midi: Some(midi), mix: None }
    }
}

/// After a pick, skip its noise, then listen this long to name the notes of a chord.
const MIX_SKIP: f64 = 0.01;
const MIX_SECONDS: f64 = 0.09;

/// How strong each note name is. Looks at the overtones from E4 up, because low notes
/// are too close together to tell apart in such a short time.
fn note_mix(samples: &[f32], sample_rate: f64) -> [f32; 12] {
    let mut mix = [0.0f32; 12];
    let count = samples.len() as f64;
    for midi in 64..=88u8 {
        let step = std::f64::consts::TAU * crate::tuner::midi_to_hz(midi as f64) / sample_rate;
        let turn = 2.0 * step.cos();
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (i, s) in samples.iter().enumerate() {
            let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / count).cos();
            (a, b) = (*s as f64 * window + turn * a - b, a);
        }
        mix[midi as usize % 12] += (a * a + b * b - turn * a * b).max(0.0).sqrt() as f32;
    }
    let total = mix.iter().sum::<f32>().max(1e-9);
    mix.map(|m| m / total)
}

/// Reports each newly picked note once, however long it rings.
pub struct Listener {
    sample_rate: f64,
    buffer: Vec<f32>,
    /// Samples that have been consumed from the front of `buffer`.
    consumed: u64,
    frame: usize,
    /// Loudness of the newest few milliseconds.
    pub loudness: f32,
    /// Time of a pick whose pitch is not known yet.
    pending: Option<f64>,
    /// Time of a pick whose mix of notes is not reported yet.
    strum: Option<f64>,
    /// The newest sound, long enough for `note_mix`.
    recent: Vec<f32>,
    last_pitch: Option<u8>,
    sounding: Option<u8>,
    /// Live pitch, for the tuner.
    pub pitch_hz: Option<f64>,
}

impl Listener {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            buffer: Vec::new(),
            consumed: 0,
            frame: WINDOW + (sample_rate / LOWEST_HZ) as usize + 2,
            loudness: 0.0,
            pending: None,
            strum: None,
            recent: Vec::new(),
            last_pitch: None,
            sounding: None,
            pitch_hz: None,
        }
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<Heard> {
        self.buffer.extend_from_slice(samples);
        let mut heard = Vec::new();
        let mut start = 0;
        while self.buffer.len() - start >= self.frame {
            let end = start + self.frame;
            heard.extend(self.step(start, end));
            heard.extend(self.strum(end));
            start += HOP;
        }
        self.buffer.drain(..start);
        self.consumed += start as u64;
        heard
    }

    fn strum(&mut self, end: usize) -> Option<Heard> {
        let length = (MIX_SECONDS * self.sample_rate) as usize;
        self.recent.extend_from_slice(&self.buffer[end - HOP..end]);
        self.recent.drain(..self.recent.len().saturating_sub(length));
        let now = (self.consumed + end as u64) as f64 / self.sample_rate;
        let time = self.strum.filter(|t| now - t >= MIX_SKIP + MIX_SECONDS)?;
        self.strum = None;
        Some(Heard { time, midi: None, mix: Some(note_mix(&self.recent, self.sample_rate)) })
    }

    fn step(&mut self, start: usize, end: usize) -> Option<Heard> {
        let newest = rms(&self.buffer[end - HOP..end]);
        let hop_time = (self.consumed + (end - HOP) as u64) as f64 / self.sample_rate;
        let picked = newest > GATE && newest > self.loudness * 1.5;
        self.loudness = newest;
        if picked && self.pending.is_none() {
            self.pending = Some(hop_time);
        }
        // A pick takes a few steps to reach full loudness; its first one is the start.
        if picked && self.strum.is_none() {
            self.strum = Some(hop_time);
        }
        if newest < GATE {
            self.sounding = None;
            self.last_pitch = None;
            self.pending = None;
            self.strum = None;
            self.pitch_hz = None;
            return None;
        }

        self.pitch_hz = detect_pitch(&self.buffer[start..end], self.sample_rate);
        let pitch = self.pitch_hz.map(|hz| hz_to_midi(hz).round() as u8);
        let steady = pitch.is_some() && pitch == self.last_pitch;
        self.last_pitch = pitch;
        let midi = pitch.filter(|_| steady)?;

        // The frame must be mostly new sound, or we would name the previous note.
        let settled = self.pending.is_none_or(|t| {
            (self.consumed + start as u64) as f64 / self.sample_rate + 0.012 >= t
        });
        let changed = self.sounding != Some(midi);
        if !settled || (self.pending.is_none() && !changed) {
            return None;
        }
        self.sounding = Some(midi);
        // A hammer-on has no pick, so its time is when the new pitch took over.
        let time = self.pending.take().unwrap_or(hop_time - self.frame as f64 / self.sample_rate / 2.0);
        Some(Heard::note(time, midi))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab::STANDARD_TUNING;
    use crate::tuner::midi_to_hz;

    const SR: f64 = 48_000.0;

    /// A rough guitar string: a fundamental, overtones and a fading tail.
    fn pluck(midi: u8, seconds: f64) -> Vec<f32> {
        let hz = midi_to_hz(midi as f64);
        (0..(seconds * SR) as usize)
            .map(|i| {
                let t = i as f64 / SR;
                let wave: f64 = [1.0, 0.6, 0.4, 0.2]
                    .iter()
                    .enumerate()
                    .map(|(k, g)| g * (t * hz * (k + 1) as f64 * std::f64::consts::TAU).sin())
                    .sum();
                (wave * 0.25 * (-t * 5.0).exp()) as f32
            })
            .collect()
    }

    #[test]
    fn hears_every_open_string_and_the_high_frets() {
        for midi in STANDARD_TUNING.into_iter().chain([76, 84]) {
            let hz = detect_pitch(&pluck(midi, 0.1), SR).expect("a pitch");
            let cents = (hz_to_midi(hz) - midi as f64) * 100.0;
            assert!(cents.abs() < 5.0, "midi {midi}: off by {cents} cents");
        }
    }

    #[test]
    fn silence_is_not_a_note() {
        assert_eq!(detect_pitch(&vec![0.0; 4096], SR), None);
        assert!(Listener::new(SR).push(&vec![0.0; 48_000]).is_empty());
    }

    #[test]
    fn reports_each_pick_once_at_the_right_time() {
        let played = [40u8, 40, 45, 64, 64];
        let mut sound = vec![0.0; 24_000];
        for midi in played {
            sound.extend(pluck(midi, 0.5));
        }
        let mut listener = Listener::new(SR);
        // Uneven chunks, as a real sound card delivers them.
        let heard: Vec<Heard> = sound.chunks(441).flat_map(|c| listener.push(c)).collect();
        assert_eq!(heard.iter().filter(|h| h.mix.is_some()).count(), played.len());
        let heard: Vec<Heard> = heard.into_iter().filter(|h| h.midi.is_some()).collect();
        assert_eq!(heard.iter().filter_map(|h| h.midi).collect::<Vec<_>>(), played);
        for (i, h) in heard.iter().enumerate() {
            let expected = 0.5 + i as f64 * 0.5;
            assert!((h.time - expected).abs() < 0.025, "pick {i} at {} not {expected}", h.time);
        }
    }
}
