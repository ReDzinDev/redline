# Redline

Lightweight Windows writing assistant for instant offline grammar checks and AI rewrites in any app.

Select text anywhere on Windows, press **`Ctrl+Alt+G`**, fix typos offline with [Harper](https://writewithharper.com) or run an AI rewrite via [OpenRouter](https://openrouter.ai), direct cloud APIs (OpenAI, Anthropic, Google Gemini), or local servers (Ollama, LM Studio), inspect the word-level diff, and press **`Enter`** to replace the text in place — without disturbing your clipboard.

![Redline inline grammar and AI rewrite demo](docs/demo.gif)

## Features

- **Inline popup in any Windows app** — reads the current selection via Windows UI Automation first (without touching your clipboard) and falls back to an atomic clipboard snapshot & delayed-render paste that preserves images, files, and rich formats. Drag the header to reposition it, or click outside while you have unsaved progress to minimize it to the taskbar and return right where you left off.
- **Instant offline English grammar checking (no API key required)** — powered by `harper-core` with distinct underline styles (wavy spelling, solid grammar, dotted style), one-click Apply, safe Fix all (`F`, spelling & grammar only so style suggestions are never overwritten blindly), personal dictionary (`+ Dict`), persistent per-rule toggles (`Hide rule`), Ignore, undo (`Ctrl+Z`), and American / British / Canadian / Australian / Indian English dialects.
- **6 streaming AI actions + in-popup Refine & Edit** — `1` Improve, `2` Fix grammar, `3` Shorten, `4` Clearer, `5` Tone (Professional / Friendly / Casual / Confident), and `6` Custom (remembers your last 5 instructions). Chain follow-up **Refine** chips (`Shorter`, `Clearer`, `More formal`, `More casual`), tweak output inline with **Edit**, or cancel a live stream with **Stop** / `Esc`.
- **Flexible AI providers (BYOK or 100% local)** — OpenRouter (default), OpenAI Direct, Anthropic Direct, Google Gemini Direct, plus local Ollama and LM Studio over strict loopback-only HTTP (`localhost` / `127.0.0.1` / `[::1]`).
- **Word-level Diff view (`D`)** — compare original vs. rewritten text before pasting. Complete-only accept rules ensure cut-off or failed streams never overwrite your selection.
- **Main window (`Write`, `History`, `Settings`)** — longer scratchpad editor (up to 40,000 characters with automatic draft persistence and word/character count), local daily / 7-day / 30-day AI spend & rewrite consumption tracker, last 20 rewrites & grammar fixes with expandable diffs and **Open in Write**, Light / Dark / System theme toggle, press-to-record global hotkey, optional Zero Data Retention (`zdr`) routing on OpenRouter, sanitized **Copy diagnostics**, manual signed in-app update check, and optional start at login.
- **Lightweight by design** — lives quietly in the system tray; the hidden popup drops into WebView2 low-memory mode and the main window is destroyed when closed.

## Install & Build from Source

Unsigned Windows installer builds are published on GitHub Releases or can be built directly from source below. Until an Authenticode certificate is configured, Windows SmartScreen may prompt before running the installer.

### Prerequisites

- Windows 10 or Windows 11 (x64)
- [Rust](https://rustup.rs/) stable toolchain (`rust-toolchain.toml` pins `stable` with `rustfmt` and `clippy`)
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload (uses Windows' built-in Schannel TLS — no NASM or CMake required)
- [Node.js](https://nodejs.org/) 24+ and [`pnpm`](https://pnpm.io/) (`pnpm@12`)

### Run locally

```powershell
pnpm install
pnpm tauri dev
```

### Build a release binary

```powershell
pnpm tauri build
```

## AI Provider Setup (Optional)

Offline English grammar checks work immediately with no account or key. To enable AI actions (`1`–`6`):

1. Open Redline from the system tray → **Settings › AI** and choose your provider:
   - **OpenRouter** _(default)_ — create a key at [openrouter.ai/keys](https://openrouter.ai/keys) (setting a small spending limit is recommended).
   - **OpenAI / Anthropic / Google Gemini (Direct)** — paste your provider key directly; stored in Windows Credential Manager under its own slot.
   - **Ollama / LM Studio (Local)** — no API key needed; point to your local server (e.g. `http://127.0.0.1:11434/v1` or `http://127.0.0.1:1234/v1`) and click **Refresh models**.
2. Click **Save** and **Test** to verify the connection (for OpenRouter, **Test** also shows the key's remaining limit and daily/weekly/monthly spend).

### Curated OpenRouter Models

| Model                                    | USD / 1M tokens (in / out) | Notes                         |
| ---------------------------------------- | -------------------------- | ----------------------------- |
| `anthropic/claude-haiku-5.5` _(default)_ | `$0.10` / `$0.50`          | Fast, strong at minimal edits |
| `openai/gpt-6-luna`                      | `$0.10` / `$0.50`          | OpenAI fast GPT-6 tier        |
| `google/gemini-2.5-flash-lite`           | `$0.10` / `$0.40`          | Low-cost Gemini               |
| `deepseek/deepseek-v4.1-flash`           | `$0.14` / `$0.42`          | Fast general-purpose rewriter |
| `qwen/qwen3.7-flash`                     | `$0.03` / `$0.13`          | Lowest cost overall           |

You can also enter any OpenRouter **Custom model ID** in Settings; Redline verifies the ID against OpenRouter's model catalog once to confirm it exists and disable unnecessary reasoning tokens.

## Privacy & Security

**Redline's own code only talks to your selected AI provider when you run an AI action, test your connection, refresh local models, or verify a custom OpenRouter model ID — and only checks GitHub Releases when you explicitly click "Check for updates" in Settings › About.** There is no telemetry, analytics, or background update phone-home in Redline.

How this is enforced — and the honest caveats:

- **Webview lockdown:** Redline applies an explicit CSP (`default-src 'self'`, `connect-src ipc: http://ipc.localhost`), blocks all non-app navigation in Rust (`on_navigation`), and restricts external link opening strictly to fixed official HTTPS URLs from the main window only.
- **Strict transport & loopback guards:** Cloud providers use HTTPS-only connections to hardcoded official API hosts with redirects disabled. Local providers (Ollama / LM Studio) strictly validate loopback-only HTTP URLs (`localhost`, `127.0.0.1`, `[::1]`) with no credentials or query strings.
- **No user text in logs or diagnostics:** Application logs (size-capped to ~1 MB × 2 files, accessible via **Settings › About › Open log folder**) and **Copy diagnostics** record only timings, character counts, error codes, model IDs, and settings counts — never your text, prompts, AI results, or API keys.
- **Provider training opt-out & optional ZDR (OpenRouter):** By default, Redline sends `provider: { data_collection: "deny" }` so OpenRouter excludes providers that retain and train on your text. You can also enable **Require Zero Data Retention (ZDR)** in Settings to add `zdr: true` (note: some models have fewer or no ZDR providers).
- **Clipboard & Win+V caveat:** UIA capture and delayed-render paste keep Win+V Clipboard History clean. In apps where Redline must fall back to synthetic `Ctrl+C` capture (such as VS Code, JetBrains IDEs, and terminals), Windows may record the app's own copy in Win+V even though Redline restores your prior clipboard right afterward; likewise, when focus cannot be restored on paste, Redline intentionally writes plain text to your clipboard so `Ctrl+V` works.
- **Signed in-app updates (manual only):** Clicking **Check for updates** in **Settings › About** checks GitHub Releases over HTTPS and cryptographically verifies the installer's Minisign Ed25519 signature before launching the NSIS updater.
- **WebView2 runtime caveat:** The Windows WebView2 runtime itself is managed by Microsoft and may contact Microsoft servers for runtime updates.
- **Credential Manager threat model:** Storing API keys in Windows Credential Manager prevents accidental config-file leaks, but cannot protect secrets from malicious software already running under the same Windows user account.
- **Cancelling in-flight requests:** Pressing `Esc` or clicking **Stop** drops the HTTP connection immediately. OpenRouter stops billing cancelled requests on Anthropic and OpenAI providers, but some upstream providers may still bill the in-flight request.
- **Local history & consumption stats:** Saved locally in your Windows AppData folder (last 20 entries + 90-day daily cost/request totals, zero text in `usage.json`) and can be cleared, reset, or turned off in Settings.

To report a security issue privately, see [SECURITY.md](SECURITY.md).

## Keyboard Reference

| Context             | Shortcut                      | Action                                                                             |
| ------------------- | ----------------------------- | ---------------------------------------------------------------------------------- |
| Anywhere on Windows | `Ctrl+Alt+G` _(configurable)_ | Capture selection and open inline popup, minimize active session, or restore       |
| Popup               | `1`–`6`                       | Run AI action (`5` opens tone chips `1`–`4`; `6` opens custom prompt)              |
| Popup               | `F`                           | Fix all offline spelling & grammar suggestions (skips style suggestions)           |
| Popup               | `D`                           | Toggle Result / Diff view                                                          |
| Popup               | `Enter`                       | Replace with complete AI result or applied grammar fixes; otherwise close          |
| Popup               | `Esc`                         | Exit inline edit / close picker / stop active stream first; then close and refocus |
| Popup               | `Ctrl+E`                      | Move current text (or completed AI result) to the Write tab                        |
| Popup               | `Ctrl+Z`                      | Undo last grammar fix or Fix all                                                   |
| Write tab           | `Ctrl+1`–`Ctrl+6`             | Run AI action on editor contents (`Esc` stops streaming or closes picker)          |

## Roadmap

- Authenticode-signed Windows installer (CI hook ready; awaiting code-signing certificate)
- `winget` distribution package
- Secondary hotkey for instant default-action rewrite

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for local commands, testing guidelines, and pull request expectations, and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for dependency licenses.

## License

MIT — see [LICENSE](LICENSE).
