//! Everything in FretSage that is not screen or sound card.

mod amp;
pub mod difficulty;
pub mod exercises;
pub mod game;
pub mod lessons;
pub mod listen;
pub mod metronome;
pub mod mysongs;
pub mod phrase;
pub mod progress;
pub mod samples;
pub mod soundcheck;
pub mod synth;
pub mod tab;
pub mod tuner;

#[cfg(test)]
mod full_run_tests;
