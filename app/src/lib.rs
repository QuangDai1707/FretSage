//! FretSage's screens, shared by PC and Android.

mod audio;
mod headstock;
mod mysound;

use audio::Engine;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};
use fretsage_core::difficulty::{adapt, Level};
use fretsage_core::game::{Game, Judgement, Stats};
use fretsage_core::lessons::{self, Lesson};
use fretsage_core::listen::Heard;
use fretsage_core::mysongs::{self, Song};
use fretsage_core::progress::Progress;
use fretsage_core::samples::{self, Kit};
use fretsage_core::soundcheck::{frets_off, NoteCheck, Phase, SoundCheck};
use fretsage_core::tab::{midi_name, Tab, Technique, STANDARD_TUNING, STRING_NAMES};
use fretsage_core::{exercises, listen, synth, tuner};
use std::path::PathBuf;

const BACKGROUND: Color32 = Color32::from_rgb(18, 16, 24);
const PANEL: Color32 = Color32::from_rgb(30, 26, 40);
const AMBER: Color32 = Color32::from_rgb(255, 176, 46);
const GREEN: Color32 = Color32::from_rgb(94, 220, 130);
const RED: Color32 = Color32::from_rgb(240, 90, 90);
const DIM: Color32 = Color32::from_rgb(130, 124, 145);
const STRING_COLOURS: [Color32; 6] = [
    Color32::from_rgb(214, 120, 255),
    // Silver, not green: green means "you hit it".
    Color32::from_rgb(205, 210, 222),
    Color32::from_rgb(255, 150, 60),
    Color32::from_rgb(80, 170, 255),
    Color32::from_rgb(255, 215, 70),
    Color32::from_rgb(255, 95, 95),
];
/// How long we wait for the listener to report a note before calling it missed.
const LISTEN_GRACE: f64 = 0.25;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Lessons,
    MySongs,
    Exercises,
    Tuner,
    SoundCheck,
    MySound,
}

/// The guitar that Listen plays with.
#[derive(Clone, Copy, PartialEq)]
enum Sound {
    Metal,
    Clean,
    Mine,
}

impl Sound {
    fn name(self) -> &'static str {
        match self {
            Sound::Metal => "Metal guitar",
            Sound::Clean => "Clean guitar",
            Sound::Mine => "My guitar",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Controls {
    Guitar,
    Tap,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Listen,
    Practice,
    Game,
}

const SONG_FILE: &str = "my-songs.txt";
const SONG_HELP: &str = "\
Type one chord or note after another, with spaces between them.

022   a chord: the fret on each string, thickest string first. A dot skips a string: ..02 starts on the D string. Fret 10 is A, 11 is B, 12 is C and so on.
w h q e s   length of the notes that follow: whole, half, quarter, eighth, sixteenth. q. is dotted. t is an eighth triplet.
-   a rest
_   hold the last note longer
|   end of a bar
0*4   the same note four times
[ ... ]x2   play a part twice
x   a muted click

How to play a note goes after it: 0'p palm mute, 'h hammer-on, 'o pull-off, 't tap, 's slide, 'b bend, 'bb full bend, 'r bend and back, 'v vibrato, 'n harmonic, 'a pinch harmonic.

Example:
[ e 0'p*6 q 022 | e 0'p*4 q 355 022 ]x2";
const BARS: [(&str, f64); 8] = [
    ("4/4", 4.0),
    ("3/4 or 6/8", 3.0),
    ("2/4", 2.0),
    ("5/4", 5.0),
    ("6/4 or 12/8", 6.0),
    ("5/8", 2.5),
    ("7/8", 3.5),
    ("9/8", 4.5),
];

struct Run {
    mode: Mode,
    tab: Tab,
    level: Level,
    game: Game,
    /// False when only listening, or when practising without a microphone.
    scored: bool,
    last: Option<(Judgement, f64)>,
    /// The newest note that came in from the guitar.
    heard: Option<u8>,
}

struct Finished {
    mode: Mode,
    stats: Stats,
    /// How late the notes usually came, in milliseconds.
    offset_ms: f64,
    score: u32,
    accuracy: f64,
    stars: u8,
    best_combo: u32,
    record: bool,
    opened: Option<Level>,
    /// For a lesson: was it played well enough to tick it off?
    lesson_done: Option<bool>,
}

pub struct FretSage {
    engine: Engine,
    songs: Vec<Tab>,
    song: usize,
    lessons: Vec<Lesson>,
    /// The lesson that is open, or `None` for the list.
    lesson: Option<usize>,
    /// The chapter shown in the list. `None` follows the player's progress.
    chapter: Option<usize>,
    /// The own song that is open, counted like `lesson`.
    my_song: Option<usize>,
    /// The player's own songs. They are also the last of `lessons`, in the same order.
    my_songs: Vec<Song>,
    /// The title being typed, while the open song is being edited.
    editing: Option<String>,
    /// Delete was pressed once.
    sure: bool,
    save_error: Option<String>,
    level: Level,
    /// Percent of the level's normal tempo.
    tempo: f64,
    click: bool,
    sound: Sound,
    /// The player's own recordings.
    kit: Kit,
    session: Option<mysound::Session>,
    /// A single recording is being played until then.
    sample_until: Option<f64>,
    controls: Controls,
    screen: Screen,
    run: Option<Run>,
    finished: Option<Finished>,
    check: Option<SoundCheck>,
    /// Last clear pitch and when it was heard, so the text does not flicker.
    last_pitch: Option<(f64, f64)>,
    tuning: tuner::Tuner,
    /// Painted the first time the tuner opens.
    head_picture: Option<egui::TextureHandle>,
    progress: Progress,
    save_file: Option<PathBuf>,
}

impl FretSage {
    fn new(ctx: &egui::Context, folder: Option<PathBuf>) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        ctx.all_styles_mut(|s| {
            s.visuals.panel_fill = BACKGROUND;
            s.visuals.selection.bg_fill = AMBER;
            s.visuals.selection.stroke = Stroke::new(1.0, Color32::BLACK);
            // Big enough for fingers.
            s.spacing.interact_size.y = 30.0;
            s.spacing.button_padding = vec2(10.0, 5.0);
            s.spacing.slider_width = 130.0;
        });
        let save_file = folder.map(|f| f.join("progress.txt"));
        let progress = save_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| Progress::from_text(&t))
            .unwrap_or_default();
        let my_songs = save_file
            .as_ref()
            .and_then(|f| std::fs::read(f.with_file_name(SONG_FILE)).ok())
            .map(|t| mysongs::from_text(&String::from_utf8_lossy(&t)))
            .unwrap_or_default();
        let kit = mysound::load(&save_file);
        let mut lessons = lessons::all();
        lessons.extend(my_songs.iter().map(Song::to_lesson));
        Self {
            engine: Engine::new(),
            songs: exercises::all(),
            song: 0,
            lessons,
            lesson: None,
            chapter: None,
            my_song: None,
            my_songs,
            editing: None,
            sure: false,
            save_error: None,
            level: Level::Easy,
            tempo: 100.0,
            click: true,
            sound: if kit.is_empty() { Sound::Metal } else { Sound::Mine },
            kit,
            session: None,
            sample_until: None,
            controls: Controls::Guitar,
            screen: Screen::Lessons,
            run: None,
            finished: None,
            check: None,
            last_pitch: None,
            tuning: tuner::Tuner::default(),
            head_picture: None,
            progress,
            save_file,
        }
    }

    fn save(&mut self) {
        self.write("progress.txt", self.progress.to_text());
    }

    fn save_songs(&mut self) {
        self.write(SONG_FILE, mysongs::to_text(&self.my_songs));
    }

