//! Rhythm-game scoring.

use crate::listen::Heard;
use crate::tab::Tab;

const PERFECT: f64 = 0.06;
const GOOD: f64 = 0.14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judgement {
    Perfect,
    Good,
    Miss,
}

/// One thing to play: a note, or a chord.
#[derive(Clone, Debug)]
pub struct Target {
    /// Seconds from the start of the song.
    pub time: f64,
    pub midis: Vec<u8>,
    pub result: Option<Judgement>,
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
            })
            .collect();
        Self { targets, score: 0, combo: 0, best_combo: 0 }
    }

    /// Call when the listener hears a note. `heard.time` is in song time.
    /// Wrong or extra notes are ignored: experimenting is not punished.
    pub fn hear(&mut self, heard: Heard) -> Option<Judgement> {
        let target = self
            .targets
            .iter_mut()
            .filter(|t| t.result.is_none() && (t.time - heard.time).abs() <= GOOD)
            .filter(|t| t.midis.iter().any(|&m| sounds_like(m, heard.midi)))
            .min_by(|a, b| (a.time - heard.time).abs().total_cmp(&(b.time - heard.time).abs()))?;
        let judgement = if (target.time - heard.time).abs() <= PERFECT {
            Judgement::Perfect
        } else {
            Judgement::Good
        };
        target.result = Some(judgement);
        self.combo += 1;
        self.best_combo = self.best_combo.max(self.combo);
        let points = if judgement == Judgement::Perfect { 100 } else { 60 };
        self.score += points * self.multiplier();
        Some(judgement)
    }

    /// Call every frame. `grace` is how late the listener may still report a note.
    pub fn advance(&mut self, now: f64, grace: f64) -> usize {
        let mut missed = 0;
        for t in &mut self.targets {
            if t.result.is_none() && now - t.time > GOOD + grace {
                t.result = Some(Judgement::Miss);
                missed += 1;
            }
        }
        if missed > 0 {
            self.combo = 0;
        }
        missed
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
            .filter(|t| matches!(t.result, Some(Judgement::Perfect | Judgement::Good)))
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
        assert_eq!(g.hear(Heard { time: 1.0, midi: 41 }), None, "wrong pitch");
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
    fn any_note_of_a_chord_counts() {
        let chord = Tab::new("c", 60.0, vec![Note::new(0.0, 1.0, 5, 3), Note::new(0.0, 1.0, 4, 5)]);
        let mut g = Game::new(&chord);
        assert_eq!(g.targets.len(), 1);
        assert!(g.hear(Heard { time: 0.0, midi: 50 }).is_some());
    }
}
