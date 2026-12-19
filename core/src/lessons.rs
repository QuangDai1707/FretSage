//! The metal rhythm guitar course. The lessons live in `lessons.txt`, in a small
//! text format that is easy to write by hand:
//!
//! ```text
//! == Chapter
//! # Lesson title
//! @ 100 3.5 dropd     speed, then (if needed) beats in a bar and the tuning
//! Words to read. A blank line starts a new paragraph.
//! > e 0'p*2 022 | q .35 -
//! ```
//!
//! Tab lines hold tokens with spaces between them:
//! - `w h q e s` set the length: whole, half, quarter, eighth, sixteenth. `t` is an eighth
//!   triplet, `T` a quarter triplet, `y` a sixteenth triplet. `q.` is dotted.
//! - `022` is a chord: the fret on each string, thickest first. `.` skips a string, `A` is
//!   fret 10, `B` fret 11 and so on.
//! - `'p` after a note is how to play it: see `technique`.
//! - `-` is a rest, `_` holds the last note longer, `*4` plays a token four times.
//! - `[ ... ]x2` plays a part twice, and `|` must fall on a bar line.

use crate::tab::{Note, Tab, Technique, DROP_D, E_FLAT_TUNING, STANDARD_TUNING};

#[derive(Clone, Debug)]
pub struct Lesson {
    pub chapter: String,
    pub text: String,
    /// Its title is the lesson's title.
    pub tab: Tab,
}

pub fn all() -> Vec<Lesson> {
    parse(include_str!("lessons.txt")).expect("the tests read every lesson")
}

fn parse(text: &str) -> Result<Vec<Lesson>, String> {
    let mut lessons = Vec::new();
    let mut chapter = String::new();
    // The text before the first lesson only names the first chapter.
    for (i, block) in text.replace("\r\n", "\n").split("\n# ").enumerate() {
        let (block, next) = match block.split_once("\n== ").or(block.strip_prefix("== ").map(|n| ("", n))) {
            Some((b, n)) => (b, Some(n.trim().to_string())),
            None => (block, None),
        };
        if i > 0 {
            let lesson = lesson(&chapter, block);
            lessons.push(lesson.map_err(|e| format!("{}: {e}", block.lines().next().unwrap_or("")))?);
        }
        if let Some(next) = next {
            chapter = next;
        }
    }
    Ok(lessons)
}

fn lesson(chapter: &str, block: &str) -> Result<Lesson, String> {
    let mut lines = block.lines();
    let title = lines.next().unwrap_or("").trim();
    let setup = lines.next().and_then(|l| l.strip_prefix("@ ")).ok_or("no @ line")?;
    let mut setup = setup.split_whitespace();
    let bpm: f64 = setup.next().and_then(|s| s.parse().ok()).ok_or("no speed")?;
    let (mut bar, mut tuning) = (4.0, STANDARD_TUNING);
    for word in setup {
        match word {
            "dropd" => tuning = DROP_D,
            "eflat" => tuning = E_FLAT_TUNING,
            beats => bar = beats.parse().map_err(|_| format!("what is {beats}?"))?,
        }
    }
    let (tab, words): (Vec<&str>, Vec<&str>) = lines.partition(|l| l.starts_with('>'));
    let tokens: Vec<&str> = tab.iter().flat_map(|l| l[1..].split_whitespace()).collect();
    let notes = notes(&tokens, bar)?;
    // Lines are joined, so that the screen can wrap them to its own width.
    let text = words.join("\n").trim().split("\n\n").map(|p| p.replace('\n', " ")).collect::<Vec<_>>().join("\n\n");
    Ok(Lesson { chapter: chapter.to_string(), text, tab: Tab { bar, tuning, ..Tab::new(title, bpm, notes) } })
}

/// Reads tab lines written in the format above, without the `>`.
pub fn read_tab(text: &str, bar: f64) -> Result<Vec<Note>, String> {
    notes(&text.split_whitespace().collect::<Vec<_>>(), bar)
}

/// More than any real song needs. Stops a typing mistake from filling the memory.
const MAX_TOKENS: usize = 20_000;
const MAX_TIMES: usize = 99;
const MAX_BEATS: f64 = 5_000.0;

/// Writes out every repeated part.
fn unfold<'a>(tokens: &[&'a str]) -> Result<Vec<&'a str>, String> {
    let mut stack: Vec<Vec<&str>> = vec![Vec::new()];
    for &token in tokens {
        if token == "[" {
            stack.push(Vec::new());
        } else if let Some(times) = token.strip_prefix("]x") {
            let part = stack.pop().ok_or("] without [")?;
            let times = times.parse().ok().filter(|&t| t <= MAX_TIMES).ok_or(format!("bad repeat {token}"))?;
            if part.len() * times > MAX_TOKENS {
                return Err("the repeats make it too long".into());
            }
            stack.last_mut().ok_or("] without [")?.extend(part.repeat(times));
        } else {
            stack.last_mut().ok_or("] without [")?.push(token);
        }
    }
    if stack.len() == 1 { Ok(stack.remove(0)) } else { Err("[ without ]".into()) }
}

