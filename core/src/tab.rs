//! Guitar tab: which string and fret to play, and when.

/// MIDI pitch of each open string in standard tuning. Index 0 is the thin high E,
/// matching the top line of written tab.
pub const STANDARD_TUNING: [u8; 6] = [64, 59, 55, 50, 45, 40];
pub const STRING_NAMES: [&str; 6] = ["e", "B", "G", "D", "A", "E"];

/// The low E string lowered two frets.
pub const DROP_D: [u8; 6] = [64, 59, 55, 50, 45, 38];
/// Every string one fret lower.
pub const E_FLAT_TUNING: [u8; 6] = [63, 58, 54, 49, 44, 39];

/// How a note is played, beyond just picking it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Technique {
    #[default]
    Plain,
    PalmMute,
    /// A click with no pitch: the fretting hand only touches the strings.
    Dead,
    Hammer,
    PullOff,
    /// Hammered with a finger of the picking hand.
    Tap,
    /// Slid into from the note before, on the same string.
    Slide,
    /// Pushed up by one fret's worth of pitch.
    Bend,
    /// Pushed up by two frets' worth of pitch.
    FullBend,
    /// A full bend that comes back down.
    Release,
    Vibrato,
    /// Touched lightly above the fret instead of pressed.
    Harmonic,
    /// The thumb brushes the string right after the pick.
    Pinch,
}

impl Technique {
    /// The short mark written next to the note.
    pub fn mark(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::PalmMute => "PM",
            Self::Dead => "x",
            Self::Hammer => "H",
            Self::PullOff => "P",
            Self::Tap => "T",
            Self::Slide => "slide",
            Self::Bend => "bend",
            Self::FullBend => "full",
            Self::Release => "up/down",
            Self::Vibrato => "~~",
            Self::Harmonic => "harm",
            Self::Pinch => "pinch",
        }
    }

    /// The string is made to sound without the pick.
    pub fn unpicked(self) -> bool {
        matches!(self, Self::Hammer | Self::PullOff | Self::Tap | Self::Slide)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// Start, in beats from the beginning of the song.
    pub beat: f64,
    /// Length in beats.
    pub length: f64,
    /// 0 = high E ... 5 = low E.
    pub string: usize,
    pub fret: u8,
    pub technique: Technique,
}

impl Note {
    pub fn new(beat: f64, length: f64, string: usize, fret: u8) -> Self {
        assert!(string < 6, "a guitar has strings 0 to 5");
        Self { beat, length, string, fret, technique: Technique::Plain }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub title: String,
    pub bpm: f64,
    /// Sorted by beat.
    pub notes: Vec<Note>,
    /// Beats in each bar. 7/8 time is 3.5.
    pub bar: f64,
    /// Pitch of each open string.
    pub tuning: [u8; 6],
}

impl Tab {
    pub fn new(title: &str, bpm: f64, mut notes: Vec<Note>) -> Self {
        assert!(bpm > 0.0, "tempo must be positive");
        notes.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.string.cmp(&b.string)));
        Self { title: title.to_string(), bpm, notes, bar: 4.0, tuning: STANDARD_TUNING }
    }

    /// The pitch a note sounds at.
    pub fn midi(&self, note: &Note) -> u8 {
        let open = self.tuning[note.string];
        match (note.technique, note.fret) {
            (Technique::Harmonic, 5) => open + 24,
            (Technique::Harmonic, 7) => open + 19,
            (_, fret) => open + fret,
        }
    }

    /// Every pitch that counts as this note. The first is the written one.
    pub fn accepted(&self, note: &Note) -> Vec<u8> {
        let midi = self.midi(note);
        match note.technique {
            Technique::Bend => vec![midi, midi + 1],
            Technique::FullBend | Technique::Release => vec![midi, midi + 1, midi + 2],
            // Which overtone rings depends on where the thumb lands.
            Technique::Pinch => vec![midi, midi + 7, midi + 4],
            _ => vec![midi],
        }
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
