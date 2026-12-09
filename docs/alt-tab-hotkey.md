# `hotkey=AltTab` — replacing the native Alt+Tab switcher

Design doc for roadmap item [C3](../ROADMAP.md#-c3--tab--shifttab-in-the-list-and-replacing-alttab-outright).
Implemented in [src/alttab_hook.rs](../src/alttab_hook.rs).

> **Revised after use.** The first implementation was a faithful clone of the
> native switcher — *hold Alt, tap Tab to advance, release Alt to commit* —
> with `Alt+Q` as the escape hatch into typing-to-filter. In practice `Alt+Q`
> was awkward enough to reach that the filtering it unlocked, which is the
> whole reason to run wappsw rather than the OS switcher, mostly went unused.
> `Alt+Tab` now means only *open the popup*: releasing Alt does nothing, the
> popup stays up to be typed into, and `Alt+Tab` / `Shift+Alt+Tab` move the
> selection while it is open. `Alt+Q`, the `DETACHED` flag and the synthetic
> Alt-up all went away with the commit-on-release model. The sections below
> marked **Historical** describe bugs that belonged to that model and no
> longer apply; they are kept because they document why the code does *not*
> touch Alt at all today.

## Goal

An opt-in second value for `hotkey=`: `AltTab` (alias `Alt+Tab`). When set,
wappsw intercepts the real Alt+Tab / Shift+Alt+Tab sequence instead of
watching a single key. The default (`CapsLock`) stays the default; this is
never on unless configured.

## Why not just add "AltTab" to the single-key table

Two reasons, and only the second one survives the revision above.

**Originally:** native Alt+Tab is a different interaction from every other
hotkey in `config.rs` (*press to open, tap again to confirm*, which is what
[hook.rs](../src/hook.rs) and `popup::on_hotkey` implement) — it needed
Alt's own up/down tracked as a commit signal, a small state machine rather
than a new row in the key table.

**Still true now that nothing commits on Alt-up:** `hook.rs` matches a
single hardware scan code with no modifier held, and swallows it
unconditionally. `Alt+Tab` is a modifier *combination*, and `Tab` is on
`hook.rs`'s own list of keys that must never be bound bare (swallowing Tab
system-wide would brick tabbing everywhere, with no recovery but Task
Manager). It also needs one key to do two different things depending on
whether the popup is already open — open it, or move the selection — which
`on_hotkey`'s open/confirm toggle cannot express. Until roadmap item 2b
brings real modifier-combo parsing, that is a separate module
(`alttab_hook.rs`), not a table entry.

## Config surface

- `hotkey=AltTab` or `hotkey=Alt+Tab` (case-insensitive, same normalization
  as other key names). Mutually exclusive with every `SingleKey` value —
  `config::HotkeyMode` is an enum, and `main.rs` installs exactly one of
  `hook::install` (single key) or `alttab_hook::install` (Alt+Tab), never
  both. This is what makes "sets `hotkey=AltTab`" also mean "CapsLock's
  hook never installs" — there was never a second, independent switch
  needed for that; it falls out of the existing one-hotkey-at-a-time
  design.
- `RegisterHotKey` is not used — it cannot reliably claim Alt+Tab away from
  the shell. This is a `WH_KEYBOARD_LL` hook, same mechanism as the
  single-key path.
- No new config for the emergency-disable chord (`Ctrl+Shift+F12`, see
  below) — it's always active whenever `hotkey=AltTab` is, not configurable
  in v1, the same way Esc/Enter/Ctrl+Q inside the popup aren't configurable
  either (see `popup.rs`'s `edit_subclass_proc` doc comment).

## Threading

**Deviation from the originally sketched spec, approved before
implementation:** no dedicated thread, no channel. The hook runs on the
same thread and message loop as everything else, exactly like `hook.rs`
today — which already calls into `popup::on_hotkey()` (including a full
`EnumWindows` window-list rebuild) directly from inside its
`WH_KEYBOARD_LL` callback, with no observed hook-timeout problems in
practice. The Alt+Tab state machine below does less work per event than
that already does, so there's no concrete reason to add cross-thread
synchronization for a first cut. Revisit only if real timeouts show up.

## State machine

One module-level flag in `alttab_hook.rs`: `DISABLED` (has the emergency
chord been toggled on). Whether a session is "in progress" is **not**
tracked with a second flag — it's read straight from `popup::is_open()`
(`IsWindowVisible`) every time, which is why the table below never says
"session active" as its own condition.

Note what is *absent* from the table: Alt. The hook no longer looks at
Alt's own key events at all, only at whether Alt happens to be held when a
`Tab` arrives. Nothing is swallowed on Alt-up, so nothing has to be
synthesized to put the system's Alt state back (see the two Historical
sections below for what the committing version had to do instead), and a
bare Alt tap is untouched because the code it would have to pass through
does not exist any more.

