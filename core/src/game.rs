//! Rhythm-game scoring.

use crate::listen::Heard;
use crate::tab::Tab;

const PERFECT: f64 = 0.06;
const GOOD: f64 = 0.14;
/// The right note this far from its time still counts as that note, played early or late.
const OFF_TIME: f64 = 0.30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judgement {
    Perfect,
    Good,
    /// Right note, too soon.
    Early,
    /// Right note, too late.
    Late,
    WrongNote,
    /// Nothing was played.
    Miss,
}

impl Judgement {
    pub fn is_hit(self) -> bool {
        matches!(self, Self::Perfect | Self::Good)
    }

    fn points(self) -> u32 {
        match self {
            Self::Perfect => 100,
            Self::Good => 60,
            Self::Early | Self::Late => 20,
            Self::WrongNote | Self::Miss => 0,
        }
    }
}

/// How many notes ended up with each judgement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub perfect: u32,
    pub good: u32,
    pub early: u32,
    pub late: u32,
    pub wrong: u32,
    pub missed: u32,
}

/// One thing to play: a note, or a chord.
#[derive(Clone, Debug)]
pub struct Target {
    /// Seconds from the start of the song.
    pub time: f64,
    pub midis: Vec<u8>,
    pub result: Option<Judgement>,
    /// Best try so far that was not a hit. It becomes the result if no hit follows.
    attempt: Option<Judgement>,
    /// How late the right note came, in seconds. Negative is early.
    offset: Option<f64>,
}

impl Target {
    /// The result, or what it will be if nothing better is played.
    pub fn verdict(&self) -> Option<Judgement> {
        self.result.or(self.attempt)
    }
}

pub struct Game {
    pub targets: Vec<Target>,
    pub score: u32,
    pub combo: u32,
    pub best_combo: u32,
}

impl Game {
    pub fn new(tab: &Tab) -> Self {
        let targets = tab
            .strums()
            .iter()
            .map(|s| Target {
                time: s[0].beat * 60.0 / tab.bpm,
                midis: s.iter().map(|n| n.midi()).collect(),
                result: None,
                attempt: None,
                offset: None,
            })
            .collect();
        Self { targets, score: 0, combo: 0, best_combo: 0 }
    }

    /// Call when the listener hears a note. `heard.time` is in song time.
    /// A slip can still be corrected while the note is due. Notes far from anything
    /// to play are ignored: experimenting is not punished.
    pub fn hear(&mut self, heard: Heard) -> Option<Judgement> {
        let nearest = |window: f64, right_note: bool| {
            self.targets
                .iter()
                .enumerate()
                .map(|(i, t)| (i, heard.time - t.time, t))
                .filter(|(_, off, t)| t.result.is_none() && off.abs() <= window)
                .filter(|(_, _, t)| !right_note || t.midis.iter().any(|&m| sounds_like(m, heard.midi)))
                .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .map(|(i, off, _)| (i, off))
        };
        let Some((i, off)) = nearest(OFF_TIME, true) else {
            // A string still ringing from a note already played is not a wrong note.
            let ringing = self.targets.iter().any(|t| {
                t.result.is_some_and(Judgement::is_hit)
                    && (0.0..=2.0 * OFF_TIME).contains(&(heard.time - t.time))
                    && t.midis.iter().any(|&m| sounds_like(m, heard.midi))
            });
            let (i, _) = nearest(GOOD, false).filter(|_| !ringing)?;
            let target = &mut self.targets[i];
            if target.attempt.is_some() {
                return None;
            }
            target.attempt = Some(Judgement::WrongNote);
            return target.attempt;
        };
        let judgement = match off {
            o if o.abs() <= PERFECT => Judgement::Perfect,
            o if o.abs() <= GOOD => Judgement::Good,
            o if o < 0.0 => Judgement::Early,
            _ => Judgement::Late,
        };
        let target = &mut self.targets[i];
        if !judgement.is_hit() {
            if target.offset.is_some_and(|o| o.abs() <= off.abs()) {
                return None;
            }
            target.attempt = Some(judgement);
            target.offset = Some(off);
            return Some(judgement);
        }
        target.offset = Some(off);
        // The player has moved on, so earlier notes are over. Settling them first keeps
        // this hit in the combo.
        for earlier in 0..i {
            self.settle(earlier);
        }
        self.targets[i].result = Some(judgement);
        self.combo += 1;
        self.best_combo = self.best_combo.max(self.combo);
        self.score += judgement.points() * self.multiplier();
        Some(judgement)
    }

    /// Closes a note that was not hit.
    fn settle(&mut self, i: usize) {
        let target = &mut self.targets[i];
        if target.result.is_none() {
            let judgement = target.attempt.unwrap_or(Judgement::Miss);
            target.result = Some(judgement);
            self.combo = 0;
            self.score += judgement.points();
        }
    }

    /// Call every frame. `grace` is how late the listener may still report a note.
    /// Returns how many notes passed without anything being played.
    pub fn advance(&mut self, now: f64, grace: f64) -> usize {
        let mut missed = 0;
        for i in 0..self.targets.len() {
            let t = &self.targets[i];
            if t.result.is_none() && now - t.time > OFF_TIME + grace {
                missed += usize::from(t.attempt.is_none());
                self.settle(i);
            }
        }
        missed
    }

    pub fn stats(&self) -> Stats {
        let mut s = Stats::default();
        for result in self.targets.iter().filter_map(|t| t.result) {
            *match result {
                Judgement::Perfect => &mut s.perfect,
                Judgement::Good => &mut s.good,
                Judgement::Early => &mut s.early,
                Judgement::Late => &mut s.late,
                Judgement::WrongNote => &mut s.wrong,
                Judgement::Miss => &mut s.missed,
            } += 1;
        }
        s
    }

