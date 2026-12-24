use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, LPARAM, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
    DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    GetAwarenessFromDpiAwarenessContext, GetDpiForWindow, GetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    SetFocus, VK_MENU,
};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW,
    GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowPlacement,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, HWND_NOTOPMOST,
    HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA, SW_RESTORE,
    SW_SHOWMAXIMIZED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow, SetWindowPlacement,
    SetWindowPos, ShowWindow, SystemParametersInfoW, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    WS_CAPTION, WS_EX_TOOLWINDOW, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};

static WINDOW_DIAGNOSTIC_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Opt-in geometry diagnostics flag (`LYCO_WINDOW_DIAGNOSTICS=1`). Resolved ONCE and cached so
/// hot paths never pay for an environment-block lookup + allocation per call.
pub fn window_diagnostics_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("LYCO_WINDOW_DIAGNOSTICS")
            .ok()
            .is_some_and(|val| {
                matches!(
                    val.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
    })
}

/// Temporary opt-in geometry diagnostics. Enable with `LYCO_WINDOW_DIAGNOSTICS=1`.
/// `GetWindowRect` and `DWMWA_EXTENDED_FRAME_BOUNDS` are logged separately because the former
/// includes invisible resize borders and API coordinates can be DPI-virtualized by context.
pub fn log_window_diagnostic(label: &str, hwnd: HWND) {
    if !window_diagnostics_enabled() {
        return;
    }

    let sequence = WINDOW_DIAGNOSTIC_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let timestamp_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut window_rect = RECT::default();
    let get_window_rect = unsafe { GetWindowRect(hwnd, &mut window_rect) };
    let mut extended_frame_bounds = RECT::default();
    let get_extended_frame_bounds = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut extended_frame_bounds as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let get_placement = unsafe { GetWindowPlacement(hwnd, &mut placement) };
    let is_zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    let is_iconic = unsafe { IsIconic(hwnd) }.as_bool();
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let dpi_context = unsafe { GetThreadDpiAwarenessContext() };
    let dpi_awareness = unsafe { GetAwarenessFromDpiAwarenessContext(dpi_context) };

    tracing::info!(
        diagnostic = true,
        sequence,
        timestamp_ns,
        label,
        ?hwnd,
        get_window_rect = ?get_window_rect,
        ?window_rect,
        get_extended_frame_bounds = ?get_extended_frame_bounds,
        ?extended_frame_bounds,
        get_placement = ?get_placement,
        show_cmd = placement.showCmd,
        placement_flags = placement.flags.0,
        rc_normal_position = ?placement.rcNormalPosition,
        is_zoomed,
        is_iconic,
        dpi,
        ?monitor,
        ?dpi_context,
        ?dpi_awareness,
        "[WIN_DIAG] Temporary window geometry diagnostic"
    );
}

/// Metadata for a single eligible top-level window shown in the switcher overlay.
#[derive(Debug, Clone)]
pub struct WindowEntry {
    pub hwnd: HWND,
    pub title: String,
    pub class_name: String,
    pub is_minimized: bool,
    /// Pre-encoded UTF-16 display string so DirectWrite rendering performs zero per-frame allocations.
    display_title_utf16: Vec<u16>,
}

impl WindowEntry {
    pub fn new(hwnd: HWND, title: String, class_name: String, is_minimized: bool) -> Self {
        let trimmed = title.trim();
        let display = if trimmed.is_empty() {
            class_name.as_str()
        } else {
            trimmed
        };
        let display_title_utf16: Vec<u16> = display.encode_utf16().collect();

        Self {
            hwnd,
            title,
            class_name,
            is_minimized,
            display_title_utf16,
        }
    }

    pub fn display_title_utf16(&self) -> &[u16] {
        &self.display_title_utf16
    }
}

/// Pure, Win32-decoupled snapshot of window attributes evaluated by [`should_include_window`].
#[derive(Debug, Clone)]
pub struct WindowFilterCandidate<'a> {
    pub is_visible: bool,
    pub is_minimized: bool,
    pub width: i32,
    pub height: i32,
    pub cloaked: u32,
    pub ex_style: u32,
    pub has_owner: bool,
    pub process_id: u32,
    pub self_process_id: u32,
    pub is_self_hwnd: bool,
    pub class_name: &'a str,
    pub title: &'a str,
}

/// Determines whether a top-level window belongs in the application switcher list.
pub fn should_include_window(c: &WindowFilterCandidate<'_>) -> bool {
    if c.is_self_hwnd || (c.process_id != 0 && c.process_id == c.self_process_id) {
        return false;
    }

    if !c.is_visible {
        return false;
    }

    // Non-minimized windows must have positive dimensions; minimized (`IsIconic`) windows
    // are always retained even when Windows parks or shrinks their window rect.
    if !c.is_minimized && (c.width <= 0 || c.height <= 0) {
        return false;
    }

    if c.cloaked != 0 {
        return false;
    }

    if (c.ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return false;
    }

    if c.has_owner {
        return false;
    }

    if is_excluded_shell_or_system_class(c.class_name, c.title) {
        return false;
    }

    true
}

fn is_excluded_shell_or_system_class(class_name: &str, title: &str) -> bool {
    const EXCLUDED_CLASSES: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
        "LycoShellOverlayWindow",
        crate::win32::dock::DOCK_CLASS_NAME_STR,
        crate::win32::dock_preview::DOCK_PREVIEW_CLASS_NAME_STR,
    ];

    if EXCLUDED_CLASSES
        .iter()
        .any(|excluded| class_name.eq_ignore_ascii_case(excluded))
    {
        return true;
    }

    if class_name.eq_ignore_ascii_case("ApplicationFrameWindow") && title.trim().is_empty() {
        return true;
    }

    false
}

