use std::collections::VecDeque;
use std::mem::size_of;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, Once};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, GetSystemMetrics, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON, LR_SHARED,
    LoadIconW, LoadImageW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW,
    RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
    WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::win32::appbar::VisibilityMode;

const TRAY_CLASS_NAME: PCWSTR = w!("LycoShellSystemTrayWindow");
const APP_ICON_RESOURCE_ID: usize = 1;
const TRAY_ICON_RESOURCE_ID: usize = 2;
const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_ICON: u32 = WM_APP + 101;
const TRAY_TOOLTIP: &str = "lyco-shell";
const SETTINGS_EXE_NAME: &str = "lyco-settings.exe";

const CMD_OPEN_SETTINGS: usize = 1;
const CMD_SHOW_DOCK: usize = 2;
const CMD_UNSTUCK_WINDOWS: usize = 3;
const CMD_QUIT: usize = 4;
const CMD_VIS_ALWAYS_VISIBLE: usize = 5;
const CMD_VIS_AUTO_HIDE_ON_MAXIMIZE: usize = 6;
const CMD_VIS_AUTO_HIDE: usize = 7;

static REGISTER_TRAY_CLASS_ONCE: Once = Once::new();
static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_HICON: AtomicIsize = AtomicIsize::new(0);
static TRAY_ICON_ACTIVE: AtomicBool = AtomicBool::new(false);

static PENDING_TRAY_EVENTS: Mutex<VecDeque<TrayEvent>> = Mutex::new(VecDeque::new());

/// Raw event posted by the System Tray window procedure to the main shell loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// User right-clicked the `lyco-shell` System Tray icon.
    ContextMenu,
}

/// High-level action selected by the user from the System Tray popup menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    None,
    OpenSettings,
    ToggleDock,
    UnstuckWindows,
    SetVisibilityMode(VisibilityMode),
    Quit,
}

/// Pops the next queued System Tray event for the main shell loop.
pub fn pop_pending_event() -> Option<TrayEvent> {
    PENDING_TRAY_EVENTS
        .lock()
        .ok()
        .and_then(|mut queue| queue.pop_front())
}

fn push_tray_event(event: TrayEvent) {
    if let Ok(mut queue) = PENDING_TRAY_EVENTS.lock() {
        if queue.back().copied() == Some(event) {
            return;
        }
        queue.push_back(event);
    }
}

fn clear_pending_events() {
    if let Ok(mut queue) = PENDING_TRAY_EVENTS.lock() {
        queue.clear();
    }
}

/// Idempotently removes the `lyco-shell` Notification Area icon (`NIM_DELETE`).
/// Safe to invoke during normal shutdown, `Drop`, or from the panic hook.
pub fn emergency_remove_tray_icon() {
    if !TRAY_ICON_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let raw_hwnd = TRAY_HWND.load(Ordering::Acquire);
    if raw_hwnd == 0 {
        return;
    }
    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(raw_hwnd as *mut core::ffi::c_void),
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    // SAFETY: `nid` has valid `cbSize`, `hWnd`, and `uID` matching the prior `NIM_ADD`.
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    tracing::debug!("Removed lyco-shell System Tray icon (NIM_DELETE)");
}