    /// How late the right notes usually came, in seconds. Negative is early.
    /// The middle value, so one slip does not change it.
    pub fn usual_offset(&self) -> Option<f64> {
        let mut offsets: Vec<f64> = self.targets.iter().filter_map(|t| t.offset).collect();
        offsets.sort_by(f64::total_cmp);
        offsets.get(offsets.len() / 2).copied()
    }

    /// x1 to x4, going up every 10 notes in a row.
    pub fn multiplier(&self) -> u32 {
        (1 + self.combo / 10).min(4)
    }

    pub fn finished(&self) -> bool {
        self.targets.iter().all(|t| t.result.is_some())
    }

    /// Share of notes hit, 0.0 to 1.0.
    pub fn accuracy(&self) -> f64 {
        let hits = self
            .targets
            .iter()
            .filter(|t| t.result.is_some_and(Judgement::is_hit))
            .count();
        hits as f64 / self.targets.len().max(1) as f64
    }

    pub fn stars(&self) -> u8 {
        match self.accuracy() {
            a if a >= 0.95 => 3,
            a if a >= 0.80 => 2,
            a if a >= 0.60 => 1,
            _ => 0,
        }
    }

    /// "Grow with the song": two stars opens the next level.
    pub fn unlocks_next_level(&self) -> bool {
        self.finished() && self.stars() >= 2
    }
}

/// Octave slips are common when a computer listens to a guitar, so allow them.
fn sounds_like(a: u8, b: u8) -> bool {
    a % 12 == b % 12
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab::Note;

    fn four_notes() -> Game {
        // 60 bpm: one beat is one second.
        Game::new(&Tab::new("t", 60.0, (0..4).map(|i| Note::new(i as f64, 1.0, 5, 0)).collect()))
    }

    #[test]
    fn a_perfect_run_gets_three_stars_and_unlocks() {
        let mut g = four_notes();
        for i in 0..4 {
            assert_eq!(g.hear(Heard { time: i as f64, midi: 40 }), Some(Judgement::Perfect));
        }
        assert_eq!((g.score, g.best_combo, g.stars()), (400, 4, 3));
        assert!(g.unlocks_next_level());
    }

    #[test]
    fn late_wrong_and_repeated_notes() {
        let mut g = four_notes();
        assert_eq!(g.hear(Heard { time: 0.1, midi: 40 }), Some(Judgement::Good));
        assert_eq!(g.hear(Heard { time: 0.1, midi: 40 }), None, "already played");
        assert_eq!(g.hear(Heard { time: 1.0, midi: 41 }), Some(Judgement::WrongNote));
        assert_eq!(g.hear(Heard { time: 1.5, midi: 40 }), None, "between notes");
    }

    #[test]
    fn silence_misses_everything() {
        let mut g = four_notes();
        g.hear(Heard { time: 0.0, midi: 40 });
        assert_eq!(g.advance(1.2, 0.1), 0, "still within the grace time");
        assert_eq!(g.advance(10.0, 0.1), 3);
        assert_eq!((g.combo, g.stars()), (0, 0));
        assert!(g.finished() && !g.unlocks_next_level());
    }

    #[test]
    fn every_kind_of_slip_is_counted() {
        let mut g = four_notes();
        assert_eq!(g.hear(Heard { time: 0.02, midi: 40 }), Some(Judgement::Perfect));
        assert_eq!(g.hear(Heard { time: 0.8, midi: 40 }), Some(Judgement::Early));
        assert_eq!(g.hear(Heard { time: 2.2, midi: 40 }), Some(Judgement::Late));
        assert_eq!(g.hear(Heard { time: 3.0, midi: 45 }), Some(Judgement::WrongNote));
        g.advance(10.0, 0.1);
        assert_eq!(g.stats(), Stats { perfect: 1, early: 1, late: 1, wrong: 1, ..Default::default() });
        assert_eq!((g.score, g.combo, g.accuracy()), (140, 0, 0.25));
        assert!((g.usual_offset().unwrap() - 0.02).abs() < 1e-9);
    }

    #[test]
    fn a_slip_can_be_corrected_in_time() {
        let mut g = four_notes();
        g.hear(Heard { time: -0.1, midi: 45 });
        assert_eq!(g.hear(Heard { time: 0.05, midi: 40 }), Some(Judgement::Perfect));
        assert_eq!(g.stats().wrong, 0);
    }

    #[test]
    fn a_hit_after_a_skipped_note_starts_a_new_combo() {
        let mut g = four_notes();
        g.hear(Heard { time: 0.0, midi: 40 });
        g.hear(Heard { time: 2.0, midi: 40 });
        assert_eq!((g.combo, g.stats().missed), (1, 1));
    }

    #[test]
    fn a_ringing_string_is_not_a_wrong_note() {
        let tab = Tab::new("t", 120.0, vec![Note::new(0.0, 1.0, 5, 0), Note::new(1.0, 1.0, 4, 2)]);
        let mut g = Game::new(&tab);
        g.hear(Heard { time: 0.0, midi: 40 });
        assert_eq!(g.hear(Heard { time: 0.45, midi: 40 }), None);
    }

    #[test]
    fn any_note_of_a_chord_counts() {
        let chord = Tab::new("c", 60.0, vec![Note::new(0.0, 1.0, 5, 3), Note::new(0.0, 1.0, 4, 5)]);
        let mut g = Game::new(&chord);
        assert_eq!(g.targets.len(), 1);
        assert!(g.hear(Heard { time: 0.0, midi: 50 }).is_some());
    }
}
