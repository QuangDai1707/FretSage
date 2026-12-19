# FretSage

An electric guitar learning app for PC and Android, written in Rust. See README.md for the layout and how to run it.

## Workflow for every change the user asks for

1. **Change**: do only what was asked. Two unrelated requests become two commits.
2. **Verify**: run `.\check.ps1` and make sure it ends with `ALL CHECKS PASSED`. For anything visible or audible, also run the app and look at the result. Add a test to `core` when logic changes.
3. **Commit**: once verification passes, commit without asking. Stage files by name and read the staged diff first. The message starts with a short, plain sentence saying what changed for the user.
4. **Ask to push**: say what changed, what was verified and what was not, then ask whether to push. Never push without a yes for those commits; an earlier yes does not count for later ones.

If verification fails, fix it or report it. Do not commit broken work, and do not skip the hook with `--no-verify`.

Questions and investigations that change no files need no commit.

## Rules from the user

- Choose the technical approach yourself and explain things simply, without jargon.
- Ask before installing anything, including new Rust libraries.
- The GitHub repository is public. Never commit passwords, keys, recordings or personal details.

## Good to know

- Shell is Windows PowerShell 5.1: no `&&`. If tools are not found, add `$env:USERPROFILE\.cargo\bin` and `C:\Program Files\Git\cmd` to `$env:PATH`.
- The PC build fails with "Access is denied" while FretSage is open. Ask the user to close it; do not stop their copy.
- `core` has no dependencies, screen or sound card. Keep it that way so it stays easy to test.
- The ignored tests in `app/src/audio.rs` use the real speakers, microphone or guitar. Run them only when the user is ready.
- The push hook needs `git config core.hooksPath .githooks` once per clone.
- If a push cannot ask for the GitHub sign-in, run it in the app's Terminal panel so the user can sign in.