**This wasn't the first cut.** The first version kept an independent
`SESSION_ACTIVE` boolean set by Tab and cleared by Alt-up/Esc/the F12
chord. It desynced from the popup's real state whenever the popup closed
through a path that doesn't go through this hook at all — `Enter` typed
into the edit control (handled directly by `popup.rs`'s
`edit_subclass_proc`) or the `autoswitch` timer firing — leaving the flag
stuck `true`. Every later bare Alt-up was then wrongly treated as "commit a
session" and swallowed (bare Alt stopped focusing menus at all), and every
later Alt+Tab press was wrongly treated as "advance an existing session"
instead of opening (Alt+Tab appeared to just stop working). Checking
`popup::is_open()` directly instead removes the second source of truth
that could ever drift, since every closing path already updates it
correctly.

| Input | Condition | Action |
| --- | --- | --- |
| Alt down or up | any time | pass through untouched — never inspected, never swallowed, so a bare Alt tap (e.g. menu-bar focus) behaves exactly as if wappsw were not running |
| Tab down | Alt not held, popup not open | pass through untouched — somebody else's Tab |
| Tab down | Alt not held, popup open | pass through; it reaches the popup, where `edit_subclass_proc` confirms the selection (`Shift+Tab` is swallowed there and does nothing) |
| Tab down | Alt held, popup not open | swallow; `popup::alttab_open()` |
| Tab down | Alt held, popup already open | swallow; `popup::alttab_advance(-1 if Shift else 1)` |
| Tab up | Alt held | swallow always (paired with every swallowed Tab down, so no stray keyup reaches anything else) |
| Esc down | popup open | swallow; `popup::alttab_cancel()` |
| `Ctrl+Shift+F12` down | any time | **toggle** `DISABLED`; if turning it on and the popup was open, cancel it first. Checked before everything else, including the `DISABLED` short-circuit itself, so it works both mid-session and while already disabled — otherwise there'd be no way back on short of restarting |
| anything, while `DISABLED` | — | pass straight to `CallNextHookEx`, unconditionally — native Alt+Tab works again |

**Committing and cancelling live in `popup.rs`, not here.** `Enter`, `Tab`,
`Ctrl+Enter` (the off-screen rescue), `Ctrl+Q` and `Up`/`Down` are all
`edit_subclass_proc`'s, shared with every single-key `hotkey=` value — one
popup, one key map, whichever hotkey opened it. The hook only duplicates
`Esc`, because Alt may still be physically held when it is pressed, and
`Alt+Esc` is a shell shortcut that would otherwise fire instead.

**Why `Tab` confirms rather than moving the selection.** Roadmap C3's
"small part" proposed `Tab`/`Shift+Tab` as aliases for `Down`/`Up`. With
`Alt+Tab` / `Shift+Alt+Tab` already moving the selection, that would have
made `Tab` the third way to do the same thing while leaving the commit key
(`Enter`) off on its own, away from the hand that is already on Tab. `Tab`
confirms instead, and `Shift+Tab` is deliberately inert rather than
"previous", because the reverse of a *commit* is nothing.

Tab was free to take. C3 assumed a bare `Tab` would move focus out of the
search box and so had to be intercepted; it does not. The popup is a plain
`WS_POPUP` with an `EDIT` child and `main()`'s message loop never calls
`IsDialogMessageW`, so there is no dialog manager to do that — a single-line
`EDIT` ignores the `Tab` keydown, and the trailing `WM_CHAR` (0x09) was
already being swallowed by the C0 filter that roadmap item 1 added. Both
arms are handled explicitly all the same, so that nothing reaches the `EDIT`
now that `hotkey=AltTab` makes `Tab` a key the user presses constantly.

**`Ctrl+Shift+F12` is a toggle, not a one-way switch** (changed after the
first round of manual testing): a one-way disable left the process running
but doing nothing, with no way to get the popup back short of restarting —
raised directly as "the app that does nothing is of no use". Pressing the
chord again turns interception back on.

