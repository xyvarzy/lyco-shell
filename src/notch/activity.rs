use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, PostMessageW, WM_APP,
};
use windows::core::{BOOL, PWSTR};

use super::tasks::{days_to_ymd, format_ymd, parse_ymd, ymd_to_days};
use super::translate::encode_json_string;

/// Custom Win32 message posted by `lyco-activity` when an updated Screen Time snapshot is ready.
pub const WM_APP_NOTCH_ACTIVITY_EVENT: u32 = WM_APP + 109;

/// Polling cadence (~1 second) on the background activity tracker thread.
const ACTIVITY_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Anti-AFK idle threshold: pause recording after 3 minutes without keyboard/mouse input.
const AFK_IDLE_THRESHOLD_MS: u32 = 3 * 60 * 1_000;

/// Sleep/hibernate guard: ignore tick deltas larger than 10 seconds.
const MAX_VALID_TICK_SECS: u64 = 10;

/// Periodic disk flush interval (30 seconds when dirty; also flushed on shutdown).
const SAVE_FLUSH_INTERVAL: Duration = Duration::from_secs(30);

/// Number of calendar days retained in `%APPDATA%\lyco-shell\activity.json`.
const ACTIVITY_RETENTION_DAYS: i64 = 30;

/// Time range filter toggled in the Screen Time notch header (`Today · Week`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityRange {
    #[default]
    Today,
    Week,
}

/// Aggregated usage entry for one Windows application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUsageSummary {
    pub app_key: String,
    pub display_name: String,
    pub exe_path: String,
    pub seconds: u64,
}

/// Snapshot of Today and 7-day Week usage forwarded from `lyco-activity` to the UI thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivitySnapshot {
    pub today_total_secs: u64,
    pub today_apps: Vec<AppUsageSummary>,
    pub week_total_secs: u64,
    pub week_apps: Vec<AppUsageSummary>,
}

