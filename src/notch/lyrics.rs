use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

/// Custom Win32 message posted by `lyco-lyrics` to wake `NotchWindow` when lyrics results arrive.
pub const WM_APP_NOTCH_LYRICS_EVENT: u32 = WM_APP + 103;

const WINHTTP_TIMEOUT_MS: i32 = 4500;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const LYRICS_CHANNEL_CAPACITY: usize = 16;

/// Single timestamped line parsed from LRC synced lyrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsLine {
    pub time_ms: u64,
    pub text: String,
}

/// Internal lyrics resolution state for the currently playing track.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LyricsStatus {
    #[default]
    Idle,
    Loading,
    OfflineUnavailable,
    NotFound,
    Ready(Vec<LyricsLine>),
}

/// Fetch request dispatched from the UI thread to the `lyco-lyrics` background worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsRequest {
    pub track_key: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration_secs: u64,
}

/// Result delivered from `lyco-lyrics` back to `NotchWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsUpdate {
    pub track_key: String,
    pub status: LyricsStatus,
}

enum WorkerMsg {
    Fetch(LyricsRequest),
    Shutdown,
}

/// RAII wrapper for a WinHTTP `HINTERNET` handle (`*mut c_void`).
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
            // SAFETY: Handle was returned by a WinHTTP open/connect/request call and is closed once.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

/// Non-blocking request sender cloned into `NotchWindow` to dispatch lyrics fetches.
#[derive(Clone)]
pub struct LyricsRequester {
    tx: SyncSender<WorkerMsg>,
}

impl LyricsRequester {
    pub fn request_lyrics(&self, req: LyricsRequest) {
        let _ = self.tx.try_send(WorkerMsg::Fetch(req));
    }
}

/// Lifecycle handle for the `lyco-lyrics` background worker thread.
pub struct LyricsWorkerHandle {
    tx: SyncSender<WorkerMsg>,
    join_handle: Option<JoinHandle<()>>,
}

