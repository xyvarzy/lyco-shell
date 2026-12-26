use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

use super::tasks::{
    IcsEventInstance, WIB_OFFSET_MINUTES, convert_offset_to_wib, days_in_month, days_to_ymd,
    format_ymd, shift_month, today_wib_ymd, weekday_sunday0, ymd_to_days,
};

/// Custom Win32 message posted by `lyco-ics` when parsed Google Calendar `.ics` occurrences arrive.
pub const WM_APP_NOTCH_ICS_EVENT: u32 = WM_APP + 106;

/// Per-stage WinHTTP timeout (6.5 seconds, within the 5–8s budget).
const WINHTTP_ICS_TIMEOUT_MS: i32 = 6_500;

/// Maximum `.ics` feed size read into memory (4 MiB).
const MAX_ICS_BYTES: usize = 4 * 1024 * 1024;

/// Past window (days before WIB today) kept when expanding `.ics` events so historical
/// calendar dates remain browsable while the main Todo list still filters `-1..=60` days.
const ICS_WINDOW_PAST_DAYS: i64 = 365;

/// Future window (days after WIB today) kept when expanding `.ics` events.
const ICS_WINDOW_FUTURE_DAYS: i64 = 90;

/// Snapshot delivered from the `lyco-ics` worker thread to `NotchWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcsUpdate {
    pub events: Vec<IcsEventInstance>,
    pub had_url: bool,
    pub fetch_ok: bool,
}

enum WorkerCmd {
    Configure {
        url: Option<String>,
        poll_mins: u64,
    },
    RefreshNow,
    Shutdown,
}

/// RAII guard for WinHTTP handles.
struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

/// Non-blocking handle cloned into `NotchWindow` to trigger `.ics` refreshes or config updates.
#[derive(Clone)]
pub struct IcsRequester {
    tx: SyncSender<WorkerCmd>,
}

impl IcsRequester {
    pub fn configure(&self, url: Option<String>, poll_mins: u64) {
        let _ = self.tx.try_send(WorkerCmd::Configure { url, poll_mins });
    }

    pub fn refresh_now(&self) {
        let _ = self.tx.try_send(WorkerCmd::RefreshNow);
    }
}

/// Lifecycle handle for the `lyco-ics` background polling thread.
pub struct IcsWorkerHandle {
    tx: SyncSender<WorkerCmd>,
    join_handle: Option<JoinHandle<()>>,
}

impl IcsWorkerHandle {
    pub fn spawn(
        hwnd: HWND,
        initial_url: Option<String>,
        initial_poll_mins: u64,
    ) -> Result<(Self, IcsRequester, Receiver<IcsUpdate>), String> {
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<WorkerCmd>(16);
        let (res_tx, res_rx) = mpsc::channel::<IcsUpdate>();
        let hwnd_raw = hwnd.0 as isize;

        let join_handle = thread::Builder::new()
            .name("lyco-ics".to_owned())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    run_ics_worker(hwnd_raw, initial_url, initial_poll_mins, cmd_rx, res_tx);
                }));
            })
            .map_err(|err| format!("Failed to spawn lyco-ics thread: {err}"))?;

        let requester = IcsRequester {
            tx: cmd_tx.clone(),
        };
        Ok((
            Self {
                tx: cmd_tx,
                join_handle: Some(join_handle),
            },
            requester,
            res_rx,
        ))
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.try_send(WorkerCmd::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for IcsWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn clamp_poll_duration(mins: u64) -> Duration {
    Duration::from_secs(mins.clamp(10, 15) * 60)
}

fn normalize_ics_source(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn is_http_like_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("webcal://")
}

fn load_ics_from_local_file(raw_path: &str) -> Option<String> {
    let cleaned = raw_path
        .strip_prefix("file:///")
        .or_else(|| raw_path.strip_prefix("file://"))
        .unwrap_or(raw_path);
    let path = std::path::Path::new(cleaned);
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) => {
            tracing::warn!(error = %err, "Failed to read local .ics calendar file");
            return None;
        }
    };
    let capped = if bytes.len() > MAX_ICS_BYTES {
        &bytes[..MAX_ICS_BYTES]
    } else {
        &bytes[..]
    };
    Some(String::from_utf8_lossy(capped).into_owned())
}

fn load_ics_source(raw: &str) -> Option<String> {
    let normalized = normalize_ics_source(raw);
    if normalized.is_empty() {
        return None;
    }
    if is_http_like_url(&normalized) {
        fetch_ics_over_winhttp(&normalized)
    } else {
        load_ics_from_local_file(&normalized)
    }
}