impl ActivitySnapshot {
    pub fn summary_for(&self, range: ActivityRange) -> (u64, &[AppUsageSummary]) {
        match range {
            ActivityRange::Today => (self.today_total_secs, &self.today_apps),
            ActivityRange::Week => (self.week_total_secs, &self.week_apps),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredAppUsage {
    display_name: String,
    exe_path: String,
    seconds: u64,
}

/// Per-date (`YYYY-MM-DD`) local usage ledger persisted to `%APPDATA%\lyco-shell\activity.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivityStore {
    days: BTreeMap<String, BTreeMap<String, StoredAppUsage>>,
}

impl ActivityStore {
    pub fn load_from_disk() -> Self {
        let Some(path) = activity_json_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        parse_activity_json(&raw)
    }

    pub fn save_to_disk(&self) {
        let Some(path) = activity_json_path() else {
            return;
        };
        write_activity_json_file(&path, &serialize_activity_json(self));
    }

    pub fn record_seconds(
        &mut self,
        date_iso: &str,
        app_key: &str,
        display_name: &str,
        exe_path: &str,
        secs: u64,
    ) {
        if secs == 0 || app_key.is_empty() || date_iso.is_empty() {
            return;
        }
        let day_map = self.days.entry(date_iso.to_owned()).or_default();
        if let Some(entry) = day_map.get_mut(app_key) {
            entry.seconds = entry.seconds.saturating_add(secs);
            if !display_name.is_empty() {
                entry.display_name = display_name.to_owned();
            }
            if !exe_path.is_empty() {
                entry.exe_path = exe_path.to_owned();
            }
        } else {
            day_map.insert(
                app_key.to_owned(),
                StoredAppUsage {
                    display_name: display_name.to_owned(),
                    exe_path: exe_path.to_owned(),
                    seconds: secs,
                },
            );
        }
    }

    /// Removes entries older than [`ACTIVITY_RETENTION_DAYS`] relative to `today_ymd`.
    pub fn prune_old_days(&mut self, today_ymd: (i32, u32, u32)) {
        let today_ord = ymd_to_days(today_ymd.0, today_ymd.1, today_ymd.2);
        self.days.retain(|date_key, apps| {
            if apps.is_empty() {
                return false;
            }
            match parse_ymd(date_key) {
                Some((y, m, d)) => today_ord - ymd_to_days(y, m, d) <= ACTIVITY_RETENTION_DAYS,
                None => false,
            }
        });
    }

    /// Builds a sorted [`ActivitySnapshot`] for `today_ymd` (Today + rolling 7-day Week).
    pub fn build_snapshot(&self, today_ymd: (i32, u32, u32)) -> ActivitySnapshot {
        let today_iso = format_ymd(today_ymd.0, today_ymd.1, today_ymd.2);
        let (today_total_secs, today_apps) = self.aggregate_dates(&[today_iso]);

        let today_ord = ymd_to_days(today_ymd.0, today_ymd.1, today_ymd.2);
        let mut week_dates: Vec<String> = Vec::with_capacity(7);
        for offset in 0..7 {
            let (y, m, d) = days_to_ymd(today_ord - offset);
            week_dates.push(format_ymd(y, m, d));
        }
        let (week_total_secs, week_apps) = self.aggregate_dates(&week_dates);

        ActivitySnapshot {
            today_total_secs,
            today_apps,
            week_total_secs,
            week_apps,
        }
    }

    fn aggregate_dates(&self, dates: &[String]) -> (u64, Vec<AppUsageSummary>) {
        let mut merged: HashMap<String, AppUsageSummary> = HashMap::new();
        let mut total_secs: u64 = 0;

        for date in dates {
            let Some(day_map) = self.days.get(date) else {
                continue;
            };
            for (key, entry) in day_map {
                if entry.seconds == 0 {
                    continue;
                }
                total_secs = total_secs.saturating_add(entry.seconds);
                if let Some(existing) = merged.get_mut(key) {
                    existing.seconds = existing.seconds.saturating_add(entry.seconds);
                    if existing.exe_path.is_empty() && !entry.exe_path.is_empty() {
                        existing.exe_path = entry.exe_path.clone();
                    }
                    if existing.display_name.is_empty() && !entry.display_name.is_empty() {
                        existing.display_name = entry.display_name.clone();
                    }
                } else {
                    merged.insert(
                        key.clone(),
                        AppUsageSummary {
                            app_key: key.clone(),
                            display_name: entry.display_name.clone(),
                            exe_path: entry.exe_path.clone(),
                            seconds: entry.seconds,
                        },
                    );
                }
            }
        }

        let mut list: Vec<AppUsageSummary> = merged.into_values().collect();
        list.sort_by(|a, b| {
            b.seconds
                .cmp(&a.seconds)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        (total_secs, list)
    }
}

/// Returns `%APPDATA%\lyco-shell\activity.json` (disabled under `cargo test` to isolate tests).
pub fn activity_json_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let appdata = std::env::var("APPDATA").ok()?;
    let trimmed = appdata.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(trimmed)
            .join("lyco-shell")
            .join("activity.json"),
    )
}

fn write_activity_json_file(path: &Path, json: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp_path = path.with_extension("json.tmp");
    if fs::write(&tmp_path, json.as_bytes()).is_ok() {
        if fs::rename(&tmp_path, path).is_err() {
            let _ = fs::write(path, json.as_bytes());
            let _ = fs::remove_file(&tmp_path);
        }
    } else {
        let _ = fs::write(path, json.as_bytes());
    }
}

/// Formats seconds cleanly for Screen Time display (`4h 32m`, `14m`, `45s`, or `0m`).
pub fn format_activity_duration(total_secs: u64) -> String {
    if total_secs == 0 {
        return "0m".to_owned();
    }
    if total_secs < 60 {
        return format!("{total_secs}s");
    }
    let total_mins = total_secs / 60;
    let hrs = total_mins / 60;
    let mins = total_mins % 60;
    if hrs > 0 {
        if mins > 0 {
            format!("{hrs}h {mins}m")
        } else {
            format!("{hrs}h")
        }
    } else {
        format!("{mins}m")
    }
}

/// Returns `true` for internal/system shell processes that should never appear in Screen Time.
pub fn is_ignored_process(exe_name_lower: &str) -> bool {
    let name = exe_name_lower.trim();
    name.is_empty()
        || matches!(
            name,
            "lyco-shell.exe"
                | "lyco-settings.exe"
                | "lyco-notch.exe"
                | "lockapp.exe"
                | "searchhost.exe"
                | "searchapp.exe"
                | "shellexperiencehost.exe"
                | "startmenuexperiencehost.exe"
                | "textinputhost.exe"
                | "screenclippinghost.exe"
                | "dwm.exe"
                | "csrss.exe"
                | "winlogon.exe"
                | "logonui.exe"
                | "idle"
        )
}

/// Converts a raw executable filename (e.g. `"code.exe"`) into a clean user-facing app name.
pub fn friendly_app_name(exe_name: &str) -> String {
    let lower = exe_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "code.exe" | "code - insiders.exe" => return "VS Code".to_owned(),
        "chrome.exe" => return "Google Chrome".to_owned(),
        "msedge.exe" => return "Microsoft Edge".to_owned(),
        "firefox.exe" => return "Firefox".to_owned(),
        "brave.exe" => return "Brave".to_owned(),
        "opera.exe" => return "Opera".to_owned(),
        "arc.exe" => return "Arc".to_owned(),
        "discord.exe" => return "Discord".to_owned(),
        "whatsapp.exe" => return "WhatsApp".to_owned(),
        "telegram.exe" => return "Telegram".to_owned(),
        "slack.exe" => return "Slack".to_owned(),
        "spotify.exe" => return "Spotify".to_owned(),
        "windowsterminal.exe" => return "Terminal".to_owned(),
        "wt.exe" => return "Terminal".to_owned(),
        "powershell.exe" | "pwsh.exe" => return "PowerShell".to_owned(),
        "cmd.exe" => return "Command Prompt".to_owned(),
        "explorer.exe" => return "File Explorer".to_owned(),
        "notepad.exe" => return "Notepad".to_owned(),
        "antigravity.exe" => return "Antigravity".to_owned(),
        "cursor.exe" => return "Cursor".to_owned(),
        "windsurf.exe" => return "Windsurf".to_owned(),
        "figma.exe" => return "Figma".to_owned(),
        "notion.exe" => return "Notion".to_owned(),
        "obsidian.exe" => return "Obsidian".to_owned(),
        "winword.exe" => return "Word".to_owned(),
        "excel.exe" => return "Excel".to_owned(),
        "powerpnt.exe" => return "PowerPoint".to_owned(),
        "onenote.exe" => return "OneNote".to_owned(),
        "obs64.exe" | "obs32.exe" => return "OBS Studio".to_owned(),
        "vlc.exe" => return "VLC".to_owned(),
        "steam.exe" | "steamwebhelper.exe" => return "Steam".to_owned(),
        "devenv.exe" => return "Visual Studio".to_owned(),
        "idea64.exe" => return "IntelliJ IDEA".to_owned(),
        "rustrover64.exe" => return "RustRover".to_owned(),
        "pycharm64.exe" => return "PyCharm".to_owned(),
        "postman.exe" => return "Postman".to_owned(),
        "ms-teams.exe" | "teams.exe" => return "Microsoft Teams".to_owned(),
        "zoom.exe" => return "Zoom".to_owned(),
        "photoshop.exe" => return "Photoshop".to_owned(),
        "blender.exe" => return "Blender".to_owned(),
        _ => {}
    }

    let stem = exe_name
        .trim()
        .strip_suffix(".exe")
        .or_else(|| exe_name.trim().strip_suffix(".EXE"))
        .unwrap_or(exe_name.trim());
    if stem.is_empty() {
        return "App".to_owned();
    }

    let mut out = String::with_capacity(stem.len());
    let mut cap_next = true;
    for ch in stem.chars() {
        if ch == '_' || ch == '-' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            cap_next = true;
        } else if cap_next {
            for up in ch.to_uppercase() {
                out.push(up);
            }
            cap_next = false;
        } else {
            out.push(ch);
        }
    }
    let cleaned = out.trim();
    if cleaned.is_empty() {
        stem.to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Lifecycle handle for the background `lyco-activity` Screen Time tracker thread.
pub struct ActivityWorkerHandle {
    shutdown_tx: SyncSender<()>,
    join_handle: Option<JoinHandle<()>>,
}

impl ActivityWorkerHandle {
    pub fn spawn(target_hwnd: HWND) -> (Self, Receiver<ActivitySnapshot>) {
        let (shutdown_tx, shutdown_rx) = mpsc::sync_channel::<()>(1);
        let (snap_tx, snap_rx) = mpsc::channel::<ActivitySnapshot>();
        let hwnd_raw = target_hwnd.0 as isize;

        let join_handle = thread::Builder::new()
            .name("lyco-activity".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    run_activity_worker(hwnd_raw, shutdown_rx, snap_tx);
                }));
                if res.is_err() {
                    tracing::error!(
                        "lyco-activity worker caught a panic and exited cleanly"
                    );
                }
            })
            .ok();

        (
            Self {
                shutdown_tx,
                join_handle,
            },
            snap_rx,
        )
    }

    pub fn shutdown(&mut self) {
        let _ = self.shutdown_tx.try_send(());
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ActivityWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn current_local_ymd() -> (i32, u32, u32) {
    let st = unsafe { GetLocalTime() };
    (
        st.wYear as i32,
        (st.wMonth as u32).clamp(1, 12),
        (st.wDay as u32).clamp(1, 31),
    )
}

fn send_snapshot(hwnd_raw: isize, snap_tx: &Sender<ActivitySnapshot>, snapshot: ActivitySnapshot) {
    if snap_tx.send(snapshot).is_ok() && hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let _ = unsafe {
            PostMessageW(
                Some(hwnd),
                WM_APP_NOTCH_ACTIVITY_EVENT,
                WPARAM(0),
                LPARAM(0),
            )
        };
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
}

fn run_activity_worker(
    hwnd_raw: isize,
    shutdown_rx: Receiver<()>,
    snap_tx: Sender<ActivitySnapshot>,
) {
    let mut store = ActivityStore::load_from_disk();
    let initial_ymd = current_local_ymd();
    store.prune_old_days(initial_ymd);
    send_snapshot(hwnd_raw, &snap_tx, store.build_snapshot(initial_ymd));

    let mut last_tick = Instant::now();
    let mut last_save = Instant::now();
    let mut last_ui_push = Instant::now();
    let mut dirty = false;
    let mut pending_ui = false;

    loop {
        match shutdown_rx.recv_timeout(ACTIVITY_POLL_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        let now = Instant::now();
        let elapsed = now.saturating_duration_since(last_tick);
        last_tick = now;

        // Sleep/hibernate guard: ignore jumps > 10 seconds.
        let elapsed_secs = ((elapsed.as_millis() + 500) / 1_000) as u64;
        if elapsed_secs == 0 || elapsed_secs > MAX_VALID_TICK_SECS {
            continue;
        }

        // Anti-AFK guard: pause recording if user has been idle for > 3 minutes.
        if is_user_afk() {
            continue;
        }

        if let Some((app_key, display_name, exe_path)) = sample_foreground_app() {
            let today = current_local_ymd();
            let date_iso = format_ymd(today.0, today.1, today.2);
            store.record_seconds(&date_iso, &app_key, &display_name, &exe_path, elapsed_secs);
            dirty = true;
            pending_ui = true;

            if now.saturating_duration_since(last_ui_push) >= Duration::from_secs(2) {
                send_snapshot(hwnd_raw, &snap_tx, store.build_snapshot(today));
                last_ui_push = now;
                pending_ui = false;
            }
        }

        if dirty && now.saturating_duration_since(last_save) >= SAVE_FLUSH_INTERVAL {
            let today = current_local_ymd();
            store.prune_old_days(today);
            store.save_to_disk();
            last_save = now;
            dirty = false;
        }
    }

    // Flush latest snapshot and persist JSON cleanly on shutdown.
    if pending_ui {
        let today = current_local_ymd();
        send_snapshot(hwnd_raw, &snap_tx, store.build_snapshot(today));
    }
    if dirty {
        let today = current_local_ymd();
        store.prune_old_days(today);
        store.save_to_disk();
    }
}

fn is_user_afk() -> bool {
    let mut lii = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if !unsafe { GetLastInputInfo(&mut lii) }.as_bool() {
        return false;
    }
    let now_tick = unsafe { GetTickCount() };
    let idle_ms = now_tick.wrapping_sub(lii.dwTime);
    idle_ms > AFK_IDLE_THRESHOLD_MS
}

fn query_process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(handle) };
    if !ok || len == 0 {
        return None;
    }
    let valid_len = (len as usize).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..valid_len]))
}

