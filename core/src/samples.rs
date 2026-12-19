//! The player's own guitar sound: which notes to record, whether a recording is good,
//! and how to play a tab with the recordings.

use crate::listen::{detect_pitch, GATE};
use crate::synth;
use crate::tab::{Note, Tab, Technique, STANDARD_TUNING};
use crate::tuner::{hz_to_midi, midi_to_hz};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Two strings. Distortion mixes them, so single notes cannot replace it.
    PowerChord,
    MutedNote,
    MutedChord,
    Note,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::PowerChord, Kind::MutedNote, Kind::MutedChord, Kind::Note];

    pub fn name(self) -> &'static str {
        match self {
            Kind::PowerChord => "Power chords",
            Kind::MutedNote => "Palm-muted notes",
            Kind::MutedChord => "Palm-muted chords",
            Kind::Note => "Single notes",
        }
    }

    pub fn muted(self) -> bool {
        matches!(self, Kind::MutedNote | Kind::MutedChord)
    }

    fn chord(self) -> bool {
        matches!(self, Kind::PowerChord | Kind::MutedChord)
    }

    /// How long to record.
    fn seconds(self) -> f64 {
        if self.muted() { 0.8 } else { 3.5 }
    }
}

/// One thing to record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Take {
    pub kind: Kind,
    /// The thickest string that is played.
    pub string: usize,
    pub fret: u8,
}

impl Take {
    /// The most useful ones first, so the player can stop at any time.
    pub fn all() -> Vec<Take> {
        let group = |kind, strings: &[usize], frets: &[u8]| -> Vec<Take> {
            let on = |&string: &usize| frets.iter().map(move |&fret| Take { kind, string, fret });
            strings.iter().flat_map(on).collect()
        };
        [
            group(Kind::PowerChord, &[5, 4], &[0, 3, 6, 9]),
            group(Kind::MutedNote, &[5, 4], &[0, 4]),
            group(Kind::MutedChord, &[5, 4], &[0, 4]),
            group(Kind::Note, &[5, 4, 3, 2, 1, 0], &[0, 4, 8, 12]),
        ]
        .concat()
    }

    pub fn midi(&self) -> u8 {
        STANDARD_TUNING[self.string] + self.fret
    }

    /// Every string to play, as (string, fret).
    pub fn strings(&self) -> Vec<(usize, u8)> {
        let root = (self.string, self.fret);
        if self.kind.chord() { vec![root, (self.string - 1, self.fret + 2)] } else { vec![root] }
    }

    pub fn file_name(&self) -> String {
        let kind = match self.kind {
            Kind::PowerChord => "chord",
            Kind::MutedNote => "muted-note",
            Kind::MutedChord => "muted-chord",
            Kind::Note => "note",
        };
        format!("{kind}-string{}-fret{}.wav", self.string + 1, self.fret)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Some other note, if one was clear.
    WrongNote(Option<u8>),
    /// How many hundredths of a fret too high.
    OutOfTune(f64),
    TooShort,
}

#[derive(Clone, Debug)]
pub struct Recording {
    pub sound: Vec<f32>,
    pub rate: f64,
    pub problem: Option<Problem>,
}

const HOP_SECONDS: f64 = 0.01;

/// Waits for one pick and cuts it out of the sound.
pub struct Recorder {
    take: Take,
    rate: f64,
    sound: Vec<f32>,
    /// Loudness of every hop so far.
    levels: Vec<f32>,
    /// The quietest it has been lately: hum and hiss from the amp.
    noise: f32,
    start: Option<usize>,
}

impl Recorder {
    pub fn new(take: Take, rate: f64) -> Self {
        Self { take, rate, sound: Vec::new(), levels: Vec::new(), noise: f32::INFINITY, start: None }
    }

    pub fn recording(&self) -> bool {
        self.start.is_some()
    }

