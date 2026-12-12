use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromWindow, SelectObject,
    SetBkMode, SetTextColor, TextOutW, HBRUSH, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT, WHITE_BRUSH,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::Ime::ImmAssociateContext;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_MENU, VK_Q,
    VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DrawIconEx, GetClientRect,
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, KillTimer,
    PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, EN_CHANGE, GWLP_WNDPROC, HWND_TOPMOST,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOW, WA_INACTIVE, WINDOW_LONG_PTR_INDEX, WM_ACTIVATE, WM_CHAR,
    WM_COMMAND, WM_DESTROY, WM_KEYDOWN, WM_PAINT, WM_TIMER, WNDCLASSW, WNDPROC, WS_BORDER,
    WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::icons::{self, ResolvedIcon};
use crate::matcher;
use crate::mru;
use crate::switch;
use crate::window_list::{self, TaskWindow};

/// On 32-bit targets `windows-sys` aliases `SetWindowLongPtrW` to
/// `SetWindowLongW`, which takes and returns `i32` rather than `isize`.
/// Wrap both behind one pointer-sized signature.
#[cfg(target_pointer_width = "64")]
unsafe fn set_window_long_ptr(hwnd: HWND, index: WINDOW_LONG_PTR_INDEX, value: isize) -> isize {
    unsafe { SetWindowLongPtrW(hwnd, index, value) }
}

#[cfg(target_pointer_width = "32")]
unsafe fn set_window_long_ptr(hwnd: HWND, index: WINDOW_LONG_PTR_INDEX, value: isize) -> isize {
    unsafe { SetWindowLongPtrW(hwnd, index, value as i32) as isize }
}

const CLASS_NAME: &str = "wappsw_popup";
const EDIT_CLASS_NAME: &str = "EDIT";
const POPUP_WIDTH: i32 = 640;
const POPUP_HEIGHT: i32 = 480;
const EDIT_HEIGHT: i32 = 28;
const EDIT_MARGIN: i32 = 8;
const LIST_TOP: i32 = EDIT_MARGIN * 2 + EDIT_HEIGHT;
const ROW_HEIGHT: i32 = 40;
const ROW_PADDING_X: i32 = 8;
const ICON_SIZE: i32 = 32;
const TEXT_START_X: i32 = ROW_PADDING_X + ICON_SIZE + 8;
const ES_AUTOHSCROLL: u32 = 0x0080;
const VISIBLE_ROWS: usize = ((POPUP_HEIGHT - LIST_TOP) / ROW_HEIGHT) as usize;

static POPUP_HWND: AtomicIsize = AtomicIsize::new(0);
static EDIT_HWND: AtomicIsize = AtomicIsize::new(0);
static ORIGINAL_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);

/// Sentinel for "disabled" -- realistically never a configured delay.
const AUTO_SWITCH_DISABLED: u32 = u32::MAX;
static AUTO_SWITCH_MS: AtomicU32 = AtomicU32::new(AUTO_SWITCH_DISABLED);
const AUTO_SWITCH_TIMER_ID: usize = 1;

/// Sets the auto-switch delay from config. Must be called before `open()`
/// can be reached (i.e. before the hotkey is live). `None` leaves the
/// feature disabled: a unique match then never switches on its own.
pub fn set_auto_switch_delay(ms: Option<u32>) {
    AUTO_SWITCH_MS.store(ms.unwrap_or(AUTO_SWITCH_DISABLED), Ordering::SeqCst);
}

