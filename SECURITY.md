# Security Policy

## Reporting a Vulnerability

Please do not report security vulnerabilities through public GitHub issues.

Instead, report them privately using GitHub's private vulnerability reporting
feature on this repository's **Security** tab.

Please include:

- A description of the issue and potential impact
- Steps to reproduce (Windows version, target app if relevant)
- Any suggested remediation if known

We will acknowledge reports promptly and coordinate a fix before public disclosure.

## Known Dependency Advisories

### `zip` < 9.0.5 (Dependabot alerts #2–#6, including GHSA-m665-v7pm-7grj)

`src-tauri/Cargo.lock` currently contains two `zip` versions that Dependabot flags (patched in `zip >= 9.0.5`):

- **`zip 8.6.0` — compiled into Windows builds.** `harper-core 3.2.0` declares
  `zip = { version = "8.6.0", default-features = false, features = ["deflate"] }`, which Cargo
  resolves as `^8.6.0` (`>=8.6.0, <9.0.0`). `harper-core 3.2.0` is the latest published release,
  so `zip 9.x` cannot be selected without an upstream `harper-core` release. Updating
  `tauri`/`tauri-plugin-updater` does not affect this chain (`tauri-plugin-updater` is already at
  its latest `2.14.1`), and `zip` is an unconditional `harper-core` dependency rather than a
  feature, so pruning `harper-core` default features cannot remove it either. **Reachability:**
  the crate is compiled and linked into the Windows binary
  via `harper-core`, but Redline only uses Harper's text linting/dictionary APIs and never invokes
  the `weirpack` archive reader/writer or opens user-supplied ZIP/Weirpack data. No safe dependency
  update removes it today; track a `harper-core` release that allows `zip >= 9.0.5`.
- **`zip 7.4.0` — lockfile-only, not compiled.** It appears under the optional
  `burn 0.19.1 -> burn-candle 0.19.1 -> candle-core 0.9.2` chain in `Cargo.lock`, but
  `burn-candle` is not an enabled feature (`cargo tree --locked --target all -i zip@7.4.0`
  prints nothing), so it is not built for Windows or any active target.

Re-check this section when bumping `harper-core`, and run
`cargo tree --locked --target x86_64-pc-windows-msvc -i zip@8.6.0` afterwards.