    fn write(&mut self, name: &str, content: impl AsRef<[u8]>) {
        let Some(file) = self.save_file.as_ref().map(|f| f.with_file_name(name)) else { return };
        let result = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, content));
        self.save_error = result.err().map(|e| format!("Could not save: {e}"));
    }

    /// How many lessons belong to the course. The player's own songs follow them.
    fn course(&self) -> usize {
        self.lessons.len() - self.my_songs.len()
    }

    fn new_song(&mut self) {
        let taken = |t: &String| self.lessons.iter().any(|l| l.tab.title == *t);
        let title = (1..).map(|n| format!("My song {n}")).find(|t| !taken(t)).unwrap_or_default();
        let song = Song::new(&title);
        let i = self.lessons.len();
        self.lessons.push(song.to_lesson());
        self.my_songs.push(song);
        self.my_song = Some(i);
        self.edit(i);
        self.save_songs();
    }

    /// The lesson or own song on the screen.
    fn open(&self) -> Option<usize> {
        match self.screen {
            Screen::Lessons => self.lesson,
            Screen::MySongs => self.my_song,
            _ => None,
        }
    }

    /// Everything typed here is saved right away.
    fn song_editor(&mut self, ui: &mut Ui, i: usize) {
        let Some(mut title) = self.editing.take() else { return };
        let mine = i - self.course();
        let before = self.my_songs[mine].clone();
        let (mut back, mut delete) = (false, false);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                back = big_button(ui, "Back to the song");
                if ui.button(if self.sure { "Really delete it?" } else { "Delete" }).clicked() {
                    delete = self.sure;
                    self.sure = true;
                }
                ui.label(RichText::new("Saved on this device as you type.").color(DIM));
            });
            let song = &mut self.my_songs[mine];
            ui.horizontal_wrapped(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut title).desired_width(220.0).char_limit(60));
                let name = title.trim();
                let taken = self.lessons.iter().enumerate().any(|(k, l)| k != i && l.tab.title == name);
                if name.is_empty() || taken {
                    let problem = if taken { "Another song has this name." } else { "Give it a name." };
                    ui.label(RichText::new(problem).color(RED));
                } else {
                    song.title = name.replace(char::is_control, " ");
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::DragValue::new(&mut song.bpm).range(mysongs::SPEEDS).max_decimals(0).suffix(" beats a minute"));
                let name = BARS.iter().find(|b| b.1 == song.bar).map_or("Other", |b| b.0);
                egui::ComboBox::from_label("Time").selected_text(name).show_ui(ui, |ui| {
                    for (name, beats) in BARS {
                        ui.selectable_value(&mut song.bar, beats, name);
                    }
                });
                let name = mysongs::TUNINGS.iter().find(|t| t.1 == song.tuning).map_or("", |t| t.0);
                egui::ComboBox::from_label("Tuning").selected_text(name).show_ui(ui, |ui| {
                    for (name, tuning) in mysongs::TUNINGS {
                        ui.selectable_value(&mut song.tuning, tuning, name);
                    }
                });
            });
            let l = &self.lessons[i];
            let (text, colour) = if l.tab.notes.is_empty() {
                (l.text.clone(), AMBER)
            } else {
                (format!("Ready to play: {} bars.", (l.tab.beats() / l.tab.bar).ceil()), GREEN)
            };
            ui.label(RichText::new(text).color(colour));
            let tab = egui::TextEdit::multiline(&mut song.tab)
                .font(egui::TextStyle::Monospace)
                .hint_text("e 0'p*6 q 022 |")
                .desired_rows(6)
                .desired_width(f32::INFINITY);
            ui.add(tab);
            egui::CollapsingHeader::new("How to write a song").default_open(true).show(ui, |ui| {
                ui.label(RichText::new(SONG_HELP).monospace());
            });
        });
        if delete {
            self.progress.lessons.remove(&before.title);
            self.my_songs.remove(mine);
            self.lessons.remove(i);
            self.my_song = None;
            self.save();
            self.save_songs();
            return;
        }
        let song = &self.my_songs[mine];
        if *song != before {
            if song.title != before.title && self.progress.lessons.remove(&before.title) {
                self.progress.lessons.insert(song.title.clone());
                self.save();
            }
            self.lessons[i] = self.my_songs[mine].to_lesson();
            self.sure = false;
            self.save_songs();
        }
        if !back {
            self.editing = Some(title);
        }
    }

    fn chosen_tab(&self) -> Tab {
        let mut tab = match self.open() {
            Some(i) => self.lessons[i].tab.clone(),
            None => adapt(&self.songs[self.song], self.level),
        };
        tab.bpm *= self.tempo / 100.0;
        tab
    }

    fn start(&mut self, mode: Mode) {
        let tab = self.chosen_tab();
        let music = if mode == Mode::Listen {
            let rate = self.engine.sample_rate();
            match self.sound {
                Sound::Metal => synth::render_metal(&tab, rate),
                Sound::Clean => synth::render(&tab, rate),
                Sound::Mine => samples::render(&tab, &self.kit, rate),
            }
        } else {
            Vec::new()
        };
        let mut scored = mode != Mode::Listen;
        if scored && self.controls == Controls::Guitar {
            self.engine.start_listening();
            if self.engine.input_error.is_some() {
                // Practice is still useful without a microphone.
                if mode == Mode::Game {
                    return;
                }
                scored = false;
            }
            self.engine.heard();
        }
        self.finished = None;
        self.engine.play(tab.bpm, tab.bar, self.click, music);
        let game = Game::new(&tab);
        self.run = Some(Run { mode, game, tab, level: self.level, scored, last: None, heard: None });
    }

    fn stop(&mut self) {
        self.engine.stop();
        self.engine.stop_listening();
        self.run = None;
        self.check = None;
        self.session = None;
        self.sample_until = None;
        self.engine.record(false);
    }

    /// Moves the current run forward: listens, scores, and ends it.
    fn update_run(&mut self, tapped: bool) {
        let Some(now) = self.engine.song_time() else { return };
        let heard = self.engine.heard();
        let delay = self.progress.delay_ms / 1000.0;
        let Some(run) = &mut self.run else { return };

        if run.scored {
            for h in heard {
                run.heard = h.midi.or(run.heard);
                let h = Heard { time: h.time - delay, ..h };
                if let Some(j) = run.game.hear(h) {
                    run.last = Some((j, now));
                }
            }
            let grace = if self.controls == Controls::Guitar { LISTEN_GRACE + delay.max(0.0) } else { 0.0 };
            if tapped {
                let next = run.game.targets.iter().filter(|t| t.result.is_none()).min_by(|a, b| {
                    (a.time - now).abs().total_cmp(&(b.time - now).abs())
                });
                if let Some(midi) = next.map(|t| t.midis[0]) {
                    if let Some(j) = run.game.hear(Heard::note(now, midi)) {
                        run.last = Some((j, now));
                    }
                }
            }
            if run.game.advance(now, grace) > 0 {
                run.last = Some((Judgement::Miss, now));
            }
        }

        if now < run.tab.beats() * 60.0 / run.tab.bpm + 0.5 + delay.max(0.0) {
            return;
        }
        if run.scored {
            run.game.advance(f64::MAX, 0.0);
            let (title, level, game) = (run.tab.title.clone(), run.level, &run.game);
            // Only the game opens harder levels and sets records. Tapping trains timing
            // only, so it does not count.
            let counts = run.mode == Mode::Game && self.controls == Controls::Guitar;
            let lesson_done = matches!(self.screen, Screen::Lessons | Screen::MySongs)
                .then(|| self.controls == Controls::Guitar && game.stars() >= 2);
            if lesson_done == Some(true) {
                self.progress.lessons.insert(title.clone());
            }
            self.finished = Some(Finished {
                lesson_done,
                mode: run.mode,
                stats: game.stats(),
                offset_ms: game.usual_offset().unwrap_or(0.0) * 1000.0,
                score: game.score,
                accuracy: game.accuracy(),
                stars: game.stars(),
                best_combo: game.best_combo,
                record: counts && self.progress.record(&title, level, game.score),
                opened: (counts && game.unlocks_next_level())
                    .then(|| self.progress.unlock_after(&title, level))
                    .flatten(),
            });
            self.save();
        }
        self.stop();
    }

    /// The tuner and the sound check listen all the time, the others only while playing.
    fn always_listens(&self) -> bool {
        matches!(self.screen, Screen::Tuner | Screen::SoundCheck | Screen::MySound)
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("FretSage").size(22.0).strong().color(AMBER));
            ui.separator();
            let screens = [
                (Screen::Lessons, "Lessons"),
                (Screen::MySongs, "My songs"),
                (Screen::Exercises, "Exercises"),
                (Screen::Tuner, "Tuner"),
                (Screen::SoundCheck, "Sound check"),
                (Screen::MySound, "My sound"),
            ];
            for (screen, name) in screens {
                if ui.selectable_label(self.screen == screen, name).clicked() {
                    // Pressing the tab you are on goes back to its list.
                    match screen {
                        _ if screen != self.screen => {}
                        Screen::Lessons => self.lesson = None,
                        Screen::MySongs => (self.my_song, self.editing) = (None, None),
                        _ => continue,
                    }
                    self.stop();
                    self.screen = screen;
                    self.finished = None;
                    self.sure = false;
                    if self.always_listens() {
                        self.engine.start_listening();
                    }
                }
            }
            for error in [&self.engine.output_error, &self.engine.input_error, &self.save_error].into_iter().flatten() {
                ui.label(RichText::new(error).color(RED));
            }
            if self.engine.microphone_muted() {
                ui.label(RichText::new("The microphone is silent. Is it muted?").color(RED));
            }
        });
    }

    fn controls(&mut self, ui: &mut Ui) {
        if self.run.is_some() {
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Stop").size(18.0)).clicked() {
                    self.stop();
                }
                if let Some(run) = self.run.as_ref().filter(|r| r.scored) {
                    let g = &run.game;
                    ui.label(RichText::new(format!("{}", g.score)).size(22.0).strong());
                    ui.label(format!("combo {}   x{}", g.combo, g.multiplier()));
                    if self.controls == Controls::Tap {
                        ui.label(RichText::new("Tap the notes, or press Space").color(DIM));
                    } else {
                        let text = run.heard.map_or("Listening...".into(), |m| format!("I hear {}", midi_name(m)));
                        ui.label(RichText::new(text).color(DIM));
                    }
                }
            });
            return;
        }
        if self.open().is_some() {
            self.lesson_controls(ui);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for i in 0..self.songs.len() {
                if ui.selectable_label(self.song == i, &self.songs[i].title).clicked() {
                    self.song = i;
                    self.finished = None;
                }
            }
            ui.separator();
            let mut step = self.level as usize;
            let slider = egui::Slider::new(&mut step, 0..=2).show_value(false);
            if ui.add(slider).on_hover_text("Difficulty").changed() {
                self.level = Level::ALL[step];
                self.finished = None;
            }
            ui.label(RichText::new(self.level.name()).color(AMBER));
            self.speed_and_click(ui);
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Listen").clicked() {
                self.start(Mode::Listen);
            }
            if ui.button("Practice").clicked() {
                self.start(Mode::Practice);
            }
            let title = &self.songs[self.song].title;
            let open = self.controls == Controls::Tap || self.progress.is_open(title, self.level);
            let best = self.progress.best(title, self.level);
            let button = egui::Button::new(RichText::new("Rhythm game").strong().color(Color32::BLACK))
                .fill(AMBER);
            if ui.add_enabled(open, button).clicked() {
                self.start(Mode::Game);
            }
            ui.selectable_value(&mut self.controls, Controls::Guitar, "Guitar");
            ui.selectable_value(&mut self.controls, Controls::Tap, "Tap");
            if !open {
                ui.label(RichText::new("Locked: earn 2 stars one level down").color(DIM));
            } else if best > 0 {
                ui.label(RichText::new(format!("Best {best}")).color(DIM));
            }
        });
    }

    fn speed_and_click(&mut self, ui: &mut Ui) {
        ui.add(egui::Slider::new(&mut self.tempo, 50.0..=120.0).step_by(5.0).fixed_decimals(0).suffix("% speed"));
        ui.checkbox(&mut self.click, "Metronome");
        let choices = [Sound::Metal, Sound::Clean, Sound::Mine];
        egui::ComboBox::from_id_salt("sound").selected_text(self.sound.name()).show_ui(ui, |ui| {
            for sound in choices.into_iter().filter(|&s| s != Sound::Mine || !self.kit.is_empty()) {
                ui.selectable_value(&mut self.sound, sound, sound.name());
            }
        });
    }

    fn lesson_controls(&mut self, ui: &mut Ui) {
        let Some(i) = self.open() else { return };
        let own = self.screen == Screen::MySongs;
        let range = if own { self.course()..self.lessons.len() } else { 0..self.course() };
        let playable = !self.lessons[i].tab.notes.is_empty();
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button(if own { "All songs" } else { "All lessons" }).clicked() {
                go = Some(None);
            }
            if ui.add_enabled(i > range.start, egui::Button::new("Previous")).clicked() {
                go = Some(Some(i - 1));
            }
            if ui.add_enabled(i + 1 < range.end, egui::Button::new("Next")).clicked() {
                go = Some(Some(i + 1));
            }
            if own && ui.button("Edit").clicked() {
                self.edit(i);
            }
            ui.separator();
            self.speed_and_click(ui);
        });
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(playable, egui::Button::new("Listen")).clicked() {
                self.start(Mode::Listen);
            }
            let button = egui::Button::new(RichText::new("Practice").strong().color(Color32::BLACK)).fill(AMBER);
            if ui.add_enabled(playable, button).clicked() {
                self.start(Mode::Practice);
            }
            ui.selectable_value(&mut self.controls, Controls::Guitar, "Guitar");
            ui.selectable_value(&mut self.controls, Controls::Tap, "Tap");
            if self.finished.is_some() && ui.button("Read again").clicked() {
                self.finished = None;
            }
            let title = self.lessons[i].tab.title.clone();
            let mut done = self.progress.lessons.contains(&title);
            if ui.checkbox(&mut done, "Done").changed() {
                if done {
                    self.progress.lessons.insert(title);
                } else {
                    self.progress.lessons.remove(&title);
                }
                self.save();
            }
        });
        if let Some(open) = go {
            if own {
                self.my_song = open;
            } else {
                self.lesson = open;
                // The list then shows the chapter the player was in.
                let before = &self.lessons[..open.unwrap_or(i)];
                let here = &self.lessons[open.unwrap_or(i)].chapter;
                let mut passed: Vec<&str> = before.iter().map(|l| l.chapter.as_str()).filter(|c| c != here).collect();
                passed.dedup();
                self.chapter = Some(passed.len());
            }
            self.finished = None;
        }
    }

    /// The course: chapters on the left, the chosen chapter's lessons on the right.
    fn lesson_list(&mut self, ui: &mut Ui) {
        let done = |l: &Lesson| self.progress.lessons.contains(&l.tab.title);
        let course = &self.lessons[..self.course()];
        let next = course.iter().position(|l| !done(l));
        let mut open = None;
        let mut chapters = Vec::new();
        for chapter in course.chunk_by(|a, b| a.chapter == b.chapter) {
            let first = chapters.last().map_or(0, |r: &std::ops::Range<usize>| r.end);
            chapters.push(first..first + chapter.len());
        }
        let with = |lesson: usize| chapters.iter().position(|r| r.contains(&lesson));
        let mut chosen = self.chapter.or(next.and_then(with)).unwrap_or(0);

        let frame = egui::Frame::new().fill(BACKGROUND).inner_margin(egui::Margin::symmetric(14, 10));
        egui::Panel::top("course").frame(frame).show_separator_line(false).show(ui, |ui| {
            let count = course.iter().filter(|l| done(l)).count();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Metal rhythm guitar").size(22.0).strong().color(Color32::WHITE));
                    ui.horizontal(|ui| {
                        let (bar, _) = ui.allocate_exact_size(vec2(170.0, 6.0), Sense::hover());
                        progress_bar(ui.painter(), bar, count, course.len());
                        ui.label(RichText::new(format!("{count} of {} lessons", course.len())).color(DIM));
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let Some(i) = next else { return };
                    if big_button(ui, if count == 0 { "Start" } else { "Continue" }) {
                        open = Some(i);
                    }
                    ui.add(egui::Label::new(RichText::new(&course[i].tab.title).color(DIM)).truncate());
                });
            });
        });

        let width = (ui.available_width() * 0.34).clamp(200.0, 310.0);
        let frame = egui::Frame::new().fill(PANEL).inner_margin(8.0);
        egui::Panel::left("chapters").frame(frame).resizable(false).exact_size(width).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (c, range) in chapters.iter().enumerate() {
                    let lessons = &course[range.clone()];
                    let count = lessons.iter().filter(|l| done(l)).count();
                    if chapter_row(ui, &lessons[0].chapter, count, lessons.len(), c == chosen) {
                        chosen = c;
                        self.chapter = Some(c);
                    }
                }
            });
        });

        let frame = egui::Frame::new().fill(BACKGROUND).inner_margin(egui::Margin::symmetric(14, 8));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let range = chapters[chosen].clone();
            ui.label(RichText::new(&course[range.start].chapter).size(18.0).strong().color(Color32::WHITE));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt(chosen).auto_shrink(false).show(ui, |ui| {
                for (n, i) in range.enumerate() {
                    let l = &course[i];
                    let badge = if done(l) { Badge::Done } else { Badge::Number(n + 1) };
                    let detail = RichText::new(format!("{:.0} BPM", l.tab.bpm)).color(DIM);
                    if list_row(ui, badge, &l.tab.title, detail, next == Some(i)) {
                        open = Some(i);
                    }
                }
            });
        });
        if open.is_some() {
            self.lesson = open;
        }
    }

    /// The songs the player typed in.
    fn song_list(&mut self, ui: &mut Ui) {
        let mut open = None;
        let mut add = false;
        let frame = egui::Frame::new().fill(BACKGROUND).inner_margin(egui::Margin::symmetric(14, 10));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(mysongs::CHAPTER).size(22.0).strong().color(Color32::WHITE));
                    ui.label(RichText::new("Kept only on this device").color(DIM));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    add = big_button(ui, "+ New song");
                });
            });
            ui.add_space(8.0);
            if self.my_songs.is_empty() {
                ui.add_space(ui.available_height() * 0.25);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No songs yet").size(20.0).color(Color32::WHITE));
                    let text = "Press + New song and type in a tab. You can then play it like any lesson.";
                    ui.label(RichText::new(text).color(DIM));
                });
                return;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let first = self.course();
                for (n, l) in self.lessons[first..].iter().enumerate() {
                    let done = self.progress.lessons.contains(&l.tab.title);
                    let badge = if done { Badge::Done } else { Badge::Number(n + 1) };
                    let detail = if l.tab.notes.is_empty() {
                        RichText::new("Not finished").color(AMBER)
                    } else {
                        let bars = (l.tab.beats() / l.tab.bar).ceil();
                        RichText::new(format!("{bars} bars, {:.0} BPM", l.tab.bpm)).color(DIM)
                    };
                    if list_row(ui, badge, &l.tab.title, detail, false) {
                        open = Some(first + n);
                    }
                }
            });
        });
        if let Some(i) = open {
            self.my_song = open;
            // There is nothing to play yet, so go on writing.
            if self.lessons[i].tab.notes.is_empty() {
                self.edit(i);
            }
        }
        if add {
            self.new_song();
        }
    }

    fn edit(&mut self, i: usize) {
        self.editing = Some(self.lessons[i].tab.title.clone());
        self.sure = false;
        self.finished = None;
    }

    fn lesson_text(&self, ui: &mut Ui, lesson: &Lesson) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&lesson.tab.title).size(22.0).strong().color(AMBER));
            ui.label(RichText::new(&lesson.chapter).color(DIM));
            if lesson.tab.tuning != STANDARD_TUNING {
                let notes: Vec<String> = lesson.tab.tuning.iter().rev().map(|&m| midi_name(m)).collect();
                ui.label(RichText::new(format!("Tune to {}", notes.join(" "))).color(RED));
            }
        });
        let height = ui.available_height() * 0.5;
        egui::ScrollArea::vertical().id_salt(&lesson.tab.title).max_height(height).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(&lesson.text).size(16.0).color(Color32::from_gray(215)));
        });
    }

    /// The scrolling tab. Returns true when it is tapped.
    fn highway(&self, ui: &mut Ui) -> bool {
        let (response, p) = ui.allocate_painter(ui.available_size(), Sense::click());
        let area = response.rect;
        let preview;
        let (tab, game, now) = match &self.run {
            Some(run) => {
                let count_in = -run.tab.bar * 60.0 / run.tab.bpm;
                (&run.tab, Some(run), self.engine.song_time().unwrap_or(count_in))
            }
            None => {
                preview = self.chosen_tab();
                (&preview, None, 0.0)
            }
        };
        let gap = (area.height() - 50.0).max(60.0) / 6.0;
        let string_y = |s: usize| area.top() + 25.0 + gap * (s as f32 + 0.5);
        let hit_x = area.left() + (area.width() * 0.16).max(60.0);
        let per_second = (area.width() * 0.22).clamp(130.0, 260.0);
        let x_at = |t: f64| hit_x + ((t - now) as f32) * per_second;
        let per_beat = 60.0 / tab.bpm;

        let bars = (tab.beats() / tab.bar).ceil() as usize;
        for bar in 0..=bars {
            let x = x_at(bar as f64 * tab.bar * per_beat);
            if x >= hit_x && x <= area.right() {
                p.line_segment(
                    [pos2(x, string_y(0)), pos2(x, string_y(5))],
                    Stroke::new(1.0, Color32::from_gray(60)),
                );
            }
        }
        for s in 0..6 {
            let y = string_y(s);
            p.line_segment(
                [pos2(area.left() + 28.0, y), pos2(area.right(), y)],
                Stroke::new(1.0 + s as f32 * 0.4, STRING_COLOURS[s].gamma_multiply(0.45)),
            );
            p.text(
                pos2(area.left() + 14.0, y),
                Align2::CENTER_CENTER,
                STRING_NAMES[s],
                FontId::proportional(16.0),
                STRING_COLOURS[s],
            );
        }
        p.line_segment([pos2(hit_x, string_y(0) - gap * 0.4), pos2(hit_x, string_y(5) + gap * 0.4)], Stroke::new(3.0, AMBER));

        let radius = (gap * 0.42).clamp(9.0, 20.0);
        for (i, strum) in tab.strums().iter().enumerate() {
            let result = game.filter(|r| r.scored).and_then(|r| r.game.verdict_of(i));
            for n in strum.iter() {
                let dead = n.technique == Technique::Dead;
                let x = x_at(n.beat * per_beat);
                let tail = x + (n.length * per_beat) as f32 * per_second - radius;
                if tail < area.left() + 28.0 || x > area.right() + radius {
                    continue;
                }
                let colour = match result {
                    Some(Judgement::Perfect | Judgement::Good) => GREEN,
                    Some(Judgement::Early | Judgement::Late) => AMBER,
                    Some(Judgement::WrongNote) => RED,
                    Some(Judgement::Miss) => Color32::from_gray(80),
                    None if dead => DIM,
                    None => STRING_COLOURS[n.string],
                };
                let y = string_y(n.string);
                let bar = Rect::from_x_y_ranges(x..=tail.max(x), y - radius * 0.25..=y + radius * 0.25);
                p.rect_filled(bar, 3.0, colour.gamma_multiply(0.5));
                p.circle_filled(pos2(x, y), radius, colour);
                let text = if dead { "x".to_string() } else { n.fret.to_string() };
                p.text(pos2(x, y), Align2::CENTER_CENTER, text, FontId::proportional(radius * 1.15), Color32::BLACK);
            }
            // How to play it, once per strum, under the lowest note.
            if let Some(n) = strum.iter().max_by_key(|n| n.string).filter(|n| n.technique != Technique::Dead) {
                let at = pos2(x_at(n.beat * per_beat), string_y(n.string) + radius + 7.0);
                if area.contains(at) {
                    p.text(at, Align2::CENTER_CENTER, n.technique.mark(), FontId::proportional(12.0), Color32::WHITE);
                }
            }
        }

        let message = if now < 0.0 && self.run.is_some() {
            Some((format!("{}", (-now / per_beat).ceil().max(1.0)), AMBER))
        } else {
            game.and_then(|r| r.last).filter(|(_, at)| now - at < 0.5).map(|(j, _)| match j {
                Judgement::Perfect => ("Perfect!".to_string(), AMBER),
                Judgement::Good => ("Good".to_string(), GREEN),
                Judgement::Early => ("Too early".to_string(), AMBER),
                Judgement::Late => ("Too late".to_string(), AMBER),
                Judgement::WrongNote => ("Wrong note".to_string(), RED),
                Judgement::Miss => ("Miss".to_string(), DIM),
            })
        };
        if let Some((text, colour)) = message {
            p.text(pos2(hit_x, area.top() + 14.0), Align2::CENTER_CENTER, text, FontId::proportional(24.0), colour);
        }
        response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed())
    }

    fn results(&self, ui: &mut Ui, f: &Finished) {
        egui::ScrollArea::vertical().show(ui, |ui| ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            let (rect, _) = ui.allocate_exact_size(vec2(150.0, 44.0), Sense::hover());
            for i in 0..3 {
                let centre = pos2(rect.left() + 25.0 + 50.0 * i as f32, rect.center().y);
                star(ui.painter(), centre, 20.0, if i < f.stars as usize { AMBER } else { Color32::from_gray(60) });
            }
            ui.label(RichText::new(format!("{}", f.score)).size(30.0).strong());
            ui.label(format!("{:.0}% hit   best combo {}", f.accuracy * 100.0, f.best_combo));
            ui.add_space(6.0);
            let s = f.stats;
            let tiles = [
                ("Perfect", s.perfect, AMBER),
                ("Good", s.good, GREEN),
                ("Too early", s.early, AMBER),
                ("Too late", s.late, AMBER),
                ("Wrong note", s.wrong, RED),
                ("Missed", s.missed, DIM),
            ];
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width().min(600.0), 58.0), Sense::hover());
            let width = row.width() / tiles.len() as f32;
            for (i, (name, count, colour)) in tiles.into_iter().enumerate() {
                let left = pos2(row.left() + width * i as f32, row.top());
                let tile = Rect::from_min_size(left, vec2(width, row.height())).shrink2(vec2(3.0, 0.0));
                let colour = if count > 0 { colour } else { Color32::from_gray(90) };
                let p = ui.painter();
                p.rect_filled(tile, 6.0, PANEL);
                let middle = tile.center();
                p.text(middle - vec2(0.0, 9.0), Align2::CENTER_CENTER, count, FontId::proportional(24.0), colour);
                p.text(middle + vec2(0.0, 17.0), Align2::CENTER_CENTER, name, FontId::proportional(13.0), DIM);
            }
            ui.add_space(4.0);
            if s.perfect + s.good + s.early + s.late > 0 {
                ui.label(match f.offset_ms.round() {
                    o if o.abs() < 20.0 => "Your timing is right on the beat".to_string(),
                    o if o < 0.0 => format!("You usually play {:.0} ms early", -o),
                    o => format!("You usually play {o:.0} ms late"),
                });
            }
            let (text, colour) = match f.lesson_done {
                Some(true) => ("Done! Two stars or more.", GREEN),
                Some(false) if self.controls == Controls::Tap => ("Play it on your guitar to tick it off.", DIM),
                Some(false) => ("Two stars tick it off.", DIM),
                None if f.mode == Mode::Practice => {
                    ("Practice score. Records and new levels come from the rhythm game.", DIM)
                }
                None => ("", DIM),
            };
            if !text.is_empty() {
                ui.label(RichText::new(text).color(colour));
            }
            if f.record {
                ui.label(RichText::new("New personal best!").color(GREEN));
            }
            if let Some(level) = f.opened {
                ui.label(RichText::new(format!("{} level unlocked!", level.name())).size(18.0).color(AMBER));
            }
        }));
    }

    fn sage(&self, ui: &mut Ui) {
        let tip = match &self.finished {
            Some(f) if f.opened.is_some() => "The strings sing for you. A harder path is open now.",
            Some(f) if f.stats.late > f.stats.perfect + f.stats.good => {
                "Right notes, but late. Felt on the beat? Raise the sound delay fix in Sound check."
            }
            Some(f) if f.stats.early > f.stats.perfect + f.stats.good => "Right notes, but rushed. Breathe, and wait for the click.",
            Some(f) if f.lesson_done == Some(true) => "Well played. Move on when you are ready for more.",
            Some(f) if f.stars == 3 && f.mode == Mode::Practice && f.lesson_done.is_none() => "Wonderful! You are ready for the rhythm game.",
            Some(f) if f.stars == 3 => "Wonderful! Try the next level, or raise the speed.",
            Some(f) if f.stars >= 1 => "Close! Slow it to 75%, play it clean, then speed up again.",
            Some(_) => "Every master missed these notes once. Listen first, then go slowly.",
            None => "Tune up, press Listen to hear it, then Practice. The game comes last.",
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
            draw_sage(ui.painter(), rect);
            ui.label(RichText::new(tip).italics());
        });
    }

    fn tuner(&mut self, ui: &mut Ui) {
        if self.engine.input_error.is_some() {
            if ui.button("Try the microphone again").clicked() {
                self.engine.start_listening();
            }
            return;
        }
        let now = ui.input(|i| i.time);
        let pitch = self.engine.pitch();
        let reading = self.tuning.update(now, pitch);
        let area = ui.available_rect_before_wrap();
        let head_width = (area.height() * 0.92).min(area.width() * 0.5);
        let (left, right) = area.split_left_right_at_x(area.left() + head_width);
        self.guitar_head(ui, left, reading, now);
        self.needle(ui, right.shrink2(vec2(12.0, 0.0)), reading, now);
    }

    /// The guitar, with a button for each string. Tapping one tunes only that string.
    fn guitar_head(&mut self, ui: &mut Ui, area: Rect, reading: Option<tuner::Reading>, now: f64) {
        let picture = self
            .head_picture
            .get_or_insert_with(|| {
                ui.ctx().load_texture("guitar head", headstock::paint(), egui::TextureOptions::LINEAR)
            })
            .id();
        let button_x = headstock::HALF_WIDTH + 22.0;
        let scale = (area.height() / headstock::HEIGHT).min(area.width() / (button_x + 26.0) / 2.0);
        let top = pos2(area.center().x, area.bottom() - headstock::HEIGHT * scale);
        let at = |(x, y): (f32, f32)| top + vec2(x, y) * scale;
        let p = ui.painter().clone();
        let rect = Rect::from_min_max(
            at((-headstock::HALF_WIDTH, 0.0)),
            at((headstock::HALF_WIDTH, headstock::HEIGHT)),
        );
        p.image(picture, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        p.text(
            at((0.0, 78.0)),
            Align2::CENTER_CENTER,
            "FretSage",
            FontId::proportional(25.0 * scale),
            Color32::from_rgb(255, 226, 160),
        );

        let active = reading.map(|r| r.string).or(self.tuning.chosen);
        for s in (0..6).rev() {
            let (post, nut) = (headstock::post(s), (headstock::nut_x(s), headstock::NUT_Y));
            let is_active = active == Some(s);
            let good = is_active && reading.is_some_and(|r| r.in_tune());
            let glow = if good { GREEN } else { AMBER };
            let thick = (1.5 + s as f32 * 0.45) * scale;
            let colour = if is_active { glow } else { Color32::from_gray(205) };
            let end = at((nut.0 * 1.04, headstock::HEIGHT));
            for (from, to) in [(at(post), at(nut)), (at(nut), end)] {
                let shadow = vec2(1.5, 1.5) * scale;
                p.line_segment([from + shadow, to + shadow], Stroke::new(thick, Color32::from_black_alpha(110)));
                p.line_segment([from, to], Stroke::new(thick, colour));
            }
            p.circle(at(post), 8.0 * scale, Color32::from_gray(215), Stroke::new(1.5 * scale, Color32::from_gray(70)));
            p.circle_filled(at(post) + vec2(-2.0, -2.5) * scale, 3.0 * scale, Color32::WHITE);

            let knob = headstock::knob(s);
            if is_active {
                let pulse = (now * 4.0).sin() as f32 * 0.5 + 0.5;
                let ring = egui::epaint::EllipseShape {
                    center: at(knob),
                    radius: vec2(21.0, 29.0) * scale,
                    fill: glow.gamma_multiply(0.45),
                    stroke: Stroke::new(2.0 + pulse, glow),
                    angle: 0.0,
                };
                p.add(ring);
            }

            let centre = at((button_x * knob.0.signum(), knob.1));
            let radius = (24.0 * scale).max(14.0);
            let hit = Rect::from_center_size(centre, egui::Vec2::splat((radius * 2.0).max(40.0)));
            let button = ui.interact(hit, ui.scope_id().with(("string", s)), Sense::click());
            if button.clicked() {
                // Tapping the chosen string again goes back to automatic.
                let next = (self.tuning.chosen != Some(s)).then_some(s);
                self.tuning.choose(next);
            }
            let (fill, text) = match (is_active, button.hovered()) {
                (true, _) => (glow, Color32::BLACK),
                (false, true) => (Color32::from_rgb(66, 60, 82), Color32::WHITE),
                (false, false) => (Color32::from_rgb(46, 41, 60), Color32::WHITE),
            };
            p.circle_filled(centre, radius, fill);
            p.text(centre, Align2::CENTER_CENTER, STRING_NAMES[s], FontId::proportional(radius), text);
            if self.tuning.tuned[s] {
                let badge = centre + vec2(radius * 0.8, -radius * 0.8);
                p.circle(badge, radius * 0.42, GREEN, Stroke::new(2.0, BACKGROUND));
                tick(&p, badge, radius * 0.22, Color32::BLACK);
            }
        }
    }

    /// Left is too low, right is too high, and the trail shows where the pitch came from.
    fn needle(&mut self, ui: &mut Ui, area: Rect, reading: Option<tuner::Reading>, now: f64) {
        let p = ui.painter().with_clip_rect(area);
        let auto = Rect::from_min_size(pos2(area.right() - 84.0, area.top() + 2.0), vec2(84.0, 32.0));
        let mut on = self.tuning.chosen.is_none();
        if ui.put(auto, egui::Checkbox::new(&mut on, "Auto")).clicked() {
            self.tuning.choose(if on { None } else { Some(reading.map_or(5, |r| r.string)) });
        }
        p.text(
            pos2(area.left(), area.top() + 18.0),
            Align2::LEFT_CENTER,
            "Standard tuning",
            FontId::proportional(16.0),
            DIM,
        );

        let chart = Rect::from_min_max(
            pos2(area.left(), area.top() + 44.0),
            pos2(area.right(), (area.bottom() - 104.0).max(area.top() + 120.0)),
        );
        let x = |cents: f64| chart.center().x + cents.clamp(-50.0, 50.0) as f32 / 50.0 * chart.width() * 0.44;
        let in_tune = reading.is_some_and(|r| r.in_tune());
        p.rect_filled(chart, 10.0, PANEL);
        for step in -5..=5 {
            let at = x(step as f64 * 10.0);
            p.line_segment([pos2(at, chart.top()), pos2(at, chart.bottom())], Stroke::new(1.0, Color32::from_gray(46)));
        }
        let zone = Rect::from_x_y_ranges(x(-5.0)..=x(5.0), chart.y_range());
        p.rect_filled(zone, 0.0, GREEN.gamma_multiply(if in_tune { 0.28 } else { 0.1 }));
        p.line_segment([pos2(x(0.0), chart.top()), pos2(x(0.0), chart.bottom())], Stroke::new(2.0, GREEN));
        for (side, align, text) in [
            (chart.left() + 10.0, Align2::LEFT_BOTTOM, "too low"),
            (chart.right() - 10.0, Align2::RIGHT_BOTTOM, "too high"),
        ] {
            p.text(pos2(side, chart.bottom() - 8.0), align, text, FontId::proportional(14.0), DIM);
        }

        let radius = 25.0;
        let needle_y = chart.top() + radius + 10.0;
        let speed = (chart.bottom() - needle_y) / tuner::TRAIL_SECONDS as f32;
        let trail: Vec<_> = self.tuning.trail.iter().collect();
        for pair in trail.windows(2) {
            let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
            // A gap means the string was silent.
            if t1 - t0 > 0.2 {
                continue;
            }
            let y = |t: f64| needle_y + (now - t) as f32 * speed;
            let fade = 1.0 - ((now - t1) / tuner::TRAIL_SECONDS) as f32;
            let colour = if c1.abs() <= 5.0 { GREEN } else { AMBER };
            p.line_segment([pos2(x(*c0), y(*t0)), pos2(x(*c1), y(*t1))], Stroke::new(3.0, colour.gamma_multiply(fade)));
        }

        let middle = area.center().x;
        let (title, hint, colour) = match reading {
            Some(r) => {
                let colour = if in_tune { GREEN } else { AMBER };
                let centre = pos2(x(r.cents), needle_y);
                p.circle(centre, radius, BACKGROUND, Stroke::new(3.0, colour));
                if in_tune {
                    tick(&p, centre, 11.0, GREEN);
                } else {
                    let text = if r.cents.abs() < 100.0 { format!("{:+.0}", r.cents) } else { "far".into() };
                    p.text(centre, Align2::CENTER_CENTER, text, FontId::proportional(18.0), colour);
                }
                let hint = match r.cents {
                    _ if in_tune => "In tune!",
                    c if c < -100.0 => "Much too low: keep tightening",
                    c if c < 0.0 => "A little low: tighten the string",
                    c if c > 100.0 => "Much too high: loosen it",
                    _ => "A little high: loosen the string",
                };
                (midi_name(STANDARD_TUNING[r.string]), hint.to_string(), colour)
            }
            None if self.tuning.tuned.iter().all(|&t| t) => {
                ("Ready!".to_string(), "All six strings are in tune. Time to play.".to_string(), GREEN)
            }
            None => match self.tuning.chosen {
                Some(s) => (midi_name(STANDARD_TUNING[s]), format!("Pluck {}", string_label(s)), Color32::WHITE),
                None => ("Pluck a string".to_string(), "I will find which one it is.".to_string(), Color32::WHITE),
            },
        };
        let size = if title.len() > 6 { 34.0 } else { 50.0 };
        p.text(pos2(middle, chart.bottom() + 36.0), Align2::CENTER_CENTER, title, FontId::proportional(size), colour);
        p.text(pos2(middle, chart.bottom() + 80.0), Align2::CENTER_CENTER, hint, FontId::proportional(19.0), colour);
    }

    fn delay_slider(&mut self, ui: &mut Ui) {
        let slider = egui::Slider::new(&mut self.progress.delay_ms, -100.0..=300.0).step_by(5.0).suffix(" ms");
        let row = egui::Layout::left_to_right(egui::Align::Center);
        let response =
            ui.allocate_ui_with_layout(vec2(310.0, 30.0), row, |ui| ui.add(slider.text("sound delay fix"))).inner;
        if response.drag_stopped() || (response.changed() && !response.dragged()) {
            self.save();
        }
        ui.label(RichText::new("Game says you are late, but you are on the beat? Raise this a little.").color(DIM));
    }
    fn sound_check(&mut self, ui: &mut Ui) {
        if self.engine.input_error.is_some() {
            if ui.button("Try the microphone again").clicked() {
                self.engine.start_listening();
            }
            return;
        }
        let (now, seconds) = ui.input(|i| (i.time, i.stable_dt.min(0.1) as f64));
        let pitch = self.engine.pitch();
        if let Some(hz) = pitch {
            self.last_pitch = Some((hz, now));
        }
        let hearing = self.last_pitch.filter(|(_, at)| now - at < 0.4).map(|(hz, _)| hz);
        let heard = self.engine.heard_notes();
        let loudness = self.engine.loudness();
        let mut start = false;

        let Some(check) = &mut self.check else {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new("Let me hear your guitar").size(28.0).strong());
                ui.label(format!("Listening to: {}", self.engine.input_name));
                ui.add_space(6.0);
                ui.label("1. Choose a clean sound: no distortion, delay or reverb.");
                ui.label("2. Tune up on the Tuner screen.");
                ui.label("3. Press Start, then play each note I show you.");
                ui.add_space(6.0);
                loudness_meter(ui, loudness, listen::GATE);
                ui.label(RichText::new("Pluck a string: the bar should pass the line.").color(DIM));
                ui.add_space(6.0);
                start = big_button(ui, "Start");
                ui.add_space(10.0);
                self.delay_slider(ui);
            });
            if start {
                self.check = Some(SoundCheck::default());
            }
            return;
        };

        let before = check.phase;
        check.update(seconds, loudness, pitch, &heard);
        let mut skip = false;
        match check.phase {
            Phase::Done => start = check_results(ui, check),
            Phase::Quiet => {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(RichText::new("Rest your hand on the strings").size(28.0).strong());
                    ui.label("Keep them silent while I measure the background noise.");
                    let left = format!("{:.0}", check.quiet_seconds_left().ceil());
                    ui.label(RichText::new(left).size(48.0).color(AMBER));
                    loudness_meter(ui, loudness, listen::GATE);
                });
            }
            Phase::Play | Phase::Praise => {
                let note = &check.notes[check.current];
                let hearing = hearing.filter(|_| loudness > check.needed());
                let right = check.phase == Phase::Praise;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} / {}", check.current + 1, check.notes.len())).color(DIM));
                    loudness_meter(ui, loudness, check.needed());
                    skip = ui.add_enabled(!right, egui::Button::new("Skip")).clicked();
                    start = ui.button("Start over").clicked();
                });
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(instruction(note)).size(24.0).strong());
                    let (text, colour) = feedback(note, right, hearing, loudness > check.needed(), check.waiting());
                    ui.label(RichText::new(text).size(18.0).color(colour));
                });
                fretboard(ui, note, right, hearing, now);
            }
        }
        if skip {
            check.skip();
        }
        if before != Phase::Done && check.phase == Phase::Done {
            let report = format!("input {}\n{}", self.engine.input_name, check.report());
            self.write("soundcheck.txt", report);
        }
        if start {
            self.check = Some(SoundCheck::default());
        }
    }
}

