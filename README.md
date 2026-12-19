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

- Three exercises, each at Easy, Medium and Original
- Listen (hear the tab), Practice (hears your guitar and scores it) and tempo from 50% to 120%
- Results after each run: perfect, good, too early, too late, wrong and missed notes
- Rhythm game with a guitar, or by tapping to train timing
- Two stars with a guitar opens the next level of that exercise
- Tuner for standard tuning
- Sound check: shows each note on a fretboard, says what it hears and what to fix

## Known limits

- For chords, any one correct note counts as a hit. Power chords are recognised; full
  chords are not checked note by note, and some may not be heard at all.
- A note played in the wrong octave counts as correct.
- The APK is signed with a debug key. Publishing needs a private release key.

## Next ideas

Loop trainer, mistake heatmap, lessons path, song to tab with an editor.