fn read_window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize).saturating_add(1).min(512)];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    let valid = (copied as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..valid]).trim().to_owned()
}

struct UwpChildSearch {
    host_pid: u32,
    found_pid: Option<u32>,
}

unsafe extern "system" fn enum_uwp_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state_ptr = lparam.0 as *mut UwpChildSearch;
    if state_ptr.is_null() {
        return BOOL(0);
    }
    let state = unsafe { &mut *state_ptr };
    let mut child_pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut child_pid)) };
    if child_pid != 0 && child_pid != state.host_pid {
        state.found_pid = Some(child_pid);
        return BOOL(0);
    }
    BOOL(1)
}

fn extract_exe_name(path: &str) -> Option<&str> {
    Path::new(path).file_name().and_then(|f| f.to_str())
}

/// Samples the foreground window's application `(app_key, display_name, exe_path)`.
/// Skips elevated processes (access denied), UWP host shells without real targets, and system processes.
fn sample_foreground_app() -> Option<(String, String, String)> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return None;
    }

    let mut pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    let path = query_process_image_path(pid)?;
    let exe_name = extract_exe_name(&path)?;
    let exe_lower = exe_name.to_ascii_lowercase();

    // Handle UWP ApplicationFrameHost.exe wrapper by resolving its hosted child process or window title.
    if exe_lower == "applicationframehost.exe" {
        let mut search = UwpChildSearch {
            host_pid: pid,
            found_pid: None,
        };
        let _ = unsafe {
            EnumChildWindows(
                Some(fg),
                Some(enum_uwp_child_proc),
                LPARAM(&mut search as *mut UwpChildSearch as isize),
            )
        };
        if let Some(child_pid) = search.found_pid {
            if let Some(child_path) = query_process_image_path(child_pid) {
                if let Some(child_exe) = extract_exe_name(&child_path) {
                    let child_lower = child_exe.to_ascii_lowercase();
                    if is_ignored_process(&child_lower) {
                        return None;
                    }
                    let display = friendly_app_name(child_exe);
                    return Some((child_lower, display, child_path));
                }
            }
        }

        let title = read_window_title(fg);
        let title_lower = title.to_ascii_lowercase();
        if title.is_empty()
            || title_lower == "applicationframehost"
            || title_lower == "program manager"
        {
            return None;
        }
        let short_title: String = title.chars().take(40).collect();
        return Some((
            format!("uwp:{}", short_title.to_ascii_lowercase()),
            short_title,
            String::new(),
        ));
    }

    if is_ignored_process(&exe_lower) {
        return None;
    }

    let display_name = friendly_app_name(exe_name);
    Some((exe_lower, display_name, path))
}

