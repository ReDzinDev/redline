# Redline Manual Testing Checklist

Run the **Core 5** apps for everyday changes and the **Full Matrix** before releases or whenever `src-tauri/src/platform/windows/` changes.

## Preparation

1. Start Redline (`pnpm tauri dev` or the release binary).
2. Copy a **screenshot or image** (or a file in Explorer) to your clipboard before starting, so you can verify clipboard preservation.
3. Open **Win+V** (Windows Clipboard History) periodically to verify UIA capture and delayed-render paste stay clean (note: clipboard-fallback apps like VS Code trigger their own `Ctrl+C`, which Windows may log in Win+V before Redline restores your prior clipboard).
4. Keep a sample English sentence with typos ready, e.g.: `Teh quick brown fox jump over the lazy dog.`

## App Compatibility Matrix

**Core 5 apps:** Notepad, Chrome, Slack, Word, VS Code.  
**Full release matrix:** all rows below.

| App                                | Capture path               | Replaced in place | `Ctrl+Z` undo in app | Copied image/files preserved | Win+V history clean | Notes                                                                          |
| ---------------------------------- | -------------------------- | ----------------- | -------------------- | ---------------------------- | ------------------- | ------------------------------------------------------------------------------ |
| **Notepad** _(Core)_               | UIA                        | [ ]               | [ ]                  | [ ]                          | [ ]                 | Also verify CRLF line endings preserved on multi-line paste                    |
| **Microsoft Word** _(Core)_        | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Verify "No changes" closes without pasting plain text over formatted selection |
| **Outlook (classic)**              | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Compose email body                                                             |
| **Outlook (new)**                  | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | WebView2 compose body                                                          |
| **Google Chrome** _(Core)_         | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Test `<textarea>` and `contenteditable` (e.g. Gmail / Docs)                    |
| **Microsoft Edge**                 | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Test `<textarea>` and `contenteditable`                                        |
| **Mozilla Firefox**                | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Test `<textarea>` and `contenteditable`                                        |
| **Slack** _(Core)_                 | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Message composer                                                               |
| **Discord**                        | UIA / Clipboard            | [ ]               | [ ]                  | [ ]                          | [ ]                 | Message composer                                                               |
| **Notion**                         | Clipboard                  | [ ]               | [ ]                  | [ ]                          | [ ]                 | Block editor                                                                   |
| **VS Code / Cursor** _(Core)_      | Clipboard (UIA skip list)  | [ ]               | [ ]                  | [ ]                          | N/A                 | Confirm UIA skip avoids accessibility lag; clipboard snapshot restores cleanly |
| **Windows Terminal / Warp**        | Clipboard (`Ctrl+Shift+C`) | [ ]               | N/A                  | [ ]                          | N/A                 | Confirm selection captures via `Ctrl+Shift+C`; multi-line paste falls back     |
| **Notepad (Run as Administrator)** | Error path                 | N/A               | N/A                  | [ ]                          | [ ]                 | Popup shows admin-app message + **Open in editor**                             |

## Multi-Monitor, High-DPI, Drag & Minimize Check

- [ ] Move target app to a **second monitor with a different DPI scaling factor** (e.g., 100% primary + 150% secondary).
- [ ] Trigger hotkey near all four screen corners: popup appears near cursor, flips inside the monitor's work area, and stays crisp and sized accurately when expanding from compact (`500×320`) to expanded (`500×560`).
- [ ] Drag the popup header to move it out of the way to read text behind it.
- [ ] Click outside **without** making edits → popup dismisses cleanly without lingering in the taskbar.
- [ ] Apply a grammar fix or run an AI action, then click outside (or click `−`) → popup minimizes to the taskbar preserving progress; pressing the hotkey or clicking the taskbar button restores it cleanly.

## Offline Grammar (Harper) Checklist

Test **without** any API key saved:

- [ ] Select `Teh cat sat` or a single misspelled word `definately` → popup shows wavy red spelling underline and a suggestion card.
- [ ] Click a suggestion with the mouse → span updates, card disappears, and pressing `Enter` immediately pastes the fixed text.
- [ ] Click **Fix all** (or press `F`) on a sentence with spelling/grammar errors and a style suggestion → spelling & grammar apply cleanly in one step while the style suggestion remains untouched; `Ctrl+Z` undoes Fix all in one step.
- [ ] Click **+ Dict** on a custom word → word disappears immediately and persists in **Settings › Grammar › Personal dictionary** across restarts.
- [ ] Click **Hide rule** on a grammar/style card → rule stops firing and appears in **Settings › Grammar › Disabled grammar rules** with a **Re-enable** button.
- [ ] Click **Ignore** → card disappears for the rest of the popup session; returns on a fresh popup session.
- [ ] Press `Enter` after applying a Harper fix (with no AI action run, or after an AI action returns unchanged) → pastes fixed text back into target app and records `Grammar fixes · Harper · $0` in History.
- [ ] Select non-English text (e.g. `Olá meu amigo, tudo bem?`) → popup shows `Grammar check: English only`.
- [ ] Change dialect in **Settings › Grammar** (e.g. American → British) → `colour` stops being flagged.