/// Selects the default highlighted card index when opening the switcher:
/// `Some(1)` (previous window in Z-order) when `>= 2` windows exist, `Some(0)` for 1 window,
/// or `None` when empty.
pub const fn default_selected_index(window_count: usize) -> Option<usize> {
    match window_count {
        0 => None,
        1 => Some(0),
        _ => Some(1),
    }
}

/// Restores (if minimized) and brings `hwnd` to the foreground on `AltTabCommit`.
///
/// Tries direct `SetForegroundWindow` first. If blocked by Windows Foreground Lock
/// (common when the overlay uses `WS_EX_NOACTIVATE`), temporarily attaches our UI thread's
/// input queue (`cur_tid` from `overlay_hwnd`) to the current foreground window's thread
/// (`AttachThreadInput`), brings the target window to front, and always detaches via RAII.
/// Logs a warning with `GetLastError()` without panicking if activation still fails (e.g. UIPI).
pub fn activate_window(hwnd: HWND, overlay_hwnd: HWND) -> bool {
    // SAFETY: `IsWindow` safely validates whether `hwnd` still refers to a live window.
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        tracing::warn!(?hwnd, "Skipping window activation: HWND is no longer valid");
        return false;
    }

    // SAFETY: Restores minimized window before requesting foreground focus.
    if unsafe { IsIconic(hwnd) }.as_bool() {
        log_window_diagnostic("activate.before_show_restore", hwnd);
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        log_window_diagnostic("activate.after_show_restore", hwnd);
        tracing::debug!(?hwnd, "Restored minimized window prior to foreground focus");
    }

    // 1. Fast path: attempt direct foreground activation first.
    // SAFETY: Non-fatal Win32 foreground request.
    log_window_diagnostic("activate.before_set_foreground", hwnd);
    let foreground_result = unsafe { SetForegroundWindow(hwnd) };
    if window_diagnostics_enabled() {
        tracing::info!(diagnostic = true, ?hwnd, set_foreground_result = ?foreground_result, "Direct SetForegroundWindow result");
    }
    log_window_diagnostic("activate.after_set_foreground", hwnd);
    if foreground_result.as_bool() {
        clamp_window_onto_visible_screen_if_offscreen(hwnd);
        tracing::info!(?hwnd, set_foreground_result = ?foreground_result, "Activated selected window directly");
        return true;
    }

    // 2. Foreground Lock fallback via temporary `AttachThreadInput`.
    // SAFETY: Read-only queries for the current foreground HWND and thread IDs.
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg_hwnd.is_invalid() {
        unsafe { GetWindowThreadProcessId(fg_hwnd, None) }
    } else {
        0
    };
    let cur_tid = if !overlay_hwnd.is_invalid() {
        unsafe { GetWindowThreadProcessId(overlay_hwnd, None) }
    } else {
        0
    };

    let mut activated = false;
    let mut last_error = unsafe { GetLastError() };

    if fg_tid != 0 && cur_tid != 0 && fg_tid != cur_tid {
        let _attachment = ThreadInputAttachment::attach(cur_tid, fg_tid);

        // SAFETY: While attached to the foreground thread's input queue, Windows permits
        // transferring foreground focus to non-elevated target windows.
        unsafe {
            let _ = BringWindowToTop(hwnd);
            let fallback_foreground_result = SetForegroundWindow(hwnd);
            activated = fallback_foreground_result.as_bool();
            if window_diagnostics_enabled() {
                tracing::info!(diagnostic = true, ?hwnd, set_foreground_result = ?fallback_foreground_result, "Fallback SetForegroundWindow result");
            }
            log_window_diagnostic("activate.after_fallback_set_foreground", hwnd);
            if !activated {
                last_error = GetLastError();
            }
            let _ = SetFocus(Some(hwnd));
        }
        // `_attachment` drops here and unconditionally calls `AttachThreadInput(cur_tid, fg_tid, false)`.
    }

    if !activated && (last_error == ERROR_ACCESS_DENIED || !foreground_result.as_bool()) {
        // Fallback 1: Send a lightweight VK_MENU (Alt) tap via SendInput to satisfy Windows'
        // foreground-lock heuristic without relying solely on AttachThreadInput (e.g. UIPI).
        let alt_inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_MENU,
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_MENU,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        unsafe {
            let _ = SendInput(&alt_inputs, size_of::<INPUT>() as i32);
            let alt_res = SetForegroundWindow(hwnd);
            activated = alt_res.as_bool();
            if !activated {
                last_error = GetLastError();
            }
        }
        if activated {
            clamp_window_onto_visible_screen_if_offscreen(hwnd);
            tracing::info!(
                ?hwnd,
                cur_tid,
                fg_tid,
                "Activated selected window via Alt-tap SendInput fallback"
            );
            return true;
        }

        // Fallback 2: TopMost/NoTopMost Z-order nudge + BringWindowToTop so the target window
        // is at least visibly raised above the current window if UIPI refuses focus transfer.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = BringWindowToTop(hwnd);
        }
    }

    clamp_window_onto_visible_screen_if_offscreen(hwnd);

    if activated {
        tracing::info!(
            ?hwnd,
            cur_tid,
            fg_tid,
            "Activated selected window via AttachThreadInput fallback"
        );
        true
    } else {
        static LAST_WARN_HWND: AtomicIsize = AtomicIsize::new(0);
        static LAST_WARN_ERR: AtomicU32 = AtomicU32::new(0);
        let hwnd_raw = hwnd.0 as isize;
        let err_raw = last_error.0;
        let prev_hwnd = LAST_WARN_HWND.swap(hwnd_raw, Ordering::Relaxed);
        let prev_err = LAST_WARN_ERR.swap(err_raw, Ordering::Relaxed);
        if prev_hwnd != hwnd_raw || prev_err != err_raw {
            tracing::warn!(
                ?hwnd,
                cur_tid,
                fg_tid,
                last_error = ?last_error,
                "SetForegroundWindow failed after Alt-tap and Z-order fallbacks (possibly UIPI/elevated target or foreground lock)"
            );
        } else {
            tracing::debug!(
                ?hwnd,
                cur_tid,
                fg_tid,
                last_error = ?last_error,
                "SetForegroundWindow repeated failure suppressed (same hwnd/error)"
            );
        }
        false
    }
}

