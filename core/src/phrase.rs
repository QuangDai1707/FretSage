//! Notes that share one pick. After a hammer-on, pull-off, tap or slide the same string
//! keeps ringing: only its pitch moves. This works out how.

use crate::tab::{Tab, Technique};

/// How many times per second the pitch is worked out.
pub const STEPS: f64 = 1_000.0;

/// The note at `first` and all that follow on the same string without a new pick.
pub fn follow(tab: &Tab, first: usize) -> Vec<usize> {
    let mut chain = vec![first];
    loop {
        let last = &tab.notes[chain[chain.len() - 1]];
        // These do not ring on, so what follows has to start by itself.
        if matches!(last.technique, Technique::PalmMute | Technique::Dead | Technique::Harmonic) {
            return chain;
        }
        let next = (chain[chain.len() - 1] + 1..tab.notes.len())
            .find(|&i| tab.notes[i].string == last.string && tab.notes[i].beat > last.beat);
        match next {
            Some(i) if tab.notes[i].technique.unpicked() && tab.notes[i].beat < last.beat + last.length + 1e-6 => chain.push(i),
            _ => return chain,
        }
    }
}

/// How one ringing string moves. Times are in seconds after its pick.
pub struct Track {
    pub seconds: f64,
    /// Every note after the first: when it starts, and how.
    pub joins: Vec<(f64, Technique)>,
    /// From when to when the finger slides along the string.
    pub slides: Vec<(f64, f64)>,
    /// Frets above the first note, `STEPS` times per second.
    frets: Vec<f32>,
}

impl Track {
    pub fn new(tab: &Tab, chain: &[usize]) -> Self {
        let per_beat = 60.0 / tab.bpm;
        let notes: Vec<_> = chain.iter().map(|&i| &tab.notes[i]).collect();
        let first = notes[0];
        let starts: Vec<f64> = notes.iter().map(|n| (n.beat - first.beat) * per_beat).collect();
        let last = chain[chain.len() - 1];
        let seconds = ((end_beat(tab, last) - first.beat) * per_beat).max(0.0);
        let end = |k: usize| starts.get(k + 1).copied().unwrap_or(seconds);
        let above = |k: usize| notes[k].fret as f64 - first.fret as f64;

        let mut slides = Vec::new();
        if first.technique == Technique::Slide {
            slides.push((0.0, (seconds * 0.4).min(0.09)));
        }
        for k in 1..notes.len() {
            if notes[k].technique == Technique::Slide {
                // The finger leaves early, to arrive on the beat.
                let way = (above(k) - above(k - 1)).abs();
                let time = (0.03 + 0.03 * way).min(0.25).min((starts[k] - starts[k - 1]) * 0.45);
                slides.push((starts[k] - time, starts[k]));
            }
        }

        let mut k = 0;
        let mut smooth: Option<f64> = None;
        let frets = (0..=(seconds * STEPS) as usize + 1)
            .map(|step| {
                let t = step as f64 / STEPS;
                while k + 1 < notes.len() && t >= starts[k + 1] {
                    k += 1;
                }
                let mut fret = above(k) + bend(notes[k].technique, t - starts[k], end(k) - starts[k]);
                let slide = slides.iter().find(|s| t >= s.0 && t < s.1);
                if let Some(&(from, to)) = slide {
                    let way = if from == 0.0 && first.technique == Technique::Slide && k == 0 {
                        // Nothing to slide from: come from two frets below.
                        fret -= 2.0;
                        2.0
                    } else {
                        above(k + 1) - above(k)
                    };
                    let moved = way.abs() * (t - from) / (to - from);
                    // The frets catch the string one after the other.
                    let step = moved.floor() + ease((moved.fract() - 0.5) / 0.5);
                    fret += step * way.signum();
                }
                let s = smooth.map_or(fret, |s| s + 0.35 * (fret - s));
                smooth = Some(s);
                s as f32
            })
            .collect();
        let joins = (1..notes.len()).map(|k| (starts[k], notes[k].technique)).collect();
        Self { seconds, joins, slides, frets }
    }

