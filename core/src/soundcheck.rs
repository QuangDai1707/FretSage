//! A guided check that the app hears the guitar: first silence, then one note at a time.

use crate::listen::GATE;
use crate::tab::{midi_name, STANDARD_TUNING};
use crate::tuner::hz_to_midi;

const QUIET_SECONDS: f64 = 4.0;
/// The player needs a moment to put a hand on the strings.
const QUIET_SETTLE: f64 = 1.0;
const PRAISE_SECONDS: f64 = 1.2;

/// (string, fret): the open strings, thickest first, then some fretted notes.
/// Neighbours never share a note name, so a note that still rings cannot pass the next step.
const SPOTS: [(usize, u8); 10] =
    [(5, 0), (4, 0), (3, 0), (2, 0), (1, 0), (0, 0), (5, 5), (4, 7), (2, 5), (0, 5)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Hands on the strings, to measure the background noise.
    Quiet,
    /// Waiting for the current note.
    Play,
    /// The current note was right.
    Praise,
    Done,
}

#[derive(Clone, Debug)]
pub struct NoteCheck {
    /// 0 = high E ... 5 = low E.
    pub string: usize,
    pub fret: u8,
    pub passed: bool,
    /// Different notes the app named while waiting for this one.
    pub wrong: Vec<u8>,
    pub peak: f32,
    /// Seconds of sound, and how many of them had no clear pitch.
    loud: f64,
    unclear: f64,
}

impl NoteCheck {
    pub fn midi(&self) -> u8 {
        STANDARD_TUNING[self.string] + self.fret
    }
}

pub struct SoundCheck {
    pub phase: Phase,
    pub notes: Vec<NoteCheck>,
    pub current: usize,
    /// Background loudness with the strings muted.
    pub noise: f32,
    quiet: Vec<f32>,
    in_phase: f64,
}

impl Default for SoundCheck {
    fn default() -> Self {
        let notes = SPOTS
            .iter()
            .map(|&(string, fret)| NoteCheck {
                string,
                fret,
                passed: false,
                wrong: Vec::new(),
                peak: 0.0,
                loud: 0.0,
                unclear: 0.0,
            })
            .collect();
        Self { phase: Phase::Quiet, notes, current: 0, noise: 0.0, quiet: Vec::new(), in_phase: 0.0 }
    }
}

impl SoundCheck {
    /// `seconds` since the last update, with what the listener reported in that time.
    pub fn update(&mut self, seconds: f64, loudness: f32, pitch_hz: Option<f64>, heard: &[u8]) {
        self.in_phase += seconds;
        match self.phase {
            Phase::Quiet => {
                if self.in_phase > QUIET_SETTLE {
                    self.quiet.push(loudness);
                }
                if self.in_phase >= QUIET_SECONDS {
                    self.quiet.sort_by(f32::total_cmp);
                    // Near the top, but a single bump does not count.
                    self.noise = self.quiet.get(self.quiet.len() * 9 / 10).copied().unwrap_or(0.0);
                    self.enter(Phase::Play);
                }
            }
            Phase::Play => {
                self.measure(seconds, loudness, pitch_hz);
                let playing = loudness > self.needed();
                let ringing = self.current.checked_sub(1).map(|i| self.notes[i].midi() % 12);
                let note = &mut self.notes[self.current];
                for &midi in heard {
                    if midi == note.midi() {
                        note.passed = true;
                    } else if playing && Some(midi % 12) != ringing && !note.wrong.contains(&midi) {
                        note.wrong.push(midi);
                    }
                }
                if note.passed {
                    self.enter(Phase::Praise);
                }
            }
            Phase::Praise => {
                self.measure(seconds, loudness, pitch_hz);
                if self.in_phase >= PRAISE_SECONDS {
                    self.next();
                }
            }
            Phase::Done => {}
        }
    }

    pub fn skip(&mut self) {
        if self.phase == Phase::Play {
            self.next();
        }
    }

    /// Anything quieter than this is background hum, not playing.
    pub fn needed(&self) -> f32 {
        (self.noise * 1.5).max(GATE)
    }

    pub fn quiet_seconds_left(&self) -> f64 {
        (QUIET_SECONDS - self.in_phase).max(0.0)
    }

    /// Seconds spent waiting for the current note.
    pub fn waiting(&self) -> f64 {
        self.in_phase
    }

    pub fn passed(&self) -> usize {
        self.notes.iter().filter(|n| n.passed).count()
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.in_phase = 0.0;
    }

    fn next(&mut self) {
        if self.current + 1 < self.notes.len() {
            self.current += 1;
            self.enter(Phase::Play);
        } else {
            self.enter(Phase::Done);
        }
    }

    fn measure(&mut self, seconds: f64, loudness: f32, pitch_hz: Option<f64>) {
        let needed = self.needed();
        let note = &mut self.notes[self.current];
        note.peak = note.peak.max(loudness);
        if loudness > needed {
            note.loud += seconds;
            if pitch_hz.is_none() {
                note.unclear += seconds;
            }
        }
    }

    /// Share of the playing that had no clear pitch, 0 to 1.
    fn unclear(&self) -> f64 {
        let loud: f64 = self.notes.iter().map(|n| n.loud).sum();
        let unclear: f64 = self.notes.iter().map(|n| n.unclear).sum();
        if loud > 0.0 { unclear / loud } else { 0.0 }
    }