impl LyricsWorkerHandle {
    /// Spawns the dedicated `lyco-lyrics` background thread and returns the lifecycle handle,
    /// non-blocking [`LyricsRequester`], and [`LyricsUpdate`] receiver for `NotchWindow`.
    pub fn spawn(hwnd: HWND) -> Result<(Self, LyricsRequester, Receiver<LyricsUpdate>), String> {
        let (req_tx, req_rx) = mpsc::sync_channel::<WorkerMsg>(LYRICS_CHANNEL_CAPACITY);
        let (res_tx, res_rx) = mpsc::sync_channel::<LyricsUpdate>(LYRICS_CHANNEL_CAPACITY);
        let hwnd_raw = hwnd.0 as isize;

        let join_handle = thread::Builder::new()
            .name("lyco-lyrics".to_owned())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    run_lyrics_worker(hwnd_raw, req_rx, res_tx);
                }));
            })
            .map_err(|err| format!("Failed to spawn lyco-lyrics thread: {err}"))?;

        let requester = LyricsRequester { tx: req_tx.clone() };
        Ok((
            Self {
                tx: req_tx,
                join_handle: Some(join_handle),
            },
            requester,
            res_rx,
        ))
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.try_send(WorkerMsg::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LyricsWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Canonical track cache key `"{artist_lower}|{title_lower}"`.
pub fn lyrics_track_key(artist: &str, title: &str) -> String {
    format!(
        "{}|{}",
        artist.trim().to_lowercase(),
        title.trim().to_lowercase()
    )
}

/// 64-bit FNV-1a hash used for deterministic offline `.lrc` cache filenames.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// RFC 3986 UTF-8 percent-encoding for URL query parameter values.
pub fn url_encode_utf8(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        let is_unreserved =
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Parses standard LRC synced lyrics (`[mm:ss.xx]` or `[mm:ss.xxx]`, including multi-tag lines
/// and `[offset:<signed_ms>]` metadata) into chronologically sorted [`LyricsLine`] entries.
///
/// Per LRC specification: `[offset:+N]` advances lyrics by `N` ms (`time_ms - N`), while
/// `[offset:-N]` delays lyrics by `N` ms (`time_ms + N`), clamped safely to `>= 0` via
/// saturating arithmetic.
pub fn parse_lrc(lrc: &str) -> Vec<LyricsLine> {
    let mut lines: Vec<LyricsLine> = Vec::new();
    let mut lrc_offset_ms: i64 = 0;

    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut timestamps: Vec<u64> = Vec::new();

        while rest.starts_with('[') {
            let Some(close_idx) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close_idx];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                rest = rest[close_idx + 1..].trim_start();
            } else {
                if let Some(parsed_offset) = parse_lrc_offset_tag(tag) {
                    lrc_offset_ms = parsed_offset;
                }
                // Non-timestamp tag (e.g. `[ar:Artist]`, `[ti:Title]`, `[offset:-500]`): skip tag or line.
                rest = rest[close_idx + 1..].trim_start();
                if timestamps.is_empty() && rest.is_empty() {
                    break;
                }
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let text = rest.trim();
        if text.is_empty() {
            continue;
        }

        for time_ms in timestamps {
            lines.push(LyricsLine {
                time_ms,
                text: text.to_owned(),
            });
        }
    }

    if lrc_offset_ms != 0 {
        // Positive `[offset:+N]` advances lyrics (subtracts N); negative `[offset:-N]` delays (adds N).
        let delta = lrc_offset_ms.saturating_neg();
        for line in &mut lines {
            line.time_ms = line.time_ms.saturating_add_signed(delta);
        }
    }

    lines.sort_by_key(|line| line.time_ms);
    lines
}

fn parse_lrc_offset_tag(tag: &str) -> Option<i64> {
    let colon_idx = tag.find(':')?;
    let key = tag.get(..colon_idx)?.trim();
    if !key.eq_ignore_ascii_case("offset") {
        return None;
    }
    let val_str = tag.get(colon_idx + 1..)?.trim();
    val_str.parse::<i64>().ok()
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let colon_idx = tag.find(':')?;
    let min_str = tag.get(..colon_idx)?.trim();
    let sec_part = tag.get(colon_idx + 1..)?.trim();

    if min_str.is_empty() || !min_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: u64 = min_str.parse().ok()?;

    let (sec_str, frac_ms) = if let Some(dot_idx) = sec_part.find(['.', ':']) {
        let s = sec_part.get(..dot_idx)?;
        let f = sec_part.get(dot_idx + 1..)?;
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let frac = parse_fractional_ms(f)?;
        (s, frac)
    } else {
        (sec_part, 0u64)
    };

    if sec_str.is_empty() || !sec_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: u64 = sec_str.parse().ok()?;

    minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(frac_ms)
}

fn parse_fractional_ms(frac: &str) -> Option<u64> {
    let bytes = frac.as_bytes();
    let d0 = (*bytes.first()? - b'0') as u64;
    let d1 = bytes.get(1).map(|&b| (b - b'0') as u64).unwrap_or(0);
    let d2 = bytes.get(2).map(|&b| (b - b'0') as u64).unwrap_or(0);
    Some(d0 * 100 + d1 * 10 + d2)
}

/// Returns the index of the active lyric line for `position_ms` (the latest line with
/// `line.time_ms <= position_ms`), or `None` if `lines` is empty or playback hasn't
/// reached the first timestamp yet.
pub fn active_line_index(lines: &[LyricsLine], position_ms: u64) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let next_idx = lines.partition_point(|line| line.time_ms <= position_ms);
    if next_idx == 0 {
        None
    } else {
        Some(next_idx - 1)
    }
}

/// Panic-free lightweight JSON string field extractor (e.g. `"syncedLyrics"`).
///
/// Handles standard JSON escapes (`\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t`, and `\uXXXX`
/// including UTF-16 surrogate pairs) and returns `None` if the field is missing or `null`.
pub fn extract_json_string_field(json: &str, field_name: &str) -> Option<String> {
    let bytes = json.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            let (key, next_i) = parse_json_string(bytes, i)?;
            i = skip_json_ws(bytes, next_i);
            if i < bytes.len() && bytes[i] == b':' {
                i = skip_json_ws(bytes, i + 1);
                if key == field_name {
                    if i < bytes.len() && bytes[i] == b'"' {
                        let (val, _) = parse_json_string(bytes, i)?;
                        return Some(val);
                    }
                    return None;
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn skip_json_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn parse_hex4(bytes: &[u8], start: usize) -> Option<u16> {
    let slice = bytes.get(start..start + 4)?;
    let mut val: u16 = 0;
    for &b in slice {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u16,
            b'a'..=b'f' => (b - b'a' + 10) as u16,
            b'A'..=b'F' => (b - b'A' + 10) as u16,
            _ => return None,
        };
        val = (val << 4) | digit;
    }
    Some(val)
}

fn parse_json_string(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if bytes.get(start).copied() != Some(b'"') {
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
                    let code = parse_hex4(bytes, i + 1)?;
                    i += 5;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'u') {
                            if let Some(low) = parse_hex4(bytes, i + 2) {
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    i += 6;
                                    let combined = 0x10000
                                        + (((code as u32 - 0xD800) << 10)
                                            | (low as u32 - 0xDC00));
                                    if let Some(ch) = char::from_u32(combined) {
                                        out.push(ch);
                                        continue;
                                    }
                                }
                            }
                        }
                        out.push('\u{FFFD}');
                    } else if let Some(ch) = char::from_u32(code as u32) {
                        out.push(ch);
                    } else {
                        out.push('\u{FFFD}');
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
            // Decode UTF-8 multi-byte sequence safely from the remaining slice.
            let rem = std::str::from_utf8(bytes.get(i..)?).ok()?;
            let ch = rem.chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    None
}

fn run_lyrics_worker(
    hwnd_raw: isize,
    req_rx: Receiver<WorkerMsg>,
    res_tx: SyncSender<LyricsUpdate>,
) {
    let mut mem_cache: HashMap<String, Vec<LyricsLine>> = HashMap::new();
    let cache_dir = resolve_lyrics_cache_dir();

    while let Ok(first_msg) = req_rx.recv() {
        let mut latest_req: Option<LyricsRequest> = None;
        let mut should_shutdown = false;

        match first_msg {
            WorkerMsg::Fetch(req) => latest_req = Some(req),
            WorkerMsg::Shutdown => should_shutdown = true,
        }

        // Coalesce rapid track skips so we only resolve the latest requested song.
        while let Ok(next_msg) = req_rx.try_recv() {
            match next_msg {
                WorkerMsg::Fetch(req) => latest_req = Some(req),
                WorkerMsg::Shutdown => should_shutdown = true,
            }
        }

        if should_shutdown {
            break;
        }

        let Some(req) = latest_req else {
            continue;
        };

        let status = resolve_lyrics(&req, &mut mem_cache, cache_dir.as_ref());
        let update = LyricsUpdate {
            track_key: req.track_key,
            status,
        };

        if res_tx.try_send(update).is_ok() && hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            // SAFETY: `PostMessageW` is thread-safe; invalid HWND after shutdown is ignored cleanly.
            let _ = unsafe {
                PostMessageW(Some(hwnd), WM_APP_NOTCH_LYRICS_EVENT, WPARAM(0), LPARAM(0))
            };
        }
    }
}

fn resolve_lyrics(
    req: &LyricsRequest,
    mem_cache: &mut HashMap<String, Vec<LyricsLine>>,
    cache_dir: Option<&PathBuf>,
) -> LyricsStatus {
    if req.title.trim().is_empty() {
        return LyricsStatus::NotFound;
    }

    // 1. In-memory cache lookup
    if let Some(lines) = mem_cache.get(&req.track_key) {
        return LyricsStatus::Ready(lines.clone());
    }

    // 2. Offline disk cache lookup (`%LOCALAPPDATA%\lyco-shell\lyrics_cache\<fnv1a_64_hex>.lrc`)
    let disk_path = cache_dir.map(|dir| {
        let hash = fnv1a_64(req.track_key.as_bytes());
        dir.join(format!("{hash:016x}.lrc"))
    });
    if let Some(ref path) = disk_path {
        if let Ok(raw_lrc) = fs::read_to_string(path) {
            let parsed = parse_lrc(&raw_lrc);
            if !parsed.is_empty() {
                mem_cache.insert(req.track_key.clone(), parsed.clone());
                return LyricsStatus::Ready(parsed);
            }
        }
    }

    // 3. Online fetch via WinHTTP from lrclib.net
    match fetch_lrclib_synced_lyrics(req) {
        FetchOutcome::SyncedLrc(raw_lrc) => {
            let mut parsed = parse_lrc(&raw_lrc);
            if parsed.is_empty() {
                LyricsStatus::NotFound
            } else {
                // Convert Japanese lyrics (kanji/kana) to romaji before caching to disk.
                romanize_japanese_lines(&mut parsed);

                if let Some(ref path) = disk_path {
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let serialized = serialize_lrc(&parsed);
                    let _ = fs::write(path, serialized.as_bytes());
                }
                mem_cache.insert(req.track_key.clone(), parsed.clone());
                LyricsStatus::Ready(parsed)
            }
        }
        FetchOutcome::NotFound => LyricsStatus::NotFound,
        FetchOutcome::OfflineUnavailable => LyricsStatus::OfflineUnavailable,
    }
}

fn serialize_lrc(lines: &[LyricsLine]) -> String {
    let mut out = String::with_capacity(lines.len() * 40);
    for line in lines {
        let total_secs = line.time_ms / 1_000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        let centis = (line.time_ms % 1_000) / 10;
        out.push_str(&format!("[{:02}:{:02}.{:02}]{}\n", mins, secs, centis, line.text));
    }
    out
}

fn resolve_lyrics_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    if base.is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join("lyco-shell").join("lyrics_cache"))
}

