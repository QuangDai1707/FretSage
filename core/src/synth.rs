//! A plucked-string sound, so learners can hear a tab before playing it: clean, or
//! through a distorted amp.

use crate::amp;
use crate::tab::{Note, Tab, Technique};
use crate::tuner::midi_to_hz;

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

/// When a note stops, in beats. A string can only ring until it is played again.
pub(crate) fn end_beat(tab: &Tab, i: usize) -> f64 {
    let note = &tab.notes[i];
    let next = tab.notes[i + 1..].iter().find(|n| n.string == note.string && n.beat > note.beat);
    (note.beat + note.length).min(next.map_or(f64::INFINITY, |n| n.beat))
}

/// A slide starts at the pitch of the note before it on that string: how many frets away?
pub(crate) fn glide(tab: &Tab, i: usize) -> f64 {
    let note = &tab.notes[i];
    let from = tab.notes[..i].iter().rev().find(|n| n.string == note.string && n.beat < note.beat);
    match (note.technique, from) {
        (Technique::Slide, Some(n)) => n.fret as f64 - note.fret as f64,
        _ => 0.0,
    }
}

/// How many frets too high the string is, `t` seconds after it was played.
pub(crate) fn pitch_at(technique: Technique, glide: f64, t: f64) -> f64 {
    match technique {
        Technique::Bend => ((t - 0.08) / 0.15).clamp(0.0, 1.0),
        Technique::Vibrato => 0.35 * (1.0 - (t * 5.5 * std::f64::consts::TAU).cos()) / 2.0,
        Technique::Slide => glide * (1.0 - t / 0.06).max(0.0),
        _ => 0.0,
    }
}

/// `damped`: distortion makes quiet sounds loud, so muted notes have to die away faster.
fn strings(tab: &Tab, sample_rate: f64, damped: bool, play: impl Fn(usize) -> bool) -> Vec<f32> {
    let per_beat = 60.0 / tab.bpm * sample_rate;
    let tail = sample_rate * 0.5;
    let mut out = vec![0.0f32; (tab.beats() * per_beat + tail) as usize];
    for (i, note) in tab.notes.iter().enumerate() {
        if !play(i) {
            continue;
        }
        let start = (note.beat * per_beat) as usize;
        let length = ((end_beat(tab, i) * per_beat) as usize).saturating_sub(start);
        let fade = (sample_rate * 0.01) as usize;
        for (k, s) in voice(tab, note, glide(tab, i), length, sample_rate, damped).into_iter().enumerate() {
            let release = ((length - k) as f32 / fade as f32).min(1.0);
            out[start + k] += s * release * 0.3;
        }
    }
    out
}

/// One note, with its technique.
fn voice(tab: &Tab, note: &Note, glide: f64, length: usize, sample_rate: f64, damped: bool) -> Vec<f32> {
    let hz = midi_to_hz(tab.midi(note) as f64);
    let pitch = |t: f64| pitch_at(note.technique, glide, t);
    let mut sound: Vec<f32> = match note.technique {
        Technique::Bend | Technique::Vibrato | Technique::Slide => {
            let source: Vec<f32> = pluck(hz, length * 2 + 2, sample_rate).collect();
            let mut at = 0.0f64;
            (0..length)
                .map(|k| {
                    let i = (at as usize).min(source.len() - 2);
                    let part = (at - i as f64).min(1.0) as f32;
                    at += 2f64.powf(pitch(k as f64 / sample_rate) / 12.0);
                    source[i] * (1.0 - part) + source[i + 1] * part
                })
                .collect()
        }
        _ => pluck(hz, length, sample_rate).collect(),
    };
    if damped && note.technique == Technique::PalmMute {
        // The hand takes the brightness out of the string.
        let keep = (-std::f64::consts::TAU * 900.0 / sample_rate).exp() as f32;
        let mut dull = 0.0;
        for s in &mut sound {
            dull = *s + keep * (dull - *s);
            *s = dull;
        }
    }
    let (volume, fade) = match note.technique {
        Technique::PalmMute if damped => (1.5, 22.0),
        Technique::PalmMute => (1.2, 7.0),
        Technique::Dead => (1.0, 120.0),
        Technique::Hammer | Technique::PullOff => (0.7, 0.0),
        _ => (1.0, 0.0),
    };
    let shape = |(k, s): (usize, f32)| s * volume * (-(k as f64 / sample_rate) * fade).exp() as f32;
    sound.into_iter().enumerate().map(shape).collect()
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
            assert!(render_metal(&tab, 48_000.0).iter().all(|s| s.abs() < 0.6));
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