fn run_ics_worker(
    hwnd_raw: isize,
    mut active_url: Option<String>,
    initial_poll_mins: u64,
    cmd_rx: Receiver<WorkerCmd>,
    res_tx: Sender<IcsUpdate>,
) {
    let mut poll_interval = clamp_poll_duration(initial_poll_mins);
    let mut should_fetch = true;

    loop {
        if should_fetch {
            should_fetch = false;
            let normalized_url = active_url
                .as_deref()
                .map(normalize_ics_source)
                .filter(|s| !s.is_empty());
            let update = match normalized_url.as_deref() {
                Some(src) => match load_ics_source(src) {
                    Some(raw_ics) => {
                        let today = today_wib_ymd();
                        let events = parse_ics_feed_for_wib(&raw_ics, today);
                        tracing::info!(
                            event_count = events.len(),
                            is_remote = is_http_like_url(src),
                            "Loaded and parsed .ics calendar feed"
                        );
                        IcsUpdate {
                            events,
                            had_url: true,
                            fetch_ok: true,
                        }
                    }
                    None => IcsUpdate {
                        events: Vec::new(),
                        had_url: true,
                        fetch_ok: false,
                    },
                },
                None => IcsUpdate {
                    events: Vec::new(),
                    had_url: false,
                    fetch_ok: false,
                },
            };

            if res_tx.send(update).is_ok() && hwnd_raw != 0 {
                let hwnd = HWND(hwnd_raw as *mut c_void);
                let _ = unsafe {
                    PostMessageW(Some(hwnd), WM_APP_NOTCH_ICS_EVENT, WPARAM(0), LPARAM(0))
                };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
        }

        match cmd_rx.recv_timeout(poll_interval) {
            Ok(cmd) => {
                let mut exit_now = false;
                let mut apply_cmd = |c: WorkerCmd| match c {
                    WorkerCmd::Configure { url, poll_mins } => {
                        poll_interval = clamp_poll_duration(poll_mins);
                        // Always invalidate cache and re-fetch/re-parse on Configure so live-reload
                        // updates or local .ics edits take effect immediately.
                        active_url = url;
                        should_fetch = true;
                    }
                    WorkerCmd::RefreshNow => {
                        if active_url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
                            should_fetch = true;
                        }
                    }
                    WorkerCmd::Shutdown => {
                        exit_now = true;
                    }
                };
                apply_cmd(cmd);
                while let Ok(next_cmd) = cmd_rx.try_recv() {
                    apply_cmd(next_cmd);
                }
                if exit_now {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if active_url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
                    should_fetch = true;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

struct ParsedHttpUrl {
    secure: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_http_url(raw: &str) -> Option<ParsedHttpUrl> {
    let trimmed = raw.trim();
    let (secure, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("webcal://") {
        // Google/Apple iCal links sometimes use `webcal://` which maps to HTTPS GET.
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return None;
    }

    let (host, port) = if let Some((h, p_str)) = authority.rsplit_once(':') {
        if !h.contains(']') && !p_str.is_empty() && p_str.bytes().all(|b| b.is_ascii_digit()) {
            let p = p_str.parse::<u16>().ok()?;
            (h.to_owned(), p)
        } else {
            (authority.to_owned(), if secure { 443 } else { 80 })
        }
    } else {
        (authority.to_owned(), if secure { 443 } else { 80 })
    };

    if host.trim().is_empty() {
        return None;
    }

    Some(ParsedHttpUrl {
        secure,
        host,
        port,
        path_and_query: path_part.to_owned(),
    })
}

fn fetch_ics_over_winhttp(url_str: &str) -> Option<String> {
    let parsed = parse_http_url(url_str)?;

    let session = WinHttpHandle::new(unsafe {
        WinHttpOpen(
            w!("lyco-shell/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;

    let _ = unsafe {
        WinHttpSetTimeouts(
            session.raw(),
            WINHTTP_ICS_TIMEOUT_MS,
            WINHTTP_ICS_TIMEOUT_MS,
            WINHTTP_ICS_TIMEOUT_MS,
            WINHTTP_ICS_TIMEOUT_MS,
        )
    };

    let mut host_w: Vec<u16> = parsed.host.encode_utf16().collect();
    host_w.push(0);
    let connect = WinHttpHandle::new(unsafe {
        WinHttpConnect(session.raw(), PCWSTR(host_w.as_ptr()), parsed.port, 0)
    })?;

    let mut path_w: Vec<u16> = parsed.path_and_query.encode_utf16().collect();
    path_w.push(0);
    let flags = if parsed.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let request = WinHttpHandle::new(unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    })?;

    if unsafe { WinHttpSendRequest(request.raw(), None, None, 0, 0, 0) }.is_err() {
        tracing::warn!(host = %parsed.host, "Google Calendar ICS request failed to send");
        return None;
    }
    if unsafe { WinHttpReceiveResponse(request.raw(), std::ptr::null_mut()) }.is_err() {
        tracing::warn!(host = %parsed.host, "Google Calendar ICS response timed out");
        return None;
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    let mut header_index: u32 = 0;
    if unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            &mut header_index,
        )
    }
    .is_err()
        || status_code != 200
    {
        tracing::warn!(host = %parsed.host, status_code, "Google Calendar ICS returned non-200 HTTP status");
        return None;
    }

    let mut body: Vec<u8> = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.raw(), &mut avail) }.is_err() {
            return None;
        }
        if avail == 0 {
            break;
        }
        let rem = MAX_ICS_BYTES.saturating_sub(body.len());
        if rem == 0 {
            break;
        }
        let to_read = (avail as usize).min(rem).min(32 * 1024);
        let mut chunk = vec![0u8; to_read];
        let mut bytes_read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.raw(),
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut bytes_read,
            )
        }
        .is_err()
        {
            return None;
        }
        if bytes_read == 0 {
            break;
        }
        let valid_len = (bytes_read as usize).min(chunk.len());
        body.extend_from_slice(&chunk[..valid_len]);
    }

    String::from_utf8(body).ok()
}

/// Unfolds RFC 5545 folded lines (`CRLF` or `LF` followed by single space `' '` or `'\t'`).
fn unfold_ics_lines(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw_line in raw.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !line.is_empty() {
            lines.push(line.to_owned());
        }
    }
    lines
}

fn unescape_ics_text(val: &str) -> String {
    let mut out = String::with_capacity(val.len());
    let mut chars = val.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push(' '),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

/// Splits an RFC 5545 property line `"NAME;PARAM1=VAL1;PARAM2=\"VAL2\":VALUE"` into
/// `(UPPERCASE_NAME, params, value)`.
fn split_ics_property(line: &str) -> Option<(String, Vec<(String, String)>, &str)> {
    let bytes = line.as_bytes();
    let mut in_quotes = false;
    let mut colon_idx = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b':' && !in_quotes {
            colon_idx = Some(i);
            break;
        }
    }
    let c_idx = colon_idx?;
    let head = &line[..c_idx];
    let value = &line[c_idx + 1..];

    let mut segments: Vec<&str> = Vec::new();
    let mut seg_start = 0usize;
    in_quotes = false;
    for (i, &b) in head.as_bytes().iter().enumerate() {
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b';' && !in_quotes {
            segments.push(&head[seg_start..i]);
            seg_start = i + 1;
        }
    }
    segments.push(&head[seg_start..]);

    let prop_name = segments.first()?.trim().to_ascii_uppercase();
    if prop_name.is_empty() {
        return None;
    }

    let mut params = Vec::new();
    for seg in segments.iter().skip(1) {
        if let Some((k, v)) = seg.split_once('=') {
            params.push((
                k.trim().to_ascii_uppercase(),
                v.trim().trim_matches('"').to_owned(),
            ));
        }
    }

    Some((prop_name, params, value))
}

fn parse_tz_offset_str(raw: &str) -> Option<i32> {
    let s = raw.trim();
    let (sign, rest) = if let Some(r) = s.strip_prefix('+') {
        (1, r)
    } else if let Some(r) = s.strip_prefix('-') {
        (-1, r)
    } else {
        return None;
    };
    if rest.len() < 4 || !rest[..4].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh = rest[..2].parse::<i32>().ok()?;
    let mm = rest[2..4].parse::<i32>().ok()?;
    Some(sign * (hh * 60 + mm))
}

fn lookup_known_tzid_offset_minutes(tzid: &str) -> Option<i32> {
    let lower = tzid.trim().to_ascii_lowercase();
    match lower.as_str() {
        "utc" | "etc/utc" | "gmt" | "etc/gmt" | "z" | "europe/london" | "gmt standard time" => {
            Some(0)
        }
        "asia/jakarta"
        | "asia/pontianak"
        | "asia/bangkok"
        | "asia/ho_chi_minh"
        | "asia/saigon"
        | "se asia standard time"
        | "wib" => Some(7 * 60),
        "asia/makassar"
        | "asia/ujung_pandang"
        | "asia/singapore"
        | "asia/kuala_lumpur"
        | "asia/manila"
        | "asia/hong_kong"
        | "asia/shanghai"
        | "asia/taipei"
        | "australia/perth"
        | "singapore standard time"
        | "china standard time"
        | "wita" => Some(8 * 60),
        "asia/jayapura" | "asia/tokyo" | "asia/seoul" | "tokyo standard time" | "wit" => {
            Some(9 * 60)
        }
        "asia/kolkata" | "asia/calcutta" | "india standard time" => Some(5 * 60 + 30),
        "asia/dubai" => Some(4 * 60),
        "asia/riyadh" | "europe/moscow" => Some(3 * 60),
        "europe/athens" | "europe/helsinki" | "africa/cairo" => Some(2 * 60),
        "europe/berlin"
        | "europe/paris"
        | "europe/amsterdam"
        | "europe/rome"
        | "europe/madrid"
        | "w. europe standard time" => Some(60),
        "australia/sydney" | "australia/melbourne" => Some(10 * 60),
        "pacific/auckland" => Some(12 * 60),
        "america/new_york" | "america/toronto" | "eastern standard time" => Some(-5 * 60),
        "america/chicago" | "central standard time" => Some(-6 * 60),
        "america/denver" | "mountain standard time" => Some(-7 * 60),
        "america/los_angeles" | "america/vancouver" | "pacific standard time" => Some(-8 * 60),
        _ => None,
    }
}

fn extract_vtimezone_offsets(lines: &[String]) -> HashMap<String, i32> {
    let mut map = HashMap::new();
    let mut in_vtz = false;
    let mut in_standard = false;
    let mut current_tzid: Option<String> = None;
    let mut standard_offset: Option<i32> = None;
    let mut fallback_offset: Option<i32> = None;

    for line in lines {
        let upper = line.trim().to_ascii_uppercase();
        if upper == "BEGIN:VTIMEZONE" {
            in_vtz = true;
            in_standard = false;
            current_tzid = None;
            standard_offset = None;
            fallback_offset = None;
            continue;
        }
        if upper == "END:VTIMEZONE" {
            if let Some(tzid) = current_tzid.take() {
                if let Some(off) = standard_offset.or(fallback_offset) {
                    map.insert(tzid.to_ascii_lowercase(), off);
                }
            }
            in_vtz = false;
            continue;
        }
        if !in_vtz {
            continue;
        }
        if upper == "BEGIN:STANDARD" {
            in_standard = true;
            continue;
        }
        if upper == "END:STANDARD" {
            in_standard = false;
            continue;
        }
        if let Some((name, _, val)) = split_ics_property(line) {
            if name == "TZID" {
                current_tzid = Some(val.trim().to_owned());
            } else if name == "TZOFFSETTO" {
                if let Some(off) = parse_tz_offset_str(val) {
                    if in_standard {
                        standard_offset = Some(off);
                    } else if fallback_offset.is_none() {
                        fallback_offset = Some(off);
                    }
                }
            }
        }
    }
    map
}

#[derive(Debug, Clone, Copy)]
struct ParsedIcsDateTime {
    /// Raw calendar date in the event's local/source timezone (used for `RRULE` calendar stepping).
    src_year: i32,
    src_month: u32,
    src_day: u32,
    src_hour: u32,
    src_min: u32,
    src_sec: u32,
    src_offset_minutes: i32,
    is_all_day: bool,
}

impl ParsedIcsDateTime {
    fn to_wib_date_and_minute(self) -> ((i32, u32, u32), Option<(u32, u32)>) {
        if self.is_all_day {
            ((self.src_year, self.src_month, self.src_day), None)
        } else {
            let wib = convert_offset_to_wib(
                self.src_year,
                self.src_month,
                self.src_day,
                self.src_hour,
                self.src_min,
                self.src_sec,
                self.src_offset_minutes,
            );
            (
                (wib.year, wib.month, wib.day),
                Some((wib.hour, wib.minute)),
            )
        }
    }

    fn with_src_ymd(self, y: i32, m: u32, d: u32) -> Self {
        Self {
            src_year: y,
            src_month: m,
            src_day: d,
            ..self
        }
    }
}

fn parse_ics_datetime(
    params: &[(String, String)],
    raw_val: &str,
    vtz_map: &HashMap<String, i32>,
) -> Option<ParsedIcsDateTime> {
    let v = raw_val.trim();
    let is_value_date = params
        .iter()
        .any(|(k, val)| k == "VALUE" && val.eq_ignore_ascii_case("DATE"));

    if v.len() < 8 || !v[..8].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y = v[..4].parse::<i32>().ok()?;
    let m = v[4..6].parse::<u32>().ok()?;
    let d = v[6..8].parse::<u32>().ok()?;
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }

    if is_value_date || v.len() == 8 {
        return Some(ParsedIcsDateTime {
            src_year: y,
            src_month: m,
            src_day: d,
            src_hour: 0,
            src_min: 0,
            src_sec: 0,
            src_offset_minutes: WIB_OFFSET_MINUTES,
            is_all_day: true,
        });
    }

    let t_part = v.get(8..)?.strip_prefix('T')?;
    let is_utc = t_part.ends_with('Z') || t_part.ends_with('z');
    let digits = t_part.trim_end_matches(['Z', 'z']);
    if digits.len() < 4 || !digits[..4].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh = digits[..2].parse::<u32>().ok()?.min(23);
    let mm = digits[2..4].parse::<u32>().ok()?.min(59);
    let ss = if digits.len() >= 6 && digits[4..6].bytes().all(|b| b.is_ascii_digit()) {
        digits[4..6].parse::<u32>().ok()?.min(59)
    } else {
        0
    };

    let offset = if is_utc {
        0
    } else if let Some((_, tzid)) = params.iter().find(|(k, _)| k == "TZID") {
        let key = tzid.trim().to_ascii_lowercase();
        vtz_map
            .get(&key)
            .copied()
            .or_else(|| lookup_known_tzid_offset_minutes(tzid))
            .unwrap_or(WIB_OFFSET_MINUTES)
    } else {
        WIB_OFFSET_MINUTES
    };

    Some(ParsedIcsDateTime {
        src_year: y,
        src_month: m,
        src_day: d,
        src_hour: hh,
        src_min: mm,
        src_sec: ss,
        src_offset_minutes: offset,
        is_all_day: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RruleFreq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone)]
struct ParsedRrule {
    freq: RruleFreq,
    interval: u32,
    count: Option<u32>,
    until_wib_days: Option<i64>,
    by_day: Vec<u32>,
    by_month_day: Vec<u32>,
}

fn parse_weekday_token(tok: &str) -> Option<u32> {
    // Strip optional ordinal prefix like `1MO` or `-1FR`.
    let letters: String = tok
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect();
    match letters.to_ascii_uppercase().as_str() {
        "SU" => Some(0),
        "MO" => Some(1),
        "TU" => Some(2),
        "WE" => Some(3),
        "TH" => Some(4),
        "FR" => Some(5),
        "SA" => Some(6),
        _ => None,
    }
}

fn parse_rrule(raw: &str, vtz_map: &HashMap<String, i32>) -> Option<ParsedRrule> {
    let mut freq = None;
    let mut interval = 1u32;
    let mut count = None;
    let mut until_wib_days = None;
    let mut by_day = Vec::new();
    let mut by_month_day = Vec::new();

    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = match v.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Some(RruleFreq::Daily),
                    "WEEKLY" => Some(RruleFreq::Weekly),
                    "MONTHLY" => Some(RruleFreq::Monthly),
                    "YEARLY" => Some(RruleFreq::Yearly),
                    _ => None,
                };
            }
            "INTERVAL" => {
                if let Ok(n) = v.trim().parse::<u32>() {
                    interval = n.max(1);
                }
            }
            "COUNT" => {
                if let Ok(n) = v.trim().parse::<u32>() {
                    count = Some(n);
                }
            }
            "UNTIL" => {
                if let Some(dt) = parse_ics_datetime(&[], v.trim(), vtz_map) {
                    let ((wy, wm, wd), _) = dt.to_wib_date_and_minute();
                    until_wib_days = Some(ymd_to_days(wy, wm, wd));
                }
            }
            "BYDAY" => {
                for tok in v.split(',') {
                    if let Some(dow) = parse_weekday_token(tok) {
                        if !by_day.contains(&dow) {
                            by_day.push(dow);
                        }
                    }
                }
                by_day.sort_unstable();
            }
            "BYMONTHDAY" => {
                for tok in v.split(',') {
                    if let Ok(md) = tok.trim().parse::<i32>() {
                        if (1..=31).contains(&md) {
                            by_month_day.push(md as u32);
                        }
                    }
                }
                by_month_day.sort_unstable();
            }
            _ => {}
        }
    }

    Some(ParsedRrule {
        freq: freq?,
        interval,
        count,
        until_wib_days,
        by_day,
        by_month_day,
    })
}

