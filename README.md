# FretSage

Learn electric guitar on PC and Android. One Rust codebase for both.

## Run it

PC:

```powershell
cargo run --release -p fretsage
```

Android (phone with USB debugging on, or an emulator):

```powershell
.\build-apk.ps1
adb install -r target\apk\FretSage.apk
```

Tests:

```powershell
cargo test
```

Plays an exercise through the speakers and listens with the microphone:

```powershell
cargo test -p fretsage --lib hears_its_own_speakers -- --ignored --nocapture
```

## Changing it

Check everything (warnings, tests, PC build, Android build):

```powershell
.\check.ps1
```

Run this once after downloading the project. Git then runs the same checks before
every push, and stops the push if something is broken:

```powershell
git config core.hooksPath .githooks
```

## How it is organised

| Folder | What it does |
|---|---|
| `core` | The brain: tabs, difficulty, pitch listening, scoring, progress. No screen or sound card, so it is easy to test. |
| `app` | The screens (egui) and sound (cpal), shared by PC and Android. |
| `android` | The small Java part: asks for the microphone and hides the system bars. |

## What works

- A metal rhythm guitar course: 106 lessons and songs in 14 chapters, from the first power
  chord to a full instrumental. Two stars with a guitar ticks a lesson off
- Lessons, My songs, Exercises, Tuner, Sound check and My sound each have their own tab
- My songs: type in a tab and play it like any lesson. Songs are saved only in the app's
  own folder on your device (on Windows `%APPDATA%\FretSage\my-songs.txt`)
- Three exercises, each at Easy, Medium and Original
- Techniques you can hear: palm mutes, hammer-ons, pull-offs, taps, slides, half and full
  bends, vibrato, dead notes, natural and pinch harmonics
- My sound: record your own guitar and amp, and Listen plays songs with it. The recordings
  stay in the app's own folder (`my-guitar`)
- Listen (hear the tab, with a metal guitar, a clean one or your own), Practice (hears your guitar and scores it) and tempo from 50% to 120%
- Results after each run: perfect, good, too early, too late, wrong and missed notes
- Rhythm game with a guitar, or by tapping to train timing
- Two stars with a guitar opens the next level of that exercise
- Tuner for standard tuning
- Sound check: shows each note on a fretboard, says what it hears and what to fix

## Known limits

- Chords are compared as a whole, not note by note. One correct note can already count as a
  hit, and a chord that shares most of its notes with the right one may pass.
- Muted clicks (x in the tab) are not scored, because they have no pitch.
- The tuner only knows standard tuning. The lessons in dropped D and E flat explain how to
  tune by ear.
- A note played in the wrong octave counts as correct.
- The APK is signed with a debug key. Publishing needs a private release key.

## Next ideas

Loop trainer, mistake heatmap, song to tab.
