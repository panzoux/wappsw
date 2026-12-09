# wappsw roadmap

Working document, not a commitment. English, to match the code comments and
commit messages.

**Status legend**

| Mark | Meaning |
| --- | --- |
| ✅ | Agreed |
| 📝 | Recorded — wanted, not scheduled |
| ❓ | Needs a decision from you |
| ✔️ | Done |
| ❌ | Decided against |
| ❄️ | Parked — recorded so it stops resurfacing |

Effort is rough: **S** ~ an hour, **M** ~ an afternoon, **L** ~ multi-session
with design decisions to settle first.

**Key naming convention.** Config key names are ASCII only, following the Win32
virtual-key names with the `VK_` prefix dropped — `CONVERT`, `NONCONVERT`,
`KANA`, `SCROLL`. Existing names (`CapsLock`, `Caps`, `ScrollLock`, `Insert`)
stay as aliases so config files already in the wild keep working. Romaji is
used in this document only as a reading aid, never as a config value.

---

## ✅ 2. More keys in `config.ini`, including modifier combos

**Decided:** modifier combos are wanted. Several hotkeys bound at once is
wanted. ASCII key names only.

**Why the current list is three keys long.** [hook.rs:63](src/hook.rs:63)
matches on a hardware scan code, and those three scan codes are hand-written
constants at [config.rs:79](src/config.rs:79).
[config.rs:85](src/config.rs:85) `key_name_to_vk` is the whole table. Adding
keys is data entry, not new logic — until modifier combos, which are.

### 2a. The key table

Rows carry `(name, vk, scancode, extended)`. The `extended` flag is not
optional once the editing cluster is included: in PS/2 set 1, `Insert` is
`E0 52` while Numpad `0` is a bare `52`, and the hook currently compares
`scanCode` alone. Every key in the second group below has a numpad twin that
shares its scan code.

| Group | Names | Notes |
| --- | --- | --- |
| Already supported | `CAPITAL` / `CapsLock`, `SCROLL`, `INSERT` | see item 3 for the CapsLock split |
| Japanese-keyboard keys | `CONVERT` (Henkan), `NONCONVERT` (Muhenkan), `KANA` (Katakana/Hiragana), `KANJI` (Hankaku/Zenkaku), `OEM_ATTN` (Eisu) | no numpad twin, no extended flag |
| Needs `extended` | `DELETE`, `HOME`, `END`, `PRIOR`, `NEXT`, `RCONTROL`, `RMENU`, `RSHIFT`, `NUMPAD_ENTER` | shares a scan code with a numpad key |
| Function keys | `F13`..`F24` | only exist on some keyboards; scan codes need verifying |
| Awkward, verify before promising | `PAUSE`, `SNAPSHOT` (PrintScreen), `NUMLOCK`, `APPS` | `PAUSE` arrives as an `E1`-prefixed sequence and `SNAPSHOT` as a pair of `E0` events; neither is a plain scan code |
| Deliberately excluded | letters, digits, `SPACE`, `TAB`, `RETURN`, `ESCAPE`, `BACK` | the hook swallows unconditionally ([hook.rs:91](src/hook.rs:91)), so binding one of these bricks typing system-wide with no recovery but Task Manager — allowed only when a modifier is also required |

**On your own key usage.** You use `NONCONVERT` (IME off) and `CONVERT`
(IME on) heavily, so those are poor hotkey candidates *for you* — the hook
swallows the key, which would break IME switching. `KANA` is the one you do not
use, so it is the free thumb key on your keyboard. All three stay in the table
because other users split differently; only the recommendation in the README
changes.

**Build the table empirically, not from memory.** The scan codes above are from
published set-1 tables and some of them (`F13`..`F24`, `PAUSE`, `SNAPSHOT`) I
would not ship without checking. Suggest adding a `-keylog` diagnostic mode
that logs `vk` / `scanCode` / `extended` for every key pressed and swallows
nothing. It makes the table verifiable on real hardware, and it doubles as the
support tool for "the hotkey does not work on my keyboard" — which will get
more common as the table grows. **Effort.** S, and it pays for itself
immediately.

### 2b. Modifier combos

`hotkey=Ctrl+Shift+Space`. This is the larger half.

`other_modifier_held()` at [hook.rs:55](src/hook.rs:55) currently means "any of
Ctrl/Alt/Win is held, so this is not ours — pass it through". That has to
become **set equality**: the held modifier set must exactly equal the
configured set. Two things fall out:

- A press whose modifiers do not match must pass through **unswallowed**. The
  current code only ever reaches the swallow path when no modifier is held, so
  this distinction does not exist yet.
- Modifiers make the excluded-key group above bindable. `Ctrl+Alt+Space` is
  safe in a way bare `Space` never is.

### 2c. Several hotkeys at once

`hotkey` becomes a list — `hotkey=CapsLock, NONCONVERT` — or numbered keys
(`hotkey1=`, `hotkey2=`). Straightforward once the parser returns a
`Vec<Binding>` and the hook matches against all of them.

**Open question.** Should each binding be able to do something *different*
(one opens the list, another switches straight to the previous window with no
UI)? That is a genuinely useful feature and a much bigger one; worth knowing
now whether the config shape should leave room for it.

**Effort.** M for 2a and 2c, L including 2b.
**Should be preceded by** 📝 E1 — see the argument there.

---

## ✅ 3. Explicit CapsLock variants by key name

**Decided:** no runtime layout detection, no `layout=` key. The keyboard
variant is encoded in the key name, e.g. `CAPS_JAPANESE_KEYBOARD`. The real
caps-lock state is never toggled in any variant.

**Why the variants differ at all.** On a Japanese keyboard driver, a *bare*
CapsLock press never arrives as `VK_CAPITAL` — Windows translates it to the
Eisu toggle, and `VK_CAPITAL` appears only when Shift is held. That is why
[hook.rs:63](src/hook.rs:63) matches on scan code `0x3A` and why
[hook.rs:69](src/hook.rs:69) deliberately lets Shift+CapsLock trigger too. On a
US/101 driver, bare CapsLock *is* `VK_CAPITAL`, so the Shift special case is
unnecessary there and actively in the way — it consumes a chord that could be
bound to something else under 2b.

**Proposed names and behaviour.**

| Name | Triggers on | Swallows |
| --- | --- | --- |
| `CAPS_JAPANESE_KEYBOARD` | scan `0x3A`, with or without Shift | both, always — today's behaviour, unchanged |
| `CAPS_ENGLISH_KEYBOARD` | scan `0x3A` only when Shift is **not** held | both; Shift+CapsLock is swallowed but does not open the popup |

Neither variant ever passes the key through, so the lock state never toggles —
that is the "no toggling lock state" decision, and it is what makes the two
variants safe to describe purely in terms of *when the popup opens*.

**Open question.** What should bare `CapsLock` / `Caps` mean now? Suggest
keeping it as an alias for `CAPS_JAPANESE_KEYBOARD`, since that is exactly
today's behaviour and existing config files should not change meaning under
the user. The alternative — making it mean the English variant — is more
intuitive for new users but silently changes behaviour for current ones.

**Note.** Under `CAPS_ENGLISH_KEYBOARD`, Shift+CapsLock becomes available as a
distinct binding once 2b lands. Worth confirming that is what you want rather
than having it simply ignored.

**Effort.** S once item 2's parser exists. **Depends on** item 2.

---

## ✔️ Done

### ✔️ Item 1 — `Ctrl+Q` quits the app while the list is showing