#[derive(Default)]
struct RawVEvent {
    uid: String,
    summary: String,
    cancelled: bool,
    dtstart: Option<ParsedIcsDateTime>,
    dtend: Option<ParsedIcsDateTime>,
    rrule: Option<ParsedRrule>,
    exdates_wib: HashSet<String>,
    recurrence_id_wib: Option<String>,
}

/// Parses an RFC 5545 `.ics` feed and returns WIB-normalized occurrences within
/// `[today_wib - 7 days, today_wib + 90 days]`, expanding `RRULE`s and respecting `EXDATE` / `RECURRENCE-ID`.
pub fn parse_ics_feed_for_wib(raw_ics: &str, today_wib: (i32, u32, u32)) -> Vec<IcsEventInstance> {
    let lines = unfold_ics_lines(raw_ics);
    let vtz_map = extract_vtimezone_offsets(&lines);
    let today_days = ymd_to_days(today_wib.0, today_wib.1, today_wib.2);
    let window_start = today_days - ICS_WINDOW_PAST_DAYS;
    let window_end = today_days + ICS_WINDOW_FUTURE_DAYS;

    let mut raw_events: Vec<RawVEvent> = Vec::new();
    let mut cur: Option<RawVEvent> = None;

    for line in &lines {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            cur = Some(RawVEvent::default());
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if let Some(ev) = cur.take() {
                if !ev.cancelled && !ev.summary.is_empty() && ev.dtstart.is_some() {
                    raw_events.push(ev);
                }
            }
            continue;
        }
        let Some(ref mut ev) = cur else {
            continue;
        };
        let Some((name, params, val)) = split_ics_property(trimmed) else {
            continue;
        };
        match name.as_str() {
            "UID" => ev.uid = val.trim().to_owned(),
            "SUMMARY" => ev.summary = unescape_ics_text(val),
            "STATUS" => {
                if val.trim().eq_ignore_ascii_case("CANCELLED") {
                    ev.cancelled = true;
                }
            }
            "DTSTART" => ev.dtstart = parse_ics_datetime(&params, val, &vtz_map),
            "DTEND" => ev.dtend = parse_ics_datetime(&params, val, &vtz_map),
            "RRULE" => ev.rrule = parse_rrule(val, &vtz_map),
            "EXDATE" => {
                for item in val.split(',') {
                    if let Some(dt) = parse_ics_datetime(&params, item, &vtz_map) {
                        let ((wy, wm, wd), _) = dt.to_wib_date_and_minute();
                        ev.exdates_wib.insert(format_ymd(wy, wm, wd));
                    }
                }
            }
            "RECURRENCE-ID" => {
                if let Some(dt) = parse_ics_datetime(&params, val, &vtz_map) {
                    let ((wy, wm, wd), _) = dt.to_wib_date_and_minute();
                    ev.recurrence_id_wib = Some(format_ymd(wy, wm, wd));
                }
            }
            _ => {}
        }
    }

    // Track single-instance overrides (`RECURRENCE-ID`) so master `RRULE` skips overridden dates.
    let mut overridden: HashSet<(String, String)> = HashSet::new();
    for ev in &raw_events {
        if let Some(ref rec_date) = ev.recurrence_id_wib {
            if !ev.uid.is_empty() {
                overridden.insert((ev.uid.clone(), rec_date.clone()));
            }
        }
    }

    let mut instances: Vec<IcsEventInstance> = Vec::new();
    for ev in &raw_events {
        let Some(dtstart) = ev.dtstart else {
            continue;
        };
        let uid = if ev.uid.is_empty() {
            format!("anon-{}", ev.summary)
        } else {
            ev.uid.clone()
        };

        // Duration in minutes for timed events so expanded recurring occurrences keep their end time.
        let duration_mins: Option<i64> = match (dtstart.is_all_day, ev.dtend) {
            (false, Some(dtend)) if !dtend.is_all_day => {
                let s_days = ymd_to_days(dtstart.src_year, dtstart.src_month, dtstart.src_day);
                let e_days = ymd_to_days(dtend.src_year, dtend.src_month, dtend.src_day);
                let s_m = s_days * 1440
                    + (dtstart.src_hour as i64) * 60
                    + (dtstart.src_min as i64)
                    - dtstart.src_offset_minutes as i64;
                let e_m = e_days * 1440
                    + (dtend.src_hour as i64) * 60
                    + (dtend.src_min as i64)
                    - dtend.src_offset_minutes as i64;
                (e_m > s_m && (e_m - s_m) <= 24 * 60).then_some(e_m - s_m)
            }
            _ => None,
        };

        if let Some(ref rule) = ev.rrule {
            if ev.recurrence_id_wib.is_none() {
                expand_recurring_event(
                    &uid,
                    &ev.summary,
                    dtstart,
                    duration_mins,
                    rule,
                    &ev.exdates_wib,
                    &overridden,
                    window_start,
                    window_end,
                    &mut instances,
                );
                continue;
            }
        }

        if let Some(inst) = build_instance_if_in_window(
            &uid,
            &ev.summary,
            dtstart,
            duration_mins,
            window_start,
            window_end,
        ) {
            if !ev.exdates_wib.contains(&inst.due_date) {
                instances.push(inst);
            }
        }
    }

    instances.sort_by(|a, b| {
        a.due_date
            .cmp(&b.due_date)
            .then_with(|| a.start_minute_wib.cmp(&b.start_minute_wib))
            .then_with(|| a.title.cmp(&b.title))
    });
    instances.dedup_by(|a, b| a.completion_key == b.completion_key && a.title == b.title);
    instances
}

