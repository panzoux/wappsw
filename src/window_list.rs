use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    MonitorFromRect, MonitorFromWindow, MONITOR_DEFAULTTONULL,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW, GetLastActivePopup, GetWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, GA_ROOTOWNER, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, WINDOWPLACEMENT,
    WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const APPLICATION_FRAME_HOST: &str = "ApplicationFrameHost.exe";
const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";

#[derive(Debug, Clone)]
pub struct TaskWindow {
    pub hwnd: HWND,
    pub title: String,
    pub exe_path: String, // used for the exe-icon fallback added in stage 6
    pub friendly_name: String,
    pub minimized: bool,
    /// The window's rectangle intersects no connected display at all, so it
    /// cannot be seen or reached with the mouse -- typically a window left at
    /// the coordinates of a monitor that has since been disconnected, or one
    /// an app restored from a saved position recorded on a different layout.
    /// `Ctrl+Enter` in the popup brings it back; see `switch::move_to_monitor`.
    pub offscreen: bool,
}

/// Enumerate the current virtual desktop's Alt-Tab-eligible top-level windows,
/// excluding `exclude`, resolving each one's owning process and friendly app name.
pub fn enumerate_task_windows(exclude: HWND, include_tool_windows: bool) -> Vec<TaskWindow> {
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect_hwnd_proc), &mut hwnds as *mut _ as LPARAM);
    }

    let mut out = Vec::new();
    for hwnd in hwnds {
        if hwnd == exclude {
            continue;
        }
        if !passes_alt_tab_filter(hwnd)
            && !(include_tool_windows && is_titled_tool_window(hwnd, &get_window_text(hwnd)))
        {
            continue;
        }
        if is_cloaked(hwnd) {
            continue;
        }

        let title = get_window_text(hwnd);
        let Some((_, mut exe_path)) = resolve_process(hwnd) else {
            continue;
        };

        // Only special-case the literal legacy-UWP host process; everything else
        // (including Windows Terminal) resolves directly with no guessing.
        if exe_path_file_name(&exe_path).eq_ignore_ascii_case(APPLICATION_FRAME_HOST) {
            if let Some(real_path) = resolve_core_window_process(hwnd) {
                exe_path = real_path;
            }
        }

        let friendly_name = friendly_app_name(&exe_path);
        let minimized = unsafe { IsIconic(hwnd) } != 0;
        let offscreen = is_offscreen(hwnd, minimized);
        if offscreen {
            crate::log::log(&format!(
                "window_list: {:?} is off-screen (no display intersects it): {:?}",
                hwnd, title
            ));
        }

        out.push(TaskWindow {
            hwnd,
            title,
            exe_path,
            friendly_name,
            minimized,
            offscreen,
        });
    }
    out
}

unsafe extern "system" fn collect_hwnd_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    let hwnds = unsafe { &mut *(lparam as *mut Vec<HWND>) };
    hwnds.push(hwnd);
    1
}

/// Raymond Chen's Alt-Tab representative-window check
/// (devblogs.microsoft.com/oldnewthing/20071008-00), layered with the
/// WS_EX_APPWINDOW / WS_EX_TOOLWINDOW override rules.
fn passes_alt_tab_filter(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return false;
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let is_tool = ex_style & WS_EX_TOOLWINDOW != 0;
        let is_appwindow = ex_style & WS_EX_APPWINDOW != 0;
        let owner = GetWindow(hwnd, GW_OWNER);

        if !is_appwindow {
            if is_tool {
                return false;
            }
            if !owner.is_null() {
                return false;
            }
        }

        let mut hwnd_walk: HWND = null_mut();
        let mut hwnd_try = GetAncestor(hwnd, GA_ROOTOWNER);
        loop {
            if hwnd_try == hwnd_walk {
                break;
            }
            hwnd_walk = hwnd_try;
            hwnd_try = GetLastActivePopup(hwnd_walk);
            if IsWindowVisible(hwnd_try) != 0 {
                break;
            }
        }
        hwnd_walk == hwnd
    }
}

/// A titled tool window (floating palette, utility panel) that the Alt-Tab
/// filter rejects but that `includeToolWindows` opts back in. Requires a
/// visible caption or topmost style so untitled helper windows stay out.
fn is_titled_tool_window(hwnd: HWND, title: &str) -> bool {
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let has_owner = !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null();
    if title.trim().is_empty() || ex_style & WS_EX_NOACTIVATE != 0
        || (ex_style & WS_EX_TOOLWINDOW == 0 && !has_owner)
    {
        return false;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_CAPTION == WS_CAPTION || ex_style & WS_EX_TOPMOST != 0
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

/// Whether `hwnd` lies entirely outside every connected display.
///
/// `MONITOR_DEFAULTTONULL` makes `MonitorFromWindow` return null for exactly
/// that case -- the window rect intersects no monitor -- so the test needs no
/// rectangle arithmetic of our own. That matters here: wappsw is deliberately
/// DPI-unaware (roadmap D1), so window and monitor rectangles it reads back on
/// a mixed-scaling multi-monitor setup are virtualized and not safely
/// comparable. Letting the OS answer the question sidesteps that entirely.
/// Partly-off-screen windows are deliberately *not* flagged: they are still
/// visible and reachable, and distinguishing them would need exactly the
/// rect math this avoids.
///
/// Minimized windows get a second opinion. `MonitorFromWindow` is documented
/// to use a minimized window's restored position rather than its parked
/// (-32000, -32000) rect, but relying on that alone would turn every
/// minimized window into a false `[off]` on any build where it does not hold,
/// so a null result is re-checked against `GetWindowPlacement`'s
/// `rcNormalPosition` before it is believed.
fn is_offscreen(hwnd: HWND, minimized: bool) -> bool {
    if !unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) }.is_null() {
        return false;
    }
    if minimized {
        let mut placement: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
        placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } != 0 {
            return unsafe {
                MonitorFromRect(&placement.rcNormalPosition, MONITOR_DEFAULTTONULL)
            }
            .is_null();
        }
    }
    true
}

fn get_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Resolves the process id and full exe path that owns `hwnd`.
fn resolve_process(hwnd: HWND) -> Option<(u32, String)> {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return None;
    }
    exe_path_for_pid(pid).map(|path| (pid, path))
}

fn exe_path_for_pid(pid: u32) -> Option<String> {
    let handle: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

fn exe_path_file_name(exe_path: &str) -> &str {
    exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path)
}

/// Legacy UWP apps are hosted inside ApplicationFrameHost.exe; the real app's
/// process owns a `Windows.UI.Core.CoreWindow` child of the frame window.
fn resolve_core_window_process(frame_hwnd: HWND) -> Option<String> {
    let mut found: HWND = null_mut();
    unsafe {
        EnumChildWindows(
            frame_hwnd,
            Some(find_core_window_proc),
            &mut found as *mut _ as LPARAM,
        );
    }
    if found.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(found, &mut pid) };
    if pid == 0 {
        return None;
    }
    exe_path_for_pid(pid)
}

unsafe extern "system" fn find_core_window_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    if get_class_name(hwnd) == CORE_WINDOW_CLASS {
        let out = unsafe { &mut *(lparam as *mut HWND) };
        *out = hwnd;
        return 0; // stop enumeration, found it
    }
    1
}

/// The exe's own filename (e.g. "chrome.exe") rather than a resource-derived
/// display name (e.g. FileDescription): the window title usually already
/// carries the human-readable app name, so pairing it with the module's
/// literal filename is a more predictable, always-present secondary label
/// than a version resource that not every exe even has.
fn friendly_app_name(exe_path: &str) -> String {
    exe_path_file_name(exe_path).to_string()
}