**Committing trusts the keyup directly, without re-checking
`GetAsyncKeyState(VK_MENU)`.** An early version additionally required
`!is_down(VK_MENU)` ("fully up, covering both L/R") before committing, and
in manual testing this *never once* fired across many long sessions —
`GetAsyncKeyState`, queried from inside Alt's own keyup event, reported
"still down" every single time. This is the same category of
self-referential staleness [hook.rs](../src/hook.rs) already documents for
`GetAsyncKeyState(VK_SHIFT)` queried during Caps Lock's own event on JIS
layouts, just for a different key and (evidently) not limited to that one
quirky layout. The fix: a keyup message existing at all means that
physical key is now up, so act on it directly. The one case this gets
wrong — both Alt keys held, releasing only one — is accepted as out of
scope rather than reintroducing the staleness risk to handle it.

`popup::alttab_open/advance/cancel` are thin `pub(crate)` wrappers added to
`popup.rs` around its existing private `open`/`move_selection`/`hide` — no
popup UI or rendering changes. `popup::is_open()` is the same kind of
wrapper around `IsWindowVisible`. There is no `alttab_commit` any more; it
existed only for the Alt-up that used to commit. The first Tab always lands
on `default_selected` (index 1, "previous window"), **regardless of whether
Shift was already held on that first press** — see Known simplifications.

`DISABLED` is a toggle and survives nothing: it is never written to config,
so a restart always comes back up with interception on.

## Interaction with `autoswitch`

`autoswitch` (a unique match auto-confirms after a delay) conflicts with
browsing the list while Alt is held: it would otherwise auto-confirm out
from under the user mid-gesture. The guard described below still applies
unchanged now that Alt-up no longer commits — what it protects is the
hold-and-tap browse phase, not the commit.

One consequence worth knowing: on a machine with exactly *one* other window
open, `Alt+Tab` opens a one-row list while Alt is held, so the timer is
refused, and nothing re-arms it afterwards because arming only happens on
`open` and on a keystroke. That single match therefore waits for `Enter` or
`Tab` rather than switching on its own. Acceptable: with one candidate the
keypress is immediate anyway.

**First fix attempt, and why it wasn't enough.** `popup::alttab_open()`
initially called `KillTimer` right after `open()` returned, to cancel
whatever `open()` had just armed. This mostly worked, but not reliably:
`open()` clears the query text via `SetWindowTextW`, which fires an
`EN_CHANGE` notification that's delivered *asynchronously* through the
message queue — not synchronously inside the `SetWindowTextW` call. By the
time that queued notification reaches `refilter()` (which can be several
Tab keydowns later, since the low-level hook callback has to return and
the message loop has to pump before a queued `WM_COMMAND` is dispatched),
it calls `update_auto_switch_timer` again and re-arms the very timer that
had already been killed. Confirmed in a log from manual testing: `"1
match, switching in 500 ms"` followed by `"timer fired, still 1 match:
true"` appeared several Tab presses into an otherwise-normal session.

**Actual fix:** `update_auto_switch_timer` itself now refuses to arm the
timer at all while Alt is physically held (`GetAsyncKeyState(VK_MENU)`),
regardless of which caller (`open`, `refilter`, at whatever point in time)
triggered it. This closes the gap regardless of call ordering, and also
generalizes correctly beyond `hotkey=AltTab`: committing on a timer while
Alt is down conflicts with any hold-to-browse interaction, not just this
one. `alttab_open()` no longer needs its own `KillTimer` call as a result.

## Historical: `Alt+Q`, detaching into filter mode

**Removed.** `Alt+Q`, pressed while a session was open, set a `DETACHED`
flag: from then on Alt's keyup no longer committed, the popup stayed open,
and `Tab` stopped being intercepted — the popup behaved like the single-key
path, which is the only way the commit-on-release model could reach migemo
filtering at all.

It was added for exactly the right reason — a pure Alt+Tab clone throws
away the one thing wappsw does better than the OS switcher — but the wrong
way round. Reaching `Q` with Alt held, mid-gesture, before you can start
typing, is an extra deliberate step in front of the feature that should be
the default. Reported after living with it as "`Alt+Q` was a bit
difficult".