fn notes(tokens: &[&str], bar: f64) -> Result<Vec<Note>, String> {
    let mut notes: Vec<Note> = Vec::new();
    let (mut beat, mut length) = (0.0f64, 1.0);
    let mut line = 0.0;
    // Checks everything since the last bar line.
    let full = |line: f64, beat: f64| {
        let bars = (beat - line) / bar;
        if (bars - bars.round()).abs() < 1e-6 {
            return Ok(beat);
        }
        let beats = ((beat - line) * 100.0).round() / 100.0;
        Err(format!("bar {} does not add up: {beats} beats before the next bar line, not {bar}", (line / bar).round() + 1.0))
    };
    for token in unfold(tokens)? {
        if let Some(l) = note_length(token) {
            length = l;
            continue;
        }
        if token == "|" {
            line = full(line, beat)?;
            continue;
        }
        let (what, times) = match token.split_once('*') {
            Some((w, n)) => {
                let times = n.parse().ok().filter(|&t| t <= MAX_TIMES);
                (w, times.ok_or(format!("I do not understand {token}"))?)
            }
            None => (token, 1),
        };
        for _ in 0..times {
            match what {
                "-" => {}
                "_" => {
                    let last = notes.last().ok_or("nothing to hold")?.beat;
                    notes.iter_mut().filter(|n| n.beat == last).for_each(|n| n.length += length);
                }
                chord => notes.extend(strum(chord, beat, length).ok_or(format!("I do not understand {token}"))?),
            }
            beat += length;
        }
        if beat > MAX_BEATS {
            return Err("it is too long".into());
        }
    }
    full(line, beat)?;
    Ok(notes)
}

fn note_length(token: &str) -> Option<f64> {
    let (name, dot) = token.strip_suffix('.').map_or((token, 1.0), |t| (t, 1.5));
    let beats = match name {
        "w" => 4.0,
        "h" => 2.0,
        "q" => 1.0,
        "e" => 0.5,
        "s" => 0.25,
        "t" => 1.0 / 3.0,
        "T" => 2.0 / 3.0,
        "y" => 1.0 / 6.0,
        _ => return None,
    };
    Some(beats * dot)
}

fn strum(token: &str, beat: f64, length: f64) -> Option<Vec<Note>> {
    let (frets, mark) = token.split_once('\'').unwrap_or((token, ""));
    let technique = technique(mark)?;
    let mut notes = Vec::new();
    for (i, c) in frets.chars().enumerate() {
        let string = 5usize.checked_sub(i)?;
        let (fret, technique) = match c {
            '.' => continue,
            'x' => (0, Technique::Dead),
            '0'..='9' => (c as u8 - b'0', technique),
            'A'..='H' => (c as u8 - b'A' + 10, technique),
            _ => return None,
        };
        notes.push(Note { technique, ..Note::new(beat, length, string, fret) });
    }
    (!notes.is_empty()).then_some(notes)
}

fn technique(mark: &str) -> Option<Technique> {
    Some(match mark {
        "" => Technique::Plain,
        "p" => Technique::PalmMute,
        "h" => Technique::Hammer,
        "o" => Technique::PullOff,
        "t" => Technique::Tap,
        "s" => Technique::Slide,
        "b" => Technique::Bend,
        "bb" => Technique::FullBend,
        "r" => Technique::Release,
        "v" => Technique::Vibrato,
        "n" => Technique::Harmonic,
        "a" => Technique::Pinch,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_lesson_can_be_read_and_played() {
        let lessons = parse(include_str!("lessons.txt")).unwrap();
        let titles: BTreeSet<&str> = lessons.iter().map(|l| l.tab.title.as_str()).collect();
        assert_eq!(titles.len(), lessons.len(), "progress is saved by title, so titles must differ");
        for l in &lessons {
            let title = &l.tab.title;
            assert!(!l.chapter.is_empty() && l.text.len() > 80, "{title}: too little to read");
            assert!(l.tab.strums().len() >= 6, "{title}: too little to play");
            assert!(!title.contains('\t'), "{title}: tabs would break the save file");
            assert!(l.tab.strums().iter().all(|s| s.len() <= 6));
        }
        let chapters: BTreeSet<&str> = lessons.iter().map(|l| l.chapter.as_str()).collect();
        assert_eq!(chapters.len(), 14);
    }

    #[test]
    fn the_format_means_what_it_says() {
        let text = "== One\n# First\n@ 90 3 dropd\nHello\nthere.\n> q 0'p 02 _ | [ e .A - ]x3 |\n== Two\n# Next\n@ 60\nHi\n> w x";
        let lessons = parse(text).unwrap();
        let (a, b) = (&lessons[0], &lessons[1]);
        assert_eq!((a.chapter.as_str(), a.text.as_str(), b.chapter.as_str()), ("One", "Hello there.", "Two"));
        assert_eq!((a.tab.bpm, a.tab.bar, a.tab.midi(&a.tab.notes[0])), (90.0, 3.0, 38));
        assert_eq!(a.tab.notes[0].technique, Technique::PalmMute);
        assert_eq!((a.tab.notes[1].length, a.tab.notes[2].length), (2.0, 2.0));
        let beats: Vec<f64> = a.tab.notes[3..].iter().map(|n| n.beat).collect();
        assert_eq!(beats, [3.0, 4.0, 5.0]);
        assert_eq!((a.tab.notes[3].string, a.tab.notes[3].fret), (4, 10));
        assert_eq!(b.tab.notes[0].technique, Technique::Dead);
        let marks: Vec<_> = read_tab("q 5't 5'bb 5'r 5'b", 4.0).unwrap().iter().map(|n| n.technique).collect();
        assert_eq!(marks, [Technique::Tap, Technique::FullBend, Technique::Release, Technique::Bend]);
        for bad in ["> q 0", "> q 0 | 0*3", "> w ]x2", "> w [ 0", "> w 0'z", "> w 0000000"] {
            assert!(parse(&format!("== C\n# T\n@ 90\n{bad}")).is_err(), "{bad}");
        }
    }
}