    /// Frets above the first note at this time.
    pub fn at(&self, t: f64) -> f32 {
        let at = t * STEPS;
        let i = (at as usize).min(self.frets.len() - 2);
        let part = (at - i as f64).min(1.0) as f32;
        self.frets[i] + (self.frets[i + 1] - self.frets[i]) * part
    }
}

/// When a note stops, in beats. A string can only ring until it is played again.
fn end_beat(tab: &Tab, i: usize) -> f64 {
    let note = &tab.notes[i];
    let next = tab.notes[i + 1..].iter().find(|n| n.string == note.string && n.beat > note.beat);
    (note.beat + note.length).min(next.map_or(f64::INFINITY, |n| n.beat))
}

/// Slow at both ends, like a hand.
fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How many frets higher the finger pushes the string, `t` seconds into a note.
fn bend(technique: Technique, t: f64, length: f64) -> f64 {
    let up = |frets: f64| frets * ease((t - 0.03) / (0.12 + 0.05 * frets).min(length * 0.4));
    match technique {
        Technique::Bend => up(1.0),
        Technique::FullBend => up(2.0),
        Technique::Release => {
            2.0 * (ease(t / (length * 0.3).min(0.25)) - ease((t / length - 0.5) / 0.25))
        }
        Technique::Vibrato | Technique::Pinch => {
            // The note settles first, then the hand starts to shake and gets faster.
            let t = (t - 0.12).max(0.0);
            let depth = 0.45 * ease(t / 0.3);
            let turns = 4.8 * t + 0.4 * t.min(1.0) * t.min(1.0);
            depth * (1.0 - (turns * std::f64::consts::TAU).cos()) / 2.0
        }
        _ => 0.0,
    }
}

/// A small difference between one pick and the next, from -1 to 1. Always the same for the same note.
pub fn vary(i: usize) -> f32 {
    let x = (i as u32).wrapping_add(1).wrapping_mul(0x9E37_79B9);
    let x = (x ^ (x >> 15)).wrapping_mul(0x85EB_CA6B);
    (x ^ (x >> 13)) as f32 / u32::MAX as f32 * 2.0 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab::Note;

    fn tab(notes: &[(f64, f64, u8, Technique)]) -> Tab {
        let note = |&(beat, length, fret, technique): &(f64, f64, u8, Technique)| Note { technique, ..Note::new(beat, length, 2, fret) };
        Tab::new("t", 60.0, notes.iter().map(note).collect())
    }

    #[test]
    fn only_unpicked_notes_share_a_pick() {
        use Technique::*;
        let t = tab(&[(0.0, 1.0, 5, Plain), (1.0, 1.0, 7, Hammer), (2.0, 1.0, 5, PullOff), (3.0, 1.0, 5, Plain)]);
        assert_eq!(follow(&t, 0), [0, 1, 2]);
        let gap = tab(&[(0.0, 0.5, 5, Plain), (1.0, 1.0, 7, Hammer)]);
        assert_eq!(follow(&gap, 0), [0], "the string was silent in between");
        let muted = tab(&[(0.0, 1.0, 5, PalmMute), (1.0, 1.0, 7, Hammer)]);
        assert_eq!(follow(&muted, 0), [0]);
    }

    #[test]
    fn the_pitch_goes_where_the_tab_says() {
        use Technique::*;
        let t = tab(&[(0.0, 1.0, 5, Plain), (1.0, 1.0, 9, Slide), (2.0, 1.0, 7, FullBend), (3.0, 2.0, 7, Release)]);
        let slide = Track::new(&t, &follow(&t, 0));
        let near = |track: &Track, t: f64, fret: f32| assert!((track.at(t) - fret).abs() < 0.06, "{t} s: {}", track.at(t));
        near(&slide, 0.5, 0.0);
        near(&slide, 1.02, 4.0);
        assert!(slide.at(0.95) > 0.5 && slide.at(0.95) < 4.0, "on its way before the beat");
        let bend = Track::new(&t, &follow(&t, 2));
        near(&bend, 0.0, 0.0);
        near(&bend, 0.6, 2.0);
        let release = Track::new(&t, &follow(&t, 3));
        near(&release, 0.9, 2.0);
        near(&release, 1.8, 0.0);
    }
}