/// Off-screen safety clamp: if a restored/activated non-minimized external window landed outside
/// the entire virtual desktop (e.g. at Stage Manager's `safe_offscreen_x` after being staged then
/// minimized and restored via Taskbar), pulls it back centered inside the primary monitor's work
/// area without affecting valid multi-monitor window positions or `lyco-shell`'s own windows.
pub fn clamp_window_onto_visible_screen_if_offscreen(hwnd: HWND) {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
    {
        return;
    }

    let mut window_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
    }
    if window_pid != 0 && window_pid == std::process::id() {
        return;
    }
    // Hands-off protection: never move or clamp fullscreen games or protected game processes.
    if should_keep_hands_off(hwnd) {
        tracing::debug!(
            ?hwnd,
            "Skipping off-screen clamp for fullscreen game / protected process"
        );
        return;
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return;
    }

    let mut work_area = RECT::default();
    let has_work_area = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work_area as *mut RECT).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && work_area.right > work_area.left
        && work_area.bottom > work_area.top;

    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

    let bounds = if vw > 0 && vh > 0 {
        RECT {
            left: vx,
            top: vy,
            right: vx.saturating_add(vw),
            bottom: vy.saturating_add(vh),
        }
    } else if has_work_area {
        work_area
    } else {
        return;
    };

    const VISIBLE_MARGIN_PX: i32 = 40;
    let is_offscreen = rect.left >= bounds.right - VISIBLE_MARGIN_PX
        || rect.right <= bounds.left + VISIBLE_MARGIN_PX
        || rect.top >= bounds.bottom - VISIBLE_MARGIN_PX
        || rect.bottom <= bounds.top + VISIBLE_MARGIN_PX;

    if !is_offscreen {
        return;
    }

    let target_area = if has_work_area { work_area } else { bounds };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;
    let area_w = (target_area.right - target_area.left).max(1);
    let area_h = (target_area.bottom - target_area.top).max(1);
    let new_left = (target_area.left + (area_w - win_w) / 2).max(target_area.left);
    let new_top = (target_area.top + (area_h - win_h) / 2).max(target_area.top);

    // SAFETY: Moves the stranded off-screen window back into the primary work area.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            new_left,
            new_top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    tracing::warn!(
        ?hwnd,
        ?rect,
        new_left,
        new_top,
        "Clamped off-screen window back into primary work area after activation"
    );
}

/// Temporarily disables or re-enables DWM minimize/restore transition animations on `hwnd`
/// via `DWMWA_TRANSITIONS_FORCEDISABLED` (no-op for fullscreen games or elevated processes).
pub fn set_dwm_transitions_disabled(hwnd: HWND, disabled: bool) {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || is_fullscreen_game_or_elevated(hwnd)
    {
        return;
    }
    let val = BOOL(i32::from(disabled));
    // SAFETY: `val` is a stack `BOOL` with exact byte size `size_of::<BOOL>()`.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&val as *const BOOL).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        )
    };
}

/// RAII guard for Win32 kernel `HANDLE`s (`OpenProcess` / `OpenProcessToken`).
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closes a handle owned exclusively by this guard.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Returns `true` when Windows reports an active exclusive Direct3D fullscreen application
/// (`SHQueryUserNotificationState() == QUNS_RUNNING_D3D_FULL_SCREEN`).
pub fn is_d3d_fullscreen_active() -> bool {
    // SAFETY: Read-only Shell query for current user notification / fullscreen state.
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// Returns `true` when `hwnd` is a borderless/exclusive fullscreen window covering its entire
/// monitor (`rcMonitor`) without `WS_CAPTION` / `WS_THICKFRAME` (excluding desktop/Explorer).
fn is_fullscreen_game_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
    {
        return false;
    }

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != 0 && pid == std::process::id() {
        return false;
    }

    let class_name = read_window_class(hwnd);
    if is_excluded_shell_or_system_class(&class_name, "")
        || class_name.eq_ignore_ascii_case("CabinetWClass")
    {
        return false;
    }

    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let is_borderless = (style & WS_CAPTION.0) == 0 && (style & WS_THICKFRAME.0) == 0;
    if !is_borderless {
        return false;
    }

    let mut win_rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rc) }.is_err() {
        return false;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
        return false;
    }

    let mon = mi.rcMonitor;
    win_rc.left <= mon.left
        && win_rc.top <= mon.top
        && win_rc.right >= mon.right
        && win_rc.bottom >= mon.bottom
}

