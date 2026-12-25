use std::collections::HashSet;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, PostMessageW, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, SetForegroundWindow,
    ShowWindow, WM_APP,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

/// Custom Win32 message posted by `lyco-wa-notif` when a new WhatsApp Toast notification arrives.
pub const WM_APP_NOTCH_NOTIF_EVENT: u32 = WM_APP + 108;

/// Lightweight polling interval (1.25s) on the background notification listener thread.
const NOTIF_POLL_INTERVAL: Duration = Duration::from_millis(1_250);

/// Maximum character length retained for sender and message preview strings.
const MAX_SENDER_CHARS: usize = 64;
const MAX_BODY_CHARS: usize = 160;

/// Payload forwarded from the WinRT `UserNotificationListener` worker to the notch UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsAppNotification {
    pub id: u32,
    pub sender: String,
    pub body: String,
    pub unread_count: usize,
    pub aumid: Option<String>,
}

/// Returns `true` when either the app display name or AppUserModelId belongs to WhatsApp.
pub fn is_whatsapp_app(display_name: &str, aumid: &str) -> bool {
    display_name.to_ascii_lowercase().contains("whatsapp")
        || aumid.to_ascii_lowercase().contains("whatsapp")
}

/// Collapses internal newlines/whitespace and truncates safely on character boundaries.
pub fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    let mut count = 0usize;
    for ch in raw.trim().chars() {
        if ch.is_control() && !ch.is_whitespace() {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_ws && !out.is_empty() {
                if count >= max_chars {
                    break;
                }
                out.push(' ');
                count += 1;
                prev_ws = true;
            }
        } else {
            if count >= max_chars {
                break;
            }
            out.push(ch);
            count += 1;
            prev_ws = false;
        }
    }
    out.trim().to_owned()
}

/// RAII guard ensuring `RoUninitialize()` is called on worker thread exit.
struct RoMtaGuard;

impl RoMtaGuard {
    fn init() -> Result<Self, String> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|err| format!("RoInitialize(RO_INIT_MULTITHREADED) failed: {err}"))?;
        Ok(Self)
    }
}

