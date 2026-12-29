use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    OBJID_WINDOW, SetTimer, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION,
};
use windows::core::PWSTR;

/// One-shot timer ID scheduled on `NotchWindow` to debounce occlusion re-evaluation.
pub const FULLSCREEN_DEBOUNCE_TIMER_ID: usize = 2;

/// Debounce delay (ms) applied to WinEvent notifications so window dragging does not spam checks.
pub const FULLSCREEN_DEBOUNCE_MS: u32 = 150;

/// Fast re-evaluation delay (ms) fired right after `EVENT_SYSTEM_MOVESIZEEND`.
const DRAG_END_RECHECK_MS: u32 = 16;

/// Fallback timeout (ms) for the drag guard in case Windows drops `EVENT_SYSTEM_MOVESIZEEND`.
const DRAG_GUARD_TIMEOUT_MS: u64 = 3_000;

/// Vertical tolerance margin (in logical DIPs) to ENTER overlap/peek when currently unobstructed.
const OVERLAP_ENTER_TOLERANCE_Y_DIP: f32 = 6.0;

/// Vertical tolerance margin (in logical DIPs) to EXIT overlap/peek (hysteresis deadzone).
const OVERLAP_EXIT_TOLERANCE_Y_DIP: f32 = 24.0;

const EXCLUDED_SHELL_CLASSES: [&str; 7] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "ControlCenterWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
];

const TRANSIENT_SHELL_FLYOUT_CLASSES: [&str; 5] = [
    "ControlCenterWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

const EXCLUDED_CORE_WINDOW_EXES: [&str; 2] = [
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
];

/// Active `NotchWindow` HWND (`HWND.0 as isize`) receiving debounced WinEvent timer triggers.
static HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);

/// Monotonic start timestamp (ms since `MONOTONIC_EPOCH`) of an active move/size drag, or `0`.
static DRAG_START_MS: AtomicU64 = AtomicU64::new(0);
static MONOTONIC_EPOCH: OnceLock<Instant> = OnceLock::new();

fn now_monotonic_ms() -> u64 {
    let epoch = *MONOTONIC_EPOCH.get_or_init(Instant::now);
    (Instant::now().saturating_duration_since(epoch).as_millis() as u64).max(1)
}

/// Returns `true` while a window move/size drag is active (within the 3-second safety timeout).
pub fn is_window_dragging() -> bool {
    let start = DRAG_START_MS.load(Ordering::Relaxed);
    if start == 0 {
        return false;
    }
    let now = now_monotonic_ms();
    if now.saturating_sub(start) >= DRAG_GUARD_TIMEOUT_MS {
        let _ = DRAG_START_MS.compare_exchange(start, 0, Ordering::Relaxed, Ordering::Relaxed);
        return false;
    }
    true
}

/// 3-level occlusion state of the target monitor's active foreground window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOcclusion {
    /// Neither a maximized window nor a fullscreen app occupies the target monitor.
    None,
    /// A standard captioned window is maximized (`IsZoomed`), even if the taskbar is hidden.
    Maximized,
    /// Exclusive D3D fullscreen, presentation mode, or borderless fullscreen (`F11` / games / video).
    Fullscreen,
}

/// Event-driven occlusion detector backed by UI-thread `SetWinEventHook` handles
/// (`EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_LOCATIONCHANGE`, and `MOVESIZESTART`/`MOVESIZEEND`).
///
/// Guarantees `UnhookWinEvent` teardown on [`Drop`].
pub struct FullscreenMonitor {
    target_hwnd_raw: isize,
    fg_hook: Option<HWINEVENTHOOK>,
    loc_hook: Option<HWINEVENTHOOK>,
    move_size_hook: Option<HWINEVENTHOOK>,
}

