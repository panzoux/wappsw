use std::thread::sleep;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsZoomed,
    SetForegroundWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE,
    SW_RESTORE,
};

const MAX_ATTEMPTS: u32 = 5;

/// Restores `hwnd` if minimized and brings it to the foreground.
pub fn switch_to(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            crate::log::log(&format!("switch::switch_to: target={:?} was minimized -- restoring", hwnd));
            ShowWindow(hwnd, SW_RESTORE);
        }
    }
    let ok = force_foreground(hwnd);
    crate::log::log(&format!("switch::switch_to: target={:?} force_foreground -> {}", hwnd, ok));
}

/// Moves `hwnd` onto `monitor`, centred in its work area, then brings it to
/// the foreground. This is the `Ctrl+Enter` rescue for a window that sits
/// entirely outside every display (`TaskWindow::offscreen`), and works just as
/// well as a plain "pull that window over to this screen" on a window that is
/// perfectly visible already.
///
/// Order matters at both ends. A minimized or maximized window is restored
/// first, because `SetWindowPos` on one either does nothing useful or is
/// remembered only as the restored rectangle; a window that *was* maximized is
/// re-maximized afterwards, which maximizes it onto whichever monitor it now
/// sits on rather than the one it came from. `force_foreground` runs last, for
/// the same reason `popup::confirm_selection` switches before hiding: the
/// popup still owns the foreground at this point, which is what lets
/// `SetForegroundWindow` succeed.
pub fn move_to_monitor(hwnd: HWND, monitor: HMONITOR) {
    let Some(work) = monitor_work_area(monitor) else {
        crate::log::log(&format!(
            "switch::move_to_monitor: GetMonitorInfoW failed for {:?} -- switching without moving",
            monitor
        ));
        switch_to(hwnd);
        return;
    };

    let was_maximized = unsafe { IsZoomed(hwnd) } != 0;
    if was_maximized || unsafe { IsIconic(hwnd) } != 0 {
        unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }

    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        crate::log::log(&format!(
            "switch::move_to_monitor: GetWindowRect failed for {:?} -- switching without moving",
            hwnd
        ));
        switch_to(hwnd);
        return;
    }

    let target = centered_in(work, rect);
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    } != 0;
    crate::log::log(&format!(
        "switch::move_to_monitor: target={:?} ({},{},{},{}) -> ({},{},{},{}) SetWindowPos ok={} was_maximized={}",
        hwnd,
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
        target.left,
        target.top,
        target.right,
        target.bottom,
        moved,
        was_maximized
    ));

    if was_maximized {
        unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
    }

    let ok = force_foreground(hwnd);
    crate::log::log(&format!(
        "switch::move_to_monitor: target={:?} force_foreground -> {}",
        hwnd, ok
    ));
}

fn monitor_work_area(monitor: HMONITOR) -> Option<RECT> {
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    Some(info.rcWork)
}

/// Centres `window`'s size inside `work`, shrinking it to fit when it is
/// larger than the target work area -- a window rescued from a 2560x1440
/// monitor onto a 1366x768 laptop panel has to come back smaller or its title
/// bar lands off-screen again. Pure arithmetic, kept separate from the Win32
/// calls above so the clamping is unit-testable.
pub fn centered_in(work: RECT, window: RECT) -> RECT {
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let w = (window.right - window.left).clamp(1, work_w);
    let h = (window.bottom - window.top).clamp(1, work_h);
    let left = work.left + (work_w - w) / 2;
    let top = work.top + (work_h - h) / 2;
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Makes `hwnd` the foreground window, retrying with AttachThreadInput.
///
/// A single plain `SetForegroundWindow` call is unreliable in practice --
/// verified via debug logging, it can get rejected even when the exemption
/// rules documented by Microsoft appear to apply (e.g. the calling process
/// currently owns the foreground window). Attaching this thread's input
/// state to the current foreground thread and retrying a few times clears
/// it up immediately in testing.
pub fn force_foreground(hwnd: HWND) -> bool {
    unsafe {
        for attempt in 0..MAX_ATTEMPTS {
            let fg = GetForegroundWindow();
            if fg == hwnd {
                return true;
            }
            let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let current_thread = GetCurrentThreadId();
            let attached = fg_thread != 0
                && fg_thread != current_thread
                && AttachThreadInput(current_thread, fg_thread, 1) != 0;

            let ok = SetForegroundWindow(hwnd);

            if attached {
                AttachThreadInput(current_thread, fg_thread, 0);
            }

            crate::log::log(&format!(
                "switch::force_foreground: attempt {}/{} target={:?} prior_fg={:?} attached={} ok={}",
                attempt + 1,
                MAX_ATTEMPTS,
                hwnd,
                fg,
                attached,
                ok != 0,
            ));

            if ok != 0 {
                return true;
            }
            if attempt + 1 < MAX_ATTEMPTS {
                sleep(Duration::from_millis(10));
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::centered_in;
    use windows_sys::Win32::Foundation::RECT;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    fn tuple(r: RECT) -> (i32, i32, i32, i32) {
        (r.left, r.top, r.right, r.bottom)
    }

    #[test]
    fn centres_a_window_that_fits() {
        let got = centered_in(rect(0, 0, 1920, 1040), rect(0, 0, 800, 600));
        assert_eq!(tuple(got), (560, 220, 1360, 820));
    }

    #[test]
    fn keeps_the_window_size_when_it_fits() {
        let got = centered_in(rect(0, 0, 1920, 1040), rect(9000, -4000, 9640, -3520));
        assert_eq!(got.right - got.left, 640);
        assert_eq!(got.bottom - got.top, 480);
    }

    #[test]
    fn offsets_by_the_work_areas_origin() {
        // Second monitor to the right of the primary, taskbar 40px tall.
        let got = centered_in(rect(1920, 0, 3840, 1040), rect(0, 0, 920, 40));
        assert_eq!(tuple(got), (2420, 500, 3340, 540));
    }

    #[test]
    fn shrinks_a_window_larger_than_the_target_monitor() {
        let got = centered_in(rect(0, 0, 1366, 728), rect(0, 0, 2560, 1440));
        assert_eq!(tuple(got), (0, 0, 1366, 728));
    }

    #[test]
    fn shrinks_only_the_axis_that_overflows() {
        let got = centered_in(rect(0, 0, 1366, 728), rect(0, 0, 800, 1440));
        assert_eq!(tuple(got), (283, 0, 1083, 728));
    }

    #[test]
    fn survives_a_degenerate_window_rect() {
        let got = centered_in(rect(0, 0, 1920, 1040), rect(50, 50, 50, 50));
        assert_eq!(got.right - got.left, 1);
        assert_eq!(got.bottom - got.top, 1);
    }

    #[test]
    fn survives_a_degenerate_work_area() {
        let got = centered_in(rect(0, 0, 0, 0), rect(0, 0, 800, 600));
        assert_eq!(tuple(got), (0, 0, 1, 1));
    }
}