fn big_button(ui: &mut Ui, text: &str) -> bool {
    let text = RichText::new(text).size(20.0).strong().color(Color32::BLACK);
    ui.add(egui::Button::new(text).fill(AMBER)).clicked()
}

fn progress_bar(p: &egui::Painter, rect: Rect, done: usize, total: usize) {
    p.rect_filled(rect, 3.0, Color32::from_gray(60));
    if done > 0 {
        let filled = rect.width() * done as f32 / total as f32;
        p.rect_filled(Rect::from_min_size(rect.min, vec2(filled.max(6.0), rect.height())), 3.0, GREEN);
    }
}

/// One line of text at `left`, cut off with "..." if it is wider than `width`.
fn line_at(ui: &Ui, left: egui::Pos2, text: RichText, width: f32) {
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Truncate), width, FontId::proportional(15.0));
    ui.painter().galley(left - vec2(0.0, galley.size().y / 2.0), galley, Color32::from_gray(225));
}

fn chapter_row(ui: &mut Ui, name: &str, done: usize, total: usize, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    if chosen || response.hovered() {
        ui.painter().rect_filled(rect, 6.0, Color32::from_gray(if chosen { 60 } else { 45 }));
    }
    if chosen {
        let mark = Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0));
        ui.painter().rect_filled(mark, 1.5, AMBER);
    }
    let text = RichText::new(name).size(15.0).color(if chosen { Color32::WHITE } else { Color32::from_gray(200) });
    line_at(ui, pos2(rect.left() + 12.0, rect.top() + 15.0), text, rect.width() - 20.0);
    let bar = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - 13.0), vec2(rect.width() - 64.0, 4.0));
    progress_bar(ui.painter(), bar, done, total);
    let at = pos2(rect.right() - 8.0, bar.center().y);
    let colour = if done == total { GREEN } else { DIM };
    ui.painter().text(at, Align2::RIGHT_CENTER, format!("{done}/{total}"), FontId::proportional(12.0), colour);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

