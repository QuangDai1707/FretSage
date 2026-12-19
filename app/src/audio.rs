//! Speakers and microphone.
//!
//! All times are "wall" seconds since the engine started, so that sound going out,
//! sound coming in and the screen can be compared with each other.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use fretsage_core::listen::{Heard, Listener};
use fretsage_core::metronome::Metronome;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};


/// True while a phone has the app in the background. The screen code does not run then,
/// so the sound threads watch this themselves.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Stays true after a pause until the screen code has dealt with it.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
pub fn set_paused(paused: bool) {
    PAUSED.store(paused, Ordering::Release);
    if paused {
        INTERRUPTED.store(true, Ordering::Release);
    }
}

pub fn take_interrupted() -> bool {
    INTERRUPTED.swap(false, Ordering::AcqRel)
}

struct Play {
    bpm: f64,
    /// Beats in a bar. One bar is counted in.
    bar: f64,
    click: bool,
    /// Sound of the song, starting after the count-in.
    music: Vec<f32>,
}

/// An `f64` that the sound threads can share with the screen. NaN means "nothing".
struct SharedF64(AtomicU64);

impl SharedF64 {
    fn new() -> Arc<Self> {
        Arc::new(Self(AtomicU64::new(f64::NAN.to_bits())))
    }
    fn set(&self, v: Option<f64>) {
        self.0.store(v.unwrap_or(f64::NAN).to_bits(), Ordering::Release);
    }
    fn get(&self) -> Option<f64> {
        Some(f64::from_bits(self.0.load(Ordering::Acquire))).filter(|v| !v.is_nan())
    }
}

