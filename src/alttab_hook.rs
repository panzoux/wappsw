use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_F12, VK_MENU, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, HHOOK, KBDLLHOOKSTRUCT, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_SYSKEYDOWN,
};

use crate::popup;

/// Toggled by Ctrl+Shift+F12: while set, every event is passed straight to
/// `CallNextHookEx`, so the native Alt+Tab works again. Not persisted --
/// restarting always comes back up with interception on.
static DISABLED: AtomicBool = AtomicBool::new(false);

/// Installs the WH_KEYBOARD_LL hook that replaces the native Alt+Tab
/// switcher with wappsw's own popup, for `hotkey=AltTab`. Mutually
/// exclusive with hook.rs's single-key hook -- main.rs installs exactly one
/// of the two, so this never runs alongside e.g. CapsLock. See
/// docs/alt-tab-hotkey.md for the full design and the state machine below.
///
/// Unlike hook.rs, this doesn't claim a fixed key: it watches Tab together
/// with Alt's current state, so a bare Alt press/release (e.g. to focus a
/// menu bar) is left completely untouched, and only a genuine Alt+Tab or
/// Shift+Alt+Tab is ever swallowed.
///
/// **Alt is not the commit signal.** `Alt+Tab` here means no more than
/// "open the popup", exactly as `CapsLock` does in single-key mode;
/// releasing Alt does nothing at all, and the popup stays up so it can be
/// typed into (migemo filtering is the whole point of the app). Committing
/// is `Enter` or `Tab`, cancelling is `Esc` -- both handled by `popup.rs`'s
/// `edit_subclass_proc`, not here. The earlier hold-to-browse,
/// release-to-commit clone of the native switcher needed an `Alt+Q` escape
/// hatch to reach filtering at all, which was awkward enough in practice to
/// be worth dropping the clone for; with it went the `DETACHED` flag and
/// the synthetic-input dance that a committing Alt-up required.
pub fn install() -> HHOOK {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0) }
}

fn is_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn is_keydown(msg: u32) -> bool {
    msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let msg = wparam as u32;
        let vk = kb.vkCode;

        // Emergency disable/re-enable toggle: Ctrl+Shift+F12. Checked
        // before the DISABLED short-circuit below (and before every other
        // arm) so it keeps working both mid-session and while disabled --
        // otherwise there would be no way back on short of restarting.
        if vk == VK_F12 as u32 && is_keydown(msg) && is_down(VK_CONTROL) && is_down(VK_SHIFT) {
            let now_disabled = !DISABLED.load(Ordering::SeqCst);
            if now_disabled && popup::is_open() {
                popup::alttab_cancel();
            }
            DISABLED.store(now_disabled, Ordering::SeqCst);
            crate::log::log(&format!(
                "alttab_hook: Ctrl+Shift+F12 -- {}",
                if now_disabled { "disabled" } else { "re-enabled" }
            ));
            return 1;
        }

        if DISABLED.load(Ordering::SeqCst) {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        if vk == VK_TAB as u32 {
            if is_down(VK_MENU) {
                if is_keydown(msg) {
                    if popup::is_open() {
                        let reverse = is_down(VK_SHIFT);
                        crate::log::log(&format!(
                            "alttab_hook: Alt+Tab while open -- {}",
                            if reverse { "previous" } else { "next" }
                        ));
                        popup::alttab_advance(if reverse { -1 } else { 1 });
                    } else {
                        crate::log::log("alttab_hook: Alt+Tab -- opening");
                        popup::alttab_open();
                    }
                }
                // Swallow both down and up -- Tab must never reach anything
                // else while Alt is held, or focus would move in whatever
                // window is behind the popup.
                return 1;
            }
            // Alt not held: not ours. A bare Tab with the popup open reaches
            // the popup like any other key and is handled there (it
            // confirms the selection); a bare Tab with the popup closed is
            // somebody else's Tab and must stay untouched.
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        // Alt itself -- down or up, left or right -- is deliberately not
        // handled at all. It is never swallowed and never triggers anything,
        // so a bare Alt tap keeps focusing menu bars as usual, and no
        // synthetic input is needed to undo a swallowed Alt-up. See the
        // "Alt getting stuck" section of docs/alt-tab-hotkey.md for what the
        // committing version of this used to have to do.

        if vk == VK_ESCAPE as u32 && popup::is_open() {
            if is_keydown(msg) {
                crate::log::log("alttab_hook: Esc -- cancelling");
                popup::alttab_cancel();
            }
            // Swallow down and up. Esc is intercepted here, ahead of the
            // popup's own Esc handling, because Alt may still be physically
            // held -- in which case Esc arrives as WM_SYSKEYDOWN and
            // Alt+Esc is a shell shortcut of its own.
            return 1;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}