enum Badge {
    Number(usize),
    Done,
}

/// A wide row that opens a lesson or song. The next one to play has an amber badge.
fn list_row(ui: &mut Ui, badge: Badge, title: &str, detail: RichText, next: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 42.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, if response.hovered() { Color32::from_gray(58) } else { PANEL });
    let centre = pos2(rect.left() + 24.0, rect.center().y);
    match badge {
        Badge::Done => {
            p.circle_filled(centre, 12.0, GREEN);
            tick(p, centre, 5.0, Color32::BLACK);
        }
        Badge::Number(n) => {
            let colour = if next { AMBER } else { DIM };
            if next {
                p.circle_filled(centre, 12.0, AMBER);
            } else {
                p.circle_stroke(centre, 12.0, Stroke::new(1.5, colour));
            }
            let text = if next { Color32::BLACK } else { Color32::from_gray(200) };
            p.text(centre, Align2::CENTER_CENTER, n, FontId::proportional(13.0), text);
        }
    }
    let detail = egui::WidgetText::from(detail).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, FontId::proportional(13.0));
    let right = rect.right() - 14.0 - detail.size().x;
    p.galley(pos2(right, rect.center().y - detail.size().y / 2.0), detail, DIM);
    let left = rect.left() + 48.0;
    line_at(ui, pos2(left, rect.center().y), RichText::new(title).size(16.0), right - left - 12.0);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The line marks the loudness a note needs to be noticed.