/// Resolves `lyco-settings.exe` across installed release and local dev (`target/debug`,
/// `target/release`, `lyco-settings/src-tauri/target/...`) layouts.
fn resolve_settings_exe_path() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // 1. Same directory as `lyco-shell.exe` (installed release build).
            candidates.push(dir.join(SETTINGS_EXE_NAME));
            // 2. Local Cargo dev/release layout (`target/debug` or `target/release` -> repo root).
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                candidates.push(
                    repo_root
                        .join("lyco-settings")
                        .join("src-tauri")
                        .join("target")
                        .join("release")
                        .join(SETTINGS_EXE_NAME),
                );
                candidates.push(
                    repo_root
                        .join("lyco-settings")
                        .join("src-tauri")
                        .join("target")
                        .join("debug")
                        .join(SETTINGS_EXE_NAME),
                );
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(
            cwd.join("lyco-settings")
                .join("src-tauri")
                .join("target")
                .join("release")
                .join(SETTINGS_EXE_NAME),
        );
        candidates.push(
            cwd.join("lyco-settings")
                .join("src-tauri")
                .join("target")
                .join("debug")
                .join(SETTINGS_EXE_NAME),
        );
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(
            std::path::PathBuf::from(pf)
                .join("lyco-shell")
                .join(SETTINGS_EXE_NAME),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Launches `lyco-settings.exe` via `explorer.exe` so the settings UI runs at normal
/// Medium Integrity instead of inheriting `uiAccess="true"`.
/// Falls back to Windows Settings (`ms-settings:`) with a warning log if `lyco-settings.exe`
/// has not been built/installed yet in a dev environment.
pub fn launch_settings_app() {
    let Some(settings_path) = resolve_settings_exe_path() else {
        tracing::warn!(
            "lyco-settings.exe not found beside lyco-shell.exe, in lyco-settings/src-tauri/target, or Program Files; opening Windows Settings fallback"
        );
        crate::win32::system_status::open_windows_settings_uri("ms-settings:");
        return;
    };

    // Launch through `explorer.exe "<full_path>"` so `lyco-settings.exe` drops the
    // `uiAccess="true"` token and runs in standard Medium Integrity (required for WebView2).
    match Command::new("explorer.exe").arg(&settings_path).spawn() {
        Ok(_) => {
            tracing::info!(
                path = %settings_path.display(),
                "Launched lyco-settings.exe via explorer.exe"
            );
        }
        Err(err) => {
            tracing::warn!(
                path = %settings_path.display(),
                error = %err,
                "Failed to launch lyco-settings.exe via explorer.exe"
            );
        }
    }
}

/// Manages the persistent Windows Notification Area (`Shell_NotifyIconW`) icon and its
/// top-level hidden message window (required to receive `TaskbarCreated` broadcasts).
pub struct SystemTray {
    hwnd: HWND,
    hicon: HICON,
}

impl SystemTray {
    pub fn create() -> Result<Self, String> {
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW(SystemTray) failed: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let mut class_err: Option<String> = None;
        REGISTER_TRAY_CLASS_ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: TRAY_CLASS_NAME,
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                class_err = Some("RegisterClassExW(SystemTray) returned 0".to_owned());
            }
        });
        if let Some(err) = class_err {
            return Err(err);
        }

        // Use a hidden top-level window (NOT `HWND_MESSAGE`) so Windows delivers the
        // `TaskbarCreated` broadcast whenever `explorer.exe` restarts.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                TRAY_CLASS_NAME,
                w!("lyco-shell tray"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|err| format!("CreateWindowExW(SystemTray) failed: {err}"))?;

        let msg_tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if msg_tc != 0 {
            WM_TASKBAR_CREATED.store(msg_tc, Ordering::Release);
        }

        // Load the embedded multi-resolution application icon (resource ID 1) sized to the
        // system small-icon DPI metrics (`SM_CXSMICON` x `SM_CYSMICON`), falling back cleanly
        // to `LoadIconW` and then `IDI_APPLICATION` if unavailable.
        let hicon = load_tray_icon(hinstance);

        TRAY_HWND.store(hwnd.0 as isize, Ordering::Release);
        TRAY_HICON.store(hicon.0 as isize, Ordering::Release);

        if register_notify_icon(hwnd, hicon) {
            TRAY_ICON_ACTIVE.store(true, Ordering::SeqCst);
            tracing::info!("Registered lyco-shell System Tray icon");
        } else {
            tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed; will retry on TaskbarCreated");
            // Still mark active so `TaskbarCreated` re-registers if Explorer was restarting.
            TRAY_ICON_ACTIVE.store(true, Ordering::SeqCst);
        }

        Ok(Self { hwnd, hicon })
    }

    /// Removes the tray icon immediately (idempotent).
    pub fn remove(&mut self) {
        emergency_remove_tray_icon();
    }

    /// Displays the Win32 right-click popup menu at the current cursor position and returns
    /// the selected [`TrayAction`].
    pub fn show_context_menu(
        &self,
        dock_enabled: bool,
        visibility_mode: VisibilityMode,
    ) -> TrayAction {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return TrayAction::None;
        };
        let _menu_guard = TrayMenuGuard(hmenu);

        let show_dock_flags = MF_STRING
            | if dock_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let vis_always_flags = MF_STRING
            | if visibility_mode == VisibilityMode::AlwaysVisible {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let vis_max_flags = MF_STRING
            | if visibility_mode == VisibilityMode::AutoHideOnMaximize {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let vis_auto_flags = MF_STRING
            | if visibility_mode == VisibilityMode::AutoHide {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };

        unsafe {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_SETTINGS, w!("Open Settings"));
            let _ = AppendMenuW(hmenu, show_dock_flags, CMD_SHOW_DOCK, w!("Show Dock"));
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_UNSTUCK_WINDOWS,
                w!("Unstuck Windows"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                hmenu,
                vis_always_flags,
                CMD_VIS_ALWAYS_VISIBLE,
                w!("Always Visible"),
            );
            let _ = AppendMenuW(
                hmenu,
                vis_max_flags,
                CMD_VIS_AUTO_HIDE_ON_MAXIMIZE,
                w!("Auto-Hide on Maximize"),
            );
            let _ = AppendMenuW(hmenu, vis_auto_flags, CMD_VIS_AUTO_HIDE, w!("Auto-Hide"));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT, w!("Quit"));
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };

        // Standard Win32 System Tray popup pattern: `SetForegroundWindow` before
        // `TrackPopupMenu` and `PostMessageW(WM_NULL)` after so clicking outside dismisses it.
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
        let flags = TPM_RETURNCMD
            | TPM_LEFTALIGN
            | TPM_BOTTOMALIGN
            | TPM_NONOTIFY
            | TPM_RIGHTBUTTON;
        let cmd = unsafe { TrackPopupMenu(hmenu, flags, pt.x, pt.y, Some(0), self.hwnd, None) }.0
            as usize;
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }

        match cmd {
            CMD_OPEN_SETTINGS => TrayAction::OpenSettings,
            CMD_SHOW_DOCK => TrayAction::ToggleDock,
            CMD_UNSTUCK_WINDOWS => TrayAction::UnstuckWindows,
            CMD_VIS_ALWAYS_VISIBLE => {
                TrayAction::SetVisibilityMode(VisibilityMode::AlwaysVisible)
            }
            CMD_VIS_AUTO_HIDE_ON_MAXIMIZE => {
                TrayAction::SetVisibilityMode(VisibilityMode::AutoHideOnMaximize)
            }
            CMD_VIS_AUTO_HIDE => TrayAction::SetVisibilityMode(VisibilityMode::AutoHide),
            CMD_QUIT => TrayAction::Quit,
            _ => TrayAction::None,
        }
    }
}