impl Drop for RoMtaGuard {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

/// Lifecycle handle for the background `lyco-wa-notif` WinRT listener thread.
pub struct NotifWorkerHandle {
    shutdown_tx: SyncSender<()>,
    join_handle: Option<JoinHandle<()>>,
}

impl NotifWorkerHandle {
    pub fn spawn(target_hwnd: HWND) -> (Self, Receiver<WhatsAppNotification>) {
        let (shutdown_tx, shutdown_rx) = mpsc::sync_channel::<()>(1);
        let (notif_tx, notif_rx) = mpsc::channel::<WhatsAppNotification>();
        let hwnd_raw = target_hwnd.0 as isize;

        let join_handle = thread::Builder::new()
            .name("lyco-wa-notif".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    run_notif_worker(hwnd_raw, shutdown_rx, notif_tx);
                }));
                if res.is_err() {
                    tracing::error!(
                        "lyco-wa-notif worker caught a panic and exited cleanly"
                    );
                }
            })
            .ok();

        (
            Self {
                shutdown_tx,
                join_handle,
            },
            notif_rx,
        )
    }

    pub fn shutdown(&mut self) {
        let _ = self.shutdown_tx.try_send(());
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for NotifWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_notif_worker(
    hwnd_raw: isize,
    shutdown_rx: Receiver<()>,
    notif_tx: Sender<WhatsAppNotification>,
) {
    let _ro_guard = match RoMtaGuard::init() {
        Ok(g) => g,
        Err(err) => {
            tracing::warn!(error = %err, "WhatsApp notification listener disabled (WinRT init failed)");
            return;
        }
    };

    let listener = match UserNotificationListener::Current() {
        Ok(l) => l,
        Err(err) => {
            tracing::warn!(
                error = %err,
                "WinRT UserNotificationListener::Current unavailable (unpackaged app or OS restriction); WhatsApp toast notifications disabled"
            );
            return;
        }
    };

    let access = match listener.RequestAccessAsync().and_then(|op| op.join()) {
        Ok(status) => status,
        Err(err) => {
            tracing::warn!(
                error = %err,
                "WinRT UserNotificationListener::RequestAccessAsync failed; WhatsApp toast notifications disabled"
            );
            return;
        }
    };

    if access != UserNotificationListenerAccessStatus::Allowed {
        tracing::warn!(
            status = ?access,
            "Windows notification access not granted (enable Settings -> Privacy -> Notifications or packaged identity); WhatsApp toast notifications disabled"
        );
        return;
    }

    tracing::info!("WinRT UserNotificationListener active for WhatsApp Dynamic Island toasts");

    let mut seen_ids: HashSet<u32> = HashSet::new();

    // Seed `seen_ids` with any pre-existing Action Center notifications so startup stays quiet.
    if let Ok(initial) = collect_whatsapp_notifications(&listener) {
        for item in initial {
            seen_ids.insert(item.id);
        }
    }

    loop {
        match shutdown_rx.recv_timeout(NOTIF_POLL_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        let Ok(active_list) = collect_whatsapp_notifications(&listener) else {
            continue;
        };

        let active_ids: HashSet<u32> = active_list.iter().map(|n| n.id).collect();
        let unread_count = active_list.len().max(1);

        let mut newest_unseen: Option<WhatsAppNotification> = None;
        for mut item in active_list {
            if seen_ids.insert(item.id) {
                item.unread_count = unread_count;
                let replace = match newest_unseen {
                    None => true,
                    Some(ref prev) => item.id >= prev.id,
                };
                if replace {
                    newest_unseen = Some(item);
                }
            }
        }

        // Prune dismissed notification IDs so `seen_ids` stays bounded.
        seen_ids.retain(|id| active_ids.contains(id));

        if let Some(notif) = newest_unseen {
            if notif_tx.send(notif).is_ok() && hwnd_raw != 0 {
                let hwnd = HWND(hwnd_raw as *mut c_void);
                let _ = unsafe {
                    PostMessageW(Some(hwnd), WM_APP_NOTCH_NOTIF_EVENT, WPARAM(0), LPARAM(0))
                };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
        }
    }
}

fn collect_whatsapp_notifications(
    listener: &UserNotificationListener,
) -> Result<Vec<WhatsAppNotification>, windows::core::Error> {
    let list = listener
        .GetNotificationsAsync(NotificationKinds::Toast)?
        .join()?;
    let count = list.Size()?;
    let toast_template = KnownNotificationBindings::ToastGeneric()?;
    let mut results: Vec<WhatsAppNotification> = Vec::new();

    for idx in 0..count {
        let Ok(user_notif) = list.GetAt(idx) else {
            continue;
        };
        if let Some(parsed) = parse_whatsapp_notification(&user_notif, &toast_template) {
            results.push(parsed);
        }
    }

    Ok(results)
}

fn parse_whatsapp_notification(
    user_notif: &UserNotification,
    toast_template: &windows::core::HSTRING,
) -> Option<WhatsAppNotification> {
    let app_info = user_notif.AppInfo().ok()?;
    let display_name = app_info
        .DisplayInfo()
        .and_then(|d| d.DisplayName())
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let aumid = app_info
        .AppUserModelId()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();

    if !is_whatsapp_app(&display_name, &aumid) {
        return None;
    }

    let id = user_notif.Id().ok()?;
    let binding = user_notif
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(toast_template)
        .ok()?;
    let elements = binding.GetTextElements().ok()?;
    let elem_count = elements.Size().ok()?;

    let mut lines: Vec<String> = Vec::new();
    for i in 0..elem_count {
        if let Ok(elem) = elements.GetAt(i) {
            if let Ok(text) = elem.Text() {
                let s = sanitize_single_line(&text.to_string_lossy(), MAX_BODY_CHARS);
                if !s.is_empty() {
                    lines.push(s);
                }
            }
        }
    }

    let sender = lines
        .first()
        .map(|s| sanitize_single_line(s, MAX_SENDER_CHARS))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "WhatsApp".to_owned());
    let body = if lines.len() > 1 {
        sanitize_single_line(&lines[1..].join(" "), MAX_BODY_CHARS)
    } else {
        String::new()
    };

    Some(WhatsAppNotification {
        id,
        sender,
        body,
        unread_count: 1,
        aumid: if aumid.trim().is_empty() {
            None
        } else {
            Some(aumid)
        },
    })
}

struct EnumWaState {
    found: Option<HWND>,
    fallback_title_hwnd: Option<HWND>,
}

unsafe extern "system" fn enum_whatsapp_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state_ptr = lparam.0 as *mut EnumWaState;
    if state_ptr.is_null() {
        return BOOL(0);
    }
    let state = unsafe { &mut *state_ptr };

    if !unsafe { IsWindowVisible(hwnd) }.as_bool() && !unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    if title_len <= 0 {
        return BOOL(1);
    }
    let mut title_buf = vec![0u16; (title_len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
    let title = if copied > 0 {
        String::from_utf16_lossy(&title_buf[..copied as usize])
    } else {
        return BOOL(1);
    };
    let title_lower = title.to_ascii_lowercase();
    if !title_lower.contains("whatsapp") {
        return BOOL(1);
    }

    // Prefer native WhatsApp Desktop executable or UWP ApplicationFrameHost over browser tabs.
    let mut pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != 0 {
        if let Ok(proc_handle) =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        {
            let mut path_buf = [0u16; 512];
            let mut path_len = path_buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    proc_handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(path_buf.as_mut_ptr()),
                    &mut path_len,
                )
            }
            .is_ok();
            let _ = unsafe { CloseHandle(proc_handle) };
            if ok && path_len > 0 {
                let exe_lower =
                    String::from_utf16_lossy(&path_buf[..path_len as usize]).to_ascii_lowercase();
                if exe_lower.contains("whatsapp")
                    || (exe_lower.ends_with("applicationframehost.exe")
                        && title_lower.trim() == "whatsapp")
                {
                    state.found = Some(hwnd);
                    return BOOL(0);
                }
            }
        }
    }

    if state.fallback_title_hwnd.is_none() {
        state.fallback_title_hwnd = Some(hwnd);
    }
    BOOL(1)
}

/// Focuses an already-running WhatsApp Desktop window, or launches it via AUMID / `whatsapp:` URI
/// on a short detached background thread so the Win32 UI thread is never blocked.
pub fn focus_or_launch_whatsapp(aumid: Option<String>) {
    let _ = thread::Builder::new()
        .name("lyco-wa-focus".to_owned())
        .spawn(move || {
            let mut enum_state = EnumWaState {
                found: None,
                fallback_title_hwnd: None,
            };
            let _ = unsafe {
                EnumWindows(
                    Some(enum_whatsapp_window_proc),
                    LPARAM(&mut enum_state as *mut EnumWaState as isize),
                )
            };

            if let Some(target) = enum_state.found.or(enum_state.fallback_title_hwnd) {
                unsafe {
                    if IsIconic(target).as_bool() {
                        let _ = ShowWindow(target, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(target, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(target);
                }
                return;
            }

            // Fallback: launch via AUMID (`shell:AppsFolder\<AUMID>`) or `whatsapp:` protocol URI.
            if let Some(ref id) = aumid {
                let trimmed = id.trim();
                if !trimmed.is_empty() && !trimmed.contains(['\r', '\n', '\0']) {
                    let apps_uri = format!("shell:AppsFolder\\{trimmed}");
                    let mut wide: Vec<u16> = apps_uri.encode_utf16().collect();
                    wide.push(0);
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
                    if (res.0 as isize) > 32 {
                        return;
                    }
                }
            }

            let _ = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    w!("whatsapp:"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
        });
}

#[cfg(test)]
mod tests {
    use super::{is_whatsapp_app, sanitize_single_line};

    #[test]
    fn whatsapp_filter_matches_display_name_or_aumid_case_insensitively() {
        assert!(is_whatsapp_app("WhatsApp", ""));
        assert!(is_whatsapp_app("WhatsApp Beta", ""));
        assert!(is_whatsapp_app(
            "",
            "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"
        ));
        assert!(!is_whatsapp_app("Telegram Desktop", "Telegram.TelegramDesktop"));
        assert!(!is_whatsapp_app("Discord", "com.squirrel.Discord.Discord"));
    }

    #[test]
    fn sanitize_single_line_collapses_newlines_and_caps_chars() {
        assert_eq!(
            sanitize_single_line("  Halo\r\n   semua\tapa kabar?  ", 64),
            "Halo semua apa kabar?"
        );
        assert_eq!(sanitize_single_line("abcdefghij", 5), "abcde");
    }
}