/// Called whenever the displayed list changes size: (re)starts the
/// auto-switch timer while it sits at exactly one match, cancels it
/// otherwise. A fresh keystroke while already at one match restarts the
/// timer, so the list must go genuinely untouched for the full delay.
///
/// Also skipped entirely while Alt is physically held. This matters even
/// outside `hotkey=AltTab`: committing on a timer while Alt is down
/// conflicts with any hold-to-browse interaction. It's also what makes
/// Alt+Tab sessions safe from it without their own bookkeeping -- `open()`
/// clears the query text via `SetWindowTextW`, which fires an `EN_CHANGE`
/// delivered *asynchronously* through the message queue, so a one-shot
/// `KillTimer` called right after `open()` returns can be undone moments
/// later when that queued notification reaches `refilter` and re-arms it.
/// Checking Alt's state here instead, at the point of arming, closes that
/// gap regardless of which caller triggered it.
fn alt_held() -> bool {
    unsafe { (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0 }
}

fn update_auto_switch_timer(h: HWND, displayed_len: usize) {
    let ms = AUTO_SWITCH_MS.load(Ordering::SeqCst);
    if ms != AUTO_SWITCH_DISABLED && displayed_len == 1 && !alt_held() {
        let ok = unsafe { SetTimer(h, AUTO_SWITCH_TIMER_ID, ms, None) } != 0;
        crate::log::log(&format!(
            "auto-switch: 1 match, switching in {} ms{}",
            ms,
            if ok { "" } else { " -- SetTimer FAILED" }
        ));
    } else {
        if displayed_len == 1 {
            crate::log::log(&format!(
                "auto-switch: 1 match, but {}",
                if alt_held() { "Alt is held" } else { "autoswitch is off" }
            ));
        }
        unsafe {
            KillTimer(h, AUTO_SWITCH_TIMER_ID);
        }
    }
}

struct PopupState {
    items: Vec<TaskWindow>,
    /// Parallel to `items`; resolved once per open() and kept alive for the
    /// popup's lifetime so paint() doesn't re-resolve icons on every redraw.
    icons: Vec<Option<ResolvedIcon>>,
    /// Indices into `items` currently displayed. On a query that matches
    /// nothing, this is deliberately left unchanged (the last list that had
    /// matches stays on screen) rather than cleared or reset to the full list.
    displayed: Vec<usize>,
    selected: usize,
    /// Index into `displayed` of the first row currently drawn. Adjusted
    /// (not reset) whenever `selected` moves outside the visible window, so
    /// the highlighted row is never scrolled off-screen.
    scroll_offset: usize,
}

/// Keeps `selected` within the visible window, scrolling the minimum
/// amount needed rather than re-centering.
fn clamp_scroll(s: &mut PopupState) {
    if VISIBLE_ROWS == 0 {
        return;
    }
    if s.selected < s.scroll_offset {
        s.scroll_offset = s.selected;
    } else if s.selected >= s.scroll_offset + VISIBLE_ROWS {
        s.scroll_offset = s.selected + 1 - VISIBLE_ROWS;
    }
}

thread_local! {
    static STATE: RefCell<PopupState> = RefCell::new(PopupState { items: Vec::new(), icons: Vec::new(), displayed: Vec::new(), selected: 0, scroll_offset: 0 });
}

/// The text of one list row. Tags come before the title so they line up down
/// the left edge of the list and stay readable when titles are long enough to
/// run off the right of the popup: `[min]` for a minimized window (restored on
/// switch), `[off]` for one that lies entirely outside every display
/// (`TaskWindow::offscreen`) and therefore needs `Ctrl+Enter` to be of any use,
/// since plain `Enter` would switch to a window that cannot be seen. A window
/// can legitimately be both.
///
/// Pure, so the tag combinations are unit-testable without a window list.
fn row_label(title: &str, friendly_name: &str, minimized: bool, offscreen: bool) -> String {
    let mut label = String::new();
    if minimized {
        label.push_str("[min] ");
    }
    if offscreen {
        label.push_str("[off] ");
    }
    if title.trim().is_empty() {
        label.push_str(friendly_name);
    } else {
        label.push_str(title);
        label.push_str("  \u{2014}  ");
        label.push_str(friendly_name);
    }
    label
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn hwnd() -> HWND {
    POPUP_HWND.load(Ordering::SeqCst) as HWND
}

fn edit_hwnd() -> HWND {
    EDIT_HWND.load(Ordering::SeqCst) as HWND
}

/// Registers the popup window class, creates the (hidden) popup window and
/// its query edit control. Must be called once from the thread that will
/// run the message loop.
pub fn init(include_tool_windows: bool) -> bool {
    INCLUDE_TOOL_WINDOWS.store(include_tool_windows, Ordering::SeqCst);
    let class_name = to_wide(CLASS_NAME);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: unsafe { GetStockObject(WHITE_BRUSH) } as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW, // topmost, and excluded from taskbar/Alt-Tab
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            POPUP_WIDTH,
            POPUP_HEIGHT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return false;
    }
    POPUP_HWND.store(hwnd as isize, Ordering::SeqCst);

    let edit_class = to_wide(EDIT_CLASS_NAME);
    let edit = unsafe {
        CreateWindowExW(
            0,
            edit_class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL,
            EDIT_MARGIN,
            EDIT_MARGIN,
            POPUP_WIDTH - EDIT_MARGIN * 2,
            EDIT_HEIGHT,
            hwnd,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    EDIT_HWND.store(edit as isize, Ordering::SeqCst);

    // Raw ASCII keystrokes must reach the migemo matcher undistorted -- the
    // system IME must never compose them.
    unsafe {
        ImmAssociateContext(edit, std::ptr::null_mut());
    }

    let old_proc =
        unsafe { set_window_long_ptr(edit, GWLP_WNDPROC, edit_subclass_proc as *const () as isize) };
    ORIGINAL_EDIT_PROC.store(old_proc, Ordering::SeqCst);
    true
}

/// Set once from `init`: whether titled tool windows (e.g. floating palettes)
/// are listed alongside normal Alt-Tab windows. See config `includeToolWindows`.
static INCLUDE_TOOL_WINDOWS: AtomicBool = AtomicBool::new(true);

/// Hides the popup if it is open. Used by the single-key hook when the
/// configured key (Caps Lock) is pressed again while the popup is up.
pub(crate) fn close() {
    hide();
}

/// Called from the low-level keyboard hook when the configured hotkey fires.
/// If the popup is hidden, snapshot the window list and show it; if it's
/// already open, treat this exactly like Enter (confirm current selection).
pub fn on_hotkey() {
    let h = hwnd();
    if h.is_null() {
        crate::log::log("popup::on_hotkey: popup HWND is null, ignoring");
        return;
    }
    if unsafe { IsWindowVisible(h) } != 0 {
        crate::log::log("popup::on_hotkey: already visible -> confirm_selection()");
        confirm_selection();
    } else {
        crate::log::log("popup::on_hotkey: hidden -> open()");
        open(h);
    }
}

/// The following three are `alttab_hook`'s equivalent of `on_hotkey()`: the
/// same actions (`open`/`move_selection`/`hide`), but invoked individually
/// rather than toggled by a single repeated key, because `Alt+Tab` has to
/// both open the popup and, once it is open, move the selection -- one key
/// doing two jobs depending on state. Committing is *not* among them: it
/// happens through `Enter`/`Tab` in `edit_subclass_proc` like every other
/// hotkey mode, so the hook never needs to reach it. See
/// docs/alt-tab-hotkey.md.
pub(crate) fn alttab_open() {
    let h = hwnd();
    if h.is_null() {
        crate::log::log("popup::alttab_open: popup HWND is null, ignoring");
        return;
    }
    // update_auto_switch_timer (called inside open()) already refuses to
    // arm while Alt is held, so no extra bookkeeping is needed here.
    open(h);
}

pub(crate) fn alttab_advance(delta: i32) {
    move_selection(delta);
}

pub(crate) fn alttab_cancel() {
    hide();
}

/// The single source of truth `alttab_hook` checks instead of tracking its
/// own "session active" flag -- the popup can close via paths that never go
/// through the Alt+Tab hook at all (Enter in the edit control, the
/// auto-switch timer, WM_ACTIVATE losing focus), and an independent flag
/// desynced from all of those. See docs/alt-tab-hotkey.md.
pub(crate) fn is_open() -> bool {
    unsafe { IsWindowVisible(hwnd()) != 0 }
}

// The current window sits at index 0 (most-recently-foregrounded); default
// the highlight to index 1 (the previous window) so an immediate Enter --
// or a second hotkey tap -- swaps straight back to it. Repeated taps then
// toggle between the last two windows. Applies both on initial open and
// whenever the query is cleared back to empty.
fn default_selected(items_len: usize) -> usize {
    if items_len > 1 {
        1
    } else {
        0
    }
}

fn open(h: HWND) {
    let include_tool_windows = INCLUDE_TOOL_WINDOWS.load(Ordering::SeqCst);
    let items = mru::order_by_mru(window_list::enumerate_task_windows(h, include_tool_windows));
    let displayed: Vec<usize> = (0..items.len()).collect();
    let displayed_len = displayed.len();
    let selected = default_selected(items.len());
    let icon_handles: Vec<Option<ResolvedIcon>> = items
        .iter()
        .map(|w| icons::resolve(w.hwnd, &w.exe_path))
        .collect();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.items = items;
        s.icons = icon_handles; // old Vec drops here, freeing any owned icons
        s.displayed = displayed;
        s.selected = selected;
        s.scroll_offset = 0;
        clamp_scroll(&mut s);
    });
    update_auto_switch_timer(h, displayed_len);

    let empty = to_wide("");
    unsafe {
        SetWindowTextW(edit_hwnd(), empty.as_ptr());
    }

    position_on_foreground_monitor(h);
    unsafe {
        ShowWindow(h, SW_SHOW);
    }
    let foregrounded = switch::force_foreground(h);
    unsafe {
        SetFocus(edit_hwnd());
    }
    crate::log::log(&format!(
        "popup::open: popup={:?} force_foreground -> {}, now foreground={:?}",
        h,
        foregrounded,
        unsafe { GetForegroundWindow() },
    ));
}

fn hide() {
    unsafe {
        KillTimer(hwnd(), AUTO_SWITCH_TIMER_ID);
        ShowWindow(hwnd(), SW_HIDE);
    }
}

fn refilter() {
    let h = hwnd();
    let query_text = read_edit_text();
    // Compiled once and shared by every row: the query is the same for all
    // of them, and generating its migemo pattern is the expensive part.
    let query = matcher::compile(&query_text);
    let displayed_len = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if query_text.trim().is_empty() {
            s.displayed = (0..s.items.len()).collect();
            s.selected = default_selected(s.items.len());
            s.scroll_offset = 0;
            clamp_scroll(&mut s);
            return s.displayed.len();
        }
        let new_displayed: Vec<usize> = s
            .items
            .iter()
            .enumerate()
            .filter(|(_, w)| query.matches(w))
            .map(|(i, _)| i)
            .collect();
        // Zero matches: deliberately keep whatever was displayed before.
        if !new_displayed.is_empty() {
            s.displayed = new_displayed;
            s.selected = 0;
            s.scroll_offset = 0;
            clamp_scroll(&mut s);
        }
        s.displayed.len()
    });
    update_auto_switch_timer(h, displayed_len);
    unsafe {
        InvalidateRect(h, std::ptr::null(), 0);
    }
}