fn build_instance_if_in_window(
    uid: &str,
    summary: &str,
    occ_dt: ParsedIcsDateTime,
    duration_mins: Option<i64>,
    window_start: i64,
    window_end: i64,
) -> Option<IcsEventInstance> {
    let ((wy, wm, wd), start_hm) = occ_dt.to_wib_date_and_minute();
    let wib_days = ymd_to_days(wy, wm, wd);
    if wib_days < window_start || wib_days > window_end {
        return None;
    }

    let due_date = format_ymd(wy, wm, wd);
    let (time_range, start_minute_wib) = match start_hm {
        None => (None, 0u16),
        Some((sh, sm)) => {
            let start_m = (sh * 60 + sm) as u16;
            let formatted = if let Some(dur) = duration_mins {
                let end_total = (sh as i64) * 60 + (sm as i64) + dur;
                if end_total < 24 * 60 {
                    let eh = (end_total / 60) as u32;
                    let em = (end_total % 60) as u32;
                    format!("{sh:02}:{sm:02}-{eh:02}:{em:02}")
                } else {
                    format!("{sh:02}:{sm:02}")
                }
            } else {
                format!("{sh:02}:{sm:02}")
            };
            (Some(formatted), start_m)
        }
    };

    Some(IcsEventInstance {
        completion_key: format!("{uid}|{due_date}"),
        uid: uid.to_owned(),
        title: summary.to_owned(),
        due_date,
        time_range,
        start_minute_wib,
    })
}