fn loudness_meter(ui: &mut Ui, loudness: f32, needed: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(220.0, 18.0), Sense::hover());
    // Ears hear steps, not amounts, so the bar is logarithmic: 0.0005 to 0.5.
    let x = |v: f32| rect.left() + rect.width() * ((v.max(1e-6).log10() + 3.3) / 3.0).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(rect, 4.0, PANEL);
    let bar = Rect::from_min_max(rect.min, pos2(x(loudness), rect.bottom()));
    p.rect_filled(bar, 4.0, if loudness > needed { GREEN } else { DIM });
    p.line_segment([pos2(x(needed), rect.top()), pos2(x(needed), rect.bottom())], Stroke::new(2.0, AMBER));
}

fn string_label(string: usize) -> String {
    let side = match string {
        0 => ", the thinnest",
        5 => ", the thickest",
        _ => "",
    };
    format!("string {}{side}", string + 1)
}

fn instruction(note: &NoteCheck) -> String {
    let (name, string) = (midi_name(note.midi()), string_label(note.string));
    if note.fret == 0 {
        format!("Play {name}: {string}, no finger")
    } else {
        format!("Play {name}: {string}, press fret {}", note.fret)
    }
}

fn feedback(note: &NoteCheck, right: bool, hearing: Option<f64>, playing: bool, waiting: f64) -> (String, Color32) {
    if right {
        return ("Yes! That is the note.".into(), GREEN);
    }
    let Some(hz) = hearing else {
        return if playing {
            ("I hear sound, but no clear note. Pluck one string, clean sound.".into(), AMBER)
        } else if waiting > 10.0 {
            ("Pluck a little harder, or press Skip.".into(), DIM)
        } else {
            ("Pluck once and let it ring.".into(), DIM)
        };
    };
    let off = frets_off(hz, note.midi());
    let name = midi_name(tuner::hz_to_midi(hz).round().clamp(0.0, 127.0) as u8);
    let frets = if off.abs() == 1 { "fret" } else { "frets" };
    let text = match off {
        0 => format!("I hear {name}. Let it ring..."),
        12 | -12 => format!("I hear {name}: right note, wrong octave."),
        1.. => format!("I hear {name}: {off} {frets} too high."),
        _ => format!("I hear {name}: {} {frets} too low.", -off),
    };
    (text, if off == 0 { GREEN } else { AMBER })
}

