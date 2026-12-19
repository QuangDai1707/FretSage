//! The first three built-in exercises. All are original or common practice patterns.

use crate::tab::{Note, Tab};

pub fn all() -> Vec<Tab> {
    vec![spider_walk(), pentatonic_climb(), power_chord_stomp()]
}

/// One finger per fret, across all six strings.
fn spider_walk() -> Tab {
    let notes = (0..24)
        .map(|i| Note::new(i as f64 * 0.5, 0.5, 5 - i / 4, (i % 4) as u8 + 1))
        .collect();
    Tab::new("Spider Walk", 90.0, notes)
}

/// A minor pentatonic at the 5th fret, up and back down.
fn pentatonic_climb() -> Tab {
    let up = [
        (5, 5), (5, 8), (4, 5), (4, 7), (3, 5), (3, 7),
        (2, 5), (2, 7), (1, 5), (1, 8), (0, 5), (0, 8),
    ];
    let notes = up
        .iter()
        .chain(up.iter().rev().skip(1))
        .enumerate()
        .map(|(i, &(string, fret))| Note::new(i as f64 * 0.5, 0.5, string, fret))
        .collect();
    Tab::new("Pentatonic Climb", 100.0, notes)
}

/// Three-note power chords: E, G, A, G with a pushed second hit.
fn power_chord_stomp() -> Tab {
    let mut notes = Vec::new();
    for (bar, root) in [0u8, 3, 5, 3].into_iter().enumerate() {
        for (offset, length) in [(0.0, 1.0), (1.5, 0.5), (2.0, 1.0), (3.0, 1.0)] {
            let beat = bar as f64 * 4.0 + offset;
            notes.push(Note::new(beat, length, 5, root));
            notes.push(Note::new(beat, length, 4, root + 2));
            notes.push(Note::new(beat, length, 3, root + 2));
        }
    }
    Tab::new("Power Chord Stomp", 110.0, notes)
}