impl FullscreenMonitor {
    pub fn new(notch_hwnd: HWND) -> Self {
        let raw = notch_hwnd.0 as isize;
        HOOK_TARGET_HWND.store(raw, Ordering::Relaxed);
        DRAG_START_MS.store(0, Ordering::Relaxed);

        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;

        // Install narrow exact-ID hooks so the OS only dispatches foreground switches,
        // window location changes, and move/size drag boundaries.
        let fg_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(fullscreen_win_event_proc),
                0,
                0,
                flags,
            )
        };
        let loc_hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(fullscreen_win_event_proc),
                0,
                0,
                flags,
            )
        };
        let move_size_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_MOVESIZESTART,
                EVENT_SYSTEM_MOVESIZEEND,
                None,
                Some(fullscreen_win_event_proc),
                0,
                0,
                flags,
            )
        };

        Self {
            target_hwnd_raw: raw,
            fg_hook: (!fg_hook.is_invalid()).then_some(fg_hook),
            loc_hook: (!loc_hook.is_invalid()).then_some(loc_hook),
            move_size_hook: (!move_size_hook.is_invalid()).then_some(move_size_hook),
        }
    }

    pub fn unhook(&mut self) {
        let _ = HOOK_TARGET_HWND.compare_exchange(
            self.target_hwnd_raw,
            0,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        DRAG_START_MS.store(0, Ordering::Relaxed);

        if let Some(hook) = self.fg_hook.take() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        if let Some(hook) = self.loc_hook.take() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        if let Some(hook) = self.move_size_hook.take() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    }
}

impl Drop for FullscreenMonitor {
    fn drop(&mut self) {
        self.unhook();
    }
}

unsafe extern "system" fn fullscreen_win_event_proc(
    _h_win_event_hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut delay_ms = FULLSCREEN_DEBOUNCE_MS;

        match event {
            EVENT_SYSTEM_MOVESIZESTART => {
                DRAG_START_MS.store(now_monotonic_ms(), Ordering::Relaxed);
                return;
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                DRAG_START_MS.store(0, Ordering::Relaxed);
                delay_ms = DRAG_END_RECHECK_MS;
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                // Ignore cursor moves (`OBJID_CURSOR`), child controls, and non-foreground windows.
                if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
                    return;
                }
                let fg = unsafe { GetForegroundWindow() };
                if hwnd != fg {
                    return;
                }
            }
            EVENT_SYSTEM_FOREGROUND => {}
            _ => return,
        }

        let target_raw = HOOK_TARGET_HWND.load(Ordering::Relaxed);
        if target_raw == 0 {
            return;
        }

        let target_hwnd = HWND(target_raw as *mut c_void);
        // Resets the one-shot debounce timer in place without flooding the message queue.
        let _ = unsafe { SetTimer(Some(target_hwnd), FULLSCREEN_DEBOUNCE_TIMER_ID, delay_ms, None) };
    }));
}

/// Evaluates whether the target monitor is currently occluded by a `Maximized`/top-overlapping
/// window or a true `Fullscreen` application (exclusive D3D, presentation mode, or borderless).
///
/// `currently_overlapped` controls the hysteresis deadzone (`<= +6px` to enter, `> +24px` to exit).
pub fn detect_window_occlusion(
    target_monitor: HMONITOR,
    compact_width_dip: f32,
    compact_height_dip: f32,
    dpi_scale: f32,
    currently_overlapped: bool,
) -> WindowOcclusion {
    let is_d3d_or_presentation = unsafe { SHQueryUserNotificationState() }
        .map(|quns| quns == QUNS_RUNNING_D3D_FULL_SCREEN || quns == QUNS_PRESENTATION_MODE)
        .unwrap_or(false);

    if is_d3d_or_presentation {
        return WindowOcclusion::Fullscreen;
    }

    let fg = unsafe { GetForegroundWindow() };
    if is_excluded_window(fg) || target_monitor.is_invalid() {
        return WindowOcclusion::None;
    }

    let fg_monitor = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    if fg_monitor != target_monitor {
        return WindowOcclusion::None;
    }

    let mut mon_info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(target_monitor, &mut mon_info) }.as_bool() {
        return WindowOcclusion::None;
    }

    let Some(win_rect) = query_window_bounds(fg) else {
        return WindowOcclusion::None;
    };

    let is_zoomed = unsafe { IsZoomed(fg) }.as_bool();
    let style = unsafe { GetWindowLongPtrW(fg, GWL_STYLE) } as u32;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let covers_monitor = rect_covers_monitor(win_rect, mon_info.rcMonitor);
    let overlaps_top_notch = rect_overlaps_compact_notch(
        win_rect,
        mon_info.rcMonitor,
        compact_width_dip,
        compact_height_dip,
        dpi_scale,
        currently_overlapped,
    );

    classify_window_occlusion(
        false,
        is_zoomed,
        has_caption,
        covers_monitor,
        overlaps_top_notch,
    )
}