/// Serializes `ActivityStore` to compact, readable JSON without external JSON dependencies.
pub fn serialize_activity_json(store: &ActivityStore) -> String {
    let mut out = String::from("{\"days\":{");
    for (day_idx, (date, apps)) in store.days.iter().enumerate() {
        if day_idx > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&encode_json_string(date));
        out.push_str("\":{");
        for (app_idx, (key, entry)) in apps.iter().enumerate() {
            if app_idx > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(&encode_json_string(key));
            out.push_str("\":{\"name\":\"");
            out.push_str(&encode_json_string(&entry.display_name));
            out.push_str("\",\"exe\":\"");
            out.push_str(&encode_json_string(&entry.exe_path));
            out.push_str("\",\"secs\":");
            out.push_str(&entry.seconds.to_string());
            out.push('}');
        }
        out.push('}');
    }
    out.push_str("}}");
    out
}

/// Parses `%APPDATA%\lyco-shell\activity.json` safely, returning an empty store on malformed input.
pub fn parse_activity_json(raw: &str) -> ActivityStore {
    let bytes = raw.as_bytes();
    let Some((root, _)) = parse_jval(bytes, 0) else {
        return ActivityStore::default();
    };
    let Some(days_obj) = root.get_obj_field("days").and_then(JVal::as_obj) else {
        return ActivityStore::default();
    };

    let mut store = ActivityStore::default();
    for (date_key, day_val) in days_obj {
        let Some(apps_obj) = day_val.as_obj() else {
            continue;
        };
        let mut day_map = BTreeMap::new();
        for (app_key, app_val) in apps_obj {
            let Some(secs) = app_val.get_obj_field("secs").and_then(JVal::as_u64) else {
                continue;
            };
            if secs == 0 {
                continue;
            }
            let display_name = app_val
                .get_obj_field("name")
                .and_then(JVal::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| friendly_app_name(app_key));
            let exe_path = app_val
                .get_obj_field("exe")
                .and_then(JVal::as_str)
                .map(str::to_owned)
                .unwrap_or_default();
            day_map.insert(
                app_key.clone(),
                StoredAppUsage {
                    display_name,
                    exe_path,
                    seconds: secs,
                },
            );
        }
        if !day_map.is_empty() {
            store.days.insert(date_key.clone(), day_map);
        }
    }
    store
}