Implemented as decided: quits immediately, no confirmation, not configurable.
[popup.rs](src/popup.rs) `edit_subclass_proc` gained a `VK_Q` arm guarded on
`GetKeyState(VK_CONTROL)`, which calls `hide()` then `PostQuitMessage(0)`;
`GetMessageW` at [main.rs:42](src/main.rs:42) returns 0, the loop breaks, and
both hooks uninstall at [main.rs:52](src/main.rs:52) — which `taskkill /F`
never did. The `WM_CHAR` swallow was widened from `0x0D | 0x1B` to
`0x01..=0x07 | 0x09..=0x1B` so `Ctrl+<letter>` does not make the edit control
beep; 📝 C5 inherits that. **Backspace (`0x08`) is deliberately excluded**
— it is the one control character a single-line `EDIT` implements, and the
first cut of this change swallowed the whole `0x01..=0x1B` range, which broke
backspace in the search box. `Ctrl+H` arrives as the same `0x08` and is
therefore backspace too. `scripts\quit.bat` was deleted in the same commit
(`scripts\` is now empty and gone), and the README's 終了方法 section documents
`Ctrl+Q` plus Task Manager as the last resort.

**Verified on hardware**, not just compiled:
[tests/popup-keyboard.ps1](tests/popup-keyboard.ps1) injects keystrokes with
`keybd_event` against the release build and reads the search box back with a
cross-process `WM_GETTEXT`. `Ctrl+Q` exits the process with code 0 — a clean
message-loop exit, not a kill — and CapsLock toggles normally again afterwards,
proving the low-level hook really was uninstalled. Bare `Q` types into the box
without quitting, `Esc` only hides, backspace deletes (including on an empty
box, and after a `Ctrl` chord), and `Ctrl+Z` / `Ctrl+K` / `Tab` insert nothing.
The harness was checked against a deliberately reverted build to confirm it
fails when backspace is broken, rather than passing vacuously.

**Lesson worth keeping.** The backspace regression shipped because the first
round of verification only watched the *process* — does the popup appear, does
the app exit — and never read the edit control's contents. The harness is now
checked in for exactly that reason; see 📝 E1.

**Still outstanding:** 📝 E4 (`--quit`). Quitting now requires a working hotkey;
if the hotkey is misconfigured, Task Manager is the only way out. E4 is the
proper fallback and should follow soon.

### ✔️ E5 — README said Windows 11 only

Updated: the app is described as Windows 10 / 11, and a 32-bit build note is
added. You confirmed a working run on Windows 10 (32-bit build), which is what
makes the claim safe to print. The underlying APIs (`DWMWA_CLOAKED`, the
`ApplicationFrameHost` / `CoreWindow` walk) are all Windows 10-era, so no code
change was involved.

### ✔️ B1 — compile once per keystroke, cache recent queries, prewarm a–z

**Measured before the work.** A scratch benchmark (same `regex` / `rustmigemo`
revisions, real dictionary, shipping release profile, 25 windows, every prefix
of 8 typed words) found the cost is migemo's `query()`, not
`RegexBuilder::build()`. One romaji letter expands to every reading that starts
with it (`c` gives a pattern of ~20,000 characters); by the full word
(`chrome`), `query()` takes 0.04 ms.

**The absolute cost is bimodal, and the cause was not found.** The same
`query("k")` measured ~172 ms in one release binary and ~31 ms in another, with
identical dependency versions. Which mode a build landed in shifted with
unrelated-looking changes: the dictionary as a local versus a `static`, LTO on
or off, main thread versus a spawned one. Two reproducible modes like that
suggest a memory-layout effect, but that is a guess. The app's own test binary
lands in the fast mode: `k` in 51 ms including the dictionary load, all 26
letters in 302 ms. The shipping exe was not measured.

Slow-mode figures, per keystroke, averaged over all prefixes:

| Path | Time |
| --- | --- |
| Before: `query()` + `build()` for each row's title and friendly name | 833 ms |
| Compile once per keystroke | 25 ms (33×) |
| Cache hit, matching only | 0.006 ms |

In the fast mode, the first two rows should be roughly a fifth of these. That
is estimated from the single-query ratio, not measured. The 33× holds in both
modes, because compiling once per keystroke removes 2N−1 of the 2N `query()`
calls either way.

A compiled regex holds ~126 KB on average (834 KB for `c`), so the 10,000-entry
cache first floated would cost about 1.2 GB. It was sized down to 100.

**What landed.**
1. `refilter` calls [`matcher::compile`](src/matcher.rs) once and tests the
   resulting `CompiledQuery` against every row. Not configurable: no behaviour
   change, and no cost.
2. `regexcache=` (default `100`, `0` disables): least-recently-used cache of
   compiled queries keyed by exact text. Helps backspace and repeat searches.
3. `prewarm=` (default `true`): a below-normal-priority thread compiles `a`–`z`
   at startup. These entries are never evicted, and are kept even with
   `regexcache=0`. It also builds the dictionary, which covers 📝 B2.

**Verified:** 14 unit tests (`cargo test`) cover INI parsing of both keys
(including invalid values and off switches), LRU eviction, zero capacity,
prewarmed entries surviving, and migemo/case-insensitive matching. Two opt-in
release tests (`cargo test --release -- --ignored --nocapture`) time a cache
miss against a hit for `k` (58 ms vs 1 µs) and run the real prewarm thread to
completion.

**Not yet verified in the running app:** the elevated instance kept
`target\release\wappsw.exe` locked, so the new build was not exercised
end-to-end. Under `-log`, `refilter` now writes one line per keystroke with the
elapsed milliseconds, so the effect can be read from `log.txt` directly. The
`matcher: prewarmed a-z in N ms` line also shows which mode the shipping exe
lands in: roughly 250–300 ms is the fast mode, above a second is the slow one.

---

## ❓ Needs your decision

### ❓ A1 — `hotkey=INSERT` probably also fires on Numpad 0

You marked this `-`, which I read as undecided rather than dropped — say the
word either way.

[hook.rs:63](src/hook.rs:63) compares `kb.scanCode` and ignores
`kb.flags & LLKHF_EXTENDED (0x01)`. Insert is `E0 52`, Numpad 0 is a bare `52`;
both reach the hook with `scanCode == 0x52`. If so, with `hotkey=Insert`,
pressing Numpad 0 opens the popup *and* has the keystroke swallowed, so `0`
cannot be typed on the numpad. Read off the code and the scan-code tables, not
reproduced. **Repro:** set `hotkey=Insert`, restart, press Numpad 0 with
NumLock on.

**This is not really optional if item 2 happens** — `DELETE`, `HOME`, `END`,
`PRIOR`, `NEXT`, `RCONTROL`, `RMENU` all have numpad twins, so the extended
flag has to be carried through `Config` regardless. Treat it as part of 2a
unless you want it fixed sooner on its own. **Effort.** S.

### ❓ A3 — window titles truncate at 512 characters

Also marked `-`. [window_list.rs:133](src/window_list.rs:133) uses a fixed
buffer. The popup cannot render that much text anyway — but truncation happens
*before* matching, so a search term late in a very long title silently fails to
match. Low impact; listed so the decision is on the record. **Effort.** S.

---

## 📝 Recorded

### 📝 A2 — drop MRU entries for windows that no longer exist

[mru.rs:63](src/mru.rs:63) never removes handles for closed windows; entries
only age out past `MAX_TRACKED = 64`. Windows recycles `HWND` values, so a new
window can inherit a dead one's handle and rank near the top for no reason.

Taking "close if not found" as: prune the entry when the window is gone.
Cheapest form is an `IsWindow` filter inside
[`order_by_mru`](src/mru.rs:76) — a few lines, runs only on popup open, and
needs no second hook. The alternative (hooking `EVENT_OBJECT_DESTROY` next to
`EVENT_SYSTEM_FOREGROUND`) is tidier in principle but adds a system-wide hook
for a cosmetic problem. **Effort.** S.

### 📝 A4 — force the log on panic

Yes, that is exactly it: install a `std::panic::set_hook` that writes to the
log file **unconditionally**, ignoring the `-log` flag and the config setting
from 📝 E2. Today `panic = "abort"` plus
`#![windows_subsystem = "windows"]` means a panic inside a hook proc kills the
app with no window, no log line and no trace — the app simply vanishes after
days in the background. Panics are exactly the case where the user has no
chance to have turned logging on in advance. **Effort.** S.

### ✔️ B2 — dictionary construction on the first keystroke

**Covered by ✔️ B1's prewarm:** with `prewarm=true` (the default) the
background thread builds the dictionary before compiling `a`–`z`. With
`prewarm=false` the original behaviour below still applies.


`dictionary()` ([matcher.rs:13](src/matcher.rs:13)) builds the
`CompactDictionary` lazily inside the first search's first keystroke, and
`&DICT_BYTES.to_vec()` copies the whole embedded dictionary to do it. Warming
it on a background thread at startup would move the cost off the first
interaction. Noted, not scheduled — you do not observe it as slow, and it
should be measured before anything is changed. **Effort.** S.

### ✔️ B3 — AND search: space-separated words all must match

Some apps append a number to a window's title to distinguish multiple
instances (e.g. "2) afx"), and there was no way to search for that directly —
migemo has no "both of these, anywhere, any order" operator in a single
pattern.

**What landed.** [`matcher::compile`](src/matcher.rs) splits the query on
whitespace (including full-width `　`) and compiles each word as its own
migemo term, cached individually under `regexcache` exactly as single-word
queries always were — `afx 2` and `afx 3` share the cached `afx` compile. A
new `Query` type wraps the resulting terms; `Query::matches` requires every
term to match (title or friendly name, same as before), so word order doesn't
matter. See the README's "複数の単語による絞り込み（AND検索）" section.

**Verified:** unit tests in `matcher.rs` cover AND matching across two words,
order independence, a match split across title and friendly name, and
whitespace normalization.

### 📝 C2 — `PageUp` / `PageDown` / `Home` / `End` in the list

[popup.rs:485](src/popup.rs:485) handles only `Up`/`Down`. With
`VISIBLE_ROWS = 10` ([popup.rs:55](src/popup.rs:55)), paging starts to matter
past roughly 30 windows. Four match arms over the existing `move_selection`.
Nice-to-have, not mandatory. **Effort.** S.

### 📝 C3 — `Tab` / `Shift+Tab` in the list, and replacing `Alt+Tab` outright

Two parts, very different sizes.

**The small part:** `Tab` / `Shift+Tab` as aliases for `Down` / `Up` inside the
popup. Two match arms — with the catch that `Tab` currently moves focus out of
the edit control, so it must be intercepted rather than merely handled.
**Effort.** S. ✔️ **Done, but not as specified** — see the revision subsection
below: `Tab` confirms instead of moving down, and `Shift+Tab` is deliberately
inert. The premise above is also wrong: `Tab` does *not* currently move focus
out of the edit control, because `main()`'s message loop never calls
`IsDialogMessageW`, so no dialog manager is there to move it — a single-line
`EDIT` ignores the keydown and the `WM_CHAR` was already swallowed by item 1's
C0 filter. Nothing had to be wrestled away; `Tab` was simply unused.

**The large part — substituting `Alt+Tab` itself.** ✅ **Implemented.** Full
design, state machine, test plan, and manual-testing notes now live in
[docs/alt-tab-hotkey.md](docs/alt-tab-hotkey.md) — summary:
`hotkey=AltTab` becomes a second value for the existing `hotkey=` key
(mutually exclusive with `CapsLock` and every other single-key value, same
one-hotkey-at-a-time model as today), implemented as its own module
([src/alttab_hook.rs](src/alttab_hook.rs)) rather than a row in item 2's key
table, since `Alt+Tab` is *hold Alt, tap Tab to advance, release Alt to
commit* — a genuinely different interaction from wappsw's *press to open,
type to filter, Enter to commit* — and needs its own state machine, not a new
key binding. Includes a `Ctrl+Shift+F12` toggle, `Alt+Q` detachment into the
normal filter mode, and synthetic input on commit so Alt is not left stuck or
mistaken for a bare menu-focus tap. The autoswitch timer also refuses to fire
while Alt is held, so it cannot close an Alt+Tab session before commit. **Effort.**
L.

#### ✔️ Alt+Tab substitution

Implemented in [src/alttab_hook.rs](src/alttab_hook.rs), with the mutually
exclusive `HotkeyMode::AltTab` configuration path and popup wrappers in
[src/popup.rs](src/popup.rs). Manual testing fixed three issues that were not
part of the first implementation: the emergency chord is a toggle, session
state comes from the popup instead of a second flag, and the committing Alt-up
uses ordered synthetic input to avoid both a system-wide stuck Alt and a menu
bar flash.

#### ✔️ Alt+Tab opens only, and `Alt+Q` is gone

Revision after living with the above. The faithful clone of the native
switcher — hold Alt, tap Tab, release Alt to commit — could only reach migemo
filtering through `Alt+Q`, and reaching `Q` with Alt held, mid-gesture, before
any typing can start, proved awkward enough that the filtering went unused.
Reported as "`Alt+Q` was a bit difficult".

`Alt+Tab` now means no more than *open the popup*, exactly as `CapsLock` does:

| Key | Was | Is |
| --- | --- | --- |
| `Alt+Tab`, popup closed | open | open (unchanged) |
| `Alt+Tab` / `Shift+Alt+Tab`, popup open | next / previous | next / previous (unchanged) |
| release `Alt` | commit | **nothing** — the popup stays open and can be typed into |
| `Alt+Q` | detach into filter mode | **removed** — every session is already that |
| `Tab`, popup open, `Alt` released | nothing (the `EDIT` ignored it) | **confirm**, same as `Enter` |
| `Shift+Tab`, popup open | nothing (the `EDIT` ignored it) | **nothing**, now swallowed explicitly |

`Tab` takes over as the commit key because the hand is already on it, and
because the reverse of a commit is nothing — which is what makes `Shift+Tab`
inert rather than "previous". This is also the answer to the small part of C3
above, in place of the `Down`/`Up` aliases originally proposed: with
`Alt+Tab` / `Shift+Alt+Tab` already moving the selection, a third way to move
down was worth less than a second way to commit. Both live in
`popup::edit_subclass_proc`, so they apply to every `hotkey=` value, not just
`AltTab`.

Deleted with the commit-on-release model: the `DETACHED` flag, the
`popup::alttab_commit` wrapper, and `release_alt_without_activating_menu` with
its `SendInput` decoy-Ctrl batch — `alttab_hook` no longer inspects or
swallows a single Alt event, which makes both the stuck-Alt and menu-bar-flash
bugs structurally impossible rather than worked around. `alttab_hook.rs` is
about 100 lines shorter.

One new guard was needed in exchange. `popup.rs`'s `WM_ACTIVATE` handler
ignored a spurious `WA_INACTIVE` by testing whether Alt was held, which was
only ever sufficient because the popup closed on Alt-up; a popup that now
stays open can receive that stale notification *after* Alt is released and
vanish mid-word. The handler re-queries `GetForegroundWindow()` and ignores
any `WA_INACTIVE` that disagrees with it.

**Verified.** `cargo test` (37 passing, including seven new `row_label` and
`default_selected` cases) and `cargo build --release`. The keyboard behaviour
itself is hook-level and needs the manual pass in
[docs/alt-tab-hotkey.md](docs/alt-tab-hotkey.md)'s test plan, steps 1-11 —
**not yet run**.

### 📝 C5 — readline/emacs editing keys in the search box

Beyond `Ctrl+Backspace` (which a plain single-line `EDIT` does not implement —
it inserts `0x7F` and beeps): `Ctrl+A` start of line, `Ctrl+E` end of line,
`Ctrl+U` clear line, `Ctrl+W` delete previous word, `Ctrl+K` kill to end.

**Note one conflict:** `Ctrl+A` is Select All in every Windows edit control.
Rebinding it to "start of line" is the bash/emacs convention but breaks a
Windows one — worth being deliberate about, since the popup is otherwise a
normal Windows text field. No conflict with `Ctrl+Q` from item 1.

The control-character swallowing this needs already landed with item 1 —
`WM_CHAR` in `0x01..=0x1B` is swallowed, so these keys can be handled on
`WM_KEYDOWN` without the edit control beeping.
**Effort.** S-M depending on how many keys.

### ✔️ C6 — off-screen windows: the `[off]` tag and `Ctrl+Enter` rescue

A window can end up at coordinates no display covers — most often left on a
monitor that has since been unplugged, or restored by an app from a position
saved under a different layout. It is then invisible and unreachable with the
mouse, and switching to it with `Enter` moves focus to nothing you can see.

**Detection.** `TaskWindow` carries an `offscreen` flag, set in
`window_list::is_offscreen` from `MonitorFromWindow(hwnd,
MONITOR_DEFAULTTONULL)` — null for exactly the case wanted, a window rect
intersecting no monitor. Letting the OS answer avoids rectangle arithmetic of
our own, which matters because DPI awareness is declined (❌ D1) and the window
and monitor rects this process reads back on a mixed-scaling setup are
virtualized. Partly-off-screen windows are deliberately *not* flagged: they are
still visible and still draggable, and separating them would need exactly that
arithmetic. Minimized windows get a second opinion from `GetWindowPlacement`'s
`rcNormalPosition` before a null result is believed, so a build where
`MonitorFromWindow` does not substitute the restored rectangle cannot turn
every minimized window into a false `[off]`.

**Display.** A `[off]` tag at the start of the row, beside the existing
`[min]`, both from the new pure `popup::row_label`. Tags lead so they line up
down the left edge and stay readable when a title runs off the right of the
popup. A window can be both: `[min] [off] Mail — olk.exe`.

**Rescue.** `Ctrl+Enter` → `switch::move_to_monitor`, which centres the window
in the work area of the monitor the *popup* is on (the popup is the foreground
window by then, and `position_on_foreground_monitor` already put it where the
user was working), then switches to it. A minimized or maximized window is
restored first, since `SetWindowPos` on either is not honoured as a move; one
that was maximized is re-maximized afterwards, onto the monitor it has just
arrived at. `switch::centered_in` clamps the size to the work area, because a
window rescued from a 2560x1440 panel onto a 1366x768 one has to come back
smaller or its title bar lands off-screen again. Deliberately not restricted to
`[off]` rows — on any row it reads as "bring that window over to this screen",
which is useful on its own.

Plain `Enter` is unchanged: it switches without moving. Auto-rescuing an
`[off]` row on `Enter` was considered and rejected — it silently moves a window
somebody may have parked off-screen on purpose, and the explicit chord costs
one modifier.

**Verified.** `cargo test` — seven new `switch::centered_in` cases (centring,
work-area origin offset, clamping per axis, degenerate rects) and the
`row_label` tag cases above; `cargo build --release`. Both Win32 halves
(`is_offscreen` against a real disconnected monitor, `move_to_monitor` against
a maximized and a minimized window) need the manual pass — **not yet run**.
**Effort.** Was S-M; came in at S.

### 📝 D3 — match counter in the empty strip at the bottom

There is real estate for it: `LIST_TOP` is 44px and ten 40px rows end at 444px
in a 480px-tall popup ([popup.rs:45](src/popup.rs:45)), leaving a 36px blank
strip. A `12 / 34` counter there tells the user both that the list scrolls
beyond the tenth row and how much the current query matched — the second is
useful feedback given that a zero-match query deliberately leaves the previous
list on screen ([popup.rs:302](src/popup.rs:302)), which is otherwise
indistinguishable from "nothing happened". **Effort.** S.

### 📝 E1 — tests

There is no `#[cfg(test)]` anywhere in `src/`. Four things are pure, Win32-free
functions with obvious inputs and outputs: `config::key_name_to_vk`,
`config::load`'s INI parsing, `mru::order_by_mru`, `popup::default_selected`.

You said many keys will need tests, and that is precisely the argument: a
30-row scan-code table is data that rots silently. A duplicated scan code, a
wrong `extended` flag, or a name colliding with an alias produces no compile
error and no crash — just a key that misbehaves on hardware you do not own.
The modifier-combo parser in 2b has the same property: set-equality logic with
five modifiers has more cases than anyone checks by hand.

Strongly suggest this lands **before** item 2 rather than after. **Effort.** S
to start, and cheap thereafter.

**First piece landed:** [tests/popup-keyboard.ps1](tests/popup-keyboard.ps1),
an end-to-end keyboard test written after item 1 shipped a backspace
regression. It drives a real `wappsw.exe` with `keybd_event` and reads the
search box back with a cross-process `WM_GETTEXT`, so it asserts on the edit
control's *contents* rather than on the process merely still being alive —
which is the distinction the regression slipped through. It exits non-zero on
failure, and was checked against a deliberately broken build to confirm it
fails when it should rather than passing vacuously.

It is **not** wired into `cargo test`, deliberately: it needs an interactive
desktop, installs a global low-level hook, injects system-wide input and stops
any running `wappsw.exe`. Run it by hand:

```text
powershell -ExecutionPolicy Bypass -File tests\popup-keyboard.ps1 -Build
```

It reads the real `%APPDATA%\wappsw\config.ini` to learn which hotkey to
press, so it works whatever `hotkey=` is set to — and it will keep working as
item 2 grows the key table, which is the other half of why it is worth having
before item 2 rather than after. The pure-function unit tests this entry
originally asked for (`key_name_to_vk`, `load`'s INI parsing, `order_by_mru`,
`default_selected`) are still unwritten and still wanted; this harness covers
the integration end, not that one.

### 📝 E2 — `log=` in config.ini, with the command line overriding

Add a `log=true|false` key; `-log` / `--log` on the command line forces it on
regardless. Useful on its own, and it is what makes a mistyped config
discoverable at all — both failure paths ([config.rs:59](src/config.rs:59)
unknown hotkey, [config.rs:50](src/config.rs:50) unparseable `autoswitch`)
currently log and silently fall back to defaults, which from the outside looks
like the config file being ignored.

**One ordering problem to solve.** `log::init` runs at
[main.rs:18](src/main.rs:18), *before* `config::load()` at
[main.rs:24](src/main.rs:24) — so the setting that enables logging lives in the
file whose parse errors are the main thing worth logging. Either buffer
messages emitted during `load()` and flush them once the log state is known, or
re-init logging after `load()` and have `load()` return its diagnostics rather
than writing them directly. The second is cleaner and makes `load()` testable,
which 📝 E1 wants anyway. **Effort.** S-M.

### 📝 E3 — CI, and automating the manual `/dist` packaging

Two halves, and the second is the reason the first is worth doing.

**CI.** No `.github/` at all. Now that the tree builds on both `i686` and
`x86_64` (commit `96e98d4`), a GitHub Actions workflow running
`cargo build --release` for both targets would stop that 64-bit-only break from
recurring silently — note its 64-bit half is *still unverified*, since only the
`i686` toolchain is installed on this machine. Once 📝 E1 exists, the same
workflow runs `cargo test`.

**Packaging.** v0.1.0 was assembled by hand into the gitignored `/dist`. The
recipe is now written down as `scripts\release.ps1`, matching that release's
layout: one flat zip per target (`wappsw-v<ver>-x86.zip` /
`wappsw-v<ver>-x86_64.zip`, no top-level folder) holding `wappsw.exe`,
`README.md`, `LICENSE`, `setup\install-task.ps1` and the `assets\LICENSE*`
files. Two things v0.1.0 got wrong are fixed on the way: the `assets\LICENSE*`
files (a redistribution requirement for the BSD-licensed Migemo dictionary)
were missing, and the shipped `install-task.ps1` only looked for
`target\release\wappsw.exe`, so it could not work from the zip. `-Publish`
tags, pushes and runs `gh release create`.

What remains for CI is to run that same script from a workflow instead of this
machine:

- **Which targets are official.** Both, or 32-bit only — a single `i686` binary
  runs on 64-bit Windows through WOW64 and halves the release matrix, at the
  cost of a WOW64 process talking to 64-bit windows. Only `i686` is installed
  here, so a two-target release currently can't be built on this machine.
- **Trigger.** Tag-driven (`v<ver>` pushes a GitHub Release) versus manual
  dispatch. Tag-driven is the point of the exercise.

**Effort.** S-M now that the recipe is a script.

### 📝 E4 — `wappsw.exe --quit`

With `scripts\quit.bat` removed in item 1, quitting requires a working hotkey.
A `--quit` flag that signals the running instance — a named event, or
`PostThreadMessage(WM_QUIT)` to the owner located via the popup's window class
— restores a scriptable, non-force path and covers the case where the hotkey
itself is the thing that is broken. Pairs with item 1; worth doing soon after.
**Effort.** S.

---

## ❌ Decided against

- **C4** — `Ctrl+1`..`Ctrl+9` to jump to the *n*th row.
- **D1** — DPI awareness. The popup stays a fixed 640x480 with fixed fonts and
  is bitmap-stretched by the OS on scaled displays.
- **D2** — dark mode. Colours stay hardcoded.
- **D4** — mouse support. Keyboard-only by design.

## ❄️ Parked

- **Tray icon, settings GUI, window-position config, i18n** — declared out of
  scope by the README.
- **Screen-reader / UI Automation support** — the popup is custom-painted with
  no automation peers, so it is invisible to assistive tech. A real gap, but
  fixing it properly means abandoning custom painting, which is the app's whole
  architecture.
- **Cross-virtual-desktop switching** — cloaked windows are filtered at
  [window_list.rs:43](src/window_list.rs:43). Showing them is easy; *switching*
  to one needs the undocumented `IVirtualDesktopManagerInternal`, whose
  interface GUID changes between Windows builds.
- **Persisting MRU across restarts** — session-only by design
  ([mru.rs:18](src/mru.rs:18)); a stale on-disk MRU is worse than none.

---

## Suggested order

1. ✔️ **Item 1** (`Ctrl+Q`) — done. 📝 **E4** (`--quit`) is the other half and is
   still open: it covers the fallback that removing `quit.bat` took away.
2. 📝 **E1** (first tests) and the `-keylog` diagnostic from 2a — both are
   infrastructure for item 2, and both are cheap.
3. ✅ **Item 2a/2c** (key table, multiple bindings), carrying the `extended`
   flag from ❓ A1 — then ✅ **item 3**, which is a small addition once the
   parser exists.
4. ✅ **Item 2b** (modifier combos) — the riskiest part of item 2, best done
   once tests exist.
5. 📝 **E2** (`log=`) and 📝 **A4** (panic logging) — small, and they make
   everything above supportable in the field.
6. 📝 **C3** (Alt+Tab substitution) as its own design pass, last.