## Inline Popup, AI Streaming, Refine & Edit Checklist

Test with OpenRouter, a direct provider (OpenAI / Anthropic / Gemini), or a local Ollama / LM Studio server:

- [ ] Press `1`–`4` (or click an action button) → result streams live; footer shows `Action · Model · $cost · X.Xs`; pressing `D` toggles Result / Diff; pressing `Enter` right after completion replaces the text.
- [ ] Press `Esc` (or click **Stop**) while streaming → stops stream without closing popup; second `Esc` closes popup and returns focus.
- [ ] Click a **Refine** chip (`Shorter`, `Clearer`, `More formal`, `More casual`) → runs on the current AI output while keeping the original text for Diff & History.
- [ ] Click **Edit** on a completed result, tweak a word, click **Done**, then press `Enter` → pastes the edited text.
- [ ] Press `5` → tone chips appear (`1`–`4`); `Esc` closes tone chips without closing popup; second `Esc` closes popup and returns focus.
- [ ] Press `6` → custom prompt input focuses; submitting remembers instruction in Recent chips (up to 5).
- [ ] Verify all rows of **What Enter does**:
  - [ ] Streaming → Enter does nothing.
  - [ ] Error or cut-off result → Enter does nothing; Retry / Copy work.
  - [ ] Complete AI result edited to empty → Enter closes without pasting.
  - [ ] Complete AI result (changed) → Enter pastes result and records History entry.
  - [ ] Complete AI result (unchanged, with Harper fixes already applied) → Enter pastes Harper-fixed text.
  - [ ] Complete AI result (unchanged, no Harper fixes) → Enter closes without pasting.
  - [ ] No AI result, Harper fixes applied → Enter pastes fixed text.
  - [ ] Nothing changed → Enter closes and returns focus.
- [ ] Press `Ctrl+E` after a completed AI rewrite → opens Write tab preloaded with the AI result.
- [ ] Select > 12,000 characters (≤ 40,000) → shows `Too long for the popup.` + **Open in editor** preloaded with the captured text.
- [ ] Browser shortcuts (`F5`, `Ctrl+R`, `Ctrl+F`, `Ctrl+P`, `Ctrl++`) do nothing inside the popup.
- [ ] Closing the target app before pressing `Enter` copies the result and shows `Couldn't paste into the original app — copied to your clipboard instead (press Ctrl+V).`.

## Main Window, Tray & Settings Checklist

- [ ] **First launch:** Welcome screen appears once with hotkey summary, offline reassurance, optional key Save/Test, start-at-login toggle, and **Done**.
- [ ] **Write tab:** Draft auto-saves across window closes; word and character count update live; debounced Harper lints (~300 ms); clicking a suggestion card selects the matching span; `Ctrl+1`–`Ctrl+6` run AI actions; `Esc` stops streaming; **Refine**, **Edit**, **Copy**, and **Use this** work; > 40,000 chars disables AI actions with warning.
- [ ] **History tab:** Auto-refreshes when a rewrite completes; shows daily / 7-day / 30-day consumption totals; expanding shows word-level diff with **Copy original**, **Copy result**, and **Open in Write**; **Clear history** empties list; turning history off shows notice.
- [ ] **Settings tab:** Press-to-record hotkey handles `Ctrl+Shift+1` cleanly (conflict rolls back and alerts); **Appearance** switches Light / Dark / System live in both windows; **AI provider** switches between OpenRouter, OpenAI, Anthropic, Gemini, Ollama, and LM Studio; **Personal dictionary** & **Disabled grammar rules** manage entries; **Copy diagnostics** copies sanitized non-text summary; **Open log folder** opens log directory.
- [ ] **Tray menu:** Left-click opens Write tab; **Pause hotkey** checks/unchecks and updates open Settings tab immediately; **Settings** opens directly to Settings even on cold start; **Quit** exits cleanly.
- [ ] **Single instance:** Launching Redline a second time focuses the main window instead of spawning a second tray icon.
- [ ] **Accessibility:** Tab reaches every button, underlined word, card, tab, checkbox, and input with visible focus rings; Left/Right arrows move between Write / History / Settings tabs.
- [ ] **Log privacy check:** Open the log file via **Settings › About › Open log folder** and confirm zero user text, prompts, AI results, or API keys appear anywhere in the logs.
