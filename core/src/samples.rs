//! The player's own guitar sound: which notes to record, whether a recording is good,
//! and how to play a tab with the recordings.

use crate::listen::{detect_pitch, GATE};
use crate::phrase::{self, Track};
use crate::synth;
use crate::tab::{Note, Tab, Technique};
use crate::tuner::{hz_to_midi, midi_to_hz};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Two strings. Distortion mixes them, so single notes cannot replace it.
    PowerChord,
    MutedNote,
    MutedChord,
    Note,
    /// Three strings that are only touched.
    Dead,
    /// The thumb brushes the string right after the pick.
    Pinch,
    Harmonic,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::PowerChord,
        Kind::MutedNote,
        Kind::MutedChord,
        Kind::Note,
        Kind::Dead,
        Kind::Pinch,
        Kind::Harmonic,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::PowerChord => "Power chords",
            Kind::MutedNote => "Palm-muted notes",
            Kind::MutedChord => "Palm-muted chords",
            Kind::Note => "Single notes",
            Kind::Dead => "Dead strums",
            Kind::Pinch => "Pinch harmonics",
            Kind::Harmonic => "Natural harmonics",
        }
    }

    pub fn technique(self) -> Technique {
        match self {
            Kind::PowerChord | Kind::Note => Technique::Plain,
            Kind::MutedNote | Kind::MutedChord => Technique::PalmMute,
            Kind::Dead => Technique::Dead,
            Kind::Pinch => Technique::Pinch,
            Kind::Harmonic => Technique::Harmonic,
        }
    }

    pub fn muted(self) -> bool {
        matches!(self, Kind::MutedNote | Kind::MutedChord)
    }

    fn chord(self) -> bool {
        matches!(self, Kind::PowerChord | Kind::MutedChord)
    }

    /// Over in a moment, instead of ringing.
    fn short(self) -> bool {
        self.muted() || self == Kind::Dead
    }

    /// How long to record.
    fn seconds(self) -> f64 {
        if self.short() { 0.8 } else { 3.5 }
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
            group(Kind::Dead, &[5, 3], &[0]),
            group(Kind::Pinch, &[5, 4, 3, 2], &[5]),
            group(Kind::Harmonic, &[4, 2], &[12, 7, 5]),
        ]
        .concat()
    }

    pub fn midi(&self) -> u8 {
        let note = Note { technique: self.kind.technique(), ..Note::new(0.0, 1.0, self.string, self.fret) };
        Tab::new("", 60.0, vec![note]).midi(&note)
    }

    /// Every string to play, as (string, fret).
    pub fn strings(&self) -> Vec<(usize, u8)> {
        let root = (self.string, self.fret);
        match self.kind {
            Kind::PowerChord | Kind::MutedChord => vec![root, (self.string - 1, self.fret + 2)],
            Kind::Dead => vec![root, (self.string - 1, 0), (self.string - 2, 0)],
            _ => vec![root],
        }
    }

    pub fn file_name(&self) -> String {
        let kind = match self.kind {
            Kind::PowerChord => "chord",
            Kind::MutedNote => "muted-note",
            Kind::MutedChord => "muted-chord",
            Kind::Note => "note",
            Kind::Dead => "dead",
            Kind::Pinch => "pinch",
            Kind::Harmonic => "harmonic",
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
    /// Much quieter than the other recordings: probably not a pick at all.
    TooQuiet,
    /// It should have been only a click.
    Rings,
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
    /// How loud the other recordings are, once there are some.
    usual: Option<f32>,
}

impl Recorder {
    pub fn new(take: Take, rate: f64, usual: Option<f32>) -> Self {
        Self { take, rate, sound: Vec::new(), levels: Vec::new(), noise: f32::INFINITY, start: None, usual }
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
            // Fingers on the strings make a noise before the real pick. Start again at the pick.
            let gap = self.levels[i.saturating_sub(8).max(start)..i].iter().fold(f32::INFINITY, |a, &l| a.min(l));
            if hops > 8 && gap < peak * 0.3 && level > gap * 3.0 && level > peak * 0.6 {
                self.start = Some(i.saturating_sub(1));
                continue;
            }
            let over = hops > 12 && last.iter().all(|&l| l < peak * 0.04 || l < self.noise * 1.5);
            if over || hops as f64 * HOP_SECONDS >= self.take.kind.seconds() {
                let sound = self.sound[start * hop..(i + 1) * hop].to_vec();
                let quiet = self.usual.is_some_and(|usual| loudness(&sound, self.rate) < usual * QUIET);
                let problem = if quiet { Some(Problem::TooQuiet) } else { check(&self.take, &sound, self.rate) };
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

fn levels(sound: &[f32], rate: f64) -> Vec<f32> {
    sound.chunks((rate * HOP_SECONDS) as usize).map(rms).collect()
}

/// The loudest moment.
fn loudness(sound: &[f32], rate: f64) -> f32 {
    sound.chunks((rate * 0.05) as usize).map(rms).fold(0.0, f32::max)
}

fn check(take: &Take, sound: &[f32], rate: f64) -> Option<Problem> {
    if take.kind == Kind::Dead {
        let levels = levels(sound, rate);
        let peak = levels.iter().fold(0.0f32, |a, &l| a.max(l));
        let rings = levels.iter().skip(40).any(|&l| l > peak * 0.35);
        return rings.then_some(Problem::Rings);
    }
    if !take.kind.muted() && sound.len() as f64 / rate < 0.8 {
        return Some(Problem::TooShort);
    }
    // Which overtone a pinch brings out is different every time.
    if take.kind == Kind::Pinch {
        return None;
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
    let strength: Vec<f64> = (-2..=25).map(|step| strength(part, rate, take.midi() as f64 + step as f64)).collect();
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

/// How strong one pitch is in a sound.
fn strength(sound: &[f32], rate: f64, midi: f64) -> f64 {
    let turn = std::f64::consts::TAU * midi_to_hz(midi) / rate;
    let (mut x, mut y) = (0.0, 0.0);
    for (k, &s) in sound.iter().enumerate() {
        let window = (std::f64::consts::PI * k as f64 / sound.len() as f64).sin().powi(2);
        x += s as f64 * window * (turn * k as f64).cos();
        y += s as f64 * window * (turn * k as f64).sin();
    }
    x * x + y * y
}

/// Cuts off everything before the real pick.
fn pick_start(kind: Kind, sound: &[f32], rate: f64) -> usize {
    let levels = levels(sound, rate);
    let hop = if kind.short() {
        let loudest = (0..levels.len()).max_by(|&a, &b| levels[a].total_cmp(&levels[b])).unwrap_or(0);
        (0..loudest).rev().find(|&i| levels[i] < levels[loudest] * 0.3).unwrap_or(0)
    } else {
        let mut sorted = levels.clone();
        sorted.sort_by(f32::total_cmp);
        let usual = sorted[sorted.len() / 2];
        // A ringing note is never this quiet, so the last quiet moment is before the pick.
        levels.iter().take(150).rposition(|&l| l < usual * 0.3).unwrap_or(0)
    };
    hop * (rate * HOP_SECONDS) as usize
}

/// Near a loud amp a note can grow while it rings. Keeps it as loud as it started.
fn hold_level(sound: &mut [f32], rate: f64, level: f32) {
    let size = (rate * 0.1) as usize;
    let gains: Vec<f32> = sound.chunks(size).map(|c| (level / rms(c).max(1e-6)).min(1.0)).collect();
    for (i, s) in sound.iter_mut().enumerate() {
        // From the middle of one part to the middle of the next.
        let at = (i as f32 / size as f32 - 0.5).clamp(0.0, (gains.len() - 1) as f32);
        let (k, part) = (at as usize, at.fract());
        let next = gains[(k + 1).min(gains.len() - 1)];
        *s *= gains[k] + (next - gains[k]) * part;
    }
}

/// How many frets too high the guitar was tuned.
fn detune(take: &Take, sound: &[f32], rate: f64) -> f64 {
    if take.kind.short() || take.kind == Kind::Pinch {
        return 0.0;
    }
    let part = &sound[((rate * 0.15) as usize).min(sound.len())..((rate * 0.9) as usize).min(sound.len())];
    let score = |cents: i32| -> f64 {
        [0.0, 12.0, 24.0].iter().map(|up| strength(part, rate, take.midi() as f64 + up + cents as f64 / 100.0)).sum()
    };
    let best = (-9..=9).map(|c| (c * 5, score(c * 5))).max_by(|a, b| a.1.total_cmp(&b.1));
    best.map_or(0.0, |b| b.0 as f64 / 100.0)
}

/// To hold a note longer than its recording, the last part is played again. How far to
/// jump back, so that both ends fit together?
fn loop_length(sound: &[f32], rate: f64) -> usize {
    let size = (rate * 0.02) as usize;
    let end = sound.len() - (rate * 0.4) as usize;
    let fit = |back: usize| -> f32 {
        let (a, b) = (&sound[end..end + size], &sound[end - back..end - back + size]);
        a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>() / (rms(b) + 1e-6)
    };
    let from = (rate * 0.95) as usize;
    (from..from + (rate * 0.03) as usize).max_by(|&a, &b| fit(a).total_cmp(&fit(b))).unwrap_or(from)
}

/// Less of the usual loudness than this is not a real pick.
const QUIET: f32 = 0.25;

/// Loudness of every recording after loading, so that they fit together.
const LEVEL: f32 = 0.16;
/// Further than this from a recorded fret, the sound would no longer be natural.
const MAX_SHIFT: f64 = 5.0;

/// Moving further than this without a new recording would sound like a toy.
const MAX_MOVE: f64 = 7.0;

struct Sample {
    take: Take,
    sound: Vec<f32>,
    rate: f64,
    /// As it was played.
    loudness: f32,
    detune: f64,
    /// For long notes: see `loop_length`.
    back: Option<usize>,
}

/// The recordings that exist.
#[derive(Default)]
pub struct Kit {
    takes: Vec<Sample>,
}

impl Kit {
    pub fn is_empty(&self) -> bool {
        self.takes.is_empty()
    }

    pub fn has(&self, take: &Take) -> bool {
        self.takes.iter().any(|t| t.take == *take)
    }

    /// How loud most recordings are.
    pub fn usual_loudness(&self) -> Option<f32> {
        let mut all: Vec<f32> = self.takes.iter().map(|t| t.loudness).collect();
        all.sort_by(f32::total_cmp);
        (all.len() >= 3).then(|| all[all.len() / 2])
    }

    /// Forgets recordings that are only a faint noise.
    pub fn drop_quiet(&mut self) {
        if let Some(usual) = self.usual_loudness() {
            self.takes.retain(|t| t.loudness >= usual * QUIET);
        }
    }

    pub fn clear(&mut self) {
        self.takes.clear();
    }

    /// Adds or replaces a recording.
    pub fn insert(&mut self, take: Take, mut sound: Vec<f32>, rate: f64) {
        if sound.is_empty() {
            return;
        }
        let loudness = loudness(&sound, rate);
        sound.drain(..pick_start(take.kind, &sound, rate));
        // Mutes swell for a moment, so measure them at their loudest.
        let level = if take.kind.short() {
            self::loudness(&sound, rate)
        } else {
            rms(&sound[..sound.len().min((rate * 0.4) as usize)])
        };
        let gain = LEVEL / level.max(1e-6);
        let fade = (rate * 0.15).min(sound.len() as f64 / 3.0);
        let n = sound.len();
        for (i, s) in sound.iter_mut().enumerate() {
            *s *= gain * ((n - i) as f64 / fade).min(1.0) as f32;
        }
        if !take.kind.short() {
            hold_level(&mut sound, rate, LEVEL);
        }
        let back = (!take.kind.short() && sound.len() as f64 > rate * 2.0).then(|| loop_length(&sound, rate));
        let detune = detune(&take, &sound, rate);
        self.takes.retain(|t| t.take != take);
        self.takes.push(Sample { take, sound, rate, loudness, detune, back });
    }

    /// The recording nearest to a pitch, and how many frets to move it.
    fn nearest(&self, kind: Kind, midi: u8, string: usize) -> Option<(usize, f64)> {
        let shift = |t: &Take| midi as f64 - t.midi() as f64;
        let all = self.takes.iter().enumerate().filter(|(_, t)| t.take.kind == kind);
        // The same string sounds most alike, if it is not much further away.
        let cost = |t: &Take| shift(t).abs() + 0.4 * t.string.abs_diff(string) as f64;
        all.filter(|(_, t)| shift(&t.take).abs() <= MAX_SHIFT)
            .min_by(|a, b| cost(&a.1.take).total_cmp(&cost(&b.1.take)))
            .map(|(i, t)| (i, shift(&t.take)))
    }

    /// Which recordings play this strum, or `None` if the built-in guitar has to.
    fn cover(&self, tab: &Tab, strum: &[Note]) -> Option<Vec<(usize, f64)>> {
        // How the string was made to sound. Bends and the like start as a plain pick.
        let sort = |n: &Note| match n.technique {
            t @ (Technique::PalmMute | Technique::Dead | Technique::Harmonic | Technique::Pinch) => t,
            _ => Technique::Plain,
        };
        let technique = sort(&strum[0]);
        if strum.iter().any(|n| sort(n) != technique) {
            return None;
        }
        let each = |kind| strum.iter().map(|n| self.nearest(kind, tab.midi(n), n.string)).collect();
        match technique {
            Technique::Dead => {
                let string = strum.iter().map(|n| n.string).max()?;
                let all = self.takes.iter().enumerate().filter(|t| t.1.take.kind == Kind::Dead);
                return all.min_by_key(|t| t.1.take.string.abs_diff(string)).map(|t| vec![(t.0, 0.0)]);
            }
            Technique::Harmonic => return each(Kind::Harmonic),
            Technique::Pinch => return each(Kind::Pinch),
            _ => {}
        }
        let muted = technique == Technique::PalmMute;
        let root = strum.iter().min_by_key(|n| tab.midi(n))?;
        let above = |n: &Note| (tab.midi(n) - tab.midi(root)) % 12;
        let power = strum.iter().any(|n| above(n) == 7) && strum.iter().all(|n| matches!(above(n), 0 | 7));
        let (single, chord) = if muted { (Kind::MutedNote, Kind::MutedChord) } else { (Kind::Note, Kind::PowerChord) };
        if power {
            return self.nearest(chord, tab.midi(root), root.string).map(|t| vec![t]);
        }
        each(single)
    }
}

/// Plays a tab with the recordings. The built-in guitar fills in what was not recorded.
pub fn render(tab: &Tab, kit: &Kit, sample_rate: f64) -> Vec<f32> {
    let per_beat = 60.0 / tab.bpm * sample_rate;
    let mut recorded = vec![0.0f32; (tab.beats() * per_beat + sample_rate * 0.5) as usize];
    let mut done = vec![false; tab.notes.len()];
    let mut first = 0;
    for strum in tab.strums() {
        let notes: Vec<usize> = (first..first + strum.len()).filter(|&i| !done[i]).collect();
        first += strum.len();
        let picked: Vec<Note> = notes.iter().map(|&i| tab.notes[i]).collect();
        let Some(cover) = (!picked.is_empty()).then(|| kit.cover(tab, &picked)).flatten() else { continue };
        let mut chains: Vec<Vec<usize>> = notes.iter().map(|&i| phrase::follow(tab, i)).collect();
        if cover.len() < notes.len() {
            // One recording plays them all, so it can only go where they go together.
            let same = together(tab, &chains);
            chains.iter_mut().for_each(|c| c.truncate(same));
            let root = (0..notes.len()).min_by_key(|&k| tab.midi(&picked[k])).unwrap_or(0);
            chains.iter().flatten().for_each(|&k| done[k] = true);
            chains = vec![chains.swap_remove(root)];
        }
        let start = (strum[0].beat * per_beat) as usize;
        let volume = 1.0 / (cover.len() as f32).sqrt();
        for (&(sample, shift), chain) in cover.iter().zip(&chains) {
            let reach = |&&i: &&usize| (shift + tab.notes[i].fret as f64 - tab.notes[chain[0]].fret as f64).abs() <= MAX_MOVE;
            let chain: Vec<usize> = chain.iter().take_while(reach).copied().collect();
            chain.iter().for_each(|&k| done[k] = true);
            let track = Track::new(tab, &chain);
            let unpicked = tab.notes[chain[0]].technique.unpicked();
            play(&kit.takes[sample], shift, &track, unpicked, volume, chain[0], sample_rate, &mut recorded[start..]);
        }
    }
    let mut out = synth::render_metal_where(tab, sample_rate, |i| !done[i]);
    out.iter_mut().zip(&recorded).for_each(|(o, r)| *o += r);
    let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    if peak > 0.7 {
        out.iter_mut().for_each(|s| *s *= 0.7 / peak);
    }
    out
}

/// For how many notes all strings of a chord move at the same time and by the same frets.
fn together(tab: &Tab, chains: &[Vec<usize>]) -> usize {
    let step = |c: &Vec<usize>, k: usize| c.get(k).map(|&i| (tab.notes[i].beat, tab.notes[i].technique, tab.notes[i].fret as i32 - tab.notes[c[0]].fret as i32));
    (0..).take_while(|&k| step(&chains[0], k).is_some() && chains.iter().all(|c| step(c, k) == step(&chains[0], k))).count()
}

#[allow(clippy::too_many_arguments)]
fn play(sample: &Sample, shift: f64, track: &Track, unpicked: bool, volume: f32, seed: usize, sample_rate: f64, out: &mut [f32]) {
    let Sample { sound, rate, back, .. } = sample;
    // No two picks are the same, even when the recording is.
    let volume = volume * (1.0 + 0.07 * phrase::vary(seed));
    let shift = shift - sample.detune + 0.03 * phrase::vary(seed + 1_000) as f64;
    let speed = |t: f64| 2f64.powf((shift + track.at(t) as f64) / 12.0) * rate / sample_rate;
    let count = ((track.seconds * sample_rate) as usize).min(out.len());
    let release = (sample_rate * 0.02).min(count as f64 / 3.0);
    // Without a pick, skip the pick's noise.
    let mut at = if unpicked { rate * 0.08 } else { 0.0 };
    // While jumping back: the old place, and how much of the change is done.
    let mut leaving: Option<(f64, f64)> = None;
    let turn = sound.len() as f64 - rate * 0.4;
    let block = (sample_rate / phrase::STEPS) as usize;
    let mut step = speed(0.0);
    let mut bite = 0.0f32;
    let mut joins = track.joins.iter().peekable();
    for (k, o) in out[..count].iter_mut().enumerate() {
        let t = k as f64 / sample_rate;
        if k % block == 0 {
            step = speed(t);
            bite *= 0.98;
            if let Some((_, technique)) = joins.next_if(|j| t >= j.0) {
                // The finger gives the string a little new energy.
                bite = match technique {
                    Technique::Tap => 0.45,
                    Technique::Hammer => 0.3,
                    Technique::PullOff => 0.35,
                    _ => bite,
                };
            }
        }
        if let Some(back) = back.filter(|_| at >= turn && leaving.is_none()) {
            leaving = Some((at, 0.0));
            at -= back as f64;
        }
        let Some(mut s) = between(sound, at) else { break };
        if let Some((old, part)) = &mut leaving {
            let angle = (*part * std::f64::consts::FRAC_PI_2) as f32;
            s = s * angle.sin() + between(sound, *old).unwrap_or(0.0) * angle.cos();
            *old += step;
            *part += 1.0 / (sample_rate * 0.08);
            if *part >= 1.0 {
                leaving = None;
            }
        }
        let end = ((count - k) as f64 / release).min(1.0);
        let begin = if unpicked { (t / 0.004).min(1.0) } else { 1.0 };
        *o += s * volume * (1.0 + bite) * (end * begin) as f32;
        at += step;
    }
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
    use crate::tab::STANDARD_TUNING;

    const SR: f64 = 44_100.0;

    /// The take as a guitarist would play it, `wrong` frets away from where it should be.
    fn play(take: &Take, wrong: u8) -> Vec<f32> {
        let technique = take.kind.technique();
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
        let mut recorder = Recorder::new(*take, SR, None);
        all.chunks(441 + 70).find_map(|c| recorder.push(c))
    }

    #[test]
    fn right_takes_are_kept_and_wrong_ones_are_not() {
        for take in Take::all() {
            let good = record(&take, &play(&take, 0)).expect("something was played");
            assert_eq!(good.problem, None, "{take:?}");
            let start = good.sound.iter().position(|s| s.abs() > 0.05).expect("a pick") as f64 / SR;
            assert!(start < 0.03, "{take:?} starts {start} s late");
            if matches!(take.kind, Kind::Dead | Kind::Pinch) {
                continue;
            }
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

    #[test]
    fn finger_noise_before_the_pick_is_left_out() {
        let take = Take::all()[0];
        let real = play(&take, 0);
        // A scratch, half a second of near silence, then the chord.
        let mut sound: Vec<f32> = real[..2_000].iter().map(|s| s * 0.5).collect();
        sound.extend(real[..24_000].iter().map(|s| s * 0.04));
        sound.extend(&real);
        let good = record(&take, &sound).expect("something was played");
        assert_eq!(good.problem, None);
        assert!(level(&good.sound[2_000..6_000]) > 0.08, "starts at the pick");
        // The same in an older recording, which was saved with the scratch.
        let mut kit = Kit::default();
        kit.insert(take, sound[..150_000].to_vec(), SR);
        let tab = Tab::new("t", 60.0, take.strings().iter().map(|&(s, f)| Note::new(0.0, 2.0, s, f)).collect());
        let out = render(&tab, &kit, SR);
        let (early, later) = (level(&out[2_000..8_000]), level(&out[40_000..60_000]));
        assert!(early > 0.08 && later < early * 1.6, "{early} then {later}");
        // And a faint noise is no recording.
        for t in &Take::all()[1..4] {
            kit.insert(*t, play(t, 0), SR);
        }
        kit.insert(Take::all()[5], real[..40_000].iter().map(|s| s * 0.05).collect(), SR);
        kit.drop_quiet();
        assert!(!kit.has(&Take::all()[5]) && kit.has(&take));
    }

    #[test]
    fn a_recorded_string_rings_through_hammers_and_slides() {
        use Technique::*;
        let kit = full_kit();
        let note = |beat, fret, technique| Note { technique, ..Note::new(beat, 1.0, 3, fret) };
        for (technique, to, sounding) in [(Hammer, 7, 7), (PullOff, 2, 2), (Slide, 9, 9), (Tap, 17, 17), (FullBend, 5, 7), (Bend, 5, 6)] {
            let tab = Tab::new("t", 60.0, vec![note(0.0, 5, Plain), note(1.0, to, technique)]);
            let sound = render(&tab, &kit, 48_000.0);
            let hz = detect_pitch(&sound[72_000..76_800], 48_000.0).expect("a pitch");
            let off = (hz_to_midi(hz) - (STANDARD_TUNING[3] + sounding) as f64) * 100.0;
            assert!(off.abs() < 15.0, "{technique:?}: {off} cents");
        }
        // A whole power chord slides as one.
        let chord = |beat, fret, technique| [(5, fret), (4, fret + 2)].map(|(s, f)| Note { technique, ..Note::new(beat, 1.0, s, f) });
        let tab = Tab::new("t", 60.0, [chord(0.0, 3, Plain), chord(1.0, 5, Slide)].concat());
        let sound = render(&tab, &kit, 48_000.0);
        let part = &sound[60_000..84_000];
        assert!(strength(part, 48_000.0, 45.0) > 4.0 * strength(part, 48_000.0, 43.0), "arrived at A");
    }

    #[test]
    fn long_notes_outlast_their_recording() {
        let kit = full_kit();
        let tab = Tab::new("t", 60.0, vec![Note::new(0.0, 8.0, 4, 3)]);
        let sound = render(&tab, &kit, 48_000.0);
        let parts: Vec<f32> = sound[4_800..48_000 * 15 / 2].chunks(4_800).map(level).collect();
        let quietest = parts.iter().fold(f32::INFINITY, |a, &p| a.min(p));
        assert!(quietest > parts[0] * 0.3, "{parts:?}");
    }

    #[test]
    fn a_guitar_that_is_a_little_flat_is_corrected() {
        let take = Take { kind: Kind::Note, string: 4, fret: 4 };
        // Played 25 hundredths of a fret too low.
        let real = play(&take, 0);
        let slow = 2f64.powf(-0.25 / 12.0);
        let flat: Vec<f32> = (0..150_000).map_while(|i| between(&real, i as f64 * slow)).collect();
        let mut kit = Kit::default();
        kit.insert(take, flat, SR);
        let sound = render(&Tab::new("t", 60.0, vec![Note::new(0.0, 2.0, 4, 4)]), &kit, 48_000.0);
        let off = (hz_to_midi(detect_pitch(&sound[24_000..30_000], 48_000.0).unwrap()) - take.midi() as f64) * 100.0;
        assert!(off.abs() < 10.0, "{off}");
    }

    fn level(sound: &[f32]) -> f32 {
        rms(sound)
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