#[allow(clippy::too_many_arguments)]
fn expand_recurring_event(
    uid: &str,
    summary: &str,
    dtstart: ParsedIcsDateTime,
    duration_mins: Option<i64>,
    rule: &ParsedRrule,
    exdates_wib: &HashSet<String>,
    overridden: &HashSet<(String, String)>,
    window_start: i64,
    window_end: i64,
    out: &mut Vec<IcsEventInstance>,
) {
    const MAX_STEPS: usize = 2048;
    const MAX_EMITTED: usize = 192;

    let start_src_days = ymd_to_days(dtstart.src_year, dtstart.src_month, dtstart.src_day);
    let effective_end = match rule.until_wib_days {
        Some(until) => window_end.min(until),
        None => window_end,
    };
    if start_src_days > effective_end + 2 {
        return;
    }

    let mut total_occurrences: u32 = 0;
    let mut emitted: usize = 0;
    let interval = rule.interval.max(1);

    let mut try_emit = |cand_y: i32, cand_m: u32, cand_d: u32| -> bool {
        let cand_dt = dtstart.with_src_ymd(cand_y, cand_m, cand_d);
        let ((wy, wm, wd), _) = cand_dt.to_wib_date_and_minute();
        let wib_days = ymd_to_days(wy, wm, wd);
        if let Some(until) = rule.until_wib_days {
            if wib_days > until {
                return false;
            }
        }
        total_occurrences = total_occurrences.saturating_add(1);
        if let Some(max_c) = rule.count {
            if total_occurrences > max_c {
                return false;
            }
        }
        if wib_days >= window_start && wib_days <= effective_end {
            let iso = format_ymd(wy, wm, wd);
            if !exdates_wib.contains(&iso) && !overridden.contains(&(uid.to_owned(), iso)) {
                if let Some(inst) = build_instance_if_in_window(
                    uid,
                    summary,
                    cand_dt,
                    duration_mins,
                    window_start,
                    effective_end,
                ) {
                    out.push(inst);
                    emitted += 1;
                }
            }
        }
        if let Some(max_c) = rule.count {
            if total_occurrences >= max_c {
                return false;
            }
        }
        wib_days <= effective_end + 2 && emitted < MAX_EMITTED
    };

    match rule.freq {
        RruleFreq::Daily => {
            let step = interval as i64;
            let mut cur_days = start_src_days;
            // Fast-forward old infinite daily series without `COUNT` directly to `window_start`.
            if rule.count.is_none() && cur_days < window_start - step {
                let jumps = (window_start - 2 - cur_days).div_euclid(step).max(0);
                cur_days += jumps * step;
            }
            for _ in 0..MAX_STEPS {
                if cur_days > effective_end + 2 {
                    break;
                }
                let (cy, cm, cd) = days_to_ymd(cur_days);
                if !rule.by_day.is_empty() && !rule.by_day.contains(&weekday_sunday0(cy, cm, cd)) {
                    cur_days += step;
                    continue;
                }
                if !try_emit(cy, cm, cd) {
                    break;
                }
                cur_days += step;
            }
        }
        RruleFreq::Weekly => {
            let active_days = if rule.by_day.is_empty() {
                vec![weekday_sunday0(
                    dtstart.src_year,
                    dtstart.src_month,
                    dtstart.src_day,
                )]
            } else {
                rule.by_day.clone()
            };
            let start_dow =
                weekday_sunday0(dtstart.src_year, dtstart.src_month, dtstart.src_day) as i64;
            let week0_sunday = start_src_days - start_dow;
            let week_step = (interval as i64) * 7;
            let mut week_sunday = week0_sunday;

            if rule.count.is_none() && week_sunday + 7 < window_start - week_step {
                let jumps = (window_start - 7 - week_sunday).div_euclid(week_step).max(0);
                week_sunday += jumps * week_step;
            }

            'weekly: for _ in 0..MAX_STEPS {
                if week_sunday > effective_end + 2 {
                    break;
                }
                for &dow in &active_days {
                    let cand_days = week_sunday + (dow as i64);
                    if cand_days < start_src_days {
                        continue;
                    }
                    let (cy, cm, cd) = days_to_ymd(cand_days);
                    if !try_emit(cy, cm, cd) {
                        break 'weekly;
                    }
                }
                week_sunday += week_step;
            }
        }
        RruleFreq::Monthly => {
            let month_days = if rule.by_month_day.is_empty() {
                vec![dtstart.src_day]
            } else {
                rule.by_month_day.clone()
            };
            let mut cy = dtstart.src_year;
            let mut cm = dtstart.src_month;
            'monthly: for _ in 0..MAX_STEPS {
                let max_d = days_in_month(cy, cm);
                for &target_d in &month_days {
                    if target_d > max_d {
                        continue;
                    }
                    let cand_days = ymd_to_days(cy, cm, target_d);
                    if cand_days < start_src_days {
                        continue;
                    }
                    if cand_days > effective_end + 2 {
                        break 'monthly;
                    }
                    if !try_emit(cy, cm, target_d) {
                        break 'monthly;
                    }
                }
                let (ny, nm) = shift_month(cy, cm, interval as i32);
                cy = ny;
                cm = nm;
            }
        }
        RruleFreq::Yearly => {
            let mut cy = dtstart.src_year;
            let cm = dtstart.src_month;
            let cd = dtstart.src_day;
            for _ in 0..MAX_STEPS {
                if cd <= days_in_month(cy, cm) {
                    let cand_days = ymd_to_days(cy, cm, cd);
                    if cand_days > effective_end + 2 {
                        break;
                    }
                    if cand_days >= start_src_days && !try_emit(cy, cm, cd) {
                        break;
                    }
                }
                cy = cy.saturating_add(interval as i32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_ics_feed_for_wib;

    #[test]
    fn parses_unfolding_utc_to_wib_tzid_weekly_rrule_and_exdate() {
        let sample_ics = concat!(
            "BEGIN:VCALENDAR\r\n",
            "VERSION:2.0\r\n",
            "BEGIN:VTIMEZONE\r\n",
            "TZID:Custom/ZonePlus9\r\n",
            "BEGIN:STANDARD\r\n",
            "TZOFFSETTO:+0900\r\n",
            "END:STANDARD\r\n",
            "END:VTIMEZONE\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:lanpro-001@google.com\r\n",
            "SUMMARY:Tugas Besar\r\n",
            "  Lanpro\r\n",
            "DTSTART:20261225T183000Z\r\n",
            "DTEND:20261225T193000Z\r\n",
            "END:VEVENT\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:weekly-class@google.com\r\n",
            "SUMMARY:Kuliah Daspro\r\n",
            "DTSTART;TZID=Custom/ZonePlus9:20261225T110000\r\n",
            "RRULE:FREQ=WEEKLY;COUNT=3\r\n",
            "EXDATE;TZID=Custom/ZonePlus9:20270101T110000\r\n",
            "END:VEVENT\r\n",
            "END:VCALENDAR\r\n",
        );

        let events = parse_ics_feed_for_wib(sample_ics, (2026, 12, 25));

        // 1) `2026-12-25 18:30 UTC` -> `2026-12-26 01:30-02:30 WIB`, unfolded title `"Tugas Besar Lanpro"`
        let lanpro = events.iter().find(|e| e.uid == "lanpro-001@google.com");
        assert!(lanpro.is_some());
        if let Some(ev) = lanpro {
            assert_eq!(ev.title, "Tugas Besar Lanpro");
            assert_eq!(ev.due_date, "2026-12-26");
            assert_eq!(ev.time_range.as_deref(), Some("01:30-02:30"));
        }

        // 2) Weekly `COUNT=3` starting `2026-12-25 11:00 (+09:00)` -> `09:00 WIB`,
        //    with middle occurrence `2027-01-01` excluded via `EXDATE` -> 2 occurrences emitted!
        let daspro: Vec<_> = events
            .iter()
            .filter(|e| e.uid == "weekly-class@google.com")
            .collect();
        assert_eq!(daspro.len(), 2);
        assert_eq!(daspro[0].due_date, "2026-12-25");
        assert_eq!(daspro[0].time_range.as_deref(), Some("09:00"));
        assert_eq!(daspro[1].due_date, "2027-01-08");
    }
}
