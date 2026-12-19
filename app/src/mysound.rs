//! The screen that records the player's own guitar, note by note.

use super::*;
use fretsage_core::samples::{self, Kind, Kit, Problem, Recorder, Recording, Take};

const FOLDER: &str = "my-guitar";
/// How long "Got it" stays before the next note.
const PRAISE_SECONDS: f64 = 2.0;

/// One sitting: the notes are gone through in order.
pub struct Session {
    takes: Vec<Take>,
    current: usize,
    recorder: Option<Recorder>,
    /// A recording that did not seem right. The player decides.
    doubtful: Option<Recording>,
    /// When the current one was saved.
    saved: Option<f64>,
}

impl Session {
    fn go(&mut self, to: usize) {
        self.current = to;
        self.recorder = None;
        self.doubtful = None;
        self.saved = None;
    }
}

pub fn load(save_file: &Option<PathBuf>) -> Kit {
    let mut kit = Kit::default();
    let Some(folder) = save_file.as_ref().map(|f| f.with_file_name(FOLDER)) else { return kit };
    for take in Take::all() {
        let file = std::fs::read(folder.join(take.file_name())).ok();
        if let Some((sound, rate)) = file.and_then(|f| samples::from_wav(&f)) {
            kit.insert(take, sound, rate);
        }
    }
    kit.drop_quiet();
    kit
}

impl FretSage {
    pub fn my_sound(&mut self, ui: &mut Ui) {
        if self.engine.input_error.is_some() {
            if ui.button("Try the microphone again").clicked() {
                self.engine.start_listening();
            }
            return;
        }
        match self.session.take() {
            Some(session) => self.session = self.record_notes(ui, session),
            None => self.my_sound_start(ui),
        }
        self.engine.record(self.session.is_some());
    }

