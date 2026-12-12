#![windows_subsystem = "windows"] // no console window for this background utility

mod alttab_hook;
mod config;
mod hook;
mod icons;
mod log;
mod matcher;
mod mru;
mod popup;
mod single_instance;
mod switch;
mod window_list;

use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG, WM_TIMER,
};

fn main() {
    let log_enabled = std::env::args().skip(1).any(|a| a == "-log" || a == "--log");
    log::init(log_enabled);

    let Some(_mutex) = single_instance::acquire_or_show_error() else {
        return;
    };

    let cfg = config::load();

    matcher::set_cache_size(cfg.regex_cache_size);
    if cfg.prewarm {
        matcher::prewarm_in_background();
    }

    // Exactly one of these installs, never both -- see config::HotkeyMode
    // and docs/alt-tab-hotkey.md. Installed on this thread so the hook's
    // callbacks can drive the popup, which is thread-local.
    let hook_handle = hook::install(cfg.hotkey_mode);
    if hook_handle.is_null() {
        let message = format!(
            "Unable to install the keyboard hook: {}",
            std::io::Error::last_os_error()
        );
        log::log(&message);
        show_startup_error(&message);
        return;
    }

    let mru_hook = mru::install();
    if mru_hook.is_null() {
        log::log("mru::install returned null -- MRU tracking hook did not install");
    }
    mru::seed_current_foreground();

    popup::set_auto_switch_delay(cfg.auto_switch_ms);
    if !popup::init(cfg.include_tool_windows) {
        show_startup_error("Unable to create the window switcher.");
        mru::uninstall(mru_hook);
        hook::uninstall(hook_handle);
        return;
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        // Thread timers carry no window; the Caps Lock repeat timer is one.
        // DispatchMessage would drop them, so route them to the hook.
        if msg.message == WM_TIMER && msg.hwnd.is_null() {
            hook::handle_timer(msg.wParam);
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    mru::uninstall(mru_hook);
    hook::uninstall(hook_handle);
}

fn show_startup_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let caption: Vec<u16> = "wappsw".encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR) };
}
