//! Songs the player types in. They are kept in a small text file in the app's own folder
//! on the device, never in the project.

use crate::lessons::{read_tab, Lesson};
use crate::tab::{Tab, DROP_D, E_FLAT_TUNING, STANDARD_TUNING};

pub const CHAPTER: &str = "My songs";
pub const TUNINGS: [(&str, [u8; 6]); 3] =
    [("Standard", STANDARD_TUNING), ("Drop D", DROP_D), ("E flat", E_FLAT_TUNING)];
pub const SPEEDS: std::ops::RangeInclusive<f64> = 30.0..=300.0;
const MAX_MINUTES: f64 = 15.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub bpm: f64,
    /// Beats in a bar.
    pub bar: f64,
    pub tuning: [u8; 6],
    /// What the player typed, finished or not. `lessons` explains the format.
    pub tab: String,
}

impl Song {
    pub fn new(title: &str) -> Self {
        Self { title: title.to_string(), bpm: 100.0, bar: 4.0, tuning: STANDARD_TUNING, tab: String::new() }
    }

    /// The song, or what is still wrong with it.
    pub fn read(&self) -> Result<Tab, String> {
        let notes = read_tab(&self.tab, self.bar)?;
        if notes.is_empty() {
            return Err("there are no notes yet".into());
        }
        let tab = Tab { bar: self.bar, tuning: self.tuning, ..Tab::new(&self.title, self.bpm, notes) };
        if tab.beats() / tab.bpm > MAX_MINUTES {
            return Err(format!("it is longer than {MAX_MINUTES} minutes"));
        }
        Ok(tab)
    }

    /// Shown and played like any lesson. An unfinished song has no notes.
    pub fn to_lesson(&self) -> Lesson {
        let (text, tab) = match self.read() {
            Ok(tab) => (String::new(), tab),
            Err(e) => (format!("Not ready to play: {e}."), Tab::new(&self.title, self.bpm, Vec::new())),
        };
        Lesson { chapter: CHAPTER.into(), text, tab }
    }
}

pub fn to_text(songs: &[Song]) -> String {
    let mut text = String::new();
    for s in songs {
        let tuning = TUNINGS.iter().find(|t| t.1 == s.tuning).map_or("Standard", |t| t.0);
        text += &format!("# {}\n@ {} {} {tuning}\n", s.title, s.bpm, s.bar);
        // The mark in front keeps anything typed from looking like a new song.
        s.tab.split('\n').for_each(|line| text += &format!("> {line}\n"));
    }
    text
}

/// Skips what it does not understand, so a damaged file never stops the app.
pub fn from_text(text: &str) -> Vec<Song> {
    let mut songs: Vec<Song> = Vec::new();
    let mut lines = 0;
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("# ") {
            songs.push(Song::new(title));
            lines = 0;
            continue;
        }
        let Some(song) = songs.last_mut() else { continue };
        if let Some(setup) = line.strip_prefix("@ ") {
            let mut words = setup.splitn(3, ' ');
            let mut number = || words.next().and_then(|w| w.parse::<f64>().ok());
            song.bpm = number().filter(|b| SPEEDS.contains(b)).unwrap_or(100.0);
            song.bar = number().filter(|b| (1.0..=12.0).contains(b)).unwrap_or(4.0);
            let name = words.next().unwrap_or("");
            song.tuning = TUNINGS.iter().find(|t| t.0 == name).map_or(STANDARD_TUNING, |t| t.1);
        } else if let Some(tab) = line.strip_prefix('>') {
            if lines > 0 {
                song.tab.push('\n');
            }
            song.tab += tab.strip_prefix(' ').unwrap_or(tab);
            lines += 1;
        }
    }
    songs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_survive_saving_finished_or_not() {
        let mut a = Song::new("My riff");
        (a.bpm, a.bar, a.tuning) = (142.0, 3.5, DROP_D);
        a.tab = "e 0*7 |\n\n# not a title\n@ 5\n> e 3*7\n".into();
        let songs = vec![a, Song::new("Empty")];
        assert_eq!(from_text(&to_text(&songs)), songs);
        assert_eq!(from_text(&to_text(&songs).replace('\n', "\r\n")), songs);
        assert_eq!(from_text("junk\n@ x\n# Ok\n@ NaN -4 what")[0], Song::new("Ok"));
    }

    #[test]
    fn mistakes_are_explained() {
        let error = |tab: &str| Song { tab: tab.into(), ..Song::new("t") }.read().unwrap_err();
        assert_eq!(error(""), "there are no notes yet");
        assert_eq!(error("q 0*4 | 0*5 | 0*4"), "bar 2 does not add up: 5 beats before the next bar line, not 4");
        assert_eq!(error("q 0*4 | e 0*7"), "bar 2 does not add up: 3.5 beats before the next bar line, not 4");
        assert!(error("q 0 9z 0 0").contains("9z"));
        // Typing mistakes must not freeze the app or fill its memory.
        for huge in ["w 0*99999999", "[ [ [ [ w 0 ]x99 ]x99 ]x99 ]x99", "[ w 0 ]x99999999999", "w 0*99 0*99 0*99 0*99 0*99"] {
            error(huge);
        }
        let draft = Song::new("t").to_lesson();
        assert!(draft.tab.notes.is_empty() && draft.text.contains("no notes"));
    }

    #[test]
    fn a_typed_song_plays() {
        let song = Song { tab: "[ e 0'p*6 q 022 ]x2\nw 355".into(), tuning: E_FLAT_TUNING, ..Song::new("t") };
        let tab = song.read().unwrap();
        assert_eq!((tab.beats(), tab.strums().len(), tab.midi(&tab.notes[0])), (12.0, 15, 39));
    }
}
