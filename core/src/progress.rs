//! What the player has unlocked, stored as a small readable text file.

use crate::difficulty::Level;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// Highest open level per song title. Songs not listed have only Easy open.
    unlocked: BTreeMap<String, Level>,
    best: BTreeMap<(String, Level), u32>,
    /// Titles of finished lessons.
    pub lessons: BTreeSet<String>,
    /// Fixes slow sound hardware: how late notes arrive, in milliseconds.
    pub delay_ms: f64,
}

impl Progress {
    pub fn is_open(&self, title: &str, level: Level) -> bool {
        level <= self.unlocked.get(title).copied().unwrap_or(Level::Easy)
    }

    /// Opens the level after `level`. Returns it if it was still locked.
    pub fn unlock_after(&mut self, title: &str, level: Level) -> Option<Level> {
        let next = level.next().filter(|&n| !self.is_open(title, n))?;
        self.unlocked.insert(title.to_string(), next);
        Some(next)
    }

    pub fn best(&self, title: &str, level: Level) -> u32 {
        self.best.get(&(title.to_string(), level)).copied().unwrap_or(0)
    }

    /// Returns true for a new record.
    pub fn record(&mut self, title: &str, level: Level, score: u32) -> bool {
        let record = score > self.best(title, level);
        if record {
            self.best.insert((title.to_string(), level), score);
        }
        record
    }

    pub fn to_text(&self) -> String {
        let mut text = format!("delay\t{}\n", self.delay_ms);
        for (title, level) in &self.unlocked {
            text += &format!("open\t{}\t{title}\n", level.name());
        }
        for ((title, level), score) in &self.best {
            text += &format!("best\t{}\t{score}\t{title}\n", level.name());
        }
        for title in &self.lessons {
            text += &format!("lesson\t{title}\n");
        }
        text
    }

    /// Skips lines it does not understand, so a damaged file never stops the app.
    pub fn from_text(text: &str) -> Self {
        let mut p = Self::default();
        let level = |name: &str| Level::ALL.into_iter().find(|l| l.name() == name);
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts[..] {
                ["delay", ms] => {
                    let ms = ms.parse().unwrap_or(0.0);
                    p.delay_ms = if (-300.0..=300.0).contains(&ms) { ms } else { 0.0 };
                }
                ["open", l, title] => {
                    if let Some(l) = level(l) {
                        p.unlocked.insert(title.to_string(), l);
                    }
                }
                ["best", l, score, title] => {
                    if let (Some(l), Ok(score)) = (level(l), score.parse()) {
                        p.best.insert((title.to_string(), l), score);
                    }
                }
                ["lesson", title] => {
                    p.lessons.insert(title.to_string());
                }
                _ => {}
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_open_one_at_a_time() {
        let mut p = Progress::default();
        assert!(p.is_open("Riff", Level::Easy) && !p.is_open("Riff", Level::Medium));
        assert_eq!(p.unlock_after("Riff", Level::Easy), Some(Level::Medium));
        assert_eq!(p.unlock_after("Riff", Level::Easy), None, "already open");
        assert!(!p.is_open("Riff", Level::Original) && !p.is_open("Other", Level::Medium));
        assert_eq!(p.unlock_after("Riff", Level::Original), None, "nothing above it");
    }

    #[test]
    fn survives_saving_and_bad_files() {
        let mut p = Progress { delay_ms: 25.0, ..Default::default() };
        p.unlock_after("Riff", Level::Easy);
        assert!(p.record("Riff", Level::Easy, 900));
        assert!(!p.record("Riff", Level::Easy, 800));
        p.lessons.insert("Power chords".into());
        assert_eq!(Progress::from_text(&p.to_text()), p);
        assert_eq!(Progress::from_text("junk\nopen\tHuge\tx\ndelay\tNaN"), Progress::default());
    }
}