fn read_edit_text() -> String {
    let e = edit_hwnd();
    let len = unsafe { GetWindowTextLengthW(e) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(e, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
}

fn move_selection(delta: i32) {
    let h = hwnd();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.displayed.is_empty() {
            return;
        }
        let len = s.displayed.len() as i32;
        let cur = s.selected as i32;
        s.selected = ((cur + delta).rem_euclid(len)) as usize;
        clamp_scroll(&mut s);
    });
    unsafe {
        InvalidateRect(h, std::ptr::null(), 0);
    }
}

fn confirm_selection() {
    let target = STATE.with(|s| {
        let s = s.borrow();
        s.displayed.get(s.selected).and_then(|&i| s.items.get(i)).map(|w| w.hwnd)
    });
    // Switch *before* hiding: the popup must still hold the foreground when
    // SetForegroundWindow(target) is called, or Windows' foreground-lock
    // restriction can reject the call once something else has reclaimed it.
    crate::log::log(&format!(
        "popup::confirm_selection: popup={:?} target={:?} current foreground={:?}",
        hwnd(),
        target,
        unsafe { GetForegroundWindow() },
    ));
    if let Some(target) = target {
        switch::switch_to(target);
    }
    hide();
}

/// `Ctrl+Enter`: move the selected window onto the monitor the popup is
/// showing on, centred, and then switch to it. The rescue for an `[off]` row,
/// and a plain "bring that window over here" for any other row.
///
/// The target monitor is read from the popup's own window rather than from the
/// foreground window, because by this point the popup *is* the foreground
/// window; `position_on_foreground_monitor` already placed it on the monitor
/// the user was working on when they opened it, so the popup is the more
/// direct answer to "here".
fn rescue_selection() {
    let target = STATE.with(|s| {
        let s = s.borrow();
        s.displayed.get(s.selected).and_then(|&i| s.items.get(i)).map(|w| w.hwnd)
    });
    let h = hwnd();
    let monitor: HMONITOR = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    crate::log::log(&format!(
        "popup::rescue_selection: popup={:?} target={:?} monitor={:?}",
        h, target, monitor
    ));
    // Move and switch before hiding, same foreground-lock reasoning as
    // confirm_selection above.
    if let Some(target) = target {
        switch::move_to_monitor(target, monitor);
    }
    hide();
}