    fn my_sound_start(&mut self, ui: &mut Ui) {
        let takes = Take::all();
        let missing = takes.iter().filter(|t| !self.kit.has(t)).count();
        let mut start = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.label(RichText::new("My guitar sound").size(22.0).strong().color(Color32::WHITE));
            let text = "Record your own guitar and amp, and Listen will play songs with that sound.";
            ui.label(RichText::new(text).color(DIM));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let name = match missing {
                    0 => None,
                    m if m == takes.len() => Some("Start recording"),
                    _ => Some("Continue recording"),
                };
                if let Some(name) = name {
                    if big_button(ui, name) {
                        start = Some(takes.iter().copied().filter(|t| !self.kit.has(t)).collect());
                    }
                }
                ui.label(RichText::new(format!("{} of {} recorded", takes.len() - missing, takes.len())).color(DIM));
            });
            ui.add_space(6.0);
            ui.label(format!("1. Check the guitar input: {}", self.engine.input_name));
            ui.label("2. Choose the amp tone you want to keep. Turn delay and reverb off.");
            ui.label("3. Tune up, then play what the screen shows, one at a time.");
            ui.horizontal(|ui| {
                loudness_meter(ui, self.engine.loudness(), listen::GATE);
                ui.label(RichText::new("Play a string: the bar should pass the line.").color(DIM));
            });
            ui.add_space(8.0);
            for kind in Kind::ALL {
                let group: Vec<Take> = takes.iter().copied().filter(|t| t.kind == kind).collect();
                let count = group.iter().filter(|t| self.kit.has(t)).count();
                let badge = if count == group.len() { Badge::Done } else { Badge::Number(count) };
                let detail = RichText::new(format!("{count} of {}", group.len())).color(DIM);
                let title = if count == group.len() { format!("{}: record again", kind.name()) } else { kind.name().into() };
                if list_row(ui, badge, &title, detail, false) {
                    let left: Vec<Take> = group.iter().copied().filter(|t| !self.kit.has(t)).collect();
                    start = Some(if left.is_empty() { group } else { left });
                }
            }
            ui.add_space(4.0);
            let text = "You can stop at any time. The app's own guitar fills in what is missing. The recordings stay on this device.";
            ui.label(RichText::new(text).color(DIM));
            if missing < takes.len() {
                let name = if self.sure { "Really delete all recordings?" } else { "Delete all recordings" };
                if ui.button(name).clicked() {
                    if self.sure {
                        self.delete_recordings();
                    }
                    self.sure = !self.sure;
                }
            }
        });
        if let Some(takes) = start {
            self.sure = false;
            // Old sound must not count as the first note.
            self.engine.sound();
            self.session = Some(Session { takes, current: 0, recorder: None, doubtful: None, saved: None });
        }
    }

    /// Returns the session, or `None` when it is over.
    fn record_notes(&mut self, ui: &mut Ui, mut session: Session) -> Option<Session> {
        let now = ui.input(|i| i.time);
        if session.saved.is_some_and(|at| now - at > PRAISE_SECONDS) && self.sample_until.is_none() {
            session.go(session.current + 1);
        }
        let take = *session.takes.get(session.current)?;
        let sound = self.engine.sound();
        // Do not record the app's own speakers.
        if let Some((sound, rate)) = sound.filter(|_| {
            session.saved.is_none() && session.doubtful.is_none() && self.sample_until.is_none()
        }) {
            let recorder = session.recorder.get_or_insert_with(|| Recorder::new(take, rate, self.kit.usual_loudness()));
            if let Some(recording) = recorder.push(&sound) {
                session.recorder = None;
                if recording.problem.is_none() {
                    self.keep(take, recording);
                    session.saved = Some(now);
                } else {
                    session.doubtful = Some(recording);
                }
            }
        }

        let mut open = true;
        ui.horizontal_wrapped(|ui| {
            open = !ui.button("Finish").clicked();
            if ui.add_enabled(session.current > 0, egui::Button::new("Back")).clicked() {
                session.go(session.current - 1);
            }
            if ui.button("Skip").clicked() {
                session.go(session.current + 1);
            }
            ui.label(RichText::new(format!("{} / {}", (session.current + 1).min(session.takes.len()), session.takes.len())).color(DIM));
            loudness_meter(ui, self.engine.loudness(), listen::GATE);
        });
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(take_title(&take)).size(26.0).strong().color(Color32::WHITE));
            let how = match take.kind {
                Kind::MutedNote | Kind::MutedChord => "Rest the palm on the strings at the bridge and pick once.",
                Kind::Dead => "Touch the strings without pressing, so that they only click.",
                Kind::Pinch => "Let the side of your thumb brush the string right after the pick, so that it squeals.",
                Kind::Harmonic => "Touch the string lightly above the fret wire, pick, then lift the finger.",
                Kind::PowerChord | Kind::Note => "Pick once and let it ring until I say so.",
            };
            ui.label(how);
            ui.add_space(6.0);
            if session.saved.is_some() {
                ui.label(RichText::new("Got it!").size(22.0).color(GREEN));
            } else if let Some(doubtful) = &session.doubtful {
                ui.label(RichText::new(problem_text(&take, doubtful.problem.as_ref())).size(18.0).color(AMBER));
            } else if session.recorder.as_ref().is_some_and(|r| r.recording()) {
                ui.label(RichText::new("Recording...").size(22.0).color(RED));
            } else {
                ui.label(RichText::new("Silence the strings, then play").size(22.0).color(AMBER));
            }
        });
        if session.doubtful.is_some() {
            ui.vertical_centered(|ui| {
                if big_button(ui, "Try again") {
                    session.doubtful = None;
                } else if ui.button("It was right, keep it").clicked() {
                    if let Some(recording) = session.doubtful.take() {
                        self.keep(take, recording);
                        session.saved = Some(now);
                    }
                }
            });
        } else if self.kit.has(&take) {
            ui.vertical_centered(|ui| {
                if ui.button("Hear it").clicked() {
                    session.recorder = None;
                    self.hear(&take, now);
                }
            });
        }
        take_tab(ui, &take);
        open.then_some(session)
    }

    fn keep(&mut self, take: Take, recording: Recording) {
        self.write(&format!("{FOLDER}/{}", take.file_name()), samples::to_wav(&recording.sound, recording.rate));
        if self.kit.is_empty() {
            self.sound = Sound::Mine;
        }
        self.kit.insert(take, recording.sound, recording.rate);
    }

    fn hear(&mut self, take: &Take, now: f64) {
        let technique = take.kind.technique();
        let note = |(string, fret)| fretsage_core::tab::Note { technique, ..fretsage_core::tab::Note::new(0.0, 3.0, string, fret) };
        let tab = Tab::new("", 60.0, take.strings().into_iter().map(note).collect());
        let music = samples::render(&tab, &self.kit, self.engine.sample_rate());
        let seconds = if take.kind.muted() { 1.0 } else { 3.0 };
        self.engine.play(60.0, 0.0, false, music);
        self.sample_until = Some(now + seconds);
    }

    fn delete_recordings(&mut self) {
        if let Some(folder) = self.save_file.as_ref().map(|f| f.with_file_name(FOLDER)) {
            for take in Take::all() {
                let _ = std::fs::remove_file(folder.join(take.file_name()));
            }
        }
        self.kit.clear();
        self.sound = Sound::Metal;
    }
}

