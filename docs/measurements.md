# Redline Performance Measurements

Idle RAM includes `redline.exe` plus all of its `msedgewebview2.exe` child processes.  
Hotkey-to-popup latency (`hotkey_to_popup_ms`) and Harper lint times (`elapsed_ms`) are logged in Redline's log file (**Settings › About › Open log folder**).

## Target Budgets

| Metric                                        | Target Budget | Notes                                                                                  |
| --------------------------------------------- | ------------- | -------------------------------------------------------------------------------------- |
| Idle RAM (tray + hidden low-memory popup)     | < 60 MB total | Measured across `redline.exe` + child `msedgewebview2.exe` processes after idle settle |
| Hotkey → Popup visible (`hotkey_to_popup_ms`) | < 50 ms       | Popup is pre-created hidden at startup                                                 |
| Harper lint (12,000-character popup cap)      | < 200 ms      | Warm linter after first-use initialization                                             |
| Release binary size (`redline.exe`)           | < 25 MB       | LTO, `codegen-units = 1`, `strip = true`, bundled Harper curated dictionary            |