/// The neck, with the thin string on top like written tab. Amber: play here. Blue: what I hear.
fn fretboard(ui: &mut Ui, note: &NoteCheck, right: bool, hearing: Option<f64>, now: f64) {
    const FRETS: usize = 8;
    let (response, p) = ui.allocate_painter(ui.available_size(), Sense::hover());
    let area = response.rect;
    let bottom = area.bottom() - 22.0;
    let gap = ((bottom - area.top()) / 6.0).clamp(14.0, 48.0);
    let y = |s: usize| area.top() + gap * (s as f32 + 0.5);
    let nut = area.left() + 84.0;
    let width = (area.right() - 10.0 - nut) / FRETS as f32;
    // Between the wires, where the finger goes. Open strings sit left of the nut.
    let x = |fret: u8| if fret == 0 { nut - 26.0 } else { nut + width * (fret as f32 - 0.5) };
    let wood = Rect::from_min_max(pos2(nut, area.top()), pos2(nut + width * FRETS as f32, area.top() + gap * 6.0));
    p.rect_filled(wood, 4.0, Color32::from_rgb(58, 38, 30));
    for fret in 0..=FRETS {
        let wire = nut + width * fret as f32;
        let (thick, colour) = if fret == 0 { (6.0, Color32::from_gray(225)) } else { (2.0, Color32::from_gray(140)) };
        p.line_segment([pos2(wire, wood.top()), pos2(wire, wood.bottom())], Stroke::new(thick, colour));
        if fret > 0 {
            let at = pos2(x(fret as u8), wood.bottom() + 11.0);
            p.text(at, Align2::CENTER_CENTER, fret, FontId::proportional(14.0), DIM);
        }
        if [3, 5, 7].contains(&fret) {
            p.circle_filled(pos2(x(fret as u8), wood.center().y), gap * 0.16, Color32::from_gray(150));
        }
    }
    for (s, name) in STRING_NAMES.iter().enumerate() {
        let wanted = s == note.string;
        let colour = if wanted { STRING_COLOURS[s] } else { STRING_COLOURS[s].gamma_multiply(0.45) };
        p.line_segment([pos2(nut - 44.0, y(s)), pos2(wood.right(), y(s))], Stroke::new(1.5 + s as f32 * 0.6, colour));
        let label = format!("{} {name}", s + 1);
        p.text(pos2(area.left() + 18.0, y(s)), Align2::CENTER_CENTER, label, FontId::proportional(16.0), colour);
    }

    let radius = gap * 0.44;
    let spot = pos2(x(note.fret), y(note.string));
    if let Some(hz) = hearing.filter(|_| !right) {
        // Show it on the wanted string if it fits there, or else on the nearest string that has it.
        let fret_on = |s: usize| frets_off(hz, STANDARD_TUNING[s]);
        let fits = |s: &usize| (0..=FRETS as i32).contains(&fret_on(*s));
        let place = Some(note.string).filter(fits).or_else(|| {
            (0..6).filter(fits).min_by_key(|s| s.abs_diff(note.string))
        });
        if let Some(s) = place.filter(|&s| (s, fret_on(s)) != (note.string, note.fret as i32)) {
            let at = pos2(x(fret_on(s) as u8), y(s));
            p.circle(at, radius * 0.8, STRING_COLOURS[3].gamma_multiply(0.35), Stroke::new(2.0, STRING_COLOURS[3]));
        }
    }
    let colour = if right { GREEN } else { AMBER };
    let pulse = if right { 1.0 } else { (now * 4.0).sin() as f32 * 0.5 + 0.5 };
    p.circle_stroke(spot, radius + 2.0 + 5.0 * pulse, Stroke::new(2.0, colour.gamma_multiply(0.6)));
    p.circle_filled(spot, radius, colour);
    p.text(spot, Align2::CENTER_CENTER, note.fret, FontId::proportional(radius * 1.2), Color32::BLACK);
}