    pub fn push(&mut self, chunk: &[f32]) -> Option<Recording> {
        self.sound.extend_from_slice(chunk);
        let hop = (self.rate * HOP_SECONDS) as usize;
        while self.sound.len() >= (self.levels.len() + 1) * hop {
            let i = self.levels.len();
            let level = rms(&self.sound[i * hop..(i + 1) * hop]);
            self.levels.push(level);
            let Some(start) = self.start else {
                self.noise = (self.noise * 1.003).min(level);
                let before = self.levels[i.saturating_sub(4)];
                // A pick jumps out of the silence. A string that still rings does not.
                if i >= 4 && level > GATE && level > self.noise * 4.0 && level > before * 3.0 {
                    self.start = Some(i.saturating_sub(1));
                }
                continue;
            };
            let peak = self.levels[start..].iter().fold(0.0f32, |a, &l| a.max(l));
            let hops = i - start;
            let last = &self.levels[i - 4..];
            let over = hops > 12 && last.iter().all(|&l| l < peak * 0.04 || l < self.noise * 1.5);
            if over || hops as f64 * HOP_SECONDS >= self.take.kind.seconds() {
                let sound = self.sound[start * hop..(i + 1) * hop].to_vec();
                let problem = check(&self.take, &sound, self.rate);
                return Some(Recording { sound, rate: self.rate, problem });
            }
        }
        // Nothing has happened for a while: forget the silence.
        if self.start.is_none() && self.levels.len() > 1_000 {
            let drop = self.levels.len() - 10;
            self.levels.drain(..drop);
            self.sound.drain(..drop * hop);
        }
        None
    }
}

fn rms(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

fn check(take: &Take, sound: &[f32], rate: f64) -> Option<Problem> {
    if !take.kind.muted() && sound.len() as f64 / rate < 0.8 {
        return Some(Problem::TooShort);
    }
    // Look in several places: the pick itself is noisy, and a mute fades at once.
    let frame = (rate * 0.06) as usize;
    let pitches: Vec<f64> = (0..8)
        .map(|i| (rate * (0.02 + i as f64 * if take.kind.muted() { 0.01 } else { 0.06 })) as usize)
        .filter_map(|at| detect_pitch(sound.get(at..at + frame)?, rate))
        .map(hz_to_midi)
        .collect();
    // Hundredths of a fret away from the wanted note, in any octave.
    let off = |pitch: f64| (pitch - take.midi() as f64 + 6.0).rem_euclid(12.0) * 100.0 - 600.0;
    let mut near: Vec<f64> = pitches.iter().map(|&p| off(p)).filter(|c| c.abs() < 60.0).collect();
    if take.kind.chord() {
        // A distorted chord often has no single pitch, so look at the notes inside it.
        if !has_chord(take, sound, rate) {
            return Some(Problem::WrongNote(None));
        }
        if near.is_empty() {
            return None;
        }
    } else if near.is_empty() || near.len() * 2 < pitches.len() {
        return Some(Problem::WrongNote(pitches.get(pitches.len() / 2).map(|p| p.round() as u8)));
    }
    near.sort_by(f64::total_cmp);
    let cents = near[near.len() / 2];
    (cents.abs() > 30.0).then_some(Problem::OutOfTune(cents))
}

/// Are the root, the fifth and their octaves the strongest notes?
fn has_chord(take: &Take, sound: &[f32], rate: f64) -> bool {
    let (from, to) = if take.kind.muted() { (0.01, 0.2) } else { (0.1, 0.5) };
    let part = &sound[((from * rate) as usize).min(sound.len())..((to * rate) as usize).min(sound.len())];
    // Strength of every fret from one below the root to two octaves above it.
    let strength: Vec<f64> = (-2..=25)
        .map(|step| {
            let turn = std::f64::consts::TAU * midi_to_hz((take.midi() as i32 + step) as f64) / rate;
            let (mut x, mut y) = (0.0, 0.0);
            for (k, &s) in part.iter().enumerate() {
                let window = (std::f64::consts::PI * k as f64 / part.len() as f64).sin().powi(2);
                x += s as f64 * window * (turn * k as f64).cos();
                y += s as f64 * window * (turn * k as f64).sin();
            }
            x * x + y * y
        })
        .collect();
    let (mut root, mut fifth, mut wrong) = (0.0, 0.0, 0.0);
    for i in 1..strength.len() - 1 {
        // Only peaks: a strong note spills over to its neighbours.
        if strength[i] < strength[i - 1] || strength[i] < strength[i + 1] {
            continue;
        }
        match i as i32 - 2 {
            0 | 12 | 24 => root += strength[i],
            7 | 19 => fifth += strength[i],
            // Distortion adds this one by itself.
            16 => {}
            _ => wrong += strength[i],
        }
    }
    let right = root + fifth;
    // The palm takes away most of the low root.
    let least = if take.kind.muted() { 0.01 } else { 0.1 };
    right > wrong * 2.0 && root > right * least && fifth > right * 0.03
}

/// Loudness of every recording after loading, so that they fit together.
const LEVEL: f32 = 0.16;
/// Further than this from a recorded fret, the sound would no longer be natural.
const MAX_SHIFT: f64 = 5.0;

/// The recordings that exist.
#[derive(Default)]
pub struct Kit {
    takes: Vec<(Take, Vec<f32>, f64)>,
}

impl Kit {
    pub fn is_empty(&self) -> bool {
        self.takes.is_empty()
    }

    pub fn has(&self, take: &Take) -> bool {
        self.takes.iter().any(|t| t.0 == *take)
    }

    pub fn clear(&mut self) {
        self.takes.clear();
    }

    /// Adds or replaces a recording.
    pub fn insert(&mut self, take: Take, mut sound: Vec<f32>, rate: f64) {
        let first = &sound[..sound.len().min((rate * if take.kind.muted() { 0.12 } else { 0.4 }) as usize)];
        let gain = LEVEL / rms(first).max(1e-6);
        let fade = (rate * 0.15).min(sound.len() as f64 / 3.0);
        let n = sound.len();
        for (i, s) in sound.iter_mut().enumerate() {
            *s *= gain * ((n - i) as f64 / fade).min(1.0) as f32;
        }
        self.takes.retain(|t| t.0 != take);
        self.takes.push((take, sound, rate));
    }

    pub fn get(&self, take: &Take) -> Option<(&[f32], f64)> {
        self.takes.iter().find(|t| t.0 == *take).map(|t| (t.1.as_slice(), t.2))
    }

    /// The recording nearest to a pitch, and how many frets to move it.
    fn nearest(&self, kind: Kind, midi: u8, string: usize) -> Option<(usize, f64)> {
        let shift = |t: &Take| midi as f64 - t.midi() as f64;
        let all = self.takes.iter().enumerate().filter(|(_, t)| t.0.kind == kind);
        // The same string sounds most alike, if it is not much further away.
        let cost = |t: &Take| shift(t).abs() + 0.4 * t.string.abs_diff(string) as f64;
        all.filter(|(_, t)| shift(&t.0).abs() <= MAX_SHIFT)
            .min_by(|a, b| cost(&a.1 .0).total_cmp(&cost(&b.1 .0)))
            .map(|(i, t)| (i, shift(&t.0)))
    }

    /// Which recordings play this strum, or `None` if the built-in guitar has to.
    fn cover(&self, tab: &Tab, strum: &[Note]) -> Option<Vec<(usize, f64)>> {
        let technique = strum[0].technique;
        let mixed = strum.iter().any(|n| (n.technique == Technique::PalmMute) != (technique == Technique::PalmMute));
        let other = |n: &Note| matches!(n.technique, Technique::Dead | Technique::Harmonic | Technique::Pinch);
        if mixed || strum.iter().any(other) {
            return None;
        }
        let muted = technique == Technique::PalmMute;
        let root = strum.iter().min_by_key(|n| tab.midi(n))?;
        let above = |n: &Note| (tab.midi(n) - tab.midi(root)) % 12;
        let power = strum.iter().any(|n| above(n) == 7) && strum.iter().all(|n| matches!(above(n), 0 | 7));
        let (single, chord) = if muted { (Kind::MutedNote, Kind::MutedChord) } else { (Kind::Note, Kind::PowerChord) };
        if power {
            return self.nearest(chord, tab.midi(root), root.string).map(|t| vec![t]);
        }
        strum.iter().map(|n| self.nearest(single, tab.midi(n), n.string)).collect()
    }
}

/// Plays a tab with the recordings. The built-in guitar fills in what was not recorded.
pub fn render(tab: &Tab, kit: &Kit, sample_rate: f64) -> Vec<f32> {
    let strums = tab.strums();
    let covers: Vec<_> = strums.iter().map(|s| kit.cover(tab, s)).collect();
    let covered: Vec<bool> = strums.iter().zip(&covers).flat_map(|(s, c)| s.iter().map(|_| c.is_some())).collect();
    let mut out = synth::render_metal_where(tab, sample_rate, |i| !covered[i]);
    let per_beat = 60.0 / tab.bpm;
    let mut first = 0;
    for (strum, cover) in strums.iter().zip(&covers) {
        let i = first;
        first += strum.len();
        let Some(cover) = cover else { continue };
        let end = (i..first).map(|k| synth::end_beat(tab, k)).fold(0.0, f64::max);
        let start = (strum[0].beat * per_beat * sample_rate) as usize;
        let length = ((end - strum[0].beat) * per_beat * sample_rate) as usize;
        let technique = strum[0].technique;
        let glide = synth::glide(tab, i);
        // Hammered and pulled notes have no pick, so skip most of it.
        let legato = matches!(technique, Technique::Hammer | Technique::PullOff);
        let volume = if legato { 0.8 } else { 1.0 } / (cover.len() as f32).sqrt();
        for &(take, shift) in cover {
            let (_, sound, rate) = &kit.takes[take];
            let mut at = if legato { rate * 0.05 } else { 0.0 };
            for k in 0..length.min(out.len() - start) {
                let Some(s) = between(sound, at) else { break };
                let edge = ((length - k) as f64 / (sample_rate * 0.012)).min(1.0);
                let begin = if legato { (k as f64 / (sample_rate * 0.004)).min(1.0) } else { 1.0 };
                out[start + k] += s * volume * (edge * begin) as f32;
                let bend = synth::pitch_at(technique, glide, k as f64 / sample_rate);
                at += 2f64.powf((shift + bend) / 12.0) * rate / sample_rate;
            }
        }
    }
    let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    if peak > 0.7 {
        out.iter_mut().for_each(|s| *s *= 0.7 / peak);
    }
    out
}

/// The sound between two samples, on a smooth curve through four of them.
fn between(s: &[f32], at: f64) -> Option<f32> {
    let i = at as usize;
    let (b, c, d) = (*s.get(i)?, *s.get(i + 1)?, *s.get(i + 2)?);
    let a = if i > 0 { s[i - 1] } else { b };
    let t = (at - i as f64) as f32;
    Some(b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a))))
}