enum FetchOutcome {
    SyncedLrc(String),
    NotFound,
    OfflineUnavailable,
}

enum HttpResponse {
    Ok(String),
    NotFound,
    Error,
}

/// Returns `true` if `s` contains any Hiragana (`U+3040..=U+309F`) or Katakana (`U+30A0..=U+30FF`).
pub fn contains_kana(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3040}'..='\u{309F}').contains(&c) || ('\u{30A0}'..='\u{30FF}').contains(&c))
}

/// Returns `true` if `s` contains any CJK Unified Ideograph (`U+4E00..=U+9FFF` or Extension A `U+3400..=U+4DBF`).
pub fn contains_kanji(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

fn is_romaji_text(s: &str) -> bool {
    !contains_kanji(s) && !contains_kana(s)
}

/// Normalizes YouTube / noisy media metadata by stripping bracketed segments `(...)`, `[...]`,
/// `【...】` containing common video/audio noise keywords and trailing channel/official suffixes
/// (case-insensitive), then collapsing redundant whitespace.
pub fn clean_youtube_metadata(raw: &str) -> String {
    const BRACKET_NOISE_KEYWORDS: &[&str] = &[
        "official music video",
        "official video",
        "official lyric video",
        "official audio",
        "music video",
        "lyric video",
        "lyrics",
        "official",
        "audio",
        "topic",
        "vevo",
        "m/v",
        "mv",
        "4k",
        "hd",
    ];

    const TRAILING_SUFFIXES: &[&str] = &[
        " - official music video",
        " - official video",
        " - music video",
        " - lyric video",
        " - official",
        " - topic",
        " official music video",
        " official video",
        " music video",
        " lyric video",
        " official",
        " lyrics",
        " topic",
        " audio",
        " vevo",
        "vevo",
        " m/v",
        " mv",
        " 4k",
        " hd",
    ];

    let mut current = strip_noisy_brackets(raw.trim(), BRACKET_NOISE_KEYWORDS);

    // Strip trailing channel/official suffixes case-insensitively.
    loop {
        let trimmed = current.trim_end_matches(|c: char| c.is_whitespace() || c == '|' || c == '-');
        let trimmed_str = trimmed.to_owned();
        let lower = trimmed_str.to_lowercase();
        let mut stripped = false;
        for suffix in TRAILING_SUFFIXES {
            if lower.ends_with(suffix) && trimmed_str.len() > suffix.len() {
                let cut = trimmed_str.len() - suffix.len();
                if trimmed_str.is_char_boundary(cut) {
                    current = trimmed_str[..cut].trim().to_owned();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            current = trimmed_str;
            break;
        }
    }

    collapse_whitespace(&current)
}

fn strip_noisy_brackets(input: &str, noise_keywords: &[&str]) -> String {
    let pairs = [('(', ')'), ('[', ']'), ('【', '】')];
    let mut current = input.to_owned();

    loop {
        let mut removed = false;
        for (open, close) in pairs {
            let mut search_from = 0usize;
            while let Some(rel_open) = current.get(search_from..).and_then(|s| s.find(open)) {
                let abs_open = search_from + rel_open;
                let after_open = abs_open + open.len_utf8();
                let Some(rel_close) = current.get(after_open..).and_then(|s| s.find(close)) else {
                    break;
                };
                let abs_close = after_open + rel_close;
                let end_idx = abs_close + close.len_utf8();
                let inner_lower = current
                    .get(after_open..abs_close)
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();

                let is_noise = noise_keywords.iter().any(|kw| {
                    if kw.len() <= 2 {
                        // Match short tokens (`mv`, `hd`, `4k`) on word boundaries.
                        inner_lower
                            .split(|c: char| !c.is_ascii_alphanumeric())
                            .any(|tok| tok == *kw)
                    } else {
                        inner_lower.contains(kw)
                    }
                });

                if is_noise && current.is_char_boundary(abs_open) && current.is_char_boundary(end_idx)
                {
                    let mut next = String::with_capacity(current.len());
                    next.push_str(&current[..abs_open]);
                    next.push(' ');
                    next.push_str(&current[end_idx..]);
                    current = next;
                    removed = true;
                    break;
                }
                search_from = end_idx;
            }
            if removed {
                break;
            }
        }
        if !removed {
            break;
        }
    }

    current
}

/// Removes all parenthesized/bracketed groups `(...)`, `[...]`, `【...】` for title-only fallback search.
fn strip_all_brackets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut paren_depth: usize = 0;
    let mut square_depth: usize = 0;
    let mut cjk_depth: usize = 0;

    for ch in input.chars() {
        match ch {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                    out.push(' ');
                }
            }
            '[' => square_depth += 1,
            ']' => {
                if square_depth > 0 {
                    square_depth -= 1;
                    out.push(' ');
                }
            }
            '【' => cjk_depth += 1,
            '】' => {
                if cjk_depth > 0 {
                    cjk_depth -= 1;
                    out.push(' ');
                }
            }
            _ => {
                if paren_depth == 0 && square_depth == 0 && cjk_depth == 0 {
                    out.push(ch);
                }
            }
        }
    }

    collapse_whitespace(&out)
}

fn collapse_whitespace(input: &str) -> String {
    let mut normalized = String::with_capacity(input.len());
    for word in input.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(word);
    }
    normalized
}

/// If `title` contains a `" - "`, `" – "`, `" — "`, or `" | "` separator (common on YouTube,
/// e.g. `"Yorushika - The Clouds and the Ghost"`), extracts `(artist_part, track_part)` when
/// both sides are non-empty.
pub fn extract_artist_title_from_dash(title: &str) -> Option<(String, String)> {
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some(idx) = title.find(sep) {
            let left = title.get(..idx)?.trim();
            let right = title.get(idx + sep.len()..)?.trim();
            if !left.is_empty() && !right.is_empty() {
                return Some((left.to_owned(), right.to_owned()));
            }
        }
    }
    None
}