enum JVal {
    Null,
    Bool,
    Num(u64),
    Str(String),
    Arr,
    Obj(Vec<(String, JVal)>),
}

impl JVal {
    fn as_obj(&self) -> Option<&[(String, JVal)]> {
        match self {
            Self::Obj(v) => Some(v),
            _ => None,
        }
    }

    fn get_obj_field(&self, key: &str) -> Option<&JVal> {
        self.as_obj()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }
}

fn skip_jws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn parse_jval(bytes: &[u8], start: usize) -> Option<(JVal, usize)> {
    let i = skip_jws(bytes, start);
    let &b = bytes.get(i)?;
    match b {
        b'"' => {
            let (s, next) = parse_jstr(bytes, i)?;
            Some((JVal::Str(s), next))
        }
        b'{' => {
            let mut idx = skip_jws(bytes, i + 1);
            let mut entries = Vec::new();
            if bytes.get(idx) == Some(&b'}') {
                return Some((JVal::Obj(entries), idx + 1));
            }
            while idx < bytes.len() {
                idx = skip_jws(bytes, idx);
                let (key, after_k) = parse_jstr(bytes, idx)?;
                idx = skip_jws(bytes, after_k);
                if bytes.get(idx) != Some(&b':') {
                    return None;
                }
                let (val, after_v) = parse_jval(bytes, idx + 1)?;
                entries.push((key, val));
                idx = skip_jws(bytes, after_v);
                match bytes.get(idx)? {
                    b',' => idx += 1,
                    b'}' => return Some((JVal::Obj(entries), idx + 1)),
                    _ => return None,
                }
            }
            None
        }
        b'[' => {
            let mut idx = skip_jws(bytes, i + 1);
            if bytes.get(idx) == Some(&b']') {
                return Some((JVal::Arr, idx + 1));
            }
            while idx < bytes.len() {
                let (_, after_v) = parse_jval(bytes, idx)?;
                idx = skip_jws(bytes, after_v);
                match bytes.get(idx)? {
                    b',' => idx += 1,
                    b']' => return Some((JVal::Arr, idx + 1)),
                    _ => return None,
                }
            }
            None
        }
        b't' if bytes.get(i..i + 4) == Some(b"true") => Some((JVal::Bool, i + 4)),
        b'f' if bytes.get(i..i + 5) == Some(b"false") => Some((JVal::Bool, i + 5)),
        b'n' if bytes.get(i..i + 4) == Some(b"null") => Some((JVal::Null, i + 4)),
        b'-' | b'0'..=b'9' => {
            let mut idx = i;
            if bytes.get(idx) == Some(&b'-') {
                idx += 1;
            }
            let num_start = idx;
            let mut acc: u64 = 0;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                acc = acc
                    .saturating_mul(10)
                    .saturating_add((bytes[idx] - b'0') as u64);
                idx += 1;
            }
            while idx < bytes.len() && matches!(bytes[idx], b'.' | b'e' | b'E' | b'+' | b'-' | b'0'..=b'9')
            {
                idx += 1;
            }
            if idx == num_start {
                return None;
            }
            Some((JVal::Num(acc), idx))
        }
        _ => None,
    }
}