    /// What to do next, most important first.
    pub fn advice(&self) -> Vec<String> {
        let mut advice = Vec::new();
        let peak = self.notes.iter().map(|n| n.peak).fold(0.0, f32::max);
        if peak < GATE {
            return vec!["No guitar sound arrived. Check the cable, the amp and the chosen input.".into()];
        }
        if peak < GATE * 4.0 {
            advice.push("Your guitar is very quiet here. Turn up its volume knob or the amp.".into());
        }
        if self.noise > GATE {
            advice.push("There is a lot of background noise. Lower the gain and move away from the screen.".into());
        }
        if self.unclear() > 0.4 {
            advice.push("The sound is often unclear. Use a clean sound: no distortion, delay or reverb.".into());
        }
        let missed = |n: &&NoteCheck| !n.passed;
        if self.notes.iter().filter(missed).any(|n| n.wrong.iter().any(|w| w % 12 == n.midi() % 12)) {
            advice.push("Some notes were heard in the wrong octave. The game still counts those.".into());
        }
        let out = |n: &NoteCheck| n.fret == 0 && n.wrong.iter().any(|w| w.abs_diff(n.midi()) == 1);
        if self.notes.iter().filter(missed).any(out) {
            advice.push("Some open strings were one fret off. Tune your guitar, then try again.".into());
        }
        if advice.is_empty() {
            advice.push(if self.passed() == self.notes.len() {
                "Every note heard. You are ready for the rhythm game!".into()
            } else {
                "The sound is good. Try the missed notes again, one clean pluck each.".into()
            });
        }
        advice
    }

    /// Plain text for finding problems later. Holds numbers only, no sound.
    pub fn report(&self) -> String {
        let mut text = format!(
            "passed {} of {}\nnoise {:.5} (gate {GATE})\nunclear {:.0}%\n",
            self.passed(),
            self.notes.len(),
            self.noise,
            self.unclear() * 100.0
        );
        for n in &self.notes {
            let wrong: Vec<String> = n.wrong.iter().map(|&w| midi_name(w)).collect();
            text += &format!(
                "string {} fret {} {}: {}, peak {:.4}, sound {:.1} s, unclear {:.1} s, also heard [{}]\n",
                n.string + 1,
                n.fret,
                midi_name(n.midi()),
                if n.passed { "ok" } else { "missed" },
                n.peak,
                n.loud,
                n.unclear,
                wrong.join(" ")
            );
        }
        text
    }
}

/// Whole frets between a pitch and the wanted note. Positive is too high.
pub fn frets_off(hz: f64, wanted: u8) -> i32 {
    (hz_to_midi(hz) - wanted as f64).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listen::Listener;
    use crate::synth;
    use crate::tab::{Note, Tab};

    const SR: f64 = 48_000.0;

    fn feed(check: &mut SoundCheck, listener: &mut Listener, sound: &[f32]) {
        for chunk in sound.chunks(800) {
            let heard: Vec<u8> = listener.push(chunk).iter().filter_map(|h| h.midi).collect();
            check.update(chunk.len() as f64 / SR, listener.loudness, listener.pitch_hz, &heard);
        }
    }

    /// Plays whatever the check asks for, shifted by some frets.
    fn play_through(shift: u8) -> SoundCheck {
        let (mut check, mut listener) = (SoundCheck::default(), Listener::new(SR));
        feed(&mut check, &mut listener, &vec![0.0; (SR * 4.1) as usize]);
        for i in 0..SPOTS.len() {
            assert_eq!((check.phase, check.current), (Phase::Play, i));
            let n = &check.notes[check.current];
            let tab = Tab::new("t", 60.0, vec![Note::new(0.0, 1.5, n.string, n.fret + shift)]);
            let mut sound = synth::render(&tab, SR);
            sound.resize((SR * 2.0) as usize, 0.0);
            feed(&mut check, &mut listener, &sound);
            if check.current == i {
                check.skip();
            }
        }
        check
    }

    #[test]
    fn a_tuned_guitar_passes_every_note() {
        let check = play_through(0);
        assert_eq!(check.phase, Phase::Done);
        assert_eq!(check.passed(), SPOTS.len(), "{}", check.report());
        assert_eq!(check.advice(), ["Every note heard. You are ready for the rhythm game!"]);
    }

    #[test]
    fn a_guitar_one_fret_off_is_told_to_tune() {
        let check = play_through(1);
        assert_eq!(check.passed(), 0, "{}", check.report());
        assert!(check.advice().iter().any(|a| a.contains("Tune your guitar")), "{}", check.report());
    }

    #[test]
    fn silence_and_noise_are_explained() {
        let mut silent = SoundCheck::default();
        let mut noisy = SoundCheck::default();
        for _ in 0..500 {
            silent.update(0.01, 0.0, None, &[]);
            noisy.update(0.01, 0.02, None, &[]);
        }
        assert!(silent.advice()[0].contains("No guitar sound"));
        noisy.update(0.5, 0.1, None, &[]);
        let advice = noisy.advice().join(" ");
        assert!(advice.contains("background noise") && advice.contains("clean sound"), "{advice}");
    }

    #[test]
    fn hum_is_not_a_wrong_note() {
        let mut check = SoundCheck::default();
        for _ in 0..500 {
            check.update(0.01, 0.01, Some(50.0), &[31]);
        }
        assert_eq!(check.phase, Phase::Play);
        assert!(check.notes[0].wrong.is_empty());
        check.update(0.01, 0.1, Some(87.3), &[41]);
        assert_eq!(check.notes[0].wrong, [41]);
    }

    #[test]
    fn a_ringing_note_cannot_pass_the_next_step() {
        for pair in SoundCheck::default().notes.windows(2) {
            assert_ne!(pair[0].midi() % 12, pair[1].midi() % 12);
        }
    }
}