/// Panic-free JSON numeric field extractor (e.g. `"duration": 215.5`).
fn extract_json_number_field(json: &str, field_name: &str) -> Option<f64> {
    let bytes = json.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            let (key, next_i) = parse_json_string(bytes, i)?;
            i = skip_json_ws(bytes, next_i);
            if i < bytes.len() && bytes[i] == b':' {
                i = skip_json_ws(bytes, i + 1);
                if key == field_name {
                    let start = i;
                    while i < bytes.len()
                        && matches!(
                            bytes[i],
                            b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'
                        )
                    {
                        i += 1;
                    }
                    let num_str = std::str::from_utf8(bytes.get(start..i)?).ok()?;
                    return num_str.parse::<f64>().ok().filter(|v| v.is_finite());
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Selects the best non-empty `"syncedLyrics"` entry from an LRCLIB `/api/search` JSON array.
///
/// - Ignores entries with null/empty `syncedLyrics`.
/// - When `duration_secs > 0`, prioritizes entries within `<= 12` seconds of the target duration
///   (closest match wins, with a small tie-break bonus for candidates already in Latin/romaji).
/// - If no entry is within 12 seconds (or `duration_secs == 0`), returns the best available synced
///   candidate (preferring romaji when tied).
pub fn select_best_synced_lyrics_from_search_array(
    json: &str,
    duration_secs: u64,
) -> Option<String> {
    let bytes = json.as_bytes();
    let mut i = skip_json_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'[') {
        return None;
    }
    i += 1;

    // Tuple: (tier: 0 = within 12s, 1 = outside 12s / unknown dur; score: lower is better; lrc)
    let mut best: Option<(u8, f64, String)> = None;
    let mut seq_idx: f64 = 0.0;

    while i < bytes.len() {
        i = skip_json_ws(bytes, i);
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b']' {
            break;
        }
        if b == b',' {
            i += 1;
            continue;
        }
        if b != b'{' {
            i += 1;
            continue;
        }

        // Scan balanced `{ ... }` object while respecting string literals and escapes.
        let obj_start = i;
        let mut depth: usize = 0;
        let mut in_string = false;
        let mut escaped = false;
        let mut obj_end: Option<usize> = None;

        while i < bytes.len() {
            let ch = bytes[i];
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == b'\\' {
                    escaped = true;
                } else if ch == b'"' {
                    in_string = false;
                }
            } else if ch == b'"' {
                in_string = true;
            } else if ch == b'{' {
                depth += 1;
            } else if ch == b'}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    obj_end = Some(i + 1);
                    i += 1;
                    break;
                }
            }
            i += 1;
        }

        let Some(end_idx) = obj_end else {
            break;
        };
        let Ok(obj_str) = std::str::from_utf8(&bytes[obj_start..end_idx]) else {
            continue;
        };

        let Some(lrc) = extract_json_string_field(obj_str, "syncedLyrics") else {
            continue;
        };
        if lrc.trim().is_empty() {
            continue;
        }

        let romaji_bonus = if is_romaji_text(&lrc) { 0.35 } else { 0.0 };
        let (tier, score) = if duration_secs > 0 {
            if let Some(cand_dur) = extract_json_number_field(obj_str, "duration") {
                let diff = (cand_dur - (duration_secs as f64)).abs();
                // Ignore wildly mismatched versions (> 15s off) so wrong edits/live tracks don't desync.
                if diff > 15.0 {
                    seq_idx += 1.0;
                    continue;
                }
                if diff <= 3.0 {
                    (0u8, diff - romaji_bonus)
                } else {
                    (1u8, diff - romaji_bonus)
                }
            } else {
                (2u8, 10_000.0 + seq_idx - romaji_bonus)
            }
        } else {
            (0u8, seq_idx - romaji_bonus * 10.0)
        };
        seq_idx += 1.0;

        let replace = match best {
            Some((best_tier, best_score, _)) => {
                tier < best_tier || (tier == best_tier && score < best_score)
            }
            None => true,
        };
        if replace {
            best = Some((tier, score, lrc));
        }
    }

    best.map(|(_, _, lrc)| lrc)
}

fn build_lrclib_get_path(artist: &str, title: &str, album: &str, duration_secs: u64) -> String {
    let mut path = format!(
        "/api/get?artist_name={}&track_name={}&album_name={}",
        url_encode_utf8(artist.trim()),
        url_encode_utf8(title.trim()),
        url_encode_utf8(album.trim()),
    );
    if duration_secs > 0 {
        path.push_str(&format!("&duration={}", duration_secs));
    }
    path
}

fn build_lrclib_search_path(query: &str) -> String {
    format!("/api/search?q={}", url_encode_utf8(query.trim()))
}

fn winhttp_get(connect: &WinHttpHandle, path_str: &str) -> HttpResponse {
    let mut path_utf16: Vec<u16> = path_str.encode_utf16().collect();
    path_utf16.push(0);

    let Some(request) = WinHttpHandle::new(unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            w!("GET"),
            PCWSTR(path_utf16.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    }) else {
        eprintln!("[lyco-lyrics] WinHttpOpenRequest failed for {path_str}");
        return HttpResponse::Error;
    };

    if let Err(err) = unsafe { WinHttpSendRequest(request.raw(), None, None, 0, 0, 0) } {
        eprintln!("[lyco-lyrics] WinHttpSendRequest failed for {path_str}: {err}");
        return HttpResponse::Error;
    }

    if let Err(err) = unsafe { WinHttpReceiveResponse(request.raw(), std::ptr::null_mut()) } {
        eprintln!("[lyco-lyrics] WinHttpReceiveResponse failed for {path_str}: {err}");
        return HttpResponse::Error;
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    let mut header_index: u32 = 0;
    if let Err(err) = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            &mut header_index,
        )
    } {
        eprintln!("[lyco-lyrics] WinHttpQueryHeaders failed for {path_str}: {err}");
        return HttpResponse::Error;
    }

    if status_code == 404 {
        eprintln!("[lyco-lyrics] LRCLIB GET {path_str} -> HTTP 404");
        return HttpResponse::NotFound;
    }
    if status_code != 200 {
        eprintln!("[lyco-lyrics] LRCLIB GET {path_str} -> HTTP {status_code}");
        return HttpResponse::Error;
    }

    let mut body: Vec<u8> = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if let Err(err) = unsafe { WinHttpQueryDataAvailable(request.raw(), &mut avail) } {
            eprintln!("[lyco-lyrics] WinHttpQueryDataAvailable failed: {err}");
            return HttpResponse::Error;
        }
        if avail == 0 {
            break;
        }

        let remaining = MAX_RESPONSE_BYTES.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        let to_read = (avail as usize).min(remaining).min(16 * 1024);
        let mut chunk = vec![0u8; to_read];
        let mut bytes_read: u32 = 0;
        if let Err(err) = unsafe {
            WinHttpReadData(
                request.raw(),
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut bytes_read,
            )
        } {
            eprintln!("[lyco-lyrics] WinHttpReadData failed: {err}");
            return HttpResponse::Error;
        }
        if bytes_read == 0 {
            break;
        }
        let valid_len = (bytes_read as usize).min(chunk.len());
        body.extend_from_slice(&chunk[..valid_len]);
    }

    match String::from_utf8(body) {
        Ok(s) => HttpResponse::Ok(s),
        Err(_) => HttpResponse::NotFound,
    }
}