fn parse_jhex4(bytes: &[u8], start: usize) -> Option<u16> {
    let slice = bytes.get(start..start + 4)?;
    let mut val: u16 = 0;
    for &b in slice {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u16,
            b'a'..=b'f' => (b - b'a' + 10) as u16,
            b'A'..=b'F' => (b - b'A' + 10) as u16,
            _ => return None,
        };
        val = (val << 4) | d;
    }
    Some(val)
}

fn parse_jstr(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' => {
                    out.push('"');
                    i += 1;
                }
                b'\\' => {
                    out.push('\\');
                    i += 1;
                }
                b'/' => {
                    out.push('/');
                    i += 1;
                }
                b'b' => {
                    out.push('\u{0008}');
                    i += 1;
                }
                b'f' => {
                    out.push('\u{000C}');
                    i += 1;
                }
                b'n' => {
                    out.push('\n');
                    i += 1;
                }
                b'r' => {
                    out.push('\r');
                    i += 1;
                }
                b't' => {
                    out.push('\t');
                    i += 1;
                }
                b'u' => {
                    let code = parse_jhex4(bytes, i + 1)?;
                    i += 5;
                    if let Some(ch) = char::from_u32(code as u32) {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push(esc as char);
                    i += 1;
                }
            }
        } else if b < 0x80 {
            out.push(b as char);
            i += 1;
        } else {
            let rem = std::str::from_utf8(bytes.get(i..)?).ok()?;
            let ch = rem.chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        ActivityRange, ActivityStore, format_activity_duration, friendly_app_name,
        is_ignored_process, parse_activity_json, serialize_activity_json,
    };

    #[test]
    fn activity_store_json_roundtrip_and_week_aggregation() {
        let mut store = ActivityStore::default();
        store.record_seconds(
            "2026-12-25",
            "code.exe",
            "VS Code",
            r"C:\Program Files\VS Code\Code.exe",
            3600,
        );
        store.record_seconds(
            "2026-12-25",
            "chrome.exe",
            "Google Chrome",
            r"C:\Program Files\Chrome\chrome.exe",
            1800,
        );
        store.record_seconds(
            "2026-12-22",
            "code.exe",
            "VS Code",
            r"C:\Program Files\VS Code\Code.exe",
            1200,
        );
        // Outside 7-day rolling window (10 days ago)
        store.record_seconds("2026-12-15", "discord.exe", "Discord", "", 900);

        let json = serialize_activity_json(&store);
        let parsed = parse_activity_json(&json);
        assert_eq!(parsed, store);

        let snap = parsed.build_snapshot((2026, 12, 25));
        let (today_total, today_apps) = snap.summary_for(ActivityRange::Today);
        assert_eq!(today_total, 5400);
        assert_eq!(today_apps.len(), 2);
        assert_eq!(today_apps[0].display_name, "VS Code");

        let (week_total, week_apps) = snap.summary_for(ActivityRange::Week);
        assert_eq!(week_total, 6600);
        assert_eq!(week_apps[0].seconds, 4800);
    }

    #[test]
    fn filters_system_processes_and_formats_durations() {
        assert!(is_ignored_process("lyco-shell.exe"));
        assert!(is_ignored_process("LockApp.exe".to_ascii_lowercase().as_str()));
        assert!(is_ignored_process("searchhost.exe"));
        assert!(is_ignored_process("shellexperiencehost.exe"));
        assert!(is_ignored_process("startmenuexperiencehost.exe"));
        assert!(!is_ignored_process("code.exe"));

        assert_eq!(friendly_app_name("code.exe"), "VS Code");
        assert_eq!(friendly_app_name("custom_tool.exe"), "Custom Tool");
        assert_eq!(format_activity_duration(0), "0m");
        assert_eq!(format_activity_duration(45), "45s");
        assert_eq!(format_activity_duration(840), "14m");
        assert_eq!(format_activity_duration(16320), "4h 32m");
    }
}