impl Drop for SystemTray {
    fn drop(&mut self) {
        clear_pending_events();
        emergency_remove_tray_icon();
        TRAY_HWND.store(0, Ordering::Release);
        TRAY_HICON.store(0, Ordering::Release);
        let _ = self.hicon;

        if !self.hwnd.is_invalid() {
            if let Err(err) = unsafe { DestroyWindow(self.hwnd) } {
                tracing::warn!(
                    error = %err,
                    "DestroyWindow(SystemTray) returned an error during cleanup"
                );
            }
        }
    }
}

fn load_tray_icon(hinstance: HINSTANCE) -> HICON {
    let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

    for resource_id in [TRAY_ICON_RESOURCE_ID, APP_ICON_RESOURCE_ID] {
        if let Ok(handle) = unsafe {
            LoadImageW(
                Some(hinstance),
                PCWSTR(resource_id as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_SHARED,
            )
        } {
            if !handle.is_invalid() {
                return HICON(handle.0);
            }
        }
    }

    unsafe { LoadIconW(Some(hinstance), PCWSTR(APP_ICON_RESOURCE_ID as *const u16)) }
        .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })
        .unwrap_or_default()
}

fn register_notify_icon(hwnd: HWND, hicon: HICON) -> bool {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: hicon,
        ..Default::default()
    };

    for (dst, src) in nid.szTip.iter_mut().zip(TRAY_TOOLTIP.encode_utf16()) {
        *dst = src;
    }

    // SAFETY: `nid` is properly sized and initialized for `NIM_ADD`.
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool()
}

struct TrayMenuGuard(HMENU);

impl Drop for TrayMenuGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { DestroyMenu(self.0) };
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_ICON => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP || mouse_msg == WM_CONTEXTMENU {
                push_tray_event(TrayEvent::ContextMenu);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            emergency_remove_tray_icon();
            LRESULT(0)
        }
        other => {
            let taskbar_created = WM_TASKBAR_CREATED.load(Ordering::Acquire);
            if taskbar_created != 0 && other == taskbar_created {
                if TRAY_ICON_ACTIVE.load(Ordering::Acquire) {
                    let raw_icon = TRAY_HICON.load(Ordering::Acquire);
                    let hicon = HICON(raw_icon as *mut core::ffi::c_void);
                    if register_notify_icon(hwnd, hicon) {
                        tracing::info!(
                            "Re-registered lyco-shell System Tray icon after TaskbarCreated"
                        );
                    }
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