/// Convenience helper returning `true` only when `target_monitor` is in true `Fullscreen`.
pub fn is_monitor_fullscreen(target_monitor: HMONITOR) -> bool {
    detect_window_occlusion(target_monitor, 0.0, 0.0, 1.0, false) == WindowOcclusion::Fullscreen
}

fn classify_window_occlusion(
    is_d3d_or_presentation: bool,
    is_zoomed: bool,
    has_caption: bool,
    covers_monitor: bool,
    overlaps_top_notch: bool,
) -> WindowOcclusion {
    if is_d3d_or_presentation {
        return WindowOcclusion::Fullscreen;
    }
    if covers_monitor && !has_caption {
        return WindowOcclusion::Fullscreen;
    }
    if is_zoomed || overlaps_top_notch {
        return WindowOcclusion::Maximized;
    }
    WindowOcclusion::None
}

fn query_window_bounds(hwnd: HWND) -> Option<RECT> {
    let mut dwm_rect = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut dwm_rect as *mut RECT).cast::<c_void>(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if dwm_ok && is_non_empty_rect(dwm_rect) {
        return Some(dwm_rect);
    }

    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_ok() && is_non_empty_rect(win_rect) {
        Some(win_rect)
    } else {
        None
    }
}

fn is_non_empty_rect(rect: RECT) -> bool {
    rect.right > rect.left && rect.bottom > rect.top
}

fn is_excluded_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid()
        || !unsafe { IsWindow(Some(hwnd)) }.as_bool()
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return true;
    }

    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != 0 && pid == unsafe { GetCurrentProcessId() } {
        return true;
    }

    if unsafe { IsIconic(hwnd) }.as_bool() {
        return true;
    }

    let mut class_buf = [0u16; 128];
    let copied = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if copied > 0 {
        let slice = &class_buf[..(copied as usize).min(class_buf.len())];
        let class_name = String::from_utf16_lossy(slice);
        if is_excluded_shell_class(&class_name) {
            return true;
        }
        if class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
            && query_hwnd_exe_name_lower(hwnd)
                .is_some_and(|exe| is_excluded_core_window_exe(&exe))
        {
            return true;
        }
    }

    false
}

/// Returns `true` when `hwnd` is a transient Windows shell flyout (Quick Control / Control Center,
/// Notification Center, Hidden Icons overflow, Start Menu, or Taskbar) that should never force the
/// Notch into peek mode.
pub fn is_transient_shell_flyout(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }

    let mut class_buf = [0u16; 128];
    let copied = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if copied <= 0 {
        return false;
    }
    let slice = &class_buf[..(copied as usize).min(class_buf.len())];
    let class_name = String::from_utf16_lossy(slice);
    if is_transient_shell_flyout_class(&class_name) {
        return true;
    }
    if class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
        return query_hwnd_exe_name_lower(hwnd)
            .is_some_and(|exe| is_excluded_core_window_exe(&exe));
    }
    false
}

/// Convenience helper checking whether the current foreground window is a transient shell flyout.
pub fn is_foreground_transient_shell_flyout() -> bool {
    is_transient_shell_flyout(unsafe { GetForegroundWindow() })
}

fn is_excluded_shell_class(class_name: &str) -> bool {
    EXCLUDED_SHELL_CLASSES.contains(&class_name)
}

fn is_transient_shell_flyout_class(class_name: &str) -> bool {
    TRANSIENT_SHELL_FLYOUT_CLASSES.contains(&class_name)
}

