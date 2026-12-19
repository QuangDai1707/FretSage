//! A virtual guitarist plays whole exercises through the real listening and scoring code.

use crate::difficulty::{adapt, Level};
use crate::exercises;
use crate::game::Game;
use crate::listen::{Heard, Listener};
use crate::metronome::Metronome;
use crate::synth;
use crate::tab::Tab;

const SR: f64 = 48_000.0;

fn listen_and_score(tab: &Tab, sound: &[f32]) -> Game {
    let mut listener = Listener::new(SR);
    let mut game = Game::new(tab);
    for chunk in sound.chunks(480) {
        for heard in listener.push(chunk) {
            game.hear(heard);
        }
    }
    game.advance(f64::MAX, 0.0);
    game
}

#[test]
fn playing_an_exercise_well_earns_the_unlock() {
    for tab in exercises::all() {
        for level in Level::ALL {
            let tab = adapt(&tab, level);
            let game = listen_and_score(&tab, &synth::render(&tab, SR));
            assert!(
                game.unlocks_next_level(),
                "{} {}: only {:.0}%",
                tab.title,
                level.name(),
                game.accuracy() * 100.0
            );
        }
    }
}

#[test]
fn playing_the_wrong_notes_does_not() {
    for tab in exercises::all() {
        let mut wrong = tab.clone();
        for n in &mut wrong.notes {
            n.fret += 1;
        }
        let game = listen_and_score(&tab, &synth::render(&wrong, SR));
        assert_eq!(game.stars(), 0, "{}: {:.0}%", tab.title, game.accuracy() * 100.0);
    }
}

#[test]
fn dragging_behind_is_reported_as_late_not_wrong() {
    let tab = adapt(&exercises::all()[0], Level::Original);
    let mut sound = vec![0.0; (SR * 0.2) as usize];
    sound.extend(synth::render(&tab, SR));
    let game = listen_and_score(&tab, &sound);
    let stats = game.stats();
    assert!(stats.late as usize >= game.targets.len() * 8 / 10, "{stats:?}");
    assert!((game.usual_offset().unwrap() - 0.2).abs() < 0.03);
}

#[test]
fn the_metronome_is_not_mistaken_for_a_guitar() {
    let mut metronome = Metronome::new(SR, 120.0, 4);
    let clicks: Vec<f32> = (0..SR as usize * 10).map(|_| metronome.next_sample()).collect();
    let heard: Vec<Heard> = Listener::new(SR).push(&clicks);
    assert!(heard.is_empty(), "{heard:?}");
}

/// Not every full chord has a clear pitch, so this only guards against lessons that
/// nobody could finish.
#[test]
fn every_lesson_can_be_finished_by_playing_it() {
    let lessons = crate::lessons::all();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().div_ceil(2));
    let weak: Vec<String> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                let mine = lessons.iter().skip(t).step_by(threads);
                s.spawn(move || {
                    mine.filter_map(|l| {
                        let game = listen_and_score(&l.tab, &synth::render(&l.tab, SR));
                        (game.stars() < 2).then(|| format!("{}: {:?}", l.tab.title, game.stats()))
                    })
                    .collect::<Vec<_>>()
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    assert!(weak.is_empty(), "{}", weak.join("\n"));
}
