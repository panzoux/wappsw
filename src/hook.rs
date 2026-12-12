use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KillTimer, SetTimer, SetWindowsHookExW, SystemParametersInfoW,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, SPI_GETKEYBOARDSPEED, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::config::HotkeyMode;
use crate::popup;

static TARGET_VK: AtomicU32 = AtomicU32::new(0);
static TARGET_SCANCODE: AtomicU32 = AtomicU32::new(0);

// Longer than the initial Windows keyboard repeat delay.
const RELEASE_RECOVERY_MS: u32 = 1_500;
// Allow a normal typematic key-down or key-up to disambiguate a second down.
// Derived from the user's keyboard repeat rate; see `caps_repeat_wait_ms`.
const CAPS_REPEAT_WAIT_MIN_MS: u32 = 150;
const CAPS_REPEAT_WAIT_MAX_MS: u32 = 500;
const CAPS_REPEAT_WAIT_FALLBACK_MS: u32 = 500;

/// Repeat rate is ~2.5 + 27.5 * speed / 31 keys per second (speed 0..=31).
/// Wait two repeat intervals plus a margin, clamped.
fn caps_repeat_wait_for_speed(speed: u32) -> u32 {
    let speed = speed.min(31);
    let interval_ms = 1000.0 / (2.5 + 27.5 * f64::from(speed) / 31.0);
    ((interval_ms * 2.0 + 50.0).round() as u32).clamp(CAPS_REPEAT_WAIT_MIN_MS, CAPS_REPEAT_WAIT_MAX_MS)
}

fn caps_repeat_wait_ms() -> u32 {
    let mut speed: u32 = 0;
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETKEYBOARDSPEED, 0, &mut speed as *mut u32 as *mut _, 0)
    };
    if ok == 0 { CAPS_REPEAT_WAIT_FALLBACK_MS } else { caps_repeat_wait_for_speed(speed) }
}

#[derive(Clone, Copy)]
struct TargetPress {
    vk: u32,
    last_event: u32,
    swallowed: bool,
    rearm: bool,
}

impl TargetPress {
    fn accepts_press(self, time: u32) -> bool {
        self.rearm || time.wrapping_sub(self.last_event) >= RELEASE_RECOVERY_MS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CapsRepeat {
    Idle,
    Pending { id: usize, deadline: Instant },
    Repeating,
}

impl CapsRepeat {
    fn reset(&mut self, cancel_timer: impl FnOnce(usize)) {
        if let Self::Pending { id, .. } = *self {
            cancel_timer(id);
        }
        *self = Self::Idle;
    }

    fn another_down(
        &mut self,
        wait_ms: u32,
        start_timer: impl FnOnce(u32) -> usize,
        cancel_timer: impl FnOnce(usize),
    ) {
        match *self {
            Self::Idle => {
                let deadline = Instant::now() + Duration::from_millis(u64::from(wait_ms));
                let id = start_timer(wait_ms);
                if id != 0 {
                    *self = Self::Pending { id, deadline };
                }
            }
            Self::Pending { id, .. } => {
                cancel_timer(id);
                *self = Self::Repeating;
            }
            Self::Repeating => {}
        }
    }

    fn expire(&mut self, id: usize, now: Instant) -> bool {
        if !matches!(*self, Self::Pending { id: pending, deadline } if id == pending && now >= deadline) {
            return false;
        }
        *self = Self::Idle;
        true
    }
}

thread_local! {
    static TARGET_PRESS: Cell<Option<TargetPress>> = const { Cell::new(None) };
    static CAPS_REPEAT: Cell<CapsRepeat> = const { Cell::new(CapsRepeat::Idle) };
}

fn cancel_caps_timer(id: usize) {
    unsafe { KillTimer(std::ptr::null_mut(), id) };
}

fn finish_caps_close(id: usize) {
    let mut repeat = CAPS_REPEAT.get();
    if !repeat.expire(id, Instant::now()) {
        return;
    }
    cancel_caps_timer(id);
    CAPS_REPEAT.set(repeat);
    if popup::is_open() && !other_modifier_held() {
        popup::close();
        TARGET_PRESS.with(|state| {
            let mut press = state.get();
            rearm_after_dismissal(&mut press);
            state.set(press);
        });
    }
}

/// Called from the main message loop for thread timers (`WM_TIMER` with no
/// window), which is how the Caps Lock repeat-disambiguation timer arrives.
pub fn handle_timer(id: usize) {
    finish_caps_close(id);
}

/// Installs the keyboard hook for the configured mode on the calling
/// (message-loop) thread. Exactly one of the single-key hook here or
/// `alttab_hook::install` is ever installed.
pub fn install(mode: HotkeyMode) -> HHOOK {
    match mode {
        HotkeyMode::SingleKey { vk, scancode } => install_single_key(vk, scancode),
        HotkeyMode::AltTab => crate::alttab_hook::install(),
    }
}

pub fn uninstall(hook: HHOOK) {
    unsafe {
        UnhookWindowsHookEx(hook);
    }
}

/// Installs the WH_KEYBOARD_LL hook that watches for the configured key and
/// swallows it entirely (never forwarded via CallNextHookEx), so e.g. Caps
/// Lock's native lock-state toggle never fires while this app is running.
///
/// Matches on the raw hardware *scan code* (`scan_code`, e.g. 0x3A for Caps
/// Lock) rather than the layout-translated virtual key (`vk_code`, kept
/// around only for logging/fallback). On JIS-style layouts, the Caps Lock
/// key only translates to VK_CAPITAL when Shift is held -- pressed bare,
/// Windows translates the same physical key to a different VK (the
/// Eisu/alphanumeric toggle), so a vkCode match alone can never see a bare
/// press on those keyboards. The scan code is positional and stays constant
/// regardless of that shift-dependent translation, so it's the only
/// reliable way to identify "this physical key" across layouts.
///
/// The scan code must be passed in rather than derived at runtime via
/// MapVirtualKeyW(vk, MAPVK_VK_TO_VSC): that reverse lookup can fail to
/// resolve VK_CAPITAL at all on JIS-style layouts, since VK_CAPITAL isn't
/// that scan code's primary (unshifted) output there.
fn install_single_key(vk_code: u32, scan_code: u32) -> HHOOK {
    TARGET_VK.store(vk_code, Ordering::SeqCst);
    TARGET_SCANCODE.store(scan_code, Ordering::SeqCst);
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0) }
}