fn fetch_lrclib_synced_lyrics(req: &LyricsRequest) -> FetchOutcome {
    // SAFETY: All WinHTTP handles are owned by RAII `WinHttpHandle` guards and closed in reverse order.
    let Some(session) = WinHttpHandle::new(unsafe {
        WinHttpOpen(
            w!("lyco-shell/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    }) else {
        eprintln!("[lyco-lyrics] WinHttpOpen failed");
        return FetchOutcome::OfflineUnavailable;
    };

    let _ = unsafe {
        WinHttpSetTimeouts(
            session.raw(),
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
        )
    };

    let Some(connect) = WinHttpHandle::new(unsafe {
        WinHttpConnect(
            session.raw(),
            w!("lrclib.net"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    }) else {
        eprintln!("[lyco-lyrics] WinHttpConnect(lrclib.net) failed");
        return FetchOutcome::OfflineUnavailable;
    };

    let clean_artist = clean_youtube_metadata(&req.artist);
    let clean_title = clean_youtube_metadata(&req.title);
    let clean_album = clean_youtube_metadata(&req.album);
    let dash_pair = extract_artist_title_from_dash(&clean_title);

    let mut had_network_error = false;
    let mut tried_paths: Vec<String> = Vec::with_capacity(5);

    // Step 1: Exact `/api/get` with cleaned metadata.
    let step1_path = build_lrclib_get_path(&clean_artist, &clean_title, &clean_album, req.duration_secs);
    tried_paths.push(step1_path.clone());
    match winhttp_get(&connect, &step1_path) {
        HttpResponse::Ok(body) => {
            if let Some(lrc) = extract_json_string_field(&body, "syncedLyrics") {
                if !lrc.trim().is_empty() {
                    return FetchOutcome::SyncedLrc(lrc);
                }
            }
        }
        HttpResponse::NotFound => {}
        HttpResponse::Error => {
            had_network_error = true;
        }
    }

    // Step 2: If title split into `(cand_artist, cand_track)` via `" - "` / `" – "` / `" | "`,
    // try `/api/get` once more with the split candidate pair.
    if let Some((ref cand_artist, ref cand_track)) = dash_pair {
        let step2_path = build_lrclib_get_path(cand_artist, cand_track, "", req.duration_secs);
        if !tried_paths.contains(&step2_path) {
            tried_paths.push(step2_path.clone());
            match winhttp_get(&connect, &step2_path) {
                HttpResponse::Ok(body) => {
                    if let Some(lrc) = extract_json_string_field(&body, "syncedLyrics") {
                        if !lrc.trim().is_empty() {
                            return FetchOutcome::SyncedLrc(lrc);
                        }
                    }
                    had_network_error = false;
                }
                HttpResponse::NotFound => {
                    had_network_error = false;
                }
                HttpResponse::Error => {
                    had_network_error = true;
                }
            }
        }
    }

    // Step 3: `/api/search?q={clean_artist} {clean_title}`
    let step3_query = if !clean_artist.is_empty()
        && !clean_title
            .to_lowercase()
            .contains(&clean_artist.to_lowercase())
    {
        format!("{clean_artist} {clean_title}")
    } else {
        clean_title.clone()
    };

    // Step 4: `/api/search?q={cand_artist} {cand_track}` (if split differs from Step 3)
    let step4_query = dash_pair
        .as_ref()
        .map(|(a, t)| format!("{a} {t}"))
        .unwrap_or_default();

    // Step 5: `/api/search?q={track_only_without_brackets}` (handles Kanji/channel artist mismatches)
    let raw_track_only = dash_pair
        .as_ref()
        .map(|(_, t)| t.as_str())
        .unwrap_or(clean_title.as_str());
    let step5_query = strip_all_brackets(raw_track_only);

    for query in [step3_query, step4_query, step5_query] {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            continue;
        }
        let search_path = build_lrclib_search_path(trimmed);
        if tried_paths.contains(&search_path) {
            continue;
        }
        tried_paths.push(search_path.clone());

        match winhttp_get(&connect, &search_path) {
            HttpResponse::Ok(body) => {
                if let Some(lrc) =
                    select_best_synced_lyrics_from_search_array(&body, req.duration_secs)
                {
                    return FetchOutcome::SyncedLrc(lrc);
                }
                had_network_error = false;
            }
            HttpResponse::NotFound => {
                had_network_error = false;
            }
            HttpResponse::Error => {
                had_network_error = true;
            }
        }
    }

    if had_network_error {
        FetchOutcome::OfflineUnavailable
    } else {
        FetchOutcome::NotFound
    }
}

/// Automatically converts Japanese lyric lines (kanji / hiragana / katakana) to romaji:
/// - No kanji & no kana: untouched.
/// - Contains kanji: 1x batched WinHTTP call per ~900-char chunk to Google Translate (`dt=rm`),
///   falling back gracefully to offline Hepburn kana-to-romaji on error/mismatch.
/// - Any remaining kana: offline Hepburn `kana_to_romaji`.
fn romanize_japanese_lines(lines: &mut [LyricsLine]) {
    let any_kanji = lines.iter().any(|l| contains_kanji(&l.text));
    let any_kana = lines.iter().any(|l| contains_kana(&l.text));
    if !any_kanji && !any_kana {
        return;
    }

    if any_kanji {
        batch_romanize_kanji_via_google(lines);
    }

    for line in lines.iter_mut() {
        if contains_kana(&line.text) {
            line.text = kana_to_romaji(&line.text);
        }
    }
}

fn batch_romanize_kanji_via_google(lines: &mut [LyricsLine]) {
    const MAX_CHUNK_CHARS: usize = 900;

    let Some(session) = WinHttpHandle::new(unsafe {
        WinHttpOpen(
            w!("lyco-shell/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    }) else {
        return;
    };

    let _ = unsafe {
        WinHttpSetTimeouts(
            session.raw(),
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
            WINHTTP_TIMEOUT_MS,
        )
    };

    let Some(connect) = WinHttpHandle::new(unsafe {
        WinHttpConnect(
            session.raw(),
            w!("translate.googleapis.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    }) else {
        return;
    };

    let mut idx = 0usize;
    while idx < lines.len() {
        let mut chunk_indices: Vec<usize> = Vec::new();
        let mut chunk_text = String::new();
        let mut chunk_chars: usize = 0;

        while idx < lines.len() {
            let line_text = lines[idx].text.replace(['\r', '\n'], " ");
            let line_chars = line_text.chars().count();
            if !chunk_indices.is_empty() && chunk_chars + line_chars + 1 > MAX_CHUNK_CHARS {
                break;
            }
            if !chunk_text.is_empty() {
                chunk_text.push('\n');
                chunk_chars += 1;
            }
            chunk_text.push_str(&line_text);
            chunk_chars += line_chars;
            chunk_indices.push(idx);
            idx += 1;
        }

        if chunk_indices.is_empty() || !contains_kanji(&chunk_text) {
            continue;
        }

        let path = format!(
            "/translate_a/single?client=gtx&sl=ja&tl=en&dt=rm&q={}",
            url_encode_utf8(&chunk_text)
        );
        if let HttpResponse::Ok(body) = winhttp_get(&connect, &path) {
            if let Some(romanized_block) = extract_google_romanization(&body) {
                let romanized_lines: Vec<&str> = romanized_block.lines().collect();
                if romanized_lines.len() == chunk_indices.len() {
                    for (line_idx, rom) in chunk_indices.into_iter().zip(romanized_lines) {
                        let cleaned = rom.trim();
                        if !cleaned.is_empty() {
                            lines[line_idx].text = cleaned.to_owned();
                        }
                    }
                }
            }
        }
    }
}

/// Panic-free extractor for the romanization string (`root[0][*][3]`) returned by
/// `translate.googleapis.com/translate_a/single?client=gtx&sl=ja&tl=en&dt=rm`.
fn extract_google_romanization(json: &str) -> Option<String> {
    let bytes = json.as_bytes();
    let mut i = skip_json_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'[') {
        return None;
    }
    i = skip_json_ws(bytes, i + 1);
    if bytes.get(i).copied() != Some(b'[') {
        return None;
    }
    i += 1;

    let mut out = String::new();
    while i < bytes.len() {
        i = skip_json_ws(bytes, i);
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b']' {
            break;
        }
        if b == b',' {
            i += 1;
            continue;
        }
        if b != b'[' {
            i = skip_json_value(bytes, i)?;
            continue;
        }

        // Inside a tuple `root[0][k] = [elem0, elem1, elem2, elem3, ...]`
        i += 1;
        let mut elem_idx: usize = 0;
        while i < bytes.len() {
            i = skip_json_ws(bytes, i);
            let Some(&eb) = bytes.get(i) else {
                break;
            };
            if eb == b']' {
                i += 1;
                break;
            }
            if eb == b',' {
                i += 1;
                continue;
            }
            if elem_idx == 3 && eb == b'"' {
                let (rom_str, next_i) = parse_json_string(bytes, i)?;
                if !rom_str.is_empty() {
                    out.push_str(&rom_str);
                }
                i = next_i;
            } else {
                i = skip_json_value(bytes, i)?;
            }
            elem_idx += 1;
        }
    }

    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let i = skip_json_ws(bytes, start);
    let &b = bytes.get(i)?;
    match b {
        b'"' => {
            let (_, next_i) = parse_json_string(bytes, i)?;
            Some(next_i)
        }
        b'[' | b'{' => {
            let mut idx = i;
            let mut depth: usize = 0;
            let mut in_string = false;
            let mut escaped = false;
            while idx < bytes.len() {
                let ch = bytes[idx];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if ch == b'\\' {
                        escaped = true;
                    } else if ch == b'"' {
                        in_string = false;
                    }
                } else if ch == b'"' {
                    in_string = true;
                } else if ch == b'[' || ch == b'{' {
                    depth += 1;
                } else if ch == b']' || ch == b'}' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(idx + 1);
                    }
                }
                idx += 1;
            }
            None
        }
        _ => {
            let mut idx = i;
            while idx < bytes.len()
                && !matches!(bytes[idx], b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n')
            {
                idx += 1;
            }
            Some(idx)
        }
    }
}

/// Offline Hepburn Hiragana/Katakana-to-Romaji converter:
/// - Handles digraphs (`きゃ/しゃ/ちゃ/にゃ/...`), sokuon (`っ/ッ` doubling next consonant),
///   long vowel mark (`ー` repeating previous vowel), and `ん/ン` -> `n`.
/// - Passes non-kana characters through unchanged.
pub fn kana_to_romaji(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];

        // Long vowel mark (`ー`): repeat last ASCII vowel in `out`.
        if ch == 'ー' {
            if let Some(last_v) = out
                .chars()
                .rev()
                .find(|c| matches!(c.to_ascii_lowercase(), 'a' | 'i' | 'u' | 'e' | 'o'))
            {
                out.push(last_v.to_ascii_lowercase());
            }
            i += 1;
            continue;
        }

        let hira = normalize_katakana_to_hiragana(ch);

        // Sokuon (`っ` / `ッ`): double the leading consonant of the following kana.
        if hira == 'っ' {
            if let Some((next_rom, _)) = lookup_kana_at(&chars, i + 1) {
                if let Some(first_c) = next_rom.chars().next() {
                    if first_c.is_ascii_alphabetic()
                        && !matches!(first_c, 'a' | 'i' | 'u' | 'e' | 'o')
                    {
                        if next_rom.starts_with("ch") {
                            out.push('t');
                        } else {
                            out.push(first_c);
                        }
                    }
                }
            }
            i += 1;
            continue;
        }

        if let Some((rom, consumed)) = lookup_kana_at(&chars, i) {
            out.push_str(rom);
            i += consumed;
        } else {
            out.push(ch);
            i += 1;
        }
    }

    out
}

#[inline]
fn normalize_katakana_to_hiragana(ch: char) -> char {
    let code = ch as u32;
    if (0x30A1..=0x30F6).contains(&code) {
        char::from_u32(code - 0x60).unwrap_or(ch)
    } else {
        ch
    }
}

fn lookup_kana_at(chars: &[char], idx: usize) -> Option<(&'static str, usize)> {
    let c0 = normalize_katakana_to_hiragana(*chars.get(idx)?);

    // Check 2-char digraphs first (yoon & extended katakana combinations).
    if let Some(&raw1) = chars.get(idx + 1) {
        let c1 = normalize_katakana_to_hiragana(raw1);
        let digraph = match (c0, c1) {
            ('き', 'ゃ') => Some("kya"),
            ('き', 'ゅ') => Some("kyu"),
            ('き', 'ょ') => Some("kyo"),
            ('し', 'ゃ') => Some("sha"),
            ('し', 'ゅ') => Some("shu"),
            ('し', 'ょ') => Some("sho"),
            ('し', 'ぇ') => Some("she"),
            ('ち', 'ゃ') => Some("cha"),
            ('ち', 'ゅ') => Some("chu"),
            ('ち', 'ょ') => Some("cho"),
            ('ち', 'ぇ') => Some("che"),
            ('に', 'ゃ') => Some("nya"),
            ('に', 'ゅ') => Some("nyu"),
            ('に', 'ょ') => Some("nyo"),
            ('ひ', 'ゃ') => Some("hya"),
            ('ひ', 'ゅ') => Some("hyu"),
            ('ひ', 'ょ') => Some("hyo"),
            ('み', 'ゃ') => Some("mya"),
            ('み', 'ゅ') => Some("myu"),
            ('み', 'ょ') => Some("myo"),
            ('り', 'ゃ') => Some("rya"),
            ('り', 'ゅ') => Some("ryu"),
            ('り', 'ょ') => Some("ryo"),
            ('ぎ', 'ゃ') => Some("gya"),
            ('ぎ', 'ゅ') => Some("gyu"),
            ('ぎ', 'ょ') => Some("gyo"),
            ('じ', 'ゃ') => Some("ja"),
            ('じ', 'ゅ') => Some("ju"),
            ('じ', 'ょ') => Some("jo"),
            ('じ', 'ぇ') => Some("je"),
            ('び', 'ゃ') => Some("bya"),
            ('び', 'ゅ') => Some("byu"),
            ('び', 'ょ') => Some("byo"),
            ('ぴ', 'ゃ') => Some("pya"),
            ('ぴ', 'ゅ') => Some("pyu"),
            ('ぴ', 'ょ') => Some("pyo"),
            ('ふ', 'ぁ') => Some("fa"),
            ('ふ', 'ぃ') => Some("fi"),
            ('ふ', 'ぇ') => Some("fe"),
            ('ふ', 'ぉ') => Some("fo"),
            ('て', 'ぃ') => Some("ti"),
            ('で', 'ぃ') => Some("di"),
            ('う', 'ぃ') => Some("wi"),
            ('う', 'ぇ') => Some("we"),
            ('う', 'ぉ') => Some("wo"),
            ('ゔ', 'ぁ') => Some("va"),
            ('ゔ', 'ぃ') => Some("vi"),
            ('ゔ', 'ぇ') => Some("ve"),
            ('ゔ', 'ぉ') => Some("vo"),
            _ => None,
        };
        if let Some(rom) = digraph {
            return Some((rom, 2));
        }
    }

    let single = match c0 {
        'あ' | 'ぁ' => "a",
        'い' | 'ぃ' => "i",
        'う' | 'ぅ' => "u",
        'え' | 'ぇ' => "e",
        'お' | 'ぉ' => "o",
        'か' => "ka",
        'き' => "ki",
        'く' => "ku",
        'け' => "ke",
        'こ' => "ko",
        'さ' => "sa",
        'し' => "shi",
        'す' => "su",
        'せ' => "se",
        'そ' => "so",
        'た' => "ta",
        'ち' => "chi",
        'つ' => "tsu",
        'て' => "te",
        'と' => "to",
        'な' => "na",
        'に' => "ni",
        'ぬ' => "nu",
        'ね' => "ne",
        'の' => "no",
        'は' => "ha",
        'ひ' => "hi",
        'ふ' => "fu",
        'へ' => "he",
        'ほ' => "ho",
        'ま' => "ma",
        'み' => "mi",
        'む' => "mu",
        'め' => "me",
        'も' => "mo",
        'や' | 'ゃ' => "ya",
        'ゆ' | 'ゅ' => "yu",
        'よ' | 'ょ' => "yo",
        'ら' => "ra",
        'り' => "ri",
        'る' => "ru",
        'れ' => "re",
        'ろ' => "ro",
        'わ' | 'ゎ' => "wa",
        'を' => "wo",
        'ん' => "n",
        'が' => "ga",
        'ぎ' => "gi",
        'ぐ' => "gu",
        'げ' => "ge",
        'ご' => "go",
        'ざ' => "za",
        'じ' => "ji",
        'ず' => "zu",
        'ぜ' => "ze",
        'ぞ' => "zo",
        'だ' => "da",
        'ぢ' => "ji",
        'づ' => "zu",
        'で' => "de",
        'ど' => "do",
        'ば' => "ba",
        'び' => "bi",
        'ぶ' => "bu",
        'べ' => "be",
        'ぼ' => "bo",
        'ぱ' => "pa",
        'ぴ' => "pi",
        'ぷ' => "pu",
        'ぺ' => "pe",
        'ぽ' => "po",
        'ゔ' => "vu",
        _ => return None,
    };
    Some((single, 1))
}

#[cfg(test)]
mod tests {
    use super::{
        LyricsLine, active_line_index, clean_youtube_metadata, contains_kana, contains_kanji,
        extract_artist_title_from_dash, extract_google_romanization, extract_json_string_field,
        kana_to_romaji, parse_lrc, select_best_synced_lyrics_from_search_array, url_encode_utf8,
    };

    #[test]
    fn parse_lrc_handles_centiseconds_milliseconds_and_multi_tags() {
        let sample = "\
[ar:YOASOBI]
[ti:夜に駆ける]
[00:12.34]First line
[00:05.500][01:02.05]Chorus repeated
[00:20.00]
[00:25.10]Third line
";
        let lines = parse_lrc(sample);
        assert_eq!(
            lines,
            vec![
                LyricsLine {
                    time_ms: 5_500,
                    text: "Chorus repeated".to_owned(),
                },
                LyricsLine {
                    time_ms: 12_340,
                    text: "First line".to_owned(),
                },
                LyricsLine {
                    time_ms: 25_100,
                    text: "Third line".to_owned(),
                },
                LyricsLine {
                    time_ms: 62_050,
                    text: "Chorus repeated".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn active_line_index_tracks_playback_position() {
        let lines = vec![
            LyricsLine {
                time_ms: 5_000,
                text: "Line 1".to_owned(),
            },
            LyricsLine {
                time_ms: 10_000,
                text: "Line 2".to_owned(),
            },
            LyricsLine {
                time_ms: 18_500,
                text: "Line 3".to_owned(),
            },
        ];

        assert_eq!(active_line_index(&[], 10_000), None);
        assert_eq!(active_line_index(&lines, 4_999), None);
        assert_eq!(active_line_index(&lines, 5_000), Some(0));
        assert_eq!(active_line_index(&lines, 9_999), Some(0));
        assert_eq!(active_line_index(&lines, 10_000), Some(1));
        assert_eq!(active_line_index(&lines, 18_500), Some(2));
        assert_eq!(active_line_index(&lines, 99_000), Some(2));
    }

    #[test]
    fn url_encode_utf8_encodes_spaces_symbols_and_cjk() {
        assert_eq!(url_encode_utf8("Hello World!"), "Hello%20World%21");
        assert_eq!(url_encode_utf8("A&B=C+D"), "A%26B%3DC%2BD");
        assert_eq!(url_encode_utf8("夜に駆ける"), "%E5%A4%9C%E3%81%AB%E9%A7%86%E3%81%91%E3%82%8B");
        assert_eq!(url_encode_utf8("safe-name_1.0~"), "safe-name_1.0~");
    }

    #[test]
    fn extract_json_string_field_parses_escapes_and_null() {
        let json = r#"{"id":1,"plainLyrics":"hi","syncedLyrics":"[00:01.00]Hello \"World\"\n[00:03.50]\u591C\u306B"}"#;
        assert_eq!(
            extract_json_string_field(json, "syncedLyrics"),
            Some("[00:01.00]Hello \"World\"\n[00:03.50]夜に".to_owned())
        );

        let null_json = r#"{"id":2,"syncedLyrics":null}"#;
        assert_eq!(extract_json_string_field(null_json, "syncedLyrics"), None);
    }

    #[test]
    fn clean_youtube_metadata_strips_common_suffixes_and_splits_dash() {
        assert_eq!(
            clean_youtube_metadata("Yorushika - The Clouds and the Ghost (Official Music Video)"),
            "Yorushika - The Clouds and the Ghost"
        );
        assert_eq!(
            clean_youtube_metadata("YOASOBI - Topic"),
            "YOASOBI"
        );
        assert_eq!(
            clean_youtube_metadata("ArtistVEVO"),
            "Artist"
        );
        assert_eq!(
            clean_youtube_metadata("Night Dancer [MV] (Lyrics) - Official"),
            "Night Dancer"
        );
        assert_eq!(
            extract_artist_title_from_dash("Yorushika - The Clouds and the Ghost"),
            Some((
                "Yorushika".to_owned(),
                "The Clouds and the Ghost".to_owned()
            ))
        );
    }

    #[test]
    fn select_best_synced_lyrics_prefers_closest_duration_within_10s() {
        let search_json = r#"[
            {"id":1,"duration":250.0,"syncedLyrics":null},
            {"id":2,"duration":240.0,"syncedLyrics":"[00:01.00]Far match"},
            {"id":3,"duration":214.0,"syncedLyrics":"[00:01.00]Close match {braces}"},
            {"id":4,"duration":211.0,"syncedLyrics":"[00:01.00]Closest match"}
        ]"#;
        assert_eq!(
            select_best_synced_lyrics_from_search_array(search_json, 210),
            Some("[00:01.00]Closest match".to_owned())
        );
        assert_eq!(
            select_best_synced_lyrics_from_search_array(search_json, 0),
            Some("[00:01.00]Far match".to_owned())
        );
    }

    #[test]
    fn parse_lrc_applies_offset_tag_and_clamps_to_zero() {
        let delayed = "\
[offset:-500]
[00:01.00]Delayed line
";
        let delayed_lines = parse_lrc(delayed);
        assert_eq!(
            delayed_lines,
            vec![LyricsLine {
                time_ms: 1_500,
                text: "Delayed line".to_owned(),
            }]
        );

        let advanced = "\
[OFFSET:+500]
[00:00.20]Clamped early line
[00:02.00]Advanced line
";
        let advanced_lines = parse_lrc(advanced);
        assert_eq!(
            advanced_lines,
            vec![
                LyricsLine {
                    time_ms: 0,
                    text: "Clamped early line".to_owned(),
                },
                LyricsLine {
                    time_ms: 1_500,
                    text: "Advanced line".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn japanese_detection_and_hepburn_kana_to_romaji() {
        assert!(contains_kana("よるしか"));
        assert!(contains_kana("ラーメン"));
        assert!(!contains_kana("Yorushika"));
        assert!(!contains_kana("夜に駆ける".replace('に', "").as_str()));

        assert!(contains_kanji("夜に駆ける"));
        assert!(!contains_kanji("よるしか"));
        assert!(!contains_kanji("Yorushika"));

        assert_eq!(kana_to_romaji("よるしか"), "yorushika");
        assert_eq!(kana_to_romaji("きっと"), "kitto");
        assert_eq!(kana_to_romaji("きゃく"), "kyaku");
        assert_eq!(kana_to_romaji("ラーメン"), "raamen");
        assert_eq!(kana_to_romaji("ほんとう"), "hontou");
    }

    #[test]
    fn youtube_noise_brackets_and_google_romanization_extract() {
        let cleaned =
            clean_youtube_metadata("Yorushika - The Clouds and the Ghost 【Official Video 4K】");
        assert_eq!(cleaned, "Yorushika - The Clouds and the Ghost");
        assert_eq!(
            extract_artist_title_from_dash(&cleaned),
            Some((
                "Yorushika".to_owned(),
                "The Clouds and the Ghost".to_owned()
            ))
        );

        let sample_gt = r#"[[[null,null,null,"Yoru ni kakeru\nKimi no koe"]],null,"ja"]"#;
        assert_eq!(
            extract_google_romanization(sample_gt),
            Some("Yoru ni kakeru\nKimi no koe".to_owned())
        );
    }
}