What replaced it is not a different shortcut but the removal of the thing
it was working around: Alt-up no longer commits, so every session is what
`Alt+Q` used to have to ask for, and `Tab` stays intercepted while Alt is
held (it is still "advance") while becoming the commit key once Alt is
released. `DETACHED` went with it, and so did the bug in the section below
that only existed because `DETACHED` had to be cleared from exactly the
right place.

## Historical: Alt getting stuck "held" system-wide after a switch, and the menu-bar flash

**No longer applicable** — both bugs, and the synthetic-input fix for them,
belonged to the committing Alt-up. The hook does not touch Alt's events at
all now, so the real Alt-up always reaches the rest of the input pipeline
and `SendInput` is gone from the module. Kept as the record of *why*
swallowing an Alt-up is not an option, should anyone be tempted to
reintroduce a commit-on-release mode.

Two bugs from manual testing, both about the committing Alt-up, and each
fix for one reintroduced the other until they were solved together.

**Bug 1: Alt stuck "held" system-wide.** After committing, Windows itself
(and every other app) kept behaving as if Alt was still physically held —
e.g. the Left arrow key acting like `Alt+Left` — until the user pressed
Alt again.

*Cause:* the committing Alt-up event was swallowed (`return 1`, never
`CallNextHookEx`). `WH_KEYBOARD_LL` fires *before* the rest of the input
pipeline, including whatever downstream code updates the keyboard state
`GetAsyncKeyState`/`GetKeyState` (and every other app) reads from — so
swallowing that event means that downstream update never runs, and the
system-wide state stays stuck at "Alt down" until a later, correctly
forwarded Alt-down/up cycle resets it (matching "pressing Alt again will
unlock" exactly).

*First fix attempt:* always call `CallNextHookEx` for the real Alt-up
regardless, fixing the stuck state. This reintroduced a second bug:

**Bug 2: the newly-focused window's menu bar flashes/focuses.** Real
Alt+Tab doesn't do this — many apps decide whether a bare Alt-up should
focus their menu bar by checking whether any *other* key was pressed
during the hold. Tab's own events never reach that check, because this
hook swallows them entirely (never forwarded to anyone). So passing the
real Alt-up straight through makes the window just switched to look
exactly like it received a bare Alt tap.

**Actual fix, solving both at once:** the real Alt-up is swallowed (as
originally), but immediately replaced with a *synthetic* one — a decoy
`Ctrl` tap followed by a synthetic Alt-up matching the real event's own
`vkCode`, sent together as a single `SendInput` batch. A single call's
events are guaranteed delivered in order with nothing interspersed, which
matters here: the decoy has to be seen as happening *before* the Alt-up,
not after. The synthetic Alt-up goes through the full normal pipeline like
any other input, fixing bug 1; the decoy Ctrl tap satisfies the "was
another key pressed" check, fixing bug 2, without typing or doing anything
else visible.

**Reentrancy note.** The synthetic Alt-up loops back through this same
hook (`SendInput` events pass through low-level hooks same as real input).
By the time it arrives, `popup::alttab_commit()` has already run and
closed the popup, so `popup::is_open()` is false and the synthetic event
just falls through to an ordinary pass-through rather than re-triggering a
commit — no explicit tagging of synthetic events was needed to prevent a
loop.

## Historical: Alt+Tab permanently stopped working after using Alt+Q once, until restart

**No longer applicable** — `DETACHED` no longer exists, so neither does the
sticky-flag failure mode. The lesson it taught (do not keep a second source
of truth about session state next to `popup::is_open()`) is the reason the
state-machine table above still has no "session active" column.

Reported as "`Ctrl+Shift+F12` disable, then re-enable, and Alt+Tab needs a
restart to work again" — the trigger turned out to be broader than just the
`F12` chord.

*Cause:* the Tab-down handler's outer condition was
`is_down(VK_MENU) && !DETACHED.load(...)`, guarding *both* "open a new
session" and "advance an existing one" behind the same check. `DETACHED` is
only ever cleared inside the "open a new session" branch itself. So once a
session was detached (`Alt+Q`) and then closed through any path that
doesn't go through this hook — `Enter`/`Esc`/`Ctrl+Q` in the edit control
(`popup.rs`'s `edit_subclass_proc`), or the `Ctrl+Shift+F12` emergency
disable cancelling it — `DETACHED` stayed `true` forever. The next Alt+Tab
press then failed `!DETACHED.load(...)` before ever reaching the branch that
would have reset it, and fell straight through to plain pass-through:
permanently, since nothing else in the hook ever clears `DETACHED`.

*Fix:* the gate now checks `!popup::is_open() || !DETACHED.load(...)` — a
*closed* popup can always be reopened regardless of whatever `DETACHED` was
left at, matching the file's own "single source of truth" principle already
used for session-active tracking (see the state machine section above).
`Ctrl+Shift+F12` also now force-resets `DETACHED` as a second layer of
defense. Not yet confirmed against the user's exact repro — needs a retest.

## Known simplifications (deliberately deferred, not fixed here)

- **Shift held on the very first Tab of a session** does not reverse the
  initial jump — it always opens onto index 1 first, same as every other
  session start, and only affects direction from the *second* Tab onward.
  Real Windows Alt+Shift+Tab held from the start jumps backward
  immediately. Matching that exactly is a minor UX nuance, not core
  correctness; can be revisited if it's noticeable in practice.
- **No visual difference** between Alt+Tab mode and the normal popup — it's
  the same window, same rendering, same typing-to-filter behaviour. Only
  `Tab`, `Esc` and the `F12` chord are intercepted, so letters reach the
  search box throughout, including while Alt is still held (though `Alt+`
  letter is a menu accelerator in many apps, so in practice you release
  Alt first).
- **The popup outlives the gesture.** Nothing commits on Alt-up, so an
  `Alt+Tab` you change your mind about leaves the popup on screen until
  `Esc`, a click elsewhere, or a switch. That is exactly how the single-key
  modes have always behaved; it is only new relative to the native
  switcher.

## Real risks, not yet resolved by design alone

- **Hook ordering.** `WH_KEYBOARD_LL` hooks fire in reverse install order
  (most recently installed first). wappsw is normally started well after
  logon, so it should usually see Alt+Tab before the shell's own handling
  — but this isn't guaranteed, and if some other tool installs a
  lower-level hook later, a brief native-switcher flash before suppression
  is possible. Only observable by testing on real hardware.
- **Synthetic-input testing is unreliable for this specific combo.**
  Windows treats Alt+Tab specially even for injected input in ways that
  don't always match real hardware scan-code behavior (the same class of
  gotcha [hook.rs](../src/hook.rs)'s doc comments already document for
  Caps Lock on JIS layouts). `tests/popup-keyboard.ps1`-style `keybd_event`
  injection may only partially exercise this; manual testing on real
  hardware is expected to be the primary verification method.

## Opening the popup on top of Notepad needed two Alt+Tab presses

Reported: switching *away from* Notepad (to open wappsw's popup) sometimes
needed two full Alt+Tab gestures before the popup's selection was actually
usable — other apps tested only needed one. Root-caused from a `-log`
capture (`popup::open`/`popup::confirm_selection`/`switch::force_foreground`
diagnostics added while chasing this):

```
alttab_hook: Alt+Tab -- opening
switch::force_foreground: attempt 1/5 target=<popup> prior_fg=<notepad> attached=true ok=false
switch::force_foreground: attempt 2/5 target=<popup> prior_fg=<other>   attached=true ok=true
popup::open: force_foreground -> true, now foreground=<popup>
alttab_hook: Alt+Tab -- opening        <-- a SECOND "opening" before any commit
popup::open: force_foreground -> true, now foreground=<popup>
alttab_hook: Alt released -- committing
```

*Cause:* reclaiming foreground from Notepad specifically needed a second
`SetForegroundWindow` attempt (attempt 1 was rejected) inside
`switch::force_foreground`'s retry loop, each attempt wrapped in its own
`AttachThreadInput` attach/detach pair. That extra attach/detach churn has a
side effect: it generates a `WM_ACTIVATE`/`WA_INACTIVE` notification for the
popup, delivered *asynchronously* (queued, not synchronous with the
`SetForegroundWindow` call that produced it) — so it lands on the popup's
`wndproc` moments *after* `open()` has already returned and successfully
shown it. `wndproc`'s `WM_ACTIVATE` handler unconditionally called `hide()`
on any `WA_INACTIVE`, immediately hiding the popup that had just opened.
`is_open()` (a plain `IsWindowVisible` check) then correctly reports `false`
to the very next Tab-down, so the hook treats it as a fresh session and opens
again from scratch — which is what the user perceived as "needing to press
twice." Apps that don't need a retried `SetForegroundWindow` attempt never
generate this spurious deactivation, which is why only some apps (so far
just Notepad) showed it.

*Fix:* the `WM_ACTIVATE` handler now skips `hide()` while Alt is physically
held (`alt_held()`, a new small helper factored out of
`update_auto_switch_timer`, which already uses the exact same guard for the
exact same class of problem — see "Interaction with `autoswitch`" above). A
real dismissal (`Esc`, `Enter`/`Tab`/`Ctrl+Q` in the edit control, or
`Ctrl+Shift+F12` disabling) never depends on this handler, so nothing
legitimate is suppressed by the guard.

*Second guard, added with the revision at the top of this document.* The
Alt-held test alone was sufficient only because the popup used to close on
Alt-up: the queued `WA_INACTIVE` had to arrive while Alt was still down to
matter at all. Now that the popup stays open and gets typed into, the same
stale notification can land *after* Alt is released, when `alt_held()` no
longer suppresses it, and close a popup the user is in the middle of
filtering. The handler therefore also re-queries `GetForegroundWindow()` and
ignores any `WA_INACTIVE` that disagrees with it — a notification that says
"you lost focus" while the live query says otherwise is stale by
definition. Both guards are cheap and independent, so both are kept.

## `Ctrl+Alt+Tab` / `Win+Alt+Tab` also open wappsw's popup

Expected, not a bug: this hook only checks whether `Alt` is held when `Tab`
arrives — it never looks at `Ctrl` or `Win`. Native Windows Alt+Tab has the
same non-distinction (that's *why* `Ctrl+Alt+Tab` opens the OS switcher at
all — Ctrl only changes whether releasing Alt commits immediately or leaves
the switcher "sticky" open). Matching that "sticky" behavior for
`Ctrl+Alt+Tab` specifically would be a real feature, not a bug fix — noted
here as a possible future roadmap item, not undertaken.

## Test plan

Manual, with `-log` on, `hotkey=AltTab` set. Steps 1-8 are the revised
model; 9-12 are regressions kept from the first implementation.

1. Bare Alt tap (press, release, nothing else) — nothing happens, and
   whatever Alt normally does (e.g. focus a menu bar) still happens.
2. Alt+Tab (single tap) — popup opens on index 1.
3. Alt held, Tab tapped repeatedly — selection advances each time, wrapping
   at the ends. Shift+Alt+Tab moves backward.
4. **Release Alt — nothing happens.** The popup stays open and stays
   focused; the window behind it does not come forward and no switch
   occurs.
5. After step 4, type a few letters — the list filters via migemo, and
   `Up`/`Down` move the selection. Then `Enter` switches. This is the path
   `Alt+Q` used to be needed for; it must now be reachable with no extra
   key at all.
6. After step 4, press `Tab` — switches to the highlighted window, same as
   `Enter`. Press `Shift+Tab` instead — nothing happens at all, and in
   particular the caret stays in the search box (focus must not move to
   another control).
7. Esc, with Alt held and again with Alt released — cancels both times
   (popup closes, no switch).
8. `Ctrl+Shift+F12` — disables; native Alt+Tab (the real OS switcher) works
   again; pressing the chord again re-enables it. Then a fresh Alt+Tab must
   open wappsw's popup normally.
9. After any switch, check Alt-modified behaviour elsewhere (e.g.
   `Alt+Left`/`Alt+Right` in a browser, or a menu-bar app) works normally —
   confirms Alt is not stuck "held". This should now be impossible to break,
   since no Alt event is ever swallowed, but it is the regression that cost
   the most to find.
10. With Notepad focused (the one app where `SetForegroundWindow` needed a
    retry), press Alt+Tab once — the popup must open and be usable on that
    single press. Then release Alt and keep typing for several seconds: the
    popup must not vanish mid-word, which is what the second `WM_ACTIVATE`
    guard is there to prevent.
11. `Ctrl+Shift+F12` to disable while a popup is open, then re-enable, then
    a fresh Alt+Tab — must open normally (the old `DETACHED` stickiness
    repro; it has no mechanism left, but it is free to check).
12. Off-screen rescue, which shares the popup with this mode: a row tagged
    `[off]` must respond to `Ctrl+Enter` by moving that window onto the
    monitor the popup is on and switching to it. See the roadmap item for
    the full plan.