fn is_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// If Ctrl/Alt/Win is held, this is presumably part of some other shortcut
/// and must pass through untouched -- neither triggering the hotkey nor
/// being swallowed.
fn other_modifier_held() -> bool {
    is_down(VK_CONTROL) || is_down(VK_MENU) || is_down(VK_LWIN) || is_down(VK_RWIN)
}

fn rearm_after_dismissal(press: &mut Option<TargetPress>) {
    if let Some(previous) = press
        && previous.swallowed
    {
        // Rearm the popup action while retaining ownership of the key-up.
        previous.rearm = true;
    }
}

fn handle_key(
    press: &mut Option<TargetPress>,
    key: &KBDLLHOOKSTRUCT,
    is_target: bool,
    down: bool,
    on_press: impl FnOnce() -> bool,
) -> bool {
    if !down {
        let matching_release = is_target
            || (key.scanCode == 0 && press.is_some_and(|previous| previous.vk == key.vkCode));
        return matching_release && press.take().is_some_and(|previous| previous.swallowed);
    }
    if !is_target {
        return false;
    }
    if let Some(previous) = press {
        if previous.swallowed && previous.accepts_press(key.time) {
            // Retry the popup action. The key sequence retains its original routing.
            on_press();
            previous.vk = key.vkCode;
        }
        previous.last_event = key.time;
        previous.rearm = false;
        return previous.swallowed;
    }
    let swallowed = on_press();
    *press = Some(TargetPress { vk: key.vkCode, last_event: key.time, swallowed, rearm: false });
    swallowed
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let target_vk = TARGET_VK.load(Ordering::SeqCst);
        let target_scancode = TARGET_SCANCODE.load(Ordering::SeqCst);
        let is_target = if target_scancode != 0 && kb.scanCode != 0 {
            kb.scanCode == target_scancode
        } else {
            kb.vkCode == target_vk
        };
        let down = match wparam as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
            WM_KEYUP | WM_SYSKEYUP => Some(false),
            _ => None,
        };
        if let Some(down) = down {
            let swallow = TARGET_PRESS.with(|state| {
                let mut press = state.get();
                let dismissing = down && kb.vkCode == u32::from(VK_ESCAPE) && popup::is_open();
                if dismissing {
                    rearm_after_dismissal(&mut press);
                }
                let previous = press;
                let caps_lock = target_vk == u32::from(VK_CAPITAL);
                let swallow = handle_key(&mut press, kb, is_target, down, || {
                    if other_modifier_held() {
                        return false;
                    }
                    // Caps Lock closes an open popup; other single keys confirm
                    // the selection (same as the original on_hotkey toggle).
                    if caps_lock && popup::is_open() {
                        popup::close();
                    } else {
                        popup::on_hotkey();
                    }
                    true
                });
                if caps_lock && (is_target || previous.is_some() && press.is_none() || dismissing) {
                    let mut repeat = CAPS_REPEAT.get();
                    if down && is_target && swallow
                        && previous.is_some_and(|old| !old.accepts_press(kb.time))
                    {
                        repeat.another_down(
                            caps_repeat_wait_ms(),
                            |ms| unsafe { SetTimer(std::ptr::null_mut(), 0, ms, None) },
                            cancel_caps_timer,
                        );
                    } else {
                        repeat.reset(cancel_caps_timer);
                    }
                    CAPS_REPEAT.set(repeat);
                }
                state.set(press);
                swallow
            });
            if swallow {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, scan_code: u32, time: u32) -> KBDLLHOOKSTRUCT {
        KBDLLHOOKSTRUCT { vkCode: u32::from(vk), scanCode: scan_code, time, ..Default::default() }
    }

    #[test]
    fn caps_lock_can_reopen_after_escape_even_without_the_previous_release() {
        let mut press = None;
        assert!(handle_key(&mut press, &key(VK_CAPITAL, 0x3a, 1), true, true, || true));
        rearm_after_dismissal(&mut press);
        assert!(!handle_key(&mut press, &key(VK_ESCAPE, 1, 2), false, true, || unreachable!()));
        let mut reopened = false;
        assert!(handle_key(&mut press, &key(VK_CAPITAL, 0x3a, 3), true, true, || {
            reopened = true;
            true
        }));
        assert!(reopened);
    }

    #[test]
    fn escape_leaves_the_release_with_the_original_press() {
        let caps = key(VK_CAPITAL, 0x3a, 1);
        let escape = key(VK_ESCAPE, 1, 2);
        let repeat = key(VK_CAPITAL, 0x3a, 3 + RELEASE_RECOVERY_MS);
        let mut press = None;

        assert!(handle_key(&mut press, &caps, true, true, || true));
        rearm_after_dismissal(&mut press);
        assert!(!handle_key(&mut press, &escape, false, true, || unreachable!()));
        assert!(handle_key(&mut press, &caps, true, false, || unreachable!()));

        assert!(!handle_key(&mut press, &caps, true, true, || false));
        rearm_after_dismissal(&mut press);
        assert!(!handle_key(&mut press, &escape, false, true, || unreachable!()));
        assert!(!handle_key(&mut press, &repeat, true, true, || unreachable!()));
        assert!(!handle_key(&mut press, &repeat, true, false, || unreachable!()));
    }

    #[test]
    fn long_press_dispatches_once_and_release_without_scan_code_rearms_it() {
        let mut press = None;
        let first = key(VK_CAPITAL, 0x3a, 1);
        let repeat = key(VK_CAPITAL, 0x3a, 500);
        let release = key(VK_CAPITAL, 0, 600);
        assert!(handle_key(&mut press, &first, true, true, || true));
        assert!(handle_key(&mut press, &repeat, true, true, || unreachable!()));
        assert!(handle_key(&mut press, &release, false, false, || unreachable!()));
        assert!(press.is_none());
        assert!(handle_key(&mut press, &key(VK_CAPITAL, 0x3a, 700), true, true, || true));
    }

    #[test]
    fn stale_press_retries_the_action_without_changing_key_routing() {
        let mut press = None;
        assert!(handle_key(&mut press, &key(VK_CAPITAL, 0x3a, 1), true, true, || true));
        let next = key(VK_CAPITAL, 0x3a, 1 + RELEASE_RECOVERY_MS);
        let mut retried = false;
        assert!(handle_key(&mut press, &next, true, true, || {
            retried = true;
            false
        }));
        assert!(retried);
        assert!(handle_key(&mut press, &next, true, false, || unreachable!()));
    }

    #[test]
    fn repeat_wait_scales_with_keyboard_speed() {
        assert_eq!(caps_repeat_wait_for_speed(31), CAPS_REPEAT_WAIT_MIN_MS);
        assert_eq!(caps_repeat_wait_for_speed(0), CAPS_REPEAT_WAIT_MAX_MS);
        assert!(caps_repeat_wait_for_speed(15) > caps_repeat_wait_for_speed(25));
    }

    #[test]
    fn a_single_extra_caps_down_can_close_without_a_release() {
        let mut repeat = CapsRepeat::Idle;
        let early = Instant::now();
        repeat.another_down(500, |_| 1, |_| unreachable!());
        let ready = Instant::now() + Duration::from_secs(1);
        assert!(!repeat.expire(1, early));
        assert!(!repeat.expire(2, ready));
        assert!(repeat.expire(1, ready));
        assert!(!repeat.expire(1, ready));
    }

    #[test]
    fn caps_release_and_continuous_repeat_cancel_the_delayed_close() {
        let mut repeat = CapsRepeat::Idle;
        repeat.another_down(500, |_| 1, |_| unreachable!());
        repeat.reset(|id| assert_eq!(id, 1));
        let ready = Instant::now() + Duration::from_secs(1);
        assert!(!repeat.expire(1, ready));
        repeat.another_down(500, |_| 2, |_| unreachable!());
        repeat.another_down(500, |_| unreachable!(), |id| assert_eq!(id, 2));
        repeat.another_down(500, |_| unreachable!(), |_| unreachable!());
        assert!(!repeat.expire(2, ready));
    }
}