fn position_on_foreground_monitor(h: HWND) {
    let fg = unsafe { GetForegroundWindow() };
    let monitor = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    let rect = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        info.rcMonitor
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
    };

    let mon_w = rect.right - rect.left;
    let mon_h = rect.bottom - rect.top;
    let x = rect.left + (mon_w - POPUP_WIDTH) / 2;
    let y = rect.top + (mon_h - POPUP_HEIGHT) / 2;

    unsafe {
        SetWindowPos(h, HWND_TOPMOST, x, y, POPUP_WIDTH, POPUP_HEIGHT, SWP_NOACTIVATE);
    }
}

fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(h, &mut ps) };

    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(h, &mut client) };
    unsafe { FillRect(hdc, &client, GetStockObject(WHITE_BRUSH) as HBRUSH) };

    let font = unsafe {
        CreateFontW(
            18, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0,
            to_wide("Yu Gothic UI").as_ptr(),
        )
    };
    let old_font = unsafe { SelectObject(hdc, font as _) };
    unsafe { SetBkMode(hdc, TRANSPARENT as i32) };

    let highlight_brush = unsafe { CreateSolidBrush(rgb(51, 122, 216)) };

    STATE.with(|s| {
        let s = s.borrow();
        if s.displayed.is_empty() {
            let text = to_wide("No windows found");
            unsafe {
                SetTextColor(hdc, rgb(120, 120, 120));
                TextOutW(hdc, ROW_PADDING_X, LIST_TOP + 4, text.as_ptr(), (text.len() - 1) as i32);
            }
            return;
        }
        for (abs_row, &item_idx) in s.displayed.iter().enumerate().skip(s.scroll_offset).take(VISIBLE_ROWS) {
            let item = &s.items[item_idx];
            let screen_row = abs_row - s.scroll_offset;
            let row_top = LIST_TOP + screen_row as i32 * ROW_HEIGHT;
            if row_top > client.bottom {
                break;
            }
            let row_rect = RECT {
                left: 0,
                top: row_top,
                right: client.right,
                bottom: row_top + ROW_HEIGHT,
            };
            if abs_row == s.selected {
                unsafe { FillRect(hdc, &row_rect, highlight_brush) };
                unsafe { SetTextColor(hdc, rgb(255, 255, 255)) };
            } else {
                unsafe { SetTextColor(hdc, rgb(20, 20, 20)) };
            }

            if let Some(Some(icon)) = s.icons.get(item_idx) {
                let icon_y = row_top + (ROW_HEIGHT - ICON_SIZE) / 2;
                unsafe {
                    DrawIconEx(
                        hdc,
                        ROW_PADDING_X,
                        icon_y,
                        icon.handle,
                        ICON_SIZE,
                        ICON_SIZE,
                        0,
                        std::ptr::null_mut(),
                        DI_NORMAL,
                    );
                }
            }

            let label = row_label(&item.title, &item.friendly_name, item.minimized, item.offscreen);
            let wide = to_wide(&label);
            let text_y = row_top + (ROW_HEIGHT - 22) / 2;
            unsafe {
                TextOutW(
                    hdc,
                    TEXT_START_X,
                    text_y,
                    wide.as_ptr(),
                    (wide.len() - 1) as i32,
                );
            }
        }
    });

    unsafe {
        SelectObject(hdc, old_font);
        DeleteObject(font as _);
        DeleteObject(highlight_brush as _);
        EndPaint(h, &ps);
    }
}