/// Returns `true` when `hwnd`'s owning process is elevated (Administrator) or inaccessible
/// (`ERROR_ACCESS_DENIED` under `PROCESS_QUERY_LIMITED_INFORMATION` / `TOKEN_QUERY`), such as
/// anti-cheat protected games or elevated system tools.
fn is_process_elevated_or_inaccessible(hwnd: HWND) -> bool {
    let mut pid: u32 = 0;
    // SAFETY: Read-only query for owning process ID.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return false;
    }

    // SAFETY: Minimal read-only access right (`PROCESS_QUERY_LIMITED_INFORMATION`).
    let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        // `ERROR_ACCESS_DENIED` on anti-cheat/protected/elevated process -> treat as protected.
        return true;
    };
    let _proc_guard = OwnedHandle(proc_handle);

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;

    windows::core::link!("advapi32.dll" "system" fn OpenProcessToken(
        processhandle: HANDLE,
        desiredaccess: u32,
        tokenhandle: *mut HANDLE,
    ) -> BOOL);
    windows::core::link!("advapi32.dll" "system" fn GetTokenInformation(
        tokenhandle: HANDLE,
        tokeninformationclass: u32,
        tokeninformation: *mut c_void,
        tokeninformationlength: u32,
        returnlength: *mut u32,
    ) -> BOOL);

    let mut token = HANDLE::default();
    // SAFETY: Read-only token query on `proc_handle`.
    if !unsafe { OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token) }.as_bool() {
        return true;
    }
    let _token_guard = OwnedHandle(token);

    let mut token_is_elevated: u32 = 0;
    let mut ret_len: u32 = 0;
    // SAFETY: `token_is_elevated` matches `TOKEN_ELEVATION` (`DWORD TokenIsElevated`, 4 bytes).
    if !unsafe {
        GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut token_is_elevated as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
            &mut ret_len,
        )
    }
    .as_bool()
    {
        return false;
    }

    token_is_elevated != 0
}

/// Returns `true` if `hwnd` is a borderless/exclusive fullscreen game window (excluding
/// desktop/Explorer/WorkerW) OR `SHQueryUserNotificationState` reports `QUNS_RUNNING_D3D_FULL_SCREEN`
/// while `hwnd` is the active foreground window.
pub fn is_fullscreen_game(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    if is_fullscreen_game_window(hwnd) {
        return true;
    }
    (unsafe { GetForegroundWindow() }) == hwnd && is_d3d_fullscreen_active()
}

/// Returns `true` when `hwnd`'s owning process is elevated (Administrator) or inaccessible
/// (`ERROR_ACCESS_DENIED` under `PROCESS_QUERY_LIMITED_INFORMATION` / `TOKEN_QUERY`).
pub fn is_elevated_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    is_process_elevated_or_inaccessible(hwnd)
}

/// Returns `true` when `hwnd` belongs to a protected game executable (e.g. `GenshinImpact.exe`)
/// even if the user temporarily switches the game into Windowed mode.
pub fn is_protected_process(hwnd: HWND) -> bool {
    const PROTECTED_EXES: &[&str] = &["genshinimpact.exe"];

    if hwnd.is_invalid() {
        return false;
    }
    let mut pid: u32 = 0;
    // SAFETY: Read-only query for owning process ID.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return false;
    }

    // SAFETY: Minimal read-only access right (`PROCESS_QUERY_LIMITED_INFORMATION`).
    let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let _proc_guard = OwnedHandle(proc_handle);

    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is valid writable UTF-16 storage of length `len`.
    if unsafe {
        QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_err()
    {
        return false;
    }

    let used = (len as usize).min(buf.len());
    if used == 0 {
        return false;
    }
    let full_path = String::from_utf16_lossy(&buf[..used]);
    let exe_name = full_path.rsplit(['\\', '/']).next().unwrap_or(&full_path);

    PROTECTED_EXES
        .iter()
        .any(|protected| exe_name.eq_ignore_ascii_case(protected))
}

/// Hands-off guard for Stage Manager window staging/repositioning:
/// Returns `true` ONLY for fullscreen games (`is_fullscreen_game`) or protected game executables
/// (`is_protected_process`, e.g. `GenshinImpact.exe`). Normal non-fullscreen Administrator apps
/// (PowerShell Admin, Task Manager, etc.) return `false` so Stage Manager works normally under `uiAccess`.
pub fn should_keep_hands_off(hwnd: HWND) -> bool {
    is_fullscreen_game(hwnd) || is_protected_process(hwnd)
}

/// Anti-cheat-safe classifier for style/opacity-sensitive operations (Pop-In, `DWMWA_TRANSITIONS_FORCEDISABLED`,
/// and non-mask `SendInput`): returns `true` for fullscreen games, protected game processes,
/// AND elevated windows.
pub fn is_fullscreen_game_or_elevated(hwnd: HWND) -> bool {
    should_keep_hands_off(hwnd) || is_elevated_window(hwnd)
}

/// Returns `true` when the current foreground window is a fullscreen game, protected process,
/// or elevated process (or exclusive D3D fullscreen is active). Used to suppress synthetic `SendInput` calls.
pub fn is_foreground_fullscreen_game_or_elevated() -> bool {
    if is_d3d_fullscreen_active() {
        return true;
    }
    let fg = unsafe { GetForegroundWindow() };
    !fg.is_invalid() && is_fullscreen_game_or_elevated(fg)
}

/// Saved original geometry and maximize state of a window parked off-screen by Stage Manager.
/// - `window_rect`: raw `GetWindowRect` used exclusively for `SetWindowPos` on `unstage_window`.
/// - `thumbnail_target_rect`: exact DWM visual landing rect (`get_window_target_rect`, matching
///   Normal Mode Pop-In 1:1) used as the Dual-Swap / Overview thumbnail destination rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StagedWindow {
    pub window_rect: RECT,
    pub thumbnail_target_rect: RECT,
    pub was_maximized: bool,
}

/// Computes a safe off-screen X coordinate strictly to the right of the virtual desktop
/// (`SM_XVIRTUALSCREEN + SM_CXVIRTUALSCREEN + 200`, fallback `10_000`), avoiding Windows'
/// internal `-32000` minimized sentinel coordinate.
pub fn compute_safe_offscreen_x() -> i32 {
    // SAFETY: Read-only Win32 virtual screen metric queries.
    let virtual_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let virtual_w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    if virtual_w > 0 {
        virtual_x.saturating_add(virtual_w).saturating_add(200)
    } else {
        10_000
    }
}

