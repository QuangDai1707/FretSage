//! The difficulty slider: makes any tab easier without changing its tune's shape.

use crate::tab::{Note, Tab};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Easy,
    Medium,
    Original,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Easy, Level::Medium, Level::Original];

    pub fn name(self) -> &'static str {
        match self {
            Level::Easy => "Easy",
            Level::Medium => "Medium",
            Level::Original => "Original",
        }
    }

    pub fn next(self) -> Option<Level> {
        match self {
            Level::Easy => Some(Level::Medium),
            Level::Medium => Some(Level::Original),
            Level::Original => None,
        }
    }

    /// (smallest beat step kept, most notes per chord, tempo multiplier)
    fn rules(self) -> (f64, usize, f64) {
        match self {
            Level::Easy => (1.0, 1, 0.7),
            Level::Medium => (0.5, 2, 0.85),
            Level::Original => (0.0, 6, 1.0),
        }
    }
}

/// Fewer notes, smaller chords and a slower tempo, depending on the level.
pub fn adapt(tab: &Tab, level: Level) -> Tab {
    let (step, max_chord, tempo) = level.rules();
    if level == Level::Original {
        return tab.clone();
    }
    let mut kept: Vec<Vec<Note>> = tab
        .strums()
        .into_iter()
        .filter(|s| on_grid(s[0].beat, step))
        .map(|s| {
            // Keep the lowest strings: that is where the root of most chords is.
            let mut notes = s.to_vec();
            notes.sort_by_key(|n| std::cmp::Reverse(n.string));
            notes.truncate(max_chord);
            notes
        })
        .collect();
    // A song written entirely off the grid would vanish; keep it as it is instead.
    if kept.is_empty() {
        kept = tab.strums().into_iter().map(|s| s.to_vec()).collect();
    }
    let notes = kept.into_iter().flatten().collect();
    Tab { bar: tab.bar, tuning: tab.tuning, ..Tab::new(&tab.title, tab.bpm * tempo, notes) }
}

fn on_grid(beat: f64, step: f64) -> bool {
    let steps = beat / step;
    (steps - steps.round()).abs() < 1e-3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exercises;

    #[test]
    fn each_level_is_harder_than_the_last() {
        for tab in exercises::all() {
            let [e, m, o] = Level::ALL.map(|l| adapt(&tab, l));
            assert!(!e.notes.is_empty());
            assert!(e.notes.len() <= m.notes.len() && m.notes.len() <= o.notes.len());
            assert!(e.bpm < m.bpm && m.bpm < o.bpm);
            assert_eq!(o, tab);
        }
    }

    #[test]
    fn easy_turns_a_power_chord_into_its_root() {
        let chord = Tab::new("c", 100.0, vec![Note::new(0.0, 1.0, 5, 3), Note::new(0.0, 1.0, 4, 5)]);
        assert_eq!(adapt(&chord, Level::Easy).notes, [Note::new(0.0, 1.0, 5, 3)]);
    }

    #[test]
    fn an_all_offbeat_tab_does_not_vanish() {
        let tab = Tab::new("o", 100.0, vec![Note::new(0.25, 0.25, 0, 0)]);
        assert_eq!(adapt(&tab, Level::Easy).notes.len(), 1);
    }
}
