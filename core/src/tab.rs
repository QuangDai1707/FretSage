//! Guitar tab: which string and fret to play, and when.

/// MIDI pitch of each open string in standard tuning. Index 0 is the thin high E,
/// matching the top line of written tab.
pub const STANDARD_TUNING: [u8; 6] = [64, 59, 55, 50, 45, 40];
pub const STRING_NAMES: [&str; 6] = ["e", "B", "G", "D", "A", "E"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// Start, in beats from the beginning of the song.
    pub beat: f64,
    /// Length in beats.
    pub length: f64,
    /// 0 = high E ... 5 = low E.
    pub string: usize,
    pub fret: u8,
}

impl Note {
    pub fn new(beat: f64, length: f64, string: usize, fret: u8) -> Self {
        assert!(string < 6, "a guitar has strings 0 to 5");
        Self { beat, length, string, fret }
    }

    pub fn midi(&self) -> u8 {
        STANDARD_TUNING[self.string] + self.fret
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub title: String,
    pub bpm: f64,
    /// Sorted by beat.
    pub notes: Vec<Note>,
}

impl Tab {
    pub fn new(title: &str, bpm: f64, mut notes: Vec<Note>) -> Self {
        assert!(bpm > 0.0, "tempo must be positive");
        notes.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.string.cmp(&b.string)));
        Self { title: title.to_string(), bpm, notes }
    }

    /// Total length in beats.
    pub fn beats(&self) -> f64 {
        self.notes.iter().map(|n| n.beat + n.length).fold(0.0, f64::max)
    }

    /// Notes grouped by start time: a group of one is a single note, more is a chord.
    pub fn strums(&self) -> Vec<&[Note]> {
        self.notes
            .chunk_by(|a, b| (a.beat - b.beat).abs() < 1e-6)
            .collect()
    }
}

pub fn midi_name(midi: u8) -> String {
    const NAMES: [&str; 12] =
        ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[midi as usize % 12], midi as i32 / 12 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_strings_have_the_right_names() {
        let names: Vec<_> = STANDARD_TUNING.iter().map(|&m| midi_name(m)).collect();
        assert_eq!(names, ["E4", "B3", "G3", "D3", "A2", "E2"]);
    }

    #[test]
    fn chords_are_grouped() {
        let tab = Tab::new(
            "t",
            100.0,
            vec![Note::new(1.0, 1.0, 0, 0), Note::new(0.0, 1.0, 5, 0), Note::new(0.0, 1.0, 4, 2)],
        );
        let sizes: Vec<_> = tab.strums().iter().map(|s| s.len()).collect();
        assert_eq!(sizes, [2, 1]);
        assert_eq!(tab.beats(), 2.0);
    }
}