fn take_title(take: &Take) -> String {
    let what = match take.kind {
        Kind::PowerChord => "Power chord",
        Kind::MutedNote => "Palm-muted note",
        Kind::MutedChord => "Palm-muted power chord",
        Kind::Note => "Single note",
        Kind::Dead => "Dead strum",
        Kind::Pinch => "Pinch harmonic",
        Kind::Harmonic => "Natural harmonic",
    };
    if take.kind == Kind::Dead {
        let names: Vec<&str> = take.strings().iter().map(|n| STRING_NAMES[n.0]).collect();
        return format!("{what}: strings {}", names.join(", "));
    }
    let places: Vec<String> = take
        .strings()
        .iter()
        .map(|&(s, f)| if f == 0 { format!("{} string open", STRING_NAMES[s]) } else { format!("{} string fret {f}", STRING_NAMES[s]) })
        .collect();
    format!("{what}: {}", places.join(" + "))
}

fn problem_text(take: &Take, problem: Option<&Problem>) -> String {
    match problem {
        Some(Problem::WrongNote(None)) if take.strings().len() > 1 => {
            "That did not sound like this chord. Check both frets and the tuning.".into()
        }
        Some(Problem::WrongNote(Some(midi))) => format!("That sounded like {}. Check the fret.", midi_name(*midi)),
        Some(Problem::WrongNote(None)) | None => "I could not tell which note that was.".into(),
        Some(Problem::OutOfTune(cents)) => {
            format!("The string is too {}. Tune it first.", if *cents > 0.0 { "high" } else { "low" })
        }
        Some(Problem::TooShort) => "That was too short. Let it ring.".into(),
        Some(Problem::TooQuiet) => "That was very quiet. Pick a little harder.".into(),
        Some(Problem::Rings) => "That kept ringing. Touch the strings so that they only click.".into(),
    }
}

/// The note as it stands in a tab.
fn take_tab(ui: &mut Ui, take: &Take) {
    let (response, p) = ui.allocate_painter(ui.available_size(), Sense::hover());
    let area = response.rect;
    let gap = (area.height() / 6.5).min(34.0);
    let width = area.width().min(420.0);
    let (left, right) = (area.center().x - width / 2.0, area.center().x + width / 2.0);
    for s in 0..6 {
        let y = area.top() + gap * (s as f32 + 0.7);
        p.line_segment([pos2(left + 24.0, y), pos2(right, y)], Stroke::new(1.0 + s as f32 * 0.4, STRING_COLOURS[s].gamma_multiply(0.45)));
        p.text(pos2(left + 10.0, y), Align2::CENTER_CENTER, STRING_NAMES[s], FontId::proportional(16.0), STRING_COLOURS[s]);
        if let Some((_, fret)) = take.strings().iter().find(|n| n.0 == s) {
            let at = pos2(area.center().x, y);
            p.circle_filled(at, gap * 0.48, STRING_COLOURS[s]);
            let text = if take.kind == Kind::Dead { "x".to_string() } else { fret.to_string() };
            p.text(at, Align2::CENTER_CENTER, text, FontId::proportional(gap * 0.6), Color32::BLACK);
        }
    }
}