/// Special keys (Up/Down/Enter/Escape/Ctrl+Q) must control the list even while
/// the edit control has keyboard focus, so they're intercepted here before
/// falling through to the edit control's own WndProc for normal typing.
/// These keys are the app's own and deliberately not configurable -- only the
/// hotkey is, because only the hotkey has to coexist with whatever else the
/// machine already uses.
unsafe extern "system" fn edit_subclass_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN {
        match wparam as u16 {
            VK_ESCAPE => {
                hide();
                return 0;
            }
            // Ctrl+Enter rescues the selected window onto this monitor
            // before switching; plain Enter switches and leaves it where it
            // is. Ctrl+Enter's trailing WM_CHAR (0x0A) is already swallowed
            // by the C0 filter below, so the edit control never beeps at it.
            VK_RETURN => {
                if unsafe { GetKeyState(VK_CONTROL as i32) } as u16 & 0x8000 != 0 {
                    rescue_selection();
                } else {
                    confirm_selection();
                }
                return 0;
            }
            // Tab confirms, exactly like Enter, and Shift+Tab is swallowed
            // and does nothing. Both are handled here rather than in
            // `alttab_hook` because the popup's key map is one map for every
            // `hotkey=` mode, whichever hotkey opened it.
            //
            // Tab was free to take: this popup is a plain WS_POPUP with an
            // EDIT child and main()'s message loop never calls
            // IsDialogMessageW, so there is no dialog manager to move focus
            // on Tab -- a single-line EDIT simply ignores the keydown, and
            // the trailing WM_CHAR (0x09) is already swallowed by the C0
            // filter below. It is still handled explicitly rather than left
            // alone, so that nothing reaches the EDIT once `hotkey=AltTab`
            // makes Tab a key the user presses constantly.
            //
            // This supersedes the "Tab/Shift+Tab as Down/Up" half of roadmap
            // C3: with `hotkey=AltTab`, Alt+Tab / Shift+Alt+Tab already move
            // the selection, so Tab is worth more as the commit key under the
            // finger that is already there.
            VK_TAB => {
                if unsafe { GetKeyState(VK_SHIFT as i32) } as u16 & 0x8000 == 0 {
                    confirm_selection();
                }
                return 0;
            }
            VK_UP => {
                move_selection(-1);
                return 0;
            }
            VK_DOWN => {
                move_selection(1);
                return 0;
            }
            // Ctrl+Q quits the whole app. hide() first so the popup is gone
            // before the message loop unwinds; PostQuitMessage makes
            // GetMessageW in main() return 0, so both hooks are uninstalled
            // and the single-instance mutex is released on the way out --
            // which `taskkill /F` never did.
            VK_Q if unsafe { GetKeyState(VK_CONTROL as i32) } as u16 & 0x8000 != 0 => {
                hide();
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
    }
    // TranslateMessage() still turns Enter/Escape/Ctrl+<letter> WM_KEYDOWNs
    // into a trailing WM_CHAR regardless of what we did with the keydown
    // above, and a plain single-line edit control beeps on every control
    // character it cannot insert -- so swallow the C0 range here.
    //
    // Backspace (0x08) is the one exception and must NOT be swallowed: it is
    // the single control character a single-line EDIT does implement, and
    // eating it leaves the search box uncorrectable. Ctrl+H arrives as the
    // same 0x08 and is therefore backspace too, which is the readline
    // behaviour roadmap item C5 wants anyway.
    if msg == WM_CHAR && matches!(wparam as u8, 0x01..=0x07 | 0x09..=0x1B) {
        return 0;
    }
    let old = ORIGINAL_EDIT_PROC.load(Ordering::SeqCst);
    let old_proc: WNDPROC = if old == 0 {
        None
    } else {
        Some(unsafe {
            std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(old)
        })
    };
    unsafe { CallWindowProcW(old_proc, hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let notify_code = (wparam as u32) >> 16;
            let source = lparam as HWND;
            if notify_code == EN_CHANGE && source == edit_hwnd() {
                refilter();
            }
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ACTIVATE => {
            // Skipped while Alt is physically held, same reasoning as
            // update_auto_switch_timer's guard above: -log showed
            // AttachThreadInput churn inside switch::force_foreground's
            // retry loop (needed when SetForegroundWindow's first attempt
            // is rejected, observed reclaiming foreground from Notepad
            // specifically) generates a queued WM_ACTIVATE/WA_INACTIVE for
            // this window shortly after it successfully became active --
            // hiding on that reopened the popup on every second Alt+Tab
            // press instead of showing the selection the first time. A real
            // dismissal (Esc/Enter/Ctrl+Q/Alt-release-commit/F12-disable)
            // never depends on this handler.
            //
            // Second guard, added with the `hotkey=AltTab` rework: the popup
            // now stays open after Alt is released instead of committing, so a
            // WA_INACTIVE queued during that same `force_foreground` churn can
            // arrive *after* Alt is up, when `alt_held()` no longer suppresses
            // it, and close a popup the user is still typing into. A
            // notification that disagrees with `GetForegroundWindow` is stale
            // by definition, so believe the live query instead.
            if (wparam as u32 & 0xFFFF) == WA_INACTIVE
                && !alt_held()
                && unsafe { GetForegroundWindow() } != hwnd
            {
                hide();
            }
            0
        }
        WM_TIMER => {
            if wparam == AUTO_SWITCH_TIMER_ID {
                unsafe {
                    KillTimer(hwnd, AUTO_SWITCH_TIMER_ID);
                }
                // Defensive re-check: the list could only have changed via
                // refilter(), which already resets this timer on any change,
                // so this should always still be true when the timer fires.
                let still_unique = STATE.with(|s| s.borrow().displayed.len() == 1);
                crate::log::log(&format!(
                    "auto-switch: timer fired, still 1 match: {}",
                    still_unique
                ));
                if still_unique {
                    confirm_selection();
                }
            }
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::{default_selected, row_label};

    #[test]
    fn selects_the_previous_window_when_there_is_one() {
        assert_eq!(default_selected(0), 0);
        assert_eq!(default_selected(1), 0);
        assert_eq!(default_selected(2), 1);
        assert_eq!(default_selected(37), 1);
    }

    #[test]
    fn plain_row_is_title_then_app_name() {
        assert_eq!(
            row_label("Untitled - Notepad", "notepad.exe", false, false),
            "Untitled - Notepad  \u{2014}  notepad.exe"
        );
    }

    #[test]
    fn titleless_row_falls_back_to_the_app_name_alone() {
        assert_eq!(row_label("", "explorer.exe", false, false), "explorer.exe");
        assert_eq!(row_label("   ", "explorer.exe", false, false), "explorer.exe");
    }

    #[test]
    fn minimized_row_is_tagged() {
        assert_eq!(
            row_label("Mail", "olk.exe", true, false),
            "[min] Mail  \u{2014}  olk.exe"
        );
    }

    #[test]
    fn offscreen_row_is_tagged() {
        assert_eq!(
            row_label("Old Project", "Code.exe", false, true),
            "[off] Old Project  \u{2014}  Code.exe"
        );
    }

    #[test]
    fn both_tags_appear_in_a_fixed_order() {
        assert_eq!(
            row_label("Mail", "olk.exe", true, true),
            "[min] [off] Mail  \u{2014}  olk.exe"
        );
    }

    #[test]
    fn tags_survive_an_empty_title() {
        assert_eq!(row_label("", "Code.exe", false, true), "[off] Code.exe");
    }
}
