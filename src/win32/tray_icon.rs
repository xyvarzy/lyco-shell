use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Once;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, HICON, HMENU, IDI_APPLICATION, LoadIconW, MF_CHECKED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SW_SHOWNORMAL, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_ENDSESSION, WM_NULL, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::config::{self, ThemePreference};
use crate::win32::dock;

const TRAY_WINDOW_CLASS_NAME: PCWSTR = w!("LycoShellTrayWindow");
const TRAY_TOOLTIP_TEXT: &str = "lyco-shell";
const TRAY_ICON_ID: u32 = 1;

/// Custom `WM_APP` callback message delivered by `Shell_NotifyIconW` on tray icon interaction.
pub const WM_APP_TRAY_ICON: u32 = WM_APP + 10;

/// Windows Registry key and value name for Auto-Start on Windows Login.
const AUTOSTART_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const AUTOSTART_VALUE_NAME: PCWSTR = w!("lyco-shell");

static REGISTER_TRAY_CLASS_ONCE: Once = Once::new();

/// Stores the active tray owner `HWND` (as `isize`) so `emergency_remove_tray_icon()`
/// can safely invoke `Shell_NotifyIconW(NIM_DELETE, ...)` from panic hooks or shutdown handlers.
static ACTIVE_TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

/// Broadcast message ID registered for `"TaskbarCreated"` so Explorer restarts re-add the tray icon.
static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Events posted by `tray_wnd_proc` to be handled safely on the main UI loop outside `WndProc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// User right-clicked the system tray icon.
    ShowContextMenu,
    /// Explorer restarted (`TaskbarCreated`); re-register the tray icon.
    RecreateIcon,
}

/// High-level actions returned after the user selects an item from the tray popup menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    None,
    /// User toggled "Use lyco-shell Dock" (Dock mode vs Native Windows Taskbar mode).
    ToggleDockEnabled,
    /// User picked a Dock color theme ("System (Auto)" / "Dark" / "Light").
    SetTheme(ThemePreference),
    /// User clicked "Restore Windows Taskbar".
    RestoreWindowsTaskbar,
    /// User clicked "Quit lyco-shell".
    QuitShell,
}

thread_local! {
    static TRAY_EVENTS: RefCell<VecDeque<TrayEvent>> = const { RefCell::new(VecDeque::new()) };
}

/// Pops the next queued [`TrayEvent`] emitted by `tray_wnd_proc`.
pub fn pop_pending_event() -> Option<TrayEvent> {
    TRAY_EVENTS.with(|cell| cell.borrow_mut().pop_front())
}

fn push_tray_event(event: TrayEvent) {
    TRAY_EVENTS.with(|cell| {
        let mut q = cell.borrow_mut();
        if q.back().copied() == Some(event) {
            return;
        }
        q.push_back(event);
    });
}

fn clear_pending_events() {
    TRAY_EVENTS.with(|cell| cell.borrow_mut().clear());
}

struct MenuGuard(HMENU);

impl Drop for MenuGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned popup `HMENU` created via `CreatePopupMenu`.
            let _ = unsafe { DestroyMenu(self.0) };
        }
    }
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned registry key handle opened via `RegOpenKeyExW`.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}

/// Native Win32 System Tray icon (`Shell_NotifyIconW`) backed by a lightweight hidden
/// top-level `WS_POPUP` window so `TrackPopupMenuEx` and session-end messages work reliably.
pub struct SystemTrayIcon {
    hwnd: HWND,
    icon: HICON,
}

impl SystemTrayIcon {
    /// Creates the hidden tray message window and registers the tray icon via `Shell_NotifyIconW`.
    pub fn create() -> Result<Self, String> {
        dock::enable_dark_mode_menus();

        // SAFETY: `GetModuleHandleW(None)` returns the current executable module handle.
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW failed for tray icon: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let mut class_err: Option<String> = None;
        REGISTER_TRAY_CLASS_ONCE.call_once(|| {
            // SAFETY: Registers the standard Explorer restart notification message.
            let msg_id = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            WM_TASKBAR_CREATED.store(msg_id, Ordering::Relaxed);

            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: TRAY_WINDOW_CLASS_NAME,
                ..Default::default()
            };
            // SAFETY: `wc` is a valid `WNDCLASSEXW` with a static wide class name.
            if unsafe { RegisterClassExW(&wc) } == 0 {
                class_err = Some("RegisterClassExW failed for LycoShellTrayWindow".to_owned());
            }
        });
        if let Some(err) = class_err {
            return Err(err);
        }

        // SAFETY: Creates a hidden 0x0 top-level tool window to own the tray icon and popup menu.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                TRAY_WINDOW_CLASS_NAME,
                w!("lyco-shell tray"),
                WS_POPUP,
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
        .map_err(|err| format!("CreateWindowExW failed for tray window: {err}"))?;

        let icon = load_tray_icon(hinstance);
        let tray = Self { hwnd, icon };
        tray.add_icon();
        Ok(tray)
    }

    /// Adds (or re-adds after Explorer restart) the tray icon via `Shell_NotifyIconW(NIM_ADD, ...)`.
    pub fn add_icon(&self) {
        let nid = build_notify_icon_data(self.hwnd, self.icon);
        // SAFETY: `nid` has `cbSize` set and points to valid handles and NUL-terminated `szTip`.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
        if added {
            ACTIVE_TRAY_HWND.store(self.hwnd.0 as isize, Ordering::SeqCst);
            tracing::info!("Registered system tray icon (Shell_NotifyIconW)");
        } else {
            tracing::warn!("Shell_NotifyIconW(NIM_ADD) returned false");
        }
    }

    /// Displays the Dark-Mode-enabled Win32 context menu at the cursor position and executes
    /// the selected command.
    pub fn show_context_menu(
        &self,
        config_path: &Path,
        dock_enabled: bool,
        theme_pref: ThemePreference,
    ) -> TrayAction {
        const CMD_USE_DOCK: usize = 1;
        const CMD_THEME_SYSTEM: usize = 2;
        const CMD_THEME_DARK: usize = 3;
        const CMD_THEME_LIGHT: usize = 4;
        const CMD_THEME_ACRYLIC: usize = 5;
        const CMD_THEME_TRANSLUCENT: usize = 6;
        const CMD_AUTOSTART: usize = 7;
        const CMD_RESTORE_TASKBAR: usize = 8;
        const CMD_OPEN_CONFIG: usize = 9;
        const CMD_OPEN_LOG: usize = 10;
        const CMD_QUIT_SHELL: usize = 11;

        dock::enable_dark_mode_menus();

        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return TrayAction::None;
        };
        let _menu_guard = MenuGuard(hmenu);

        let dock_flags = MF_STRING
            | if dock_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let theme_flag = |target: ThemePreference| {
            MF_STRING
                | if theme_pref == target {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
        };
        let autostart_enabled = is_autostart_enabled();
        let autostart_flags = MF_STRING
            | if autostart_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };

        // SAFETY: `hmenu` is a valid popup menu handle with static wide labels.
        unsafe {
            let _ = AppendMenuW(
                hmenu,
                dock_flags,
                CMD_USE_DOCK,
                w!("Use lyco-shell Dock"),
            );

            if let Ok(theme_submenu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    theme_submenu,
                    theme_flag(ThemePreference::System),
                    CMD_THEME_SYSTEM,
                    w!("System (Auto)"),
                );
                let _ = AppendMenuW(
                    theme_submenu,
                    theme_flag(ThemePreference::Dark),
                    CMD_THEME_DARK,
                    w!("Dark"),
                );
                let _ = AppendMenuW(
                    theme_submenu,
                    theme_flag(ThemePreference::Light),
                    CMD_THEME_LIGHT,
                    w!("Light"),
                );
                let _ = AppendMenuW(
                    theme_submenu,
                    theme_flag(ThemePreference::Acrylic),
                    CMD_THEME_ACRYLIC,
                    w!("Acrylic (Liquid Glass)"),
                );
                let _ = AppendMenuW(
                    theme_submenu,
                    theme_flag(ThemePreference::Translucent),
                    CMD_THEME_TRANSLUCENT,
                    w!("Translucent (Icons Only)"),
                );
                // Ownership of `theme_submenu` transfers to `hmenu` on `AppendMenuW(MF_POPUP)`.
                if AppendMenuW(
                    hmenu,
                    MF_POPUP,
                    theme_submenu.0 as usize,
                    w!("Dock Theme"),
                )
                .is_err()
                {
                    let _ = DestroyMenu(theme_submenu);
                }
            }

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                hmenu,
                autostart_flags,
                CMD_AUTOSTART,
                w!("Auto-Start on Windows Login"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_RESTORE_TASKBAR,
                w!("Restore Windows Taskbar"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_OPEN_CONFIG,
                w!("Open config.toml"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_OPEN_LOG,
                w!("Open Log File"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_QUIT_SHELL,
                w!("Quit lyco-shell"),
            );
        }

        let mut pt = POINT::default();
        // SAFETY: Retrieves current screen cursor coordinates for popup placement.
        let _ = unsafe { GetCursorPos(&mut pt) };

        // Win32 requirement: set the tray owner window as foreground before `TrackPopupMenuEx`
        // and post `WM_NULL` afterward so clicking outside dismisses the menu cleanly.
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
        let flags = (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_NONOTIFY).0;
        let cmd = unsafe { TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, self.hwnd, None) }.0 as usize;
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }

        match cmd {
            CMD_USE_DOCK => TrayAction::ToggleDockEnabled,
            CMD_THEME_SYSTEM => TrayAction::SetTheme(ThemePreference::System),
            CMD_THEME_DARK => TrayAction::SetTheme(ThemePreference::Dark),
            CMD_THEME_LIGHT => TrayAction::SetTheme(ThemePreference::Light),
            CMD_THEME_ACRYLIC => TrayAction::SetTheme(ThemePreference::Acrylic),
            CMD_THEME_TRANSLUCENT => TrayAction::SetTheme(ThemePreference::Translucent),
            CMD_AUTOSTART => {
                let target = !autostart_enabled;
                if let Err(err) = set_autostart_enabled(target) {
                    tracing::error!(
                        enabled = target,
                        error = %err,
                        "Failed to update Windows Auto-Start registry entry"
                    );
                } else {
                    tracing::info!(
                        enabled = target,
                        "Updated Windows Auto-Start on Login registry entry"
                    );
                }
                TrayAction::None
            }
            CMD_RESTORE_TASKBAR => {
                dock::force_restore_windows_taskbar();
                tracing::info!("Manually restored Windows Taskbar from system tray menu");
                TrayAction::RestoreWindowsTaskbar
            }
            CMD_OPEN_CONFIG => {
                let path_str = config_path.to_string_lossy();
                open_path_with_default_app(&path_str);
                TrayAction::None
            }
            CMD_OPEN_LOG => {
                let log_path = config::log_file_path();
                let path_str = log_path.to_string_lossy();
                open_path_with_default_app(&path_str);
                TrayAction::None
            }
            CMD_QUIT_SHELL => {
                dock::force_restore_windows_taskbar();
                emergency_remove_tray_icon();
                tracing::info!("Quit lyco-shell triggered from system tray menu");
                TrayAction::QuitShell
            }
            _ => TrayAction::None,
        }
    }
}

impl Drop for SystemTrayIcon {
    fn drop(&mut self) {
        emergency_remove_tray_icon();
        clear_pending_events();
        if !self.hwnd.0.is_null() {
            // SAFETY: `SystemTrayIcon` uniquely owns `self.hwnd`.
            if let Err(err) = unsafe { DestroyWindow(self.hwnd) } {
                tracing::warn!(error = %err, "DestroyWindow failed for tray window");
            } else {
                tracing::debug!("Destroyed system tray window");
            }
        }
    }
}

/// Idempotently removes the system tray icon via `Shell_NotifyIconW(NIM_DELETE, ...)`
/// so no ghost icon remains in the Windows notification area.
/// Safe to invoke from `Drop`, panic hooks, `WM_ENDSESSION`, or `WM_CLOSE`.
pub fn emergency_remove_tray_icon() {
    let raw_hwnd = ACTIVE_TRAY_HWND.swap(0, Ordering::SeqCst);
    if raw_hwnd == 0 {
        return;
    }

    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(raw_hwnd as *mut c_void),
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    // SAFETY: `nid` identifies the registered tray icon by `(hWnd, uID)`.
    let removed = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) }.as_bool();
    if removed {
        tracing::debug!("Removed system tray icon (NIM_DELETE)");
    }
}

/// Checks whether `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\lyco-shell` exists.
pub fn is_autostart_enabled() -> bool {
    let mut hkey = HKEY::default();
    // SAFETY: Opens HKCU Run key read-only to check value presence.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            AUTOSTART_SUBKEY,
            None,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = RegKeyGuard(hkey);

    // SAFETY: Queries whether the `lyco-shell` value exists without allocating a data buffer.
    let query_status =
        unsafe { RegQueryValueExW(hkey, AUTOSTART_VALUE_NAME, None, None, None, None) };
    query_status == ERROR_SUCCESS
}

/// Adds or removes `lyco-shell` in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
/// pointing to `std::env::current_exe()`.
pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
    let mut hkey = HKEY::default();
    // SAFETY: Opens HKCU Run key with `KEY_SET_VALUE` to write or delete the startup value.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            AUTOSTART_SUBKEY,
            None,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("RegOpenKeyExW(Run) failed with {status:?}"));
    }
    let _guard = RegKeyGuard(hkey);

    if enable {
        let exe_path = std::env::current_exe()
            .map_err(|err| format!("std::env::current_exe() failed: {err}"))?;
        let quoted = format!("\"{}\"", exe_path.to_string_lossy());
        let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a valid aligned `Vec<u16>`; reinterpreting as bytes preserves exact UTF-16LE layout.
        let bytes =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };

        let set_status = unsafe {
            RegSetValueExW(hkey, AUTOSTART_VALUE_NAME, None, REG_SZ, Some(bytes))
        };
        if set_status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW(lyco-shell) failed with {set_status:?}"));
        }
    } else {
        let del_status = unsafe { RegDeleteValueW(hkey, AUTOSTART_VALUE_NAME) };
        // Treat "already deleted" (`ERROR_FILE_NOT_FOUND` = 2) as success.
        if del_status != ERROR_SUCCESS && del_status.0 != 2 {
            return Err(format!(
                "RegDeleteValueW(lyco-shell) failed with {del_status:?}"
            ));
        }
    }

    Ok(())
}

fn load_tray_icon(hinstance: HINSTANCE) -> HICON {
    // Try loading embedded application icon resource (ID 1) first, then fall back to `IDI_APPLICATION`.
    if let Ok(app_icon) = unsafe { LoadIconW(Some(hinstance), PCWSTR(1 as *const u16)) } {
        if !app_icon.is_invalid() {
            return app_icon;
        }
    }
    unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default()
}

fn build_notify_icon_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut tip = [0u16; 128];
    for (dst, src) in tip
        .iter_mut()
        .take(127)
        .zip(TRAY_TOOLTIP_TEXT.encode_utf16())
    {
        *dst = src;
    }

    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY_ICON,
        hIcon: icon,
        szTip: tip,
        ..Default::default()
    }
}

fn open_path_with_default_app(path: &str) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and lives across the synchronous `ShellExecuteW` call.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        tracing::warn!(
            path = trimmed,
            code = res.0 as isize,
            "ShellExecuteW failed to open file from system tray"
        );
    } else {
        tracing::info!(path = trimmed, "Opened file via ShellExecuteW from system tray");
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let taskbar_created = WM_TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar_created != 0 && msg == taskbar_created {
            push_tray_event(TrayEvent::RecreateIcon);
            return LRESULT(0);
        }

        match msg {
            WM_APP_TRAY_ICON => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_RBUTTONUP || mouse_msg == WM_CONTEXTMENU {
                    push_tray_event(TrayEvent::ShowContextMenu);
                }
                LRESULT(0)
            }
            WM_QUERYENDSESSION => {
                // Allow Windows shutdown/restart to proceed cleanly.
                LRESULT(1)
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    crate::shell::emergency_restore_staged_windows();
                    dock::force_restore_windows_taskbar();
                    emergency_remove_tray_icon();
                    unsafe { PostQuitMessage(0) };
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                crate::shell::emergency_restore_staged_windows();
                dock::force_restore_windows_taskbar();
                emergency_remove_tray_icon();
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }));

    match outcome {
        Ok(res) => res,
        Err(_) => {
            tracing::error!(msg, "Caught panic in tray_wnd_proc FFI callback");
            LRESULT(0)
        }
    }
}