/// Returns true when the player wants to start again.
fn check_results(ui: &mut Ui, check: &SoundCheck) -> bool {
    let mut again = false;
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            let title = format!("I heard {} of {} notes", check.passed(), check.notes.len());
            ui.label(RichText::new(title).size(28.0).strong());
            for line in check.advice() {
                ui.label(RichText::new(line).size(17.0).color(AMBER));
            }
            ui.add_space(8.0);
            for n in &check.notes {
                let wrong: Vec<String> = n.wrong.iter().take(4).map(|&w| midi_name(w)).collect();
                let result = match (n.passed, wrong.is_empty()) {
                    (true, _) => "heard".to_string(),
                    (false, true) => "not heard".to_string(),
                    (false, false) => format!("missed, I heard {}", wrong.join(", ")),
                };
                let text = format!("{}   string {} fret {}:  {result}", midi_name(n.midi()), n.string + 1, n.fret);
                ui.label(RichText::new(text).color(if n.passed { GREEN } else { RED }));
            }
            ui.add_space(8.0);
            again = big_button(ui, "Check again");
        });
    });
    again
}

impl eframe::App for FretSage {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        // The sound has already stopped by itself; a running song would only collect misses.
        if audio::take_interrupted() {
            self.stop();
        }
        // Also turns the tuner back on when the player returns to the app.
        if self.always_listens() && self.engine.input_error.is_none() {
            self.engine.start_listening();
        }
        let bar = egui::Frame::new().fill(PANEL).inner_margin(6.0);
        egui::Panel::top("top").frame(bar).show(ui, |ui| self.top_bar(ui));
        if self.screen == Screen::Tuner {
            egui::CentralPanel::default().show(ui, |ui| self.tuner(ui));
            ui.ctx().request_repaint();
            return;
        }
        if self.screen == Screen::MySound {
            let now = ui.input(|i| i.time);
            if self.sample_until.is_some_and(|t| now > t) {
                self.engine.stop();
                self.sample_until = None;
            }
            egui::CentralPanel::default().show(ui, |ui| self.my_sound(ui));
            ui.ctx().request_repaint();
            return;
        }
        if self.screen == Screen::SoundCheck {
            egui::CentralPanel::default().show(ui, |ui| self.sound_check(ui));
            ui.ctx().request_repaint();
            return;
        }
        if self.screen == Screen::Lessons && self.lesson.is_none() {
            self.lesson_list(ui);
            return;
        }
        if self.screen == Screen::MySongs && self.my_song.is_none() {
            self.song_list(ui);
            return;
        }
        if let Some(i) = self.my_song.filter(|_| self.screen == Screen::MySongs && self.editing.is_some()) {
            egui::CentralPanel::default().show(ui, |ui| self.song_editor(ui, i));
            return;
        }
        egui::Panel::bottom("controls").frame(bar).show(ui, |ui| self.controls(ui));
        let mut tapped = ui.input(|i| i.key_pressed(egui::Key::Space));
        egui::CentralPanel::default().show(ui, |ui| {
            if self.run.is_none() {
                match self.open().filter(|_| self.finished.is_none()) {
                    Some(i) => self.lesson_text(ui, &self.lessons[i]),
                    None => self.sage(ui),
                }
            }
            match &self.finished {
                Some(f) => self.results(ui, f),
                None => tapped |= self.highway(ui),
            }
        });
        if self.run.is_some() {
            self.update_run(tapped && self.controls == Controls::Tap);
            ui.ctx().request_repaint();
        }
    }
}