/// A standard 16-bit mono sound file.
pub fn to_wav(sound: &[f32], rate: f64) -> Vec<u8> {
    let peak = sound.iter().fold(1.0f32, |a, s| a.max(s.abs()));
    let (rate, size) = (rate as u32, sound.len() as u32 * 2);
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend([1, 0, 1, 0]);
    file.extend(rate.to_le_bytes());
    file.extend((rate * 2).to_le_bytes());
    file.extend([2, 0, 16, 0]);
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    for s in sound {
        file.extend(((s / peak * 32_767.0) as i16).to_le_bytes());
    }
    file
}

/// Reads only files made by `to_wav`.
pub fn from_wav(file: &[u8]) -> Option<(Vec<f32>, f64)> {
    let head = file.get(..44)?;
    if &head[..4] != b"RIFF" || &head[8..16] != b"WAVEfmt " || head[20..24] != [1, 0, 1, 0] || &head[36..40] != b"data" {
        return None;
    }
    let rate = u32::from_le_bytes(head[24..28].try_into().ok()?) as f64;
    let sound: Vec<f32> = file[44..].as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b) as f32 / 32_767.0).collect();
    ((8_000.0..=400_000.0).contains(&rate) && sound.len() as f64 > rate * 0.05).then_some((sound, rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 44_100.0;

    /// The take as a guitarist would play it, `wrong` frets away from where it should be.
    fn play(take: &Take, wrong: u8) -> Vec<f32> {
        let technique = if take.kind.muted() { Technique::PalmMute } else { Technique::Plain };
        let note = |(string, fret)| Note { technique, ..Note::new(0.0, 4.0, string, fret + wrong) };
        synth::render_metal(&Tab::new("t", 60.0, take.strings().into_iter().map(note).collect()), SR)
    }

    /// Half a second of amp hiss, then the sound on top of it.
    fn record(take: &Take, sound: &[f32]) -> Option<Recording> {
        let mut seed = 1u32;
        let mut hiss = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.01
        };
        let all: Vec<f32> = std::iter::repeat_n(&0.0, 22_050).chain(sound).map(|s| s + hiss()).collect();
        let mut recorder = Recorder::new(*take, SR);
        all.chunks(441 + 70).find_map(|c| recorder.push(c))
    }

    #[test]
    fn right_takes_are_kept_and_wrong_ones_are_not() {
        for take in Take::all() {
            let good = record(&take, &play(&take, 0)).expect("something was played");
            assert_eq!(good.problem, None, "{take:?}");
            let start = good.sound.iter().position(|s| s.abs() > 0.05).expect("a pick") as f64 / SR;
            assert!(start < 0.03, "{take:?} starts {start} s late");
            let wrong = record(&take, &play(&take, 1)).expect("something was played");
            assert!(wrong.problem.is_some(), "{take:?} one fret too high");
        }
        // Another chord on the same strings.
        let takes = Take::all();
        for (i, take) in takes.iter().enumerate().filter(|t| t.1.kind.chord()) {
            let other = &takes[if i % 4 == 0 { i + 1 } else { i - 1 }];
            let wrong = record(take, &play(other, 0)).expect("something was played");
            assert!(wrong.problem.is_some(), "{other:?} instead of {take:?}");
        }
        let take = takes[0];
        assert!(record(&take, &[0.0; 88_200]).is_none(), "hiss is not a note");
        let short = &play(&take, 0)[..13_000];
        let short: Vec<f32> = short.iter().copied().chain([0.0; 44_100]).collect();
        assert_eq!(record(&take, &short).unwrap().problem, Some(Problem::TooShort));
    }

    fn full_kit() -> Kit {
        let mut kit = Kit::default();
        for take in Take::all() {
            kit.insert(take, play(&take, 0)[..(SR * 3.0) as usize].to_vec(), SR);
        }
        kit
    }

    #[test]
    fn recordings_play_in_tune() {
        let kit = full_kit();
        for (string, open) in STANDARD_TUNING.into_iter().enumerate() {
            for fret in [1, 6, 14] {
                let tab = Tab::new("t", 60.0, vec![Note::new(0.0, 1.0, string, fret)]);
                let sound = render(&tab, &kit, 48_000.0);
                let hz = detect_pitch(&sound[9_600..14_400], 48_000.0).expect("a pitch");
                let off = (hz_to_midi(hz) - (open + fret) as f64) * 100.0;
                assert!(off.abs() < 12.0, "string {string} fret {fret}: {off}");
            }
        }
    }

    #[test]
    fn every_lesson_plays_with_any_number_of_recordings() {
        let full = full_kit();
        let mut few = Kit::default();
        let first = Take::all()[0];
        few.insert(first, play(&first, 0), SR);
        for l in crate::lessons::all().iter().step_by(5) {
            for kit in [&full, &few, &Kit::default()] {
                let sound = render(&l.tab, kit, 48_000.0);
                let peak = sound.iter().fold(0.0f32, |a, s| a.max(s.abs()));
                assert!((0.1..=0.71).contains(&peak), "{}: {peak}", l.tab.title);
            }
        }
    }

    #[test]
    fn power_chords_use_the_chord_recording() {
        let mut kit = Kit::default();
        let take = Take { kind: Kind::PowerChord, string: 5, fret: 3 };
        kit.insert(take, vec![0.2; 44_100], SR);
        let chord = |frets: &[(usize, u8)]| Tab::new("t", 60.0, frets.iter().map(|&(s, f)| Note::new(0.0, 1.0, s, f)).collect());
        let shift = |tab: &Tab| kit.cover(tab, &tab.notes).map(|c| c[0].1);
        assert_eq!(shift(&chord(&[(5, 5), (4, 7)])), Some(2.0));
        assert_eq!(shift(&chord(&[(5, 5), (4, 7), (3, 7)])), Some(2.0));
        assert_eq!(shift(&chord(&[(5, 5), (4, 4)])), None, "another chord");
        assert_eq!(shift(&chord(&[(5, 5)])), None, "a single note");
        assert_eq!(shift(&chord(&[(5, 12), (4, 14)])), None, "too far away");
    }

    #[test]
    fn files_survive_saving() {
        let sound: Vec<f32> = (0..9_000).map(|i| (i as f32 * 0.05).sin() * 0.8).collect();
        let (back, rate) = from_wav(&to_wav(&sound, SR)).expect("a sound file");
        assert_eq!((back.len(), rate), (sound.len(), SR));
        assert!(sound.iter().zip(&back).all(|(a, b)| (a - b).abs() < 1e-3));
        assert!(from_wav(b"RIFF junk").is_none());
        let mut names: Vec<String> = Take::all().iter().map(Take::file_name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Take::all().len());
    }
}