/// Moves `hwnd` to a safe off-screen X coordinate (`compute_safe_offscreen_x()`, keeping its
/// original `top` and size) if it is a live, non-minimized window not yet present in `staged`,
/// saving both its `GetWindowRect` (for `SetWindowPos` restore) and `get_window_target_rect`
/// (matching Normal Mode Pop-In 1:1 for DWM thumbnail landing) plus `IsZoomed` state first.
pub fn stage_window_offscreen(
    hwnd: HWND,
    monitor_rect: RECT,
    staged: &mut HashMap<isize, StagedWindow>,
) {
    if hwnd.is_invalid() {
        return;
    }
    let key = hwnd.0 as isize;
    if staged.contains_key(&key) {
        return;
    }
    // SAFETY: Validates live window state and never stages any `lyco-shell` own-process
    // window (such as the persistent GNOME Top Bar or overlay).
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return;
    }
    let mut window_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
    }
    if window_pid != 0 && window_pid == std::process::id() {
        return;
    }
    // Hands-off protection: never move, hide, or stage fullscreen games or protected game processes
    // (normal non-fullscreen Admin apps such as PowerShell Admin / Task Manager are allowed).
    if should_keep_hands_off(hwnd) {
        tracing::debug!(
            ?hwnd,
            "Skipping off-screen staging for fullscreen game / protected process"
        );
        return;
    }

    let was_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    let mut window_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_err()
        || window_rect.right <= window_rect.left
        || window_rect.bottom <= window_rect.top
    {
        return;
    }
    let thumbnail_target_rect = get_window_target_rect(hwnd, monitor_rect);

    let safe_offscreen_x = compute_safe_offscreen_x();
    log_window_diagnostic("stage.before_set_window_pos", hwnd);
    let stage_result = unsafe {
        SetWindowPos(
            hwnd,
            None,
            safe_offscreen_x,
            window_rect.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
        )
    };
    if window_diagnostics_enabled() {
        tracing::info!(diagnostic = true, ?hwnd, set_window_pos_result = ?stage_result, "Stage SetWindowPos result");
    }
    log_window_diagnostic("stage.after_set_window_pos", hwnd);
    if let Err(err) = stage_result {
        tracing::debug!(
            ?hwnd,
            error = %err,
            "SetWindowPos failed while staging window off-screen (e.g. elevated without uiAccess)"
        );
        return;
    }

    staged.insert(
        key,
        StagedWindow {
            window_rect,
            thumbnail_target_rect,
            was_maximized,
        },
    );
}

/// Restores `hwnd` to its saved original `(left, top)` screen position (and maximized state
/// if `was_maximized` was true) when present in `staged`, removing it from `staged`.
/// If `hwnd` is currently minimized (`IsIconic`), updates `WINDOWPLACEMENT::rcNormalPosition`
/// via `SetWindowPlacement` so Windows does not retain `safe_offscreen_x` as its restore rect.
/// Returns `true` if the window was staged and restored.
pub fn unstage_window(hwnd: HWND, staged: &mut HashMap<isize, StagedWindow>) -> bool {
    let key = hwnd.0 as isize;
    let Some(saved) = staged.remove(&key) else {
        return false;
    };

    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }

    restore_staged_window_geometry(hwnd, saved);
    true
}

/// Restores all windows currently parked in `staged` back to their original screen positions
/// (and maximized states) and clears the map. Returns the number of staged windows restored.
pub fn unstage_all_windows(staged: &mut HashMap<isize, StagedWindow>) -> usize {
    let mut restored = 0usize;
    for (key, saved) in staged.drain() {
        let hwnd = HWND(key as *mut c_void);
        if !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            restore_staged_window_geometry(hwnd, saved);
            restored += 1;
        }
    }
    if restored > 0 {
        tracing::info!(
            restored,
            "Restored all off-screen staged windows to original positions"
        );
    }
    restored
}

