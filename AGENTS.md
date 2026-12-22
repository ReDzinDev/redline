# Redline

Windows tray app that fixes grammar and rewrites selected text in place. Rust and Tauri in `src-tauri/`, React in `src/`.

[CONTRIBUTING.md](CONTRIBUTING.md) has the setup, the checks to run before a PR and the conventions (privacy, design tokens, copy, commit prefixes). [docs/testing.md](docs/testing.md) is the manual checklist.

- **A dev build is not isolated.** `pnpm tauri dev` uses the same app id as an installed Redline, so it reads and writes that copy's settings, history and saved API keys. On a computer where someone uses Redline, ask before running it, and don't open those files or the saved keys.
- **Changes to capture, paste, clipboard or focus** (`src-tauri/src/capture.rs` and `src-tauri/src/platform/windows/`) can't be proven by the automated tests. Say in the PR that the full manual matrix is still needed, and leave the merge to the maintainer. Tick a box only for an app you tested.
- The live model check calls a paid API: ask before running it.
- Version numbers, tags, releases and the updater's signing setup are the maintainer's.
