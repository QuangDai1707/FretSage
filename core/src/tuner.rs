//! Turns a pitch into "which string, and how far off".

use crate::tab::STANDARD_TUNING;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// 0 = high E ... 5 = low E.
    pub string: usize,
    /// Negative is flat, positive is sharp. 100 cents is one fret.
    pub cents: f64,
}

impl Reading {
    pub fn in_tune(&self) -> bool {
        self.cents.abs() <= 5.0
    }
}

pub fn hz_to_midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

pub fn midi_to_hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

/// Compares a pitch with the nearest open string.
pub fn read(hz: f64) -> Reading {
    let midi = hz_to_midi(hz);
    let (string, cents) = STANDARD_TUNING
        .iter()
        .enumerate()
        .map(|(i, &open)| (i, (midi - open as f64) * 100.0))
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .expect("six strings");
    Reading { string, cents }
}

/// Readings are combined over this time, so one wrong reading does not move the needle.
const SMOOTH_SECONDS: f64 = 0.25;
/// A fading note stays on screen for a moment.
const HOLD_SECONDS: f64 = 1.5;
/// How long a string must stay right, or wrong, before its tick changes.
const SETTLE_SECONDS: f64 = 0.5;
/// Further than this from every string is hum or noise, not a guitar.
const NOISE_CENTS: f64 = 550.0;
pub const TRAIL_SECONDS: f64 = 4.0;

/// A steady tuner needle, made from jumpy pitch readings.
#[derive(Default)]
pub struct Tuner {
    /// The string chosen by the player. `None` finds the nearest one.
    pub chosen: Option<usize>,
    /// Strings that have been in tune.
    pub tuned: [bool; 6],
    /// (time, cents) of the current string, oldest first.
    pub trail: VecDeque<(f64, f64)>,
    recent: VecDeque<(f64, f64)>,
    shown: Option<(f64, Reading)>,
    /// Since when the string has been in tune (true) or clearly out (false).
    settling: Option<(bool, f64)>,
}

impl Tuner {
    pub fn choose(&mut self, string: Option<usize>) {
        *self = Self { chosen: string, tuned: self.tuned, ..Self::default() };
    }

    pub fn update(&mut self, now: f64, pitch_hz: Option<f64>) -> Option<Reading> {
        while self.recent.front().is_some_and(|r| now - r.0 > SMOOTH_SECONDS) {
            self.recent.pop_front();
        }
        while self.trail.front().is_some_and(|t| now - t.0 > TRAIL_SECONDS) {
            self.trail.pop_front();
        }
        if let Some(hz) = pitch_hz.filter(|&hz| read(hz).cents.abs() < NOISE_CENTS) {
            self.recent.push_back((now, hz));
            let mut sorted: Vec<f64> = self.recent.iter().map(|r| r.1).collect();
            sorted.sort_by(f64::total_cmp);
            self.show(now, sorted[sorted.len() / 2]);
        } else {
            self.settling = None;
        }
        self.shown.filter(|s| now - s.0 < HOLD_SECONDS).map(|s| s.1)
    }

    fn show(&mut self, now: f64, hz: f64) {
        let reading = match self.chosen {
            Some(string) => {
                let cents = (hz_to_midi(hz) - STANDARD_TUNING[string] as f64) * 100.0;
                Reading { string, cents }
            }
            None => read(hz),
        };
        if self.shown.is_some_and(|s| s.1.string != reading.string) {
            self.trail.clear();
            self.settling = None;
        }
        self.shown = Some((now, reading));
        self.trail.push_back((now, reading.cents));
        // Between the two limits nothing changes, so the tick does not flicker.
        let state = match reading.cents.abs() {
            c if c <= 5.0 => Some(true),
            c if c > 10.0 => Some(false),
            _ => None,
        };
        self.settling = state.map(|s| match self.settling {
            Some((before, since)) if before == s => (s, since),
            _ => (s, now),
        });
        if let Some((good, _)) = self.settling.filter(|s| now - s.1 >= SETTLE_SECONDS) {
            self.tuned[reading.string] = good;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds one pitch for a while at 60 readings a second and returns the end time.
    fn hold(tuner: &mut Tuner, from: f64, seconds: f64, hz: Option<f64>) -> f64 {
        let steps = (seconds * 60.0) as usize;
        for i in 0..steps {
            tuner.update(from + i as f64 / 60.0, hz);
        }
        from + steps as f64 / 60.0
    }

    #[test]
    fn a_string_gets_its_tick_only_after_staying_in_tune() {
        let mut t = Tuner::default();
        let now = hold(&mut t, 0.0, 0.3, Some(110.0));
        assert!(!t.tuned[4]);
        let now = hold(&mut t, now, 0.4, Some(110.0));
        assert!(t.tuned[4]);
        hold(&mut t, now, 1.0, Some(107.0));
        assert!(!t.tuned[4], "a string that went out of tune keeps no tick");
    }

    #[test]
    fn one_wrong_reading_does_not_move_the_needle() {
        let mut t = Tuner::default();
        let now = hold(&mut t, 0.0, 0.5, Some(146.8));
        assert_eq!(t.update(now, Some(293.6)).unwrap().string, 3);
    }

    #[test]
    fn mains_hum_is_ignored_and_old_notes_fade() {
        let mut t = Tuner::default();
        assert_eq!(t.update(0.0, Some(50.0)), None);
        let now = hold(&mut t, 1.0, 0.5, Some(196.0));
        assert!(t.update(now + 1.0, None).is_some());
        assert!(t.update(now + 2.0, None).is_none());
    }

    #[test]
    fn a_chosen_string_is_kept_however_far_off_it_is() {
        let mut t = Tuner::default();
        t.choose(Some(5));
        let r = t.update(0.0, Some(110.0)).unwrap();
        assert_eq!(r.string, 5);
        assert!((r.cents - 500.0).abs() < 1.0);
    }

    #[test]
    fn finds_the_string_and_direction() {
        let a = read(110.0);
        assert_eq!(a.string, 4);
        assert!(a.in_tune());
        let flat = read(80.0);
        assert_eq!(flat.string, 5);
        assert!(flat.cents < -5.0 && !flat.in_tune());
    }
}