fn restore_staged_window_geometry(hwnd: HWND, saved: StagedWindow) {
    log_window_diagnostic("restore.before", hwnd);
    // If the window is currently minimized (`IsIconic`), `SetWindowPos` alone does not update
    // its saved restore position; overwrite `WINDOWPLACEMENT::rcNormalPosition` so Windows
    // restores it cleanly on-screen instead of at `safe_offscreen_x`.
    if unsafe { IsIconic(hwnd) }.as_bool() {
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_ok() {
            let rc_work = query_window_monitor_work_area(hwnd, RECT::default());
            // `WINDOWPLACEMENT::rcNormalPosition` expects workspace coordinates (relative to
            // `rcWork.left`, `rcWork.top`), whereas `saved.window_rect` is in screen coordinates.
            wp.rcNormalPosition = RECT {
                left: saved.window_rect.left.saturating_sub(rc_work.left),
                top: saved.window_rect.top.saturating_sub(rc_work.top),
                right: saved.window_rect.right.saturating_sub(rc_work.left),
                bottom: saved.window_rect.bottom.saturating_sub(rc_work.top),
            };
            if saved.was_maximized {
                wp.flags |= WPF_RESTORETOMAXIMIZED;
            }
            // SAFETY: `wp.length` is initialized to `size_of::<WINDOWPLACEMENT>()`.
            let placement_result = unsafe { SetWindowPlacement(hwnd, &wp) };
            if window_diagnostics_enabled() {
                tracing::info!(diagnostic = true, ?hwnd, set_window_placement_result = ?placement_result, "Restore minimized SetWindowPlacement result");
            }
            log_window_diagnostic("restore.after_set_window_placement", hwnd);
        }
        log_window_diagnostic("restore.after", hwnd);
        return;
    }

    // SAFETY: Restores the window to its original screen coordinates synchronously without
    // resizing or activating, then re-applies `SW_SHOWMAXIMIZED` if it was maximized.
    log_window_diagnostic("restore.before_set_window_pos", hwnd);
    let set_position_result = unsafe {
        SetWindowPos(
            hwnd,
            None,
            saved.window_rect.left,
            saved.window_rect.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if window_diagnostics_enabled() {
        tracing::info!(diagnostic = true, ?hwnd, set_window_pos_result = ?set_position_result, "Restore SetWindowPos result");
    }
    log_window_diagnostic("restore.after_set_window_pos", hwnd);
    if let Err(err) = set_position_result {
        tracing::debug!(
            ?hwnd,
            error = %err,
            "SetWindowPos failed while restoring staged window"
        );
    }
    if saved.was_maximized && !unsafe { IsZoomed(hwnd) }.as_bool() {
        let shown = unsafe { ShowWindow(hwnd, SW_SHOWMAXIMIZED) };
        if window_diagnostics_enabled() {
            tracing::info!(diagnostic = true, ?hwnd, show_window_return = ?shown, "Restore ShowWindow(SW_SHOWMAXIMIZED) return value (previous visibility state)");
        }
        log_window_diagnostic("restore.after_show_maximized", hwnd);
        if !shown.as_bool() {
            let err = unsafe { GetLastError() };
            if err.0 != 0 {
                tracing::debug!(
                    ?hwnd,
                    last_error = ?err,
                    "ShowWindow(SW_SHOWMAXIMIZED) reported an error while restoring staged window"
                );
            }
        }
    }
    log_window_diagnostic("restore.after", hwnd);
}

/// Captures the active foreground application window (and its target screen `RECT` inside
/// `monitor_rect`) prior to Alt+Tab so Stage-Manager Dual-Swap can animate it outgoing.
/// Returns `None` if no eligible application window is in the foreground (e.g. desktop shell).
pub fn capture_foreground_outgoing_window(
    self_overlay_hwnd: HWND,
    monitor_rect: RECT,
) -> Option<(HWND, RECT)> {
    // SAFETY: Read-only Win32 query for the current foreground HWND.
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || fg == self_overlay_hwnd {
        return None;
    }

    // Ensure the foreground HWND is a genuine switcher-eligible app window (not Progman/Taskbar)
    // and is not minimized.
    if unsafe { IsIconic(fg) }.as_bool() {
        return None;
    }
    let entry = inspect_hwnd(fg, self_overlay_hwnd, std::process::id())?;
    let rect = get_window_target_rect(entry.hwnd, monitor_rect);
    Some((entry.hwnd, rect))
}

/// Computes the landing screen `RECT` of `hwnd` for Dual-Swap transitions:
/// - Non-minimized (`!IsIconic`): uses `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` for
///   all non-minimized windows (maximized and floating), falling back to `GetWindowRect(hwnd)`
///   only if `DwmGetWindowAttribute` fails.
/// - Minimized (`IsIconic`): uses `WINDOWPLACEMENT::rcNormalPosition` via `GetWindowPlacement`
///   (or full `monitor_rect` if `WPF_RESTORETOMAXIMIZED` is set), falling back to a centered
///   75% `monitor_rect` if unavailable or invalid.
pub fn get_window_target_rect(hwnd: HWND, monitor_rect: RECT) -> RECT {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return centered_fallback_rect(monitor_rect);
    }

    // SAFETY: `IsIconic` safely queries minimized state on `hwnd`.
    if !unsafe { IsIconic(hwnd) }.as_bool() {
        let mut extended_rect = RECT::default();
        // SAFETY: `extended_rect` is a stack `RECT` with exact byte size `size_of::<RECT>()`.
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut extended_rect as *mut RECT).cast::<c_void>(),
                size_of::<RECT>() as u32,
            )
        }
        .is_ok()
            && extended_rect.right > extended_rect.left
            && extended_rect.bottom > extended_rect.top
        {
            return extended_rect;
        }

        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok()
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            return rect;
        }
        return centered_fallback_rect(monitor_rect);
    }

    let mut wp = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `wp` has `length` initialized to `size_of::<WINDOWPLACEMENT>()`.
    if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_ok() {
        let rc_work = query_window_monitor_work_area(hwnd, monitor_rect);
        if (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0 {
            return rc_work;
        }
        let normal = wp.rcNormalPosition;
        if normal.right > normal.left && normal.bottom > normal.top {
            // `WINDOWPLACEMENT::rcNormalPosition` is in workspace coordinates (relative to
            // `rcWork.left`, `rcWork.top`); add `rcWork` origin to convert to screen coordinates.
            let screen_normal = RECT {
                left: normal.left.saturating_add(rc_work.left),
                top: normal.top.saturating_add(rc_work.top),
                right: normal.right.saturating_add(rc_work.left),
                bottom: normal.bottom.saturating_add(rc_work.top),
            };
            return clamp_or_fit_rect_to_monitor(screen_normal, monitor_rect);
        }
    }

    centered_fallback_rect(monitor_rect)
}

fn query_window_monitor_work_area(hwnd: HWND, fallback: RECT) -> RECT {
    // SAFETY: Queries the work area (`rcWork`) of the monitor nearest to `hwnd`.
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return fallback;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool()
        && info.rcWork.right > info.rcWork.left
        && info.rcWork.bottom > info.rcWork.top
    {
        info.rcWork
    } else {
        fallback
    }
}

