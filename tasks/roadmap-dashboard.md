# Roadmap Dashboard

> Generated from `ROADMAP.md` by `scripts/update_roadmap.ps1`.

**Tasks:** 32  
**Agreed:** 2  
**Recorded:** 11  
**Needs a decision:** 3  
**Done:** 8  
**Decided against:** 4  
**Parked:** 4

| Level | Task | Status | Mark |
| --- | --- | --- | --- |
| 2 | 2. More keys in `config.ini`, including modifier combos | Agreed | ✅ |
| 2 | 3. Explicit CapsLock variants by key name | Agreed | ✅ |
| 3 |   Item 1 — `Ctrl+Q` quits the app while the list is showing | Done | ✔️ |
| 3 |   E5 — README said Windows 11 only | Done | ✔️ |
| 3 |   B1 — compile once per keystroke, cache recent queries, prewarm a–z | Done | ✔️ |
| 2 | Needs your decision | Needs a decision | ❓ |
| 3 |   A1 — `hotkey=INSERT` probably also fires on Numpad 0 | Needs a decision | ❓ |
| 3 |   A3 — window titles truncate at 512 characters | Needs a decision | ❓ |
| 2 | Recorded | Recorded | 📝 |
| 3 |   A2 — drop MRU entries for windows that no longer exist | Recorded | 📝 |
| 3 |   A4 — force the log on panic | Recorded | 📝 |
| 3 |   B2 — dictionary construction on the first keystroke | Done | ✔️ |
| 3 |   B3 — AND search: space-separated words all must match | Done | ✔️ |
| 3 |   C2 — `PageUp` / `PageDown` / `Home` / `End` in the list | Recorded | 📝 |
| 3 |   C3 — `Tab` / `Shift+Tab` in the list, and replacing `Alt+Tab` outright | Recorded | 📝 |
| 4 |     Alt+Tab substitution | Done | ✔️ |
| 4 |     Alt+Tab opens only, and `Alt+Q` is gone | Done | ✔️ |
| 3 |   C5 — readline/emacs editing keys in the search box | Recorded | 📝 |
| 3 |   C6 — off-screen windows: the `[off]` tag and `Ctrl+Enter` rescue | Done | ✔️ |
| 3 |   D3 — match counter in the empty strip at the bottom | Recorded | 📝 |
| 3 |   E1 — tests | Recorded | 📝 |
| 3 |   E2 — `log=` in config.ini, with the command line overriding | Recorded | 📝 |
| 3 |   E3 — CI, and automating the manual `/dist` packaging | Recorded | 📝 |
| 3 |   E4 — `wappsw.exe --quit` | Recorded | 📝 |
| 3 |   **C4** — `Ctrl+1`..`Ctrl+9` to jump to the *n*th row. | Decided against | ❌ |
| 3 |   **D1** — DPI awareness. The popup stays a fixed 640x480 with fixed fonts and is bitmap-stretched by the OS on scaled displays. | Decided against | ❌ |
| 3 |   **D2** — dark mode. Colours stay hardcoded. | Decided against | ❌ |
| 3 |   **D4** — mouse support. Keyboard-only by design. | Decided against | ❌ |
| 3 |   **Tray icon, settings GUI, window-position config, i18n** — declared out of scope by the README. | Parked | ❄️ |
| 3 |   **Screen-reader / UI Automation support** — the popup is custom-painted with no automation peers, so it is invisible to assistive tech. A real gap, but fixing it properly means abandoning custom painting, which is the app's whole architecture. | Parked | ❄️ |
| 3 |   **Cross-virtual-desktop switching** — cloaked windows are filtered at [window_list.rs:43](src/window_list.rs:43). Showing them is easy; *switching* to one needs the undocumented `IVirtualDesktopManagerInternal`, whose interface GUID changes between Windows builds. | Parked | ❄️ |
| 3 |   **Persisting MRU across restarts** — session-only by design ([mru.rs:18](src/mru.rs:18)); a stale on-disk MRU is worse than none. | Parked | ❄️ |