fn tick(p: &egui::Painter, c: egui::Pos2, r: f32, colour: Color32) {
    let points = vec![c + vec2(-r, 0.0), c + vec2(-r * 0.25, r * 0.7), c + vec2(r, -r * 0.7)];
    p.add(egui::Shape::line(points, Stroke::new((r * 0.35).max(2.0), colour)));
}

fn star(p: &egui::Painter, centre: egui::Pos2, radius: f32, colour: Color32) {
    // Five thin triangles around a middle, because egui can only fill convex shapes.
    let at = |angle: f32, r: f32| {
        let a = angle.to_radians() - std::f32::consts::FRAC_PI_2;
        centre + vec2(a.cos(), a.sin()) * r
    };
    for i in 0..5 {
        let tip = i as f32 * 72.0;
        let points = vec![centre, at(tip - 36.0, radius * 0.45), at(tip, radius), at(tip + 36.0, radius * 0.45)];
        p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    }
}

fn draw_sage(p: &egui::Painter, r: Rect) {
    let c = r.center();
    let u = r.width() / 34.0;
    let beard = vec![c + vec2(-11.0, 1.0) * u, c + vec2(11.0, 1.0) * u, c + vec2(0.0, 17.0) * u];
    p.circle_filled(c + vec2(0.0, -3.0) * u, 11.0 * u, Color32::from_rgb(236, 188, 150));
    p.add(egui::Shape::convex_polygon(beard, Color32::from_gray(235), Stroke::NONE));
    for side in [-1.0, 1.0] {
        p.circle_filled(c + vec2(4.0 * side, -4.0) * u, 1.6 * u, Color32::BLACK);
    }
    // Headband: he used to be in a band.
    let band = Rect::from_center_size(c + vec2(0.0, -10.0) * u, vec2(20.0, 4.0) * u);
    p.rect_filled(band, 1.0, RED);
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    let folder = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|f| f.join("FretSage"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 560.0])
            .with_min_inner_size([640.0, 380.0]),
        ..Default::default()
    };
    eframe::run_native("FretSage", options, Box::new(|cc| Ok(Box::new(FretSage::new(&cc.egui_ctx, folder)))))
}

/// Called from Java as `MainActivity.setPaused(paused)`.
#[cfg(target_os = "android")]
#[no_mangle]
extern "system" fn Java_com_fretsage_app_MainActivity_setPaused(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
    paused: u8,
) {
    audio::set_paused(paused != 0);
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: android_activity::AndroidApp) {
    let folder = app.internal_data_path();
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let result = eframe::run_native(
        "FretSage",
        options,
        Box::new(|cc| Ok(Box::new(FretSage::new(&cc.egui_ctx, folder)))),
    );
    if let Err(e) = result {
        eprintln!("FretSage stopped: {e}");
    }
}