/// The listening thread owns the microphone and closes it when told to stop.
struct Input {
    heard: Receiver<Heard>,
    /// The sound itself, while `Engine::recording` is on.
    sound: Receiver<Vec<f32>>,
    rate: f64,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Drop for Input {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub struct Engine {
    epoch: Instant,
    song_start: Arc<SharedF64>,
    pitch: Arc<SharedF64>,
    loudness: Arc<SharedF64>,
    /// The microphone is on but sends nothing at all.
    muted: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    output: Option<(Stream, Sender<Option<Play>>, f64)>,
    input: Option<Input>,
    pub output_error: Option<String>,
    pub input_error: Option<String>,
    /// Name of the microphone or guitar input in use.
    pub input_name: String,
}

impl Engine {
    pub fn new() -> Self {
        let mut engine = Self {
            epoch: Instant::now(),
            song_start: SharedF64::new(),
            pitch: SharedF64::new(),
            loudness: SharedF64::new(),
            muted: Arc::new(AtomicBool::new(false)),
            recording: Arc::new(AtomicBool::new(false)),
            output: None,
            input: None,
            output_error: None,
            input_error: None,
            input_name: String::new(),
        };
        match engine.open_output() {
            Ok(output) => engine.output = Some(output),
            Err(e) => engine.output_error = Some(e),
        }
        engine
    }

    pub fn sample_rate(&self) -> f64 {
        self.output.as_ref().map_or(48_000.0, |o| o.2)
    }

    /// Starts the count-in, then the song.
    pub fn play(&mut self, bpm: f64, bar: f64, click: bool, music: Vec<f32>) {
        self.song_start.set(None);
        let sent = self
            .output
            .as_ref()
            .is_some_and(|(_, tx, _)| tx.send(Some(Play { bpm, bar, click, music })).is_ok());
        if !sent {
            // No speakers: the notes can still scroll silently.
            let now = self.epoch.elapsed().as_secs_f64();
            self.song_start.set(Some(now + bar * 60.0 / bpm));
        }
    }

    pub fn stop(&mut self) {
        if let Some((_, tx, _)) = &self.output {
            let _ = tx.send(None);
        }
        self.song_start.set(None);
    }

    /// Seconds into the song. Negative during the count-in, `None` until sound starts.
    pub fn song_time(&self) -> Option<f64> {
        self.song_start.get().map(|s| self.epoch.elapsed().as_secs_f64() - s)
    }

    /// Turns the microphone on. Does nothing if it is already on.
    pub fn start_listening(&mut self) {
        let running = self.input.as_ref().is_some_and(|i| !i.thread.is_finished());
        if !running && !PAUSED.load(Ordering::Acquire) {
            match self.open_input() {
                Ok(input) => {
                    self.input = Some(input);
                    self.input_error = None;
                }
                Err(e) => self.input_error = Some(e),
            }
        }
    }

    pub fn stop_listening(&mut self) {
        self.input = None;
        self.pitch.set(None);
        self.loudness.set(None);
    }

    /// Turns `sound` on or off.
    pub fn record(&self, on: bool) {
        self.recording.store(on, Ordering::Release);
    }

    /// The sound that came in since the last call, and its sample rate.
    pub fn sound(&self) -> Option<(Vec<f32>, f64)> {
        self.input.as_ref().map(|i| (i.sound.try_iter().flatten().collect(), i.rate))
    }

    pub fn microphone_muted(&self) -> bool {
        self.input.is_some() && self.muted.load(Ordering::Acquire)
    }

    pub fn pitch(&self) -> Option<f64> {
        self.pitch.get()
    }

    pub fn loudness(&self) -> f32 {
        self.loudness.get().unwrap_or(0.0) as f32
    }

    /// Notes heard since the last call, when no song is playing.
    pub fn heard_notes(&self) -> Vec<u8> {
        self.input.iter().flat_map(|i| i.heard.try_iter()).filter_map(|h| h.midi).collect()
    }

    /// Notes heard since the last call, in song time.
    pub fn heard(&self) -> Vec<Heard> {
        let Some(input) = &self.input else { return Vec::new() };
        let notes = input.heard.try_iter();
        match self.song_start.get() {
            Some(start) => notes.map(|h| Heard { time: h.time - start, ..h }).collect(),
            None => {
                notes.for_each(drop);
                Vec::new()
            }
        }
    }

    fn open_output(&self) -> Result<(Stream, Sender<Option<Play>>, f64), String> {
        let device = cpal::default_host().default_output_device().ok_or("No speakers found")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let (tx, rx) = channel();
        let rate = config.sample_rate() as f64;
        let player = Player {
            rx,
            epoch: self.epoch,
            song_start: self.song_start.clone(),
            rate,
            now_playing: None,
        };
        let stream = match config.sample_format() {
            SampleFormat::F32 => output_stream::<f32>(&device, config.into(), player),
            SampleFormat::I16 => output_stream::<i16>(&device, config.into(), player),
            SampleFormat::I32 => output_stream::<i32>(&device, config.into(), player),
            other => return Err(format!("Unsupported speaker format {other}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((stream, tx, rate))
    }

    fn open_input(&mut self) -> Result<Input, String> {
        let device = cpal::default_host().default_input_device().ok_or("No microphone found")?;
        self.input_name = device.to_string();
        let config = device.default_input_config().map_err(|e| e.to_string())?;
        let rate = config.sample_rate() as f64;
        let (sound_tx, sound_rx) = channel::<(Vec<f32>, f64)>();
        let (heard_tx, heard_rx) = channel();
        let (raw_tx, raw_rx) = channel();
        let stream = match config.sample_format() {
            SampleFormat::F32 => input_stream::<f32>(&device, config.into(), self.epoch, sound_tx),
            SampleFormat::I16 => input_stream::<i16>(&device, config.into(), self.epoch, sound_tx),
            SampleFormat::I32 => input_stream::<i32>(&device, config.into(), self.epoch, sound_tx),
            other => return Err(format!("Unsupported microphone format {other}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let (pitch, loudness) = (self.pitch.clone(), self.loudness.clone());
        let (stopped, muted) = (stop.clone(), self.muted.clone());
        let raw = (self.recording.clone(), raw_tx);
        muted.store(false, Ordering::Release);
        // Pitch finding is too slow for the sound card's own thread.
        let thread = std::thread::spawn(move || {
            listen(rate, sound_rx, heard_tx, raw, &pitch, &loudness, &stopped, &muted);
            drop(stream);
            // After a restart, the pitch belongs to the newer thread.
            if !stopped.load(Ordering::Acquire) {
                pitch.set(None);
                loudness.set(None);
            }
        });
        Ok(Input { heard: heard_rx, sound: raw_rx, rate, stop, thread })
    }
}

#[allow(clippy::too_many_arguments)]
fn listen(
    rate: f64,
    sound: Receiver<(Vec<f32>, f64)>,
    heard: Sender<Heard>,
    (recording, raw): (Arc<AtomicBool>, Sender<Vec<f32>>),
    pitch: &SharedF64,
    loudness: &SharedF64,
    stop: &AtomicBool,
    muted: &AtomicBool,
) {
    let mut listener = Listener::new(rate);
    let mut samples = 0u64;
    // A working microphone always has some noise. Muted ones can still send a trace
    // (2e-10 on one laptop), so compare with a level far below any real microphone.
    const MUTED_LEVEL: f32 = 1e-6;
    let mut quiet = 0usize;
    // Wall time of the listener's zero. Averaged, because each chunk's arrival jitters.
    let mut zero: Option<f64> = None;
    loop {
        let next = sound.recv_timeout(Duration::from_millis(200));
        if stop.load(Ordering::Acquire) || PAUSED.load(Ordering::Acquire) {
            return;
        }
        let (chunk, chunk_start) = match next {
            Ok(chunk) => chunk,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let measured = chunk_start - samples as f64 / rate;
        let z = match zero {
            Some(z) if (measured - z).abs() < 0.1 => z + 0.05 * (measured - z),
            _ => measured,
        };
        zero = Some(z);
        samples += chunk.len() as u64;
        quiet = if chunk.iter().all(|s| s.abs() < MUTED_LEVEL) { quiet + chunk.len() } else { 0 };
        muted.store(quiet as f64 > rate, Ordering::Release);
        if recording.load(Ordering::Acquire) {
            let _ = raw.send(chunk.clone());
        }
        for h in listener.push(&chunk) {
            if heard.send(Heard { time: h.time + z, ..h }).is_err() {
                return;
            }
        }
        pitch.set(listener.pitch_hz);
        loudness.set(Some(listener.loudness as f64));
    }
}

fn input_stream<T: SizedSample>(
    device: &cpal::Device,
    config: StreamConfig,
    epoch: Instant,
    tx: Sender<(Vec<f32>, f64)>,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let rate = config.sample_rate as f64;
    device.build_input_stream(
        config,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            // Guitar interfaces often use only one channel, so add them up instead of averaging.
            let mono: Vec<f32> = data
                .chunks_exact(channels)
                .map(|f| f.iter().map(|&s| f32::from_sample(s)).sum())
                .collect();
            let ts = info.timestamp();
            let latency = ts.callback.saturating_duration_since(ts.capture).as_secs_f64();
            // Sound cannot have arrived before it finished happening.
            let age = latency.max(mono.len() as f64 / rate);
            let _ = tx.send((mono, epoch.elapsed().as_secs_f64() - age));
        },
        |e| eprintln!("microphone: {e}"),
        None,
    )
}

struct Player {
    rx: Receiver<Option<Play>>,
    epoch: Instant,
    song_start: Arc<SharedF64>,
    rate: f64,
    now_playing: Option<NowPlaying>,
}

struct NowPlaying {
    play: Play,
    metronome: Metronome,
    count_in: usize,
    position: usize,
}

impl Player {
    /// `latency` is the time until this block reaches the speakers.
    fn start_block(&mut self, latency: f64) {
        if PAUSED.load(Ordering::Acquire) {
            self.now_playing = None;
        }
        // Only the newest command matters.
        let Some(command) = self.rx.try_iter().last() else { return };
        self.now_playing = command.map(|play| {
            let count_in = play.bar * 60.0 / play.bpm;
            let now = self.epoch.elapsed().as_secs_f64();
            self.song_start.set(Some(now + latency + count_in));
            NowPlaying {
                metronome: Metronome::for_bar(self.rate, play.bpm, play.bar),
                count_in: (count_in * self.rate) as usize,
                position: 0,
                play,
            }
        });
    }

    fn next_sample(&mut self) -> f32 {
        let Some(p) = &mut self.now_playing else { return 0.0 };
        let click = p.metronome.next_sample();
        let counting = p.position < p.count_in;
        let mut out = if counting || p.play.click { click } else { 0.0 };
        if !counting {
            out += p.play.music.get(p.position - p.count_in).copied().unwrap_or(0.0);
        }
        p.position += 1;
        out.clamp(-1.0, 1.0)
    }
}

fn output_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut player: Player,
) -> Result<Stream, cpal::Error> {
    let channels = config.channels as usize;
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            player.start_block(ts.playback.saturating_duration_since(ts.callback).as_secs_f64());
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(player.next_sample()));
            }
        },
        |e| eprintln!("speakers: {e}"),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fretsage_core::difficulty::{adapt, Level};
    use fretsage_core::game::Game;
    use fretsage_core::{exercises, synth};

    /// Average loudness of the recorded chunks, on the same scale as the listener's gate.
    fn loudness(chunks: &[(Vec<f32>, f64)]) -> f32 {
        let count: usize = chunks.iter().map(|c| c.0.len()).sum();
        let power: f32 = chunks.iter().flat_map(|c| &c.0).map(|s| s * s).sum();
        (power / count.max(1) as f32).sqrt()
    }

    /// Needs real speakers, a microphone near them and a quiet room. Run with:
    /// cargo test -p fretsage -- --ignored --nocapture
    #[test]
    #[ignore = "plays sound and uses the microphone"]
    fn hears_its_own_speakers() {
        let tab = adapt(&exercises::all()[1], Level::Easy);
        let mut engine = Engine::new();
        assert_eq!(engine.output_error, None);
        engine.start_listening();
        assert_eq!(engine.input_error, None);

        // A second recording, only to measure how much sound arrives.
        let device = cpal::default_host().default_input_device().unwrap();
        let config = device.default_input_config().unwrap();
        assert_eq!(config.sample_format(), SampleFormat::F32);
        let (tx, recorded) = channel();
        let meter = input_stream::<f32>(&device, config.into(), engine.epoch, tx).unwrap();
        meter.play().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        let room = loudness(&recorded.try_iter().collect::<Vec<_>>());

        engine.play(tab.bpm, tab.bar, false, synth::render(&tab, engine.sample_rate()));

        let mut game = Game::new(&tab);
        let mut heard = Vec::new();
        let end = tab.beats() * 60.0 / tab.bpm + 0.5;
        let started = Instant::now();
        while engine.song_time().is_none_or(|t| t < end) {
            assert!(started.elapsed().as_secs_f64() < end + 15.0, "the song never finished");
            heard.extend(engine.heard());
            std::thread::sleep(Duration::from_millis(10));
        }
        let start = engine.song_start.get().unwrap();
        let song: Vec<_> = recorded.try_iter().filter(|c: &(Vec<f32>, f64)| c.1 > start).collect();
        println!("loudness: room {room:.5}, song {:.5} (the app needs 0.006)", loudness(&song));
        for &h in &heard {
            game.hear(h);
            let near = game.targets.iter().map(|t| h.time - t.time).min_by(|a, b| a.abs().total_cmp(&b.abs()));
            println!("heard {:?} at {:.3} s, {:+.0} ms from a note", h.midi, h.time, near.unwrap_or(0.0) * 1000.0);
        }
        println!("{} notes heard, {:.0}% of {} scored", heard.len(), game.accuracy() * 100.0, game.targets.len());
        assert!(game.accuracy() >= 0.6, "the app did not hear the song well enough");
    }

    /// Play the open strings, thickest first, while this runs. Nothing is saved. Run with:
    /// cargo test -p fretsage --lib hears_a_real_guitar -- --ignored --nocapture
    #[test]
    #[ignore = "needs someone to play a guitar"]
    fn hears_a_real_guitar() {
        let device = cpal::default_host().default_input_device().unwrap();
        let config = device.default_input_config().unwrap();
        println!("input: {device}, {config:?}");
        assert_eq!(config.sample_format(), SampleFormat::F32);
        let channels = config.channels() as usize;
        let (tx, recorded) = channel::<Vec<f32>>();
        let meter = device
            .build_input_stream(
                config.into(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| drop(tx.send(data.to_vec())),
                |e| eprintln!("meter: {e}"),
                None,
            )
            .unwrap();
        meter.play().unwrap();

        let mut engine = Engine::new();
        engine.song_start.set(Some(0.0));
        engine.start_listening();
        assert_eq!(engine.input_error, None);
        let mut strings = Vec::new();
        for half_second in 1..=80 {
            std::thread::sleep(Duration::from_millis(500));
            let sound: Vec<f32> = recorded.try_iter().flatten().collect();
            let levels: Vec<String> = (0..channels)
                .map(|c| {
                    let power: f32 = sound.iter().skip(c).step_by(channels).map(|s| s * s).sum();
                    format!("{:.5}", (power * channels as f32 / sound.len().max(1) as f32).sqrt())
                })
                .collect();
            let peak = sound.iter().fold(0.0f32, |a, s| a.max(s.abs()));
            let heard = engine.heard();
            let heard: Vec<(u8, f64)> = heard.iter().filter_map(|h| Some((h.midi?, h.time))).collect();
            let notes: Vec<String> = heard.iter().map(|(midi, time)| format!("{midi}@{time:.2}")).collect();
            println!(
                "{:4.1} s  loudness {}  peak {peak:.3}  pitch {:6.1} Hz  heard {}",
                half_second as f64 / 2.0,
                levels.join(" / "),
                engine.pitch().unwrap_or(0.0),
                notes.join(" ")
            );
            strings.extend(heard.iter().map(|h| h.0));
        }
        let missing: Vec<u8> =
            fretsage_core::tab::STANDARD_TUNING.into_iter().filter(|m| !strings.contains(m)).collect();
        assert!(missing.is_empty(), "open strings not heard (MIDI numbers): {missing:?}");
    }
}