/// Clamps `rect` to `monitor_rect` boundaries (trimming invisible maximized borders), or centers
/// it inside `monitor_rect` if the window lives entirely on a different monitor.
pub fn clamp_or_fit_rect_to_monitor(rect: RECT, monitor_rect: RECT) -> RECT {
    let mon_w = (monitor_rect.right - monitor_rect.left).max(1);
    let mon_h = (monitor_rect.bottom - monitor_rect.top).max(1);

    let clamped_left = rect.left.max(monitor_rect.left);
    let clamped_top = rect.top.max(monitor_rect.top);
    let clamped_right = rect.right.min(monitor_rect.right);
    let clamped_bottom = rect.bottom.min(monitor_rect.bottom);

    let clamped_w = clamped_right - clamped_left;
    let clamped_h = clamped_bottom - clamped_top;

    // Keep clamped intersection if a meaningful portion of the window lies on this monitor.
    if clamped_w >= 120.min(mon_w) && clamped_h >= 80.min(mon_h) {
        return RECT {
            left: clamped_left,
            top: clamped_top,
            right: clamped_right,
            bottom: clamped_bottom,
        };
    }

    // Window was positioned on a different monitor: preserve its size (clamped to `monitor_rect`)
    // and center it cleanly on `monitor_rect`.
    let w = (rect.right - rect.left).clamp(120.min(mon_w), mon_w);
    let h = (rect.bottom - rect.top).clamp(80.min(mon_h), mon_h);
    let left = monitor_rect.left + (mon_w - w) / 2;
    let top = monitor_rect.top + (mon_h - h) / 2;
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// Returns a centered rectangle occupying 75% of `monitor_rect`.
pub fn centered_fallback_rect(monitor_rect: RECT) -> RECT {
    let mon_w = (monitor_rect.right - monitor_rect.left).max(1);
    let mon_h = (monitor_rect.bottom - monitor_rect.top).max(1);
    let w = (((mon_w as f32) * 0.75).round() as i32).clamp(1, mon_w);
    let h = (((mon_h as f32) * 0.75).round() as i32).clamp(1, mon_h);
    let left = monitor_rect.left + (mon_w - w) / 2;
    let top = monitor_rect.top + (mon_h - h) / 2;
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// RAII guard guaranteeing `AttachThreadInput(cur_tid, fg_tid, false)` always runs.
struct ThreadInputAttachment {
    cur_tid: u32,
    fg_tid: u32,
    attached: bool,
}

impl ThreadInputAttachment {
    fn attach(cur_tid: u32, fg_tid: u32) -> Self {
        let attached = unsafe { attach_thread_input(cur_tid, fg_tid, true) };
        if !attached {
            let err = unsafe { GetLastError() };
            tracing::debug!(
                cur_tid,
                fg_tid,
                last_error = ?err,
                "AttachThreadInput(true) returned false"
            );
        }
        Self {
            cur_tid,
            fg_tid,
            attached,
        }
    }
}

impl Drop for ThreadInputAttachment {
    fn drop(&mut self) {
        if self.attached {
            // SAFETY: Balances the successful `AttachThreadInput(cur_tid, fg_tid, true)` call.
            let _ = unsafe { attach_thread_input(self.cur_tid, self.fg_tid, false) };
        }
    }
}

/// Direct `user32.dll` binding for `AttachThreadInput` so `Cargo.toml` does not require
/// adding `Win32_System_Threading`.
unsafe fn attach_thread_input(id_attach: u32, id_attach_to: u32, attach: bool) -> bool {
    windows::core::link!("user32.dll" "system" fn AttachThreadInput(
        idattach: u32,
        idattachto: u32,
        fattach: BOOL,
    ) -> BOOL);
    unsafe { AttachThreadInput(id_attach, id_attach_to, attach.into()) }.as_bool()
}

struct EnumContext {
    self_hwnd: HWND,
    self_pid: u32,
    entries: Vec<WindowEntry>,
}

/// Enumerates all eligible top-level desktop windows in Z-order via `EnumWindows`.
pub fn enumerate_switcher_windows(self_overlay_hwnd: HWND) -> Vec<WindowEntry> {
    let mut ctx = EnumContext {
        self_hwnd: self_overlay_hwnd,
        self_pid: std::process::id(),
        entries: Vec::with_capacity(16),
    };

    let lparam = LPARAM((&mut ctx as *mut EnumContext) as isize);
    // SAFETY: `lparam` points to stack-allocated `ctx` valid for the entire synchronous
    // `EnumWindows` call, and `enum_windows_proc` catches any panic across FFI.
    if let Err(err) = unsafe { EnumWindows(Some(enum_windows_proc), lparam) } {
        tracing::warn!(error = %err, "EnumWindows returned an error");
    }

    tracing::debug!(
        count = ctx.entries.len(),
        "Enumerated eligible switcher windows"
    );
    ctx.entries
}

/// FFI callback for `EnumWindows`, wrapped in `std::panic::catch_unwind`.
unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        // SAFETY: `lparam` was created from `&mut EnumContext` in `enumerate_switcher_windows`.
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumContext) };

        if let Some(entry) = inspect_hwnd(hwnd, ctx.self_hwnd, ctx.self_pid) {
            ctx.entries.push(entry);
        }
        BOOL(1)
    }));

    match outcome {
        Ok(cont) => cont,
        Err(_) => {
            tracing::error!(?hwnd, "Caught panic in enum_windows_proc FFI callback");
            BOOL(0)
        }
    }
}

