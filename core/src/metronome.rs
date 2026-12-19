//! A metronome that counts audio samples, so it cannot drift from the sound.

pub struct Metronome {
    sample_rate: f64,
    bpm: f64,
    beats_per_bar: u32,
    /// Position inside the current beat, 0.0 to 1.0.
    phase: f64,
    beat: u32,
    started: bool,
    seed: u32,
}

impl Metronome {
    pub fn new(sample_rate: f64, bpm: f64, beats_per_bar: u32) -> Self {
        assert!(sample_rate > 0.0 && bpm > 0.0 && beats_per_bar > 0);
        Self { sample_rate, bpm, beats_per_bar, phase: 0.0, beat: 0, started: false, seed: 0x9E37_79B9 }
    }

    /// For a tab with `bar` beats in a bar. Bars like 7/8 hold half a beat, so they
    /// click twice as often to keep the loud click on the first beat.
    pub fn for_bar(sample_rate: f64, bpm: f64, bar: f64) -> Self {
        let clicks = if bar.fract() == 0.0 { 1.0 } else { 2.0 };
        Self::new(sample_rate, bpm * clicks, ((bar * clicks).round() as u32).max(1))
    }

    /// The next sample of click sound. The first beat of each bar is louder.
    ///
    /// Clicks are noise rather than beeps, because a beep coming back through the
    /// microphone has a pitch and would be scored as a guitar note.
    pub fn next_sample(&mut self) -> f32 {
        if self.started {
            self.phase += self.bpm / 60.0 / self.sample_rate;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
                self.beat = (self.beat + 1) % self.beats_per_bar;
            }
        }
        self.started = true;
        let t = self.phase * 60.0 / self.bpm;
        if t > 0.03 {
            return 0.0;
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let noise = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
        let (volume, fade) = if self.beat == 0 { (0.6, 130.0) } else { (0.3, 260.0) };
        noise * volume * (-t * fade).exp() as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_eight_is_loud_every_seventh_click() {
        // 120 bpm: a half beat is 12 000 samples, and a 3.5 beat bar is 84 000.
        let mut m = Metronome::for_bar(48_000.0, 120.0, 3.5);
        let sound: Vec<f32> = (0..100_000).map(|_| m.next_sample()).collect();
        let peak = |at: usize| sound[at..at + 200].iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!(peak(84_000) > 0.4 && peak(12_000) < 0.35 && peak(72_000) < 0.35);
    }

    #[test]
    fn clicks_land_exactly_on_the_beat() {
        let mut m = Metronome::new(48_000.0, 120.0, 4);
        let sound: Vec<f32> = (0..96_000).map(|_| m.next_sample()).collect();
        for beat in 0..4 {
            let at = beat * 24_000;
            let loud = |r: &[f32]| r.iter().any(|s| s.abs() > 0.1);
            assert!(loud(&sound[at..at + 500]), "click {beat} is missing");
            assert!(!loud(&sound[at + 4_000..at + 23_900]), "noise after click {beat}");
        }
    }
}