fn is_excluded_core_window_exe(exe_name: &str) -> bool {
    let lower = exe_name.to_ascii_lowercase();
    EXCLUDED_CORE_WINDOW_EXES.contains(&lower.as_str())
}

fn query_hwnd_exe_name_lower(hwnd: HWND) -> Option<String> {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let proc_handle =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(proc_handle) };
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    let file = full
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&full)
        .to_ascii_lowercase();
    if file.is_empty() { None } else { Some(file) }
}

fn rect_covers_monitor(window_rect: RECT, monitor_rect: RECT) -> bool {
    let mon_w = monitor_rect.right - monitor_rect.left;
    let mon_h = monitor_rect.bottom - monitor_rect.top;
    if mon_w <= 0 || mon_h <= 0 {
        return false;
    }

    window_rect.left <= monitor_rect.left
        && window_rect.top <= monitor_rect.top
        && window_rect.right >= monitor_rect.right
        && window_rect.bottom >= monitor_rect.bottom
}

/// Returns `true` when `window_rect` overlaps the centered top compact notch zone on
/// `monitor_rect` using hysteresis (`<= +6 DIP` to enter, `> +24 DIP` to exit).
pub(crate) fn rect_overlaps_compact_notch(
    window_rect: RECT,
    monitor_rect: RECT,
    compact_width_dip: f32,
    compact_height_dip: f32,
    dpi_scale: f32,
    currently_overlapped: bool,
) -> bool {
    if !is_non_empty_rect(window_rect)
        || !is_non_empty_rect(monitor_rect)
        || !compact_width_dip.is_finite()
        || !compact_height_dip.is_finite()
        || compact_width_dip <= 0.0
        || compact_height_dip <= 0.0
    {
        return false;
    }

    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let mon_w = monitor_rect.right - monitor_rect.left;
    let notch_w = (compact_width_dip * scale).round() as i32;
    let notch_h = (compact_height_dip * scale).round() as i32;
    let tol_dip = if currently_overlapped {
        OVERLAP_EXIT_TOLERANCE_Y_DIP
    } else {
        OVERLAP_ENTER_TOLERANCE_Y_DIP
    };
    let tol_y = (tol_dip * scale).round() as i32;

    let notch_left = monitor_rect.left + (mon_w - notch_w) / 2;
    let notch_right = notch_left + notch_w;
    let notch_top = monitor_rect.top;
    let threshold_bottom = monitor_rect.top + notch_h + tol_y;

    let horiz_overlap = window_rect.left < notch_right && window_rect.right > notch_left;
    let vert_overlap = window_rect.top <= threshold_bottom && window_rect.bottom > notch_top;
    horiz_overlap && vert_overlap
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::RECT;

    use super::{
        WindowOcclusion, classify_window_occlusion, is_excluded_core_window_exe,
        is_excluded_shell_class, is_transient_shell_flyout_class, rect_covers_monitor,
        rect_overlaps_compact_notch,
    };

    #[test]
    fn shell_desktop_and_taskbar_classes_are_excluded() {
        assert!(is_excluded_shell_class("Progman"));
        assert!(is_excluded_shell_class("WorkerW"));
        assert!(is_excluded_shell_class("Shell_TrayWnd"));
        assert!(is_excluded_shell_class("Shell_SecondaryTrayWnd"));
        assert!(is_excluded_shell_class("ControlCenterWindow"));
        assert!(is_excluded_shell_class("TopLevelWindowForOverflowXamlIsland"));
        assert!(is_excluded_shell_class("NotifyIconOverflowWindow"));
        assert!(is_transient_shell_flyout_class("ControlCenterWindow"));
        assert!(is_transient_shell_flyout_class("TopLevelWindowForOverflowXamlIsland"));
        assert!(is_transient_shell_flyout_class("NotifyIconOverflowWindow"));
        assert!(is_transient_shell_flyout_class("Shell_TrayWnd"));
        assert!(is_transient_shell_flyout_class("Shell_SecondaryTrayWnd"));
        assert!(!is_transient_shell_flyout_class("Progman"));
        assert!(is_excluded_core_window_exe("ShellExperienceHost.exe"));
        assert!(is_excluded_core_window_exe("StartMenuExperienceHost.exe"));
        assert!(!is_excluded_core_window_exe("chrome.exe"));
        assert!(!is_excluded_shell_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn rect_coverage_checks_full_monitor_not_work_area() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work_area_maximized = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let borderless_fullscreen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };

        assert!(!rect_covers_monitor(work_area_maximized, monitor));
        assert!(rect_covers_monitor(borderless_fullscreen, monitor));
    }

    #[test]
    fn classifies_maximized_vs_true_fullscreen_accurately() {
        // Exclusive D3D / presentation mode -> Fullscreen.
        assert_eq!(
            classify_window_occlusion(true, false, true, false, false),
            WindowOcclusion::Fullscreen
        );
        // Captioned window maximized even when taskbar is hidden (covers entire rcMonitor) -> Maximized.
        assert_eq!(
            classify_window_occlusion(false, true, true, true, true),
            WindowOcclusion::Maximized
        );
        // Captioned window maximized with visible taskbar -> Maximized.
        assert_eq!(
            classify_window_occlusion(false, true, true, false, true),
            WindowOcclusion::Maximized
        );
        // Borderless fullscreen game (Genshin Impact) or YouTube/F11 (no WS_CAPTION, covers rcMonitor) -> Fullscreen.
        assert_eq!(
            classify_window_occlusion(false, false, false, true, true),
            WindowOcclusion::Fullscreen
        );
        assert_eq!(
            classify_window_occlusion(false, true, false, true, true),
            WindowOcclusion::Fullscreen
        );
        // Non-maximized floating window overlapping top notch zone -> Maximized (shrinks to peek bar).
        assert_eq!(
            classify_window_occlusion(false, false, true, false, true),
            WindowOcclusion::Maximized
        );
        // Normal floating window clear of notch -> None.
        assert_eq!(
            classify_window_occlusion(false, false, true, false, false),
            WindowOcclusion::None
        );
    }

    #[test]
    fn top_notch_overlap_detects_close_windows_and_ignores_distant_ones() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // Compact notch at 100% DPI: centered [878..1042], y [0..34].
        // Enter threshold: <= 40 (+6px). Exit threshold: > 58 (+24px).
        let flush_top = RECT {
            left: 500,
            top: 0,
            right: 1400,
            bottom: 700,
        };
        let at_enter_edge = RECT {
            left: 880,
            top: 40, // notch_bottom (34) + 6
            right: 1200,
            bottom: 600,
        };
        let in_deadzone = RECT {
            left: 880,
            top: 46, // notch_bottom (34) + 12
            right: 1200,
            bottom: 600,
        };
        let past_exit_edge = RECT {
            left: 880,
            top: 59, // notch_bottom (34) + 25 (> +24)
            right: 1200,
            bottom: 600,
        };
        let side_clear = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 700,
        };

        // Enter overlap when unobstructed
        assert!(rect_overlaps_compact_notch(
            flush_top, monitor, 164.0, 34.0, 1.0, false
        ));
        assert!(rect_overlaps_compact_notch(
            at_enter_edge,
            monitor,
            164.0,
            34.0,
            1.0,
            false
        ));
        // Deadzone (+12px): does NOT enter when unobstructed, STAYS overlapped when already overlapped
        assert!(!rect_overlaps_compact_notch(
            in_deadzone,
            monitor,
            164.0,
            34.0,
            1.0,
            false
        ));
        assert!(rect_overlaps_compact_notch(
            in_deadzone,
            monitor,
            164.0,
            34.0,
            1.0,
            true
        ));
        // Past exit threshold (> +24px): exits overlap
        assert!(!rect_overlaps_compact_notch(
            past_exit_edge,
            monitor,
            164.0,
            34.0,
            1.0,
            true
        ));
        // Clear horizontally: never overlaps
        assert!(!rect_overlaps_compact_notch(
            side_clear, monitor, 164.0, 34.0, 1.0, true
        ));
    }
}