fn inspect_hwnd(hwnd: HWND, self_hwnd: HWND, self_pid: u32) -> Option<WindowEntry> {
    if hwnd.is_invalid() || hwnd == self_hwnd {
        return None;
    }

    // Fast inexpensive checks first before string/DWM queries.
    // SAFETY: Read-only Win32 window state queries on a top-level HWND supplied by `EnumWindows`.
    let is_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    if !is_visible {
        return None;
    }

    let mut window_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
    }
    if window_pid != 0 && window_pid == self_pid {
        return None;
    }

    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let has_owner = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid());
    let is_minimized = unsafe { IsIconic(hwnd) }.as_bool();

    let mut rect = RECT::default();
    if !is_minimized && unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    let mut cloaked: u32 = 0;
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };

    let class_name = read_window_class(hwnd);
    let title = read_window_title(hwnd);

    let candidate = WindowFilterCandidate {
        is_visible,
        is_minimized,
        width,
        height,
        cloaked,
        ex_style,
        has_owner,
        process_id: window_pid,
        self_process_id: self_pid,
        is_self_hwnd: hwnd == self_hwnd,
        class_name: &class_name,
        title: &title,
    };

    if should_include_window(&candidate) {
        Some(WindowEntry::new(hwnd, title, class_name, is_minimized))
    } else {
        None
    }
}

fn read_window_class(hwnd: HWND) -> String {
    // Win32 maximum class name length is 256 WCHARs.
    let mut buf = [0u16; 257];
    // SAFETY: `buf` is valid writable UTF-16 storage on stack.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())])
}

fn read_window_title(hwnd: HWND) -> String {
    // SAFETY: Queries current title length in UTF-16 code units.
    let approx_len = unsafe { GetWindowTextLengthW(hwnd) };
    if approx_len <= 0 {
        return String::new();
    }

    // Allocate +2 slack in case title changed slightly between length check and copy.
    let cap = (approx_len as usize).saturating_add(2).min(1024);
    let mut buf = vec![0u16; cap];
    // SAFETY: `buf` has capacity `cap` >= 2.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(copied as usize).min(buf.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_candidate() -> WindowFilterCandidate<'static> {
        WindowFilterCandidate {
            is_visible: true,
            is_minimized: false,
            width: 1280,
            height: 720,
            cloaked: 0,
            ex_style: 0,
            has_owner: false,
            process_id: 4242,
            self_process_id: 1000,
            is_self_hwnd: false,
            class_name: "Chrome_WidgetWin_1",
            title: "SPEC.md - Visual Studio Code",
        }
    }

    #[test]
    fn accepts_normal_visible_top_level_window() {
        let c = valid_candidate();
        assert!(should_include_window(&c));
    }

    #[test]
    fn rejects_invisible_or_cloaked_or_tool_or_owned_windows() {
        let mut invisible = valid_candidate();
        invisible.is_visible = false;
        assert!(!should_include_window(&invisible));

        let mut cloaked = valid_candidate();
        cloaked.cloaked = 2; // DWM_CLOAKED_SHELL
        assert!(!should_include_window(&cloaked));

        let mut tool = valid_candidate();
        tool.ex_style = WS_EX_TOOLWINDOW.0;
        assert!(!should_include_window(&tool));

        let mut owned = valid_candidate();
        owned.has_owner = true;
        assert!(!should_include_window(&owned));
    }

    #[test]
    fn rejects_zero_or_negative_size_unless_minimized() {
        let mut zero_w = valid_candidate();
        zero_w.width = 0;
        assert!(!should_include_window(&zero_w));

        let mut neg_h = valid_candidate();
        neg_h.height = -10;
        assert!(!should_include_window(&neg_h));

        // Minimized (`IsIconic`) windows MUST still be included even if rect size <= 0.
        let mut minimized = valid_candidate();
        minimized.is_minimized = true;
        minimized.width = 0;
        minimized.height = 0;
        assert!(should_include_window(&minimized));
    }

    #[test]
    fn rejects_self_process_and_self_hwnd() {
        let mut same_pid = valid_candidate();
        same_pid.process_id = same_pid.self_process_id;
        assert!(!should_include_window(&same_pid));

        let mut same_hwnd = valid_candidate();
        same_hwnd.is_self_hwnd = true;
        assert!(!should_include_window(&same_hwnd));
    }

    #[test]
    fn rejects_shell_system_classes_and_untitled_application_frame() {
        for sys_class in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Windows.UI.Core.CoreWindow",
            "LycoShellOverlayWindow",
            crate::win32::dock::DOCK_CLASS_NAME_STR,
            crate::win32::dock_preview::DOCK_PREVIEW_CLASS_NAME_STR,
        ] {
            let mut c = valid_candidate();
            c.class_name = sys_class;
            assert!(
                !should_include_window(&c),
                "expected system class `{sys_class}` to be excluded"
            );
        }

        let mut empty_uwp_frame = valid_candidate();
        empty_uwp_frame.class_name = "ApplicationFrameWindow";
        empty_uwp_frame.title = "   ";
        assert!(!should_include_window(&empty_uwp_frame));

        let mut titled_uwp_frame = valid_candidate();
        titled_uwp_frame.class_name = "ApplicationFrameWindow";
        titled_uwp_frame.title = "Settings";
        assert!(should_include_window(&titled_uwp_frame));
    }

    #[test]
    fn computes_expected_default_selected_index() {
        assert_eq!(default_selected_index(0), None);
        assert_eq!(default_selected_index(1), Some(0));
        assert_eq!(default_selected_index(2), Some(1));
        assert_eq!(default_selected_index(6), Some(1));
    }

    #[test]
    fn clamps_and_falls_back_target_window_rects_inside_monitor() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        // Maximized window with 8px invisible border trims flush to monitor
        let maximized_raw = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1040,
        };
        assert_eq!(
            clamp_or_fit_rect_to_monitor(maximized_raw, monitor),
            monitor
        );

        // Centered 75% fallback rect
        let fallback = centered_fallback_rect(monitor);
        assert_eq!(fallback.right - fallback.left, 1440);
        assert_eq!(fallback.bottom - fallback.top, 774);
        assert_eq!(fallback.left, 240);
        assert_eq!(fallback.top, 129);
    }
}
