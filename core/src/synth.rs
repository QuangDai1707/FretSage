//! A simple plucked-string sound, so learners can hear a tab before playing it.

use crate::tab::Tab;
use crate::tuner::midi_to_hz;

/// Renders the whole tab as mono sound. Sample 0 is beat 0.
pub fn render(tab: &Tab, sample_rate: f64) -> Vec<f32> {
    let per_beat = 60.0 / tab.bpm * sample_rate;
    let tail = sample_rate * 0.5;
    let mut out = vec![0.0f32; (tab.beats() * per_beat + tail) as usize];
    for (i, note) in tab.notes.iter().enumerate() {
        let start = (note.beat * per_beat) as usize;
        // A string can only ring until it is played again.
        let next = tab.notes[i + 1..]
            .iter()
            .find(|n| n.string == note.string && n.beat > note.beat)
            .map_or(f64::INFINITY, |n| n.beat);
        let end = (note.beat + note.length).min(next) * per_beat;
        let length = (end as usize).saturating_sub(start);
        let fade = (sample_rate * 0.01) as usize;
        for (k, s) in pluck(midi_to_hz(note.midi() as f64), length, sample_rate).enumerate() {
            let release = ((length - k) as f32 / fade as f32).min(1.0);
            out[start + k] += s * release * 0.3;
        }
    }
    out
}

/// Karplus-Strong: a burst of noise going round a loop as long as one wave.
fn pluck(hz: f64, length: usize, sample_rate: f64) -> impl Iterator<Item = f32> {
    // The averaging filter below adds half a sample of delay.
    let delay = sample_rate / hz - 0.5;
    let whole = delay.floor() as usize;
    let part = (delay - whole as f64) as f32;
    let mut seed = 0x2545_F491u32;
    let mut smooth = 0.0f32;
    let mut line: Vec<f32> = (0..whole + 2)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            smooth += 0.35 * (noise - smooth);
            smooth * 2.0
        })
        .collect();
    let mean = line.iter().sum::<f32>() / line.len() as f32;
    line.iter_mut().for_each(|s| *s -= mean);
    let mut at = 0;
    (0..length).map(move |_| {
        let n = line.len();
        // line[at] is the oldest sample: whole + 2 ago.
        let (c, b, a) = (line[at], line[(at + 1) % n], line[(at + 2) % n]);
        let value = 0.997 * 0.5 * ((1.0 - part) * (a + b) + part * (b + c));
        line[at] = value;
        at = (at + 1) % n;
        value
    })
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
        }
    }
}
