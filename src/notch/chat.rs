use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WinHttpWriteData,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

use super::translate::{encode_json_string, parse_gemini_response_text};

/// Custom Win32 message posted by `lyco-gemini-chat` when a multi-turn Gemini reply arrives.
pub const WM_APP_NOTCH_CHAT_EVENT: u32 = WM_APP + 107;

/// Maximum input character count allowed in the Ask Gemini prompt box.
pub const CHAT_MAX_INPUT_CHARS: usize = 2_000;

/// Maximum number of recent conversation turns sent to `:generateContent` to save tokens.
pub const CHAT_MAX_CONTEXT_MESSAGES: usize = 12;

/// Maximum number of messages kept in local session memory.
pub const CHAT_MAX_STORED_MESSAGES: usize = 64;

/// WinHTTP per-phase network timeout (~15 seconds) on the background chat worker thread.
const WINHTTP_MODELS_TIMEOUT_MS: i32 = 10_000;
const WINHTTP_CHAT_TIMEOUT_MS: i32 = 14_000;

/// Upper bound on Gemini response body size (512 KiB) to prevent unbounded allocation.
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

/// Bounded worker request queue capacity.
const REQUEST_CHANNEL_CAPACITY: usize = 16;

/// Conversation turn role matching Gemini's `contents[].role` schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Model,
}

impl ChatRole {
    pub const fn api_name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Model => "model",
        }
    }
}

/// Single conversation message stored in `ChatState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    /// Original unstripped text (used for clipboard copy and multi-turn API context).
    pub raw_text: String,
    /// Clean lightly-formatted text stripped of raw markdown clutter for Direct2D display.
    pub display_text: String,
    /// Short local timestamp label (e.g. `"12:35 PM"`).
    pub timestamp: String,
    /// `true` when this entry represents an API/network error message rather than a model reply.
    pub is_error: bool,
}

/// Minimal payload turn sent across threads to the background Gemini chat worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTurnPayload {
    pub role: ChatRole,
    pub text: String,
}

/// Current request lifecycle status for the Ask Gemini panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatStatus {
    #[default]
    Idle,
    Loading,
}

/// Request sent from the UI thread to the `lyco-gemini-chat` background worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    pub request_id: u64,
    pub turns: Vec<ChatTurnPayload>,
    pub api_key: String,
    pub model: String,
}

/// Outcome returned by the `lyco-gemini-chat` background worker for `request_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatOutcome {
    Reply(String),
    Error(String),
}

/// Asynchronous chat update posted back to `NotchWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatUpdate {
    pub request_id: u64,
    pub outcome: ChatOutcome,
}

/// Interactive hit-test targets inside the floating Ask Gemini panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatHit {
    InputBox,
    Close,
    CopyMessage(usize),
    Regenerate(usize),
    ClearChat,
}

/// Self-contained UI, multiline prompt editor, scroll, and multi-turn history state for Ask Gemini.
#[derive(Debug, Clone)]
pub struct ChatState {
    pub messages: Vec<ChatMessage>,
    pub input_text: String,
    pub cursor_char_idx: usize,
    pub anchor_char_idx: Option<usize>,
    pub status: ChatStatus,
    pub caret_visible: bool,
    pub active_request_id: u64,
    pub loading_phase: f32,
    pub scroll_px: f32,
    pub max_scroll_px: f32,
    pub auto_scroll_to_bottom: bool,
    pub copied_msg: Option<(usize, Instant)>,
    pub hovered_hit: Option<ChatHit>,
}

impl PartialEq for ChatState {
    fn eq(&self, other: &Self) -> bool {
        self.messages == other.messages
            && self.input_text == other.input_text
            && self.cursor_char_idx == other.cursor_char_idx
            && self.anchor_char_idx == other.anchor_char_idx
            && self.status == other.status
            && self.caret_visible == other.caret_visible
            && self.active_request_id == other.active_request_id
            && self.auto_scroll_to_bottom == other.auto_scroll_to_bottom
            && self.hovered_hit == other.hovered_hit
    }
}

impl Default for ChatState {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatState {
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            input_text: String::new(),
            cursor_char_idx: 0,
            anchor_char_idx: None,
            status: ChatStatus::Idle,
            caret_visible: true,
            active_request_id: 0,
            loading_phase: 0.0,
            scroll_px: 0.0,
            max_scroll_px: 0.0,
            auto_scroll_to_bottom: true,
            copied_msg: None,
            hovered_hit: None,
        }
    }

    pub fn has_conversation(&self) -> bool {
        !self.messages.is_empty() || self.status == ChatStatus::Loading
    }

    pub fn input_char_count(&self) -> usize {
        self.input_text.chars().count()
    }

    /// Number of logical visual lines in the prompt box (`1..=3`) for subtle input bar growth.
    pub fn input_line_estimate(&self) -> usize {
        if self.input_text.is_empty() {
            return 1;
        }
        let mut lines = 1usize;
        let mut col = 0usize;
        for ch in self.input_text.chars() {
            if ch == '\n' {
                lines += 1;
                col = 0;
            } else {
                col += 1;
                if col >= 58 {
                    lines += 1;
                    col = 0;
                }
            }
            if lines >= 3 {
                return 3;
            }
        }
        lines.clamp(1, 3)
    }

    /// Returns UTF-16 code unit offset of `cursor_char_idx` inside `input_text`.
    pub fn cursor_utf16_offset(&self) -> u32 {
        let clamped = self.cursor_char_idx.min(self.input_char_count());
        self.input_text
            .chars()
            .take(clamped)
            .map(|c| c.len_utf16() as u32)
            .sum()
    }

    /// Returns `(start_utf16, len_utf16)` when a non-empty text selection is active.
    pub fn selection_utf16_range(&self) -> Option<(u32, u32)> {
        let (start_char, end_char) = self.selected_char_range()?;
        let mut start_u16 = 0u32;
        let mut sel_u16 = 0u32;
        for (idx, ch) in self.input_text.chars().enumerate() {
            if idx < start_char {
                start_u16 += ch.len_utf16() as u32;
            } else if idx < end_char {
                sel_u16 += ch.len_utf16() as u32;
            } else {
                break;
            }
        }
        if sel_u16 > 0 {
            Some((start_u16, sel_u16))
        } else {
            None
        }
    }

    pub fn selected_char_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor_char_idx?;
        let len = self.input_char_count();
        let a = anchor.min(len);
        let b = self.cursor_char_idx.min(len);
        if a == b {
            None
        } else if a < b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selected_char_range()?;
        Some(
            self.input_text
                .chars()
                .skip(start)
                .take(end.saturating_sub(start))
                .collect(),
        )
    }

    pub fn select_all(&mut self) {
        let len = self.input_char_count();
        if len == 0 {
            self.anchor_char_idx = None;
            self.cursor_char_idx = 0;
        } else {
            self.anchor_char_idx = Some(0);
            self.cursor_char_idx = len;
        }
        self.caret_visible = true;
    }

    pub fn set_cursor_from_utf16(&mut self, utf16_offset: u32, extend_selection: bool) {
        let mut acc_u16 = 0u32;
        let mut char_idx = 0usize;
        for ch in self.input_text.chars() {
            let w = ch.len_utf16() as u32;
            if acc_u16 + w > utf16_offset {
                break;
            }
            acc_u16 += w;
            char_idx += 1;
        }
        let len = self.input_char_count();
        let target = char_idx.min(len);
        if extend_selection {
            if self.anchor_char_idx.is_none() {
                self.anchor_char_idx = Some(self.cursor_char_idx.min(len));
            }
            self.cursor_char_idx = target;
            if self.anchor_char_idx == Some(self.cursor_char_idx) {
                self.anchor_char_idx = None;
            }
        } else {
            self.anchor_char_idx = None;
            self.cursor_char_idx = target;
        }
        self.caret_visible = true;
    }

    fn char_to_byte_idx(&self, char_idx: usize) -> usize {
        self.input_text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.input_text.len())
    }

    fn delete_selection_internal(&mut self) -> bool {
        let Some((start, end)) = self.selected_char_range() else {
            self.anchor_char_idx = None;
            return false;
        };
        let b_start = self.char_to_byte_idx(start);
        let b_end = self.char_to_byte_idx(end);
        if b_start <= b_end && b_end <= self.input_text.len() {
            self.input_text.replace_range(b_start..b_end, "");
        }
        self.cursor_char_idx = start;
        self.anchor_char_idx = None;
        true
    }

    pub fn insert_char(&mut self, ch: char) -> bool {
        if ch.is_control() && ch != '\n' {
            return false;
        }
        let had_sel = self.selected_char_range().is_some();
        if !had_sel && self.input_char_count() >= CHAT_MAX_INPUT_CHARS {
            return false;
        }
        self.delete_selection_internal();
        if self.input_char_count() >= CHAT_MAX_INPUT_CHARS {
            return had_sel;
        }
        let pos = self.cursor_char_idx.min(self.input_char_count());
        let byte_idx = self.char_to_byte_idx(pos);
        self.input_text.insert(byte_idx, ch);
        self.cursor_char_idx = pos + 1;
        self.caret_visible = true;
        true
    }

    pub fn insert_newline(&mut self) -> bool {
        self.insert_char('\n')
    }

    pub fn paste_text(&mut self, raw: &str) -> bool {
        let mut sanitized = String::with_capacity(raw.len());
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                sanitized.push('\n');
            } else if c == '\n' || c == '\t' || !c.is_control() {
                sanitized.push(if c == '\t' { ' ' } else { c });
            }
        }
        if sanitized.is_empty() {
            return false;
        }
        let sel_len = self
            .selected_char_range()
            .map(|(a, b)| b.saturating_sub(a))
            .unwrap_or(0);
        let remaining_after_del = self.input_char_count().saturating_sub(sel_len);
        let available = CHAT_MAX_INPUT_CHARS.saturating_sub(remaining_after_del);
        if available == 0 && sel_len == 0 {
            return false;
        }
        let to_insert: String = sanitized.chars().take(available).collect();
        if to_insert.is_empty() && sel_len == 0 {
            return false;
        }
        self.delete_selection_internal();
        let pos = self.cursor_char_idx.min(self.input_char_count());
        let byte_idx = self.char_to_byte_idx(pos);
        let inserted_chars = to_insert.chars().count();
        self.input_text.insert_str(byte_idx, &to_insert);
        self.cursor_char_idx = pos + inserted_chars;
        self.caret_visible = true;
        true
    }

    pub fn backspace(&mut self, ctrl: bool) -> bool {
        if self.selected_char_range().is_some() {
            self.delete_selection_internal();
            self.caret_visible = true;
            return true;
        }
        let pos = self.cursor_char_idx.min(self.input_char_count());
        if pos == 0 {
            return false;
        }
        let target_start = if ctrl {
            self.prev_word_boundary(pos)
        } else {
            pos - 1
        };
        let b_start = self.char_to_byte_idx(target_start);
        let b_end = self.char_to_byte_idx(pos);
        if b_start < b_end && b_end <= self.input_text.len() {
            self.input_text.replace_range(b_start..b_end, "");
            self.cursor_char_idx = target_start;
            self.caret_visible = true;
            return true;
        }
        false
    }

    pub fn delete_forward(&mut self, ctrl: bool) -> bool {
        if self.selected_char_range().is_some() {
            self.delete_selection_internal();
            self.caret_visible = true;
            return true;
        }
        let len = self.input_char_count();
        let pos = self.cursor_char_idx.min(len);
        if pos >= len {
            return false;
        }
        let target_end = if ctrl {
            self.next_word_boundary(pos)
        } else {
            pos + 1
        };
        let b_start = self.char_to_byte_idx(pos);
        let b_end = self.char_to_byte_idx(target_end);
        if b_start < b_end && b_end <= self.input_text.len() {
            self.input_text.replace_range(b_start..b_end, "");
            self.caret_visible = true;
            return true;
        }
        false
    }

    pub fn move_left(&mut self, ctrl: bool, shift: bool) {
        let len = self.input_char_count();
        let cur = self.cursor_char_idx.min(len);
        if !shift {
            if let Some((start, _)) = self.selected_char_range() {
                self.cursor_char_idx = start;
                self.anchor_char_idx = None;
                self.caret_visible = true;
                return;
            }
        }
        let next = if ctrl {
            self.prev_word_boundary(cur)
        } else {
            cur.saturating_sub(1)
        };
        self.apply_cursor_move(next, shift);
    }

    pub fn move_right(&mut self, ctrl: bool, shift: bool) {
        let len = self.input_char_count();
        let cur = self.cursor_char_idx.min(len);
        if !shift {
            if let Some((_, end)) = self.selected_char_range() {
                self.cursor_char_idx = end;
                self.anchor_char_idx = None;
                self.caret_visible = true;
                return;
            }
        }
        let next = if ctrl {
            self.next_word_boundary(cur)
        } else {
            (cur + 1).min(len)
        };
        self.apply_cursor_move(next, shift);
    }

    pub fn move_home(&mut self, shift: bool) {
        let chars: Vec<char> = self.input_text.chars().collect();
        let mut idx = self.cursor_char_idx.min(chars.len());
        while idx > 0 && chars[idx - 1] != '\n' {
            idx -= 1;
        }
        self.apply_cursor_move(idx, shift);
    }

    pub fn move_end(&mut self, shift: bool) {
        let chars: Vec<char> = self.input_text.chars().collect();
        let mut idx = self.cursor_char_idx.min(chars.len());
        while idx < chars.len() && chars[idx] != '\n' {
            idx += 1;
        }
        self.apply_cursor_move(idx, shift);
    }

    fn apply_cursor_move(&mut self, next_pos: usize, shift: bool) {
        let len = self.input_char_count();
        let clamped = next_pos.min(len);
        if shift {
            if self.anchor_char_idx.is_none() {
                self.anchor_char_idx = Some(self.cursor_char_idx.min(len));
            }
            self.cursor_char_idx = clamped;
            if self.anchor_char_idx == Some(self.cursor_char_idx) {
                self.anchor_char_idx = None;
            }
        } else {
            self.anchor_char_idx = None;
            self.cursor_char_idx = clamped;
        }
        self.caret_visible = true;
    }

    fn prev_word_boundary(&self, pos: usize) -> usize {
        let chars: Vec<char> = self.input_text.chars().collect();
        let mut i = pos.min(chars.len());
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    fn next_word_boundary(&self, pos: usize) -> usize {
        let chars: Vec<char> = self.input_text.chars().collect();
        let len = chars.len();
        let mut i = pos.min(len);
        while i < len && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
        i
    }

    /// Submits the current prompt, appending a `User` bubble, clearing input, and returning
    /// `(request_id, bounded_context_turns)` ready for the background Gemini worker.
    pub fn submit_prompt(&mut self, timestamp: String) -> Option<(u64, Vec<ChatTurnPayload>)> {
        let trimmed = self.input_text.trim().to_owned();
        if trimmed.is_empty() {
            return None;
        }

        // Drop any trailing transient error message before appending the new user prompt.
        while self.messages.last().is_some_and(|m| m.is_error) {
            self.messages.pop();
        }

        self.messages.push(ChatMessage {
            role: ChatRole::User,
            display_text: trimmed.clone(),
            raw_text: trimmed,
            timestamp,
            is_error: false,
        });
        if self.messages.len() > CHAT_MAX_STORED_MESSAGES {
            let excess = self.messages.len() - CHAT_MAX_STORED_MESSAGES;
            self.messages.drain(0..excess);
        }

        self.input_text.clear();
        self.cursor_char_idx = 0;
        self.anchor_char_idx = None;
        self.caret_visible = true;

        self.active_request_id = self.active_request_id.wrapping_add(1);
        if self.active_request_id == 0 {
            self.active_request_id = 1;
        }
        self.status = ChatStatus::Loading;
        self.loading_phase = 0.0;
        self.auto_scroll_to_bottom = true;

        let context = self.build_bounded_context();
        if context.is_empty() {
            self.status = ChatStatus::Idle;
            return None;
        }
        Some((self.active_request_id, context))
    }

    /// Re-sends the conversation up to the user prompt corresponding to `target_idx`
    /// (or the latest user prompt if `target_idx` is out of range).
    pub fn regenerate_from(&mut self, target_idx: usize) -> Option<(u64, Vec<ChatTurnPayload>)> {
        let search_end = target_idx.min(self.messages.len().saturating_sub(1));
        let user_pos = if !self.messages.is_empty() {
            (0..=search_end)
                .rev()
                .find(|&i| self.messages[i].role == ChatRole::User)
                .or_else(|| {
                    self.messages
                        .iter()
                        .rposition(|m| m.role == ChatRole::User)
                })
        } else {
            None
        }?;

        self.messages.truncate(user_pos + 1);
        self.copied_msg = None;

        self.active_request_id = self.active_request_id.wrapping_add(1);
        if self.active_request_id == 0 {
            self.active_request_id = 1;
        }
        self.status = ChatStatus::Loading;
        self.loading_phase = 0.0;
        self.auto_scroll_to_bottom = true;

        let context = self.build_bounded_context();
        if context.is_empty() {
            self.status = ChatStatus::Idle;
            return None;
        }
        Some((self.active_request_id, context))
    }

    /// Clears all conversation messages and cancels any in-flight Gemini request.
    pub fn clear_conversation(&mut self) {
        self.messages.clear();
        self.active_request_id = self.active_request_id.wrapping_add(1);
        if self.active_request_id == 0 {
            self.active_request_id = 1;
        }
        self.status = ChatStatus::Idle;
        self.loading_phase = 0.0;
        self.scroll_px = 0.0;
        self.max_scroll_px = 0.0;
        self.auto_scroll_to_bottom = true;
        self.copied_msg = None;
    }

    /// Collects at most [`CHAT_MAX_CONTEXT_MESSAGES`] recent valid messages, ensuring the
    /// sequence starts with a `User` turn and coalesces adjacent turns with the same role.
    pub fn build_bounded_context(&self) -> Vec<ChatTurnPayload> {
        let valid: Vec<&ChatMessage> = self
            .messages
            .iter()
            .filter(|m| !m.is_error && !m.raw_text.trim().is_empty())
            .collect();
        let start = valid.len().saturating_sub(CHAT_MAX_CONTEXT_MESSAGES);
        let mut slice = &valid[start..];
        while let Some(first) = slice.first() {
            if first.role == ChatRole::User {
                break;
            }
            slice = &slice[1..];
        }

        let mut turns: Vec<ChatTurnPayload> = Vec::with_capacity(slice.len());
        for msg in slice {
            if let Some(last) = turns.last_mut() {
                if last.role == msg.role {
                    last.text.push_str("\n\n");
                    last.text.push_str(&msg.raw_text);
                    continue;
                }
            }
            turns.push(ChatTurnPayload {
                role: msg.role,
                text: msg.raw_text.clone(),
            });
        }
        turns
    }

    /// Applies an asynchronous `ChatUpdate` if its `request_id` matches `active_request_id`.
    /// Stale responses from superseded or cleared requests are silently ignored.
    pub fn apply_update(&mut self, update: ChatUpdate, timestamp: String) -> bool {
        if update.request_id == 0 || update.request_id != self.active_request_id {
            return false;
        }
        self.status = ChatStatus::Idle;
        self.auto_scroll_to_bottom = true;
        match update.outcome {
            ChatOutcome::Reply(raw) => {
                let cleaned = strip_markdown_light(&raw);
                let display_text = if cleaned.is_empty() {
                    raw.trim().to_owned()
                } else {
                    cleaned
                };
                self.messages.push(ChatMessage {
                    role: ChatRole::Model,
                    raw_text: raw.trim().to_owned(),
                    display_text,
                    timestamp,
                    is_error: false,
                });
            }
            ChatOutcome::Error(err) => {
                self.messages.push(ChatMessage {
                    role: ChatRole::Model,
                    raw_text: err.clone(),
                    display_text: err,
                    timestamp,
                    is_error: true,
                });
            }
        }
        if self.messages.len() > CHAT_MAX_STORED_MESSAGES {
            let excess = self.messages.len() - CHAT_MAX_STORED_MESSAGES;
            self.messages.drain(0..excess);
        }
        true
    }
}

/// Formats the current local system time as `"12:35 PM"` (12-hour clock) using Win32 `GetLocalTime`.
pub fn format_chat_timestamp_ampm() -> String {
    let st = unsafe { GetLocalTime() };
    let (hour12, suffix) = match st.wHour {
        0 => (12, "AM"),
        1..=11 => (st.wHour, "AM"),
        12 => (12, "PM"),
        _ => (st.wHour.saturating_sub(12), "PM"),
    };
    format!("{hour12}:{:02} {suffix}", st.wMinute)
}

/// Lightly strips/normalizes common Markdown tokens (`**bold**`, `### Heading`, `` `code` ``,
/// fenced code blocks, and `*`/`-` bullet lists) into clean plain typography for DirectWrite.
pub fn strip_markdown_light(raw: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut in_code_fence = false;

    for raw_line in raw.lines() {
        let trimmed_start = raw_line.trim_start();
        if trimmed_start.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            out_lines.push(format!("  {}", raw_line.trim_end()));
            continue;
        }

        let mut line = raw_line.trim_end();

        // Strip leading ATX heading hashes (`# `, `## `, `### `, etc.).
        let hash_count = line.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hash_count) {
            let rest = &line[hash_count..];
            if let Some(stripped) = rest.strip_prefix(' ') {
                line = stripped.trim_start();
            }
        }

        // Normalize leading bullet markers (`* `, `- `, `+ `) into `• `.
        let indent_bytes = line.len() - line.trim_start().len();
        let indent = &line[..indent_bytes];
        let body = &line[indent_bytes..];
        let normalized = if let Some(item) = body
            .strip_prefix("* ")
            .or_else(|| body.strip_prefix("- "))
            .or_else(|| body.strip_prefix("+ "))
        {
            format!("{indent}\u{2022} {}", strip_inline_markdown(item))
        } else if let Some(quote) = body.strip_prefix("> ") {
            format!("{indent}\u{2502} {}", strip_inline_markdown(quote))
        } else {
            format!("{indent}{}", strip_inline_markdown(body))
        };

        out_lines.push(normalized);
    }

    // Collapse runs of >2 blank lines and trim outer whitespace.
    let mut result = String::new();
    let mut blank_run = 0usize;
    for l in out_lines {
        if l.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !result.is_empty() {
                result.push('\n');
            }
        } else {
            blank_run = 0;
            if !result.is_empty() {
                result.push('\n');
            }
            result.push_str(&l);
        }
    }
    result.trim().to_owned()
}

fn strip_inline_markdown(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;

    while i < len {
        // Inline code `` `...` ``
        if chars[i] == '`' {
            let mut end = i + 1;
            while end < len && chars[end] != '`' {
                end += 1;
            }
            if end < len {
                for &ch in &chars[i + 1..end] {
                    out.push(ch);
                }
                i = end + 1;
                continue;
            }
        }

        // Bold/strikethrough `**...**`, `__...__`, `~~...~~`
        if i + 1 < len
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_')
                || (chars[i] == '~' && chars[i + 1] == '~'))
        {
            let marker = chars[i];
            let mut end = i + 2;
            let mut found = None;
            while end + 1 < len {
                if chars[end] == marker && chars[end + 1] == marker {
                    found = Some(end);
                    break;
                }
                end += 1;
            }
            if let Some(close) = found {
                let inner: String = chars[i + 2..close].iter().collect();
                out.push_str(&strip_inline_markdown(&inner));
                i = close + 2;
                continue;
            }
        }

        // Single `*italic*` (only when non-space right after opening `*`)
        if chars[i] == '*' && i + 1 < len && !chars[i + 1].is_whitespace() {
            let mut end = i + 1;
            let mut found = None;
            while end < len {
                if chars[end] == '*' && !chars[end - 1].is_whitespace() {
                    found = Some(end);
                    break;
                }
                end += 1;
            }
            if let Some(close) = found {
                for &ch in &chars[i + 1..close] {
                    out.push(ch);
                }
                i = close + 1;
                continue;
            }
        }

        // Markdown link `[label](url)` -> `label`
        if chars[i] == '[' {
            let mut close_br = i + 1;
            while close_br < len && chars[close_br] != ']' {
                close_br += 1;
            }
            if close_br + 1 < len && chars[close_br] == ']' && chars[close_br + 1] == '(' {
                let mut close_par = close_br + 2;
                while close_par < len && chars[close_par] != ')' {
                    close_par += 1;
                }
                if close_par < len {
                    let label: String = chars[i + 1..close_br].iter().collect();
                    out.push_str(&strip_inline_markdown(&label));
                    i = close_par + 1;
                    continue;
                }
            }
        }

        out.push(chars[i]);
        i += 1;
    }

    out
}

enum WorkerMsg {
    Ask(ChatRequest),
    Shutdown,
}

/// Non-blocking handle held by `NotchWindow` to dispatch multi-turn Gemini chat requests.
#[derive(Clone)]
pub struct ChatRequester {
    tx: SyncSender<WorkerMsg>,
    latest_request_id: Arc<AtomicU64>,
}

impl ChatRequester {
    pub fn request(&self, req: ChatRequest) {
        self.latest_request_id
            .store(req.request_id, Ordering::Release);
        let _ = self.tx.try_send(WorkerMsg::Ask(req));
    }

    pub fn cancel_inflight(&self, next_id: u64) {
        self.latest_request_id.store(next_id, Ordering::Release);
    }
}

/// RAII WinHTTP handle wrapper ensuring `WinHttpCloseHandle` runs on every exit path.
struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() { None } else { Some(Self(raw)) }
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Lifecycle handle for the `lyco-gemini-chat` background worker thread.
pub struct ChatWorkerHandle {
    tx: SyncSender<WorkerMsg>,
    join_handle: Option<JoinHandle<()>>,
}

impl ChatWorkerHandle {
    pub fn spawn(target_hwnd: HWND) -> (Self, ChatRequester, Receiver<ChatUpdate>) {
        let (req_tx, req_rx) = mpsc::sync_channel::<WorkerMsg>(REQUEST_CHANNEL_CAPACITY);
        let (res_tx, res_rx) = mpsc::channel::<ChatUpdate>();
        let latest_request_id = Arc::new(AtomicU64::new(0));
        let req_latest = Arc::clone(&latest_request_id);
        let hwnd_raw = target_hwnd.0 as isize;

        let join_handle = thread::Builder::new()
            .name("lyco-gemini-chat".to_owned())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    run_chat_worker(hwnd_raw, req_rx, res_tx, req_latest);
                }));
                if result.is_err() {
                    tracing::error!("lyco-gemini-chat worker caught a panic and exited cleanly");
                }
            })
            .ok();

        let requester = ChatRequester {
            tx: req_tx.clone(),
            latest_request_id,
        };

        (
            Self {
                tx: req_tx,
                join_handle,
            },
            requester,
            res_rx,
        )
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.try_send(WorkerMsg::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ChatWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_chat_worker(
    hwnd_raw: isize,
    req_rx: Receiver<WorkerMsg>,
    res_tx: Sender<ChatUpdate>,
    latest_request_id: Arc<AtomicU64>,
) {
    while let Ok(first_msg) = req_rx.recv() {
        let mut latest_req: Option<ChatRequest> = None;
        let mut should_shutdown = false;

        match first_msg {
            WorkerMsg::Ask(req) => latest_req = Some(req),
            WorkerMsg::Shutdown => should_shutdown = true,
        }

        while let Ok(next_msg) = req_rx.try_recv() {
            match next_msg {
                WorkerMsg::Ask(req) => latest_req = Some(req),
                WorkerMsg::Shutdown => should_shutdown = true,
            }
        }

        if should_shutdown {
            break;
        }

        let Some(req) = latest_req else {
            continue;
        };

        if req.request_id != latest_request_id.load(Ordering::Acquire) {
            continue;
        }

        let outcome = execute_gemini_chat(&req);

        if req.request_id != latest_request_id.load(Ordering::Acquire) {
            continue;
        }

        let update = ChatUpdate {
            request_id: req.request_id,
            outcome,
        };
        if res_tx.send(update).is_ok() && hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            let _ = unsafe {
                PostMessageW(Some(hwnd), WM_APP_NOTCH_CHAT_EVENT, WPARAM(0), LPARAM(0))
            };
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
    }
}

static CACHED_GEMINI_MODEL: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();
static CACHED_GEMINI_MODELS: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> =
    std::sync::OnceLock::new();

fn gemini_model_cache() -> &'static std::sync::Mutex<Option<String>> {
    CACHED_GEMINI_MODEL.get_or_init(|| std::sync::Mutex::new(None))
}

fn gemini_models_list_cache() -> &'static std::sync::Mutex<Vec<String>> {
    CACHED_GEMINI_MODELS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Promotes a working fallback model to the active in-memory cache after a timeout/503 recovery.
pub(crate) fn set_cached_gemini_model(model: &str) {
    let clean = model.trim().trim_start_matches("models/").trim();
    if !clean.is_empty() {
        if let Ok(mut guard) = gemini_model_cache().lock() {
            *guard = Some(clean.to_owned());
        }
    }
}

/// Returns the next ranked fallback model (e.g. another `flash` / `flash-lite` model)
/// different from `failed_model` when `HTTP 503` or a timeout (`0x80072EE2`) occurs.
pub(crate) fn next_fallback_gemini_model(failed_model: &str, api_key: &str) -> Option<String> {
    let failed_clean = failed_model.trim().trim_start_matches("models/").trim();
    let mut list = gemini_models_list_cache()
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();
    if list.is_empty() {
        let _ = detect_and_cache_gemini_model(api_key);
        list = gemini_models_list_cache()
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
    }
    list.into_iter().find(|m| !m.eq_ignore_ascii_case(failed_clean))
}

/// Resolves the Gemini model to use: explicit `configured` name -> in-memory cache ->
/// auto-detect via `GET /v1beta/models?key=...`.
pub(crate) fn resolve_gemini_model(configured: &str, api_key: &str) -> Option<String> {
    let explicit = configured
        .trim()
        .strip_prefix("models/")
        .unwrap_or(configured.trim())
        .trim();
    if !explicit.is_empty() {
        return Some(explicit.to_owned());
    }
    if let Ok(guard) = gemini_model_cache().lock() {
        if let Some(ref cached) = *guard {
            if !cached.is_empty() {
                return Some(cached.clone());
            }
        }
    }
    detect_and_cache_gemini_model(api_key)
}

/// Queries `GET https://generativelanguage.googleapis.com/v1beta/models?key={API_KEY}`,
/// filters models supporting `"generateContent"`, selects the newest `"flash"` model
/// (or falls back to the first available model), and caches it in memory.
pub(crate) fn detect_and_cache_gemini_model(api_key: &str) -> Option<String> {
    let key = api_key.trim();
    if key.is_empty() || key.chars().any(|c| c == '\r' || c == '\n') {
        return None;
    }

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
            WINHTTP_MODELS_TIMEOUT_MS,
            WINHTTP_MODELS_TIMEOUT_MS,
            WINHTTP_MODELS_TIMEOUT_MS,
            WINHTTP_MODELS_TIMEOUT_MS,
        )
    };
    let connect = WinHttpHandle::new(unsafe {
        WinHttpConnect(
            session.raw(),
            w!("generativelanguage.googleapis.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    })?;

    let path_str = format!("/v1beta/models?key={}", encode_model_segment(key));
    let mut path_utf16: Vec<u16> = path_str.encode_utf16().collect();
    path_utf16.push(0);

    let request = WinHttpHandle::new(unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            w!("GET"),
            PCWSTR(path_utf16.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;

    if let Err(err) = unsafe { WinHttpSendRequest(request.raw(), None, None, 0, 0, 0) } {
        tracing::warn!(error = %err, "Gemini /v1beta/models WinHttpSendRequest failed");
        return None;
    }
    if let Err(err) = unsafe { WinHttpReceiveResponse(request.raw(), std::ptr::null_mut()) } {
        tracing::warn!(error = %err, "Gemini /v1beta/models WinHttpReceiveResponse failed");
        return None;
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
        tracing::warn!(error = %err, "Gemini /v1beta/models WinHttpQueryHeaders failed");
        return None;
    }
    if status_code != 200 {
        tracing::warn!(status_code, "Gemini /v1beta/models returned non-200 status");
        return None;
    }

    let mut body: Vec<u8> = Vec::new();
    const MAX_MODELS_BYTES: usize = 512 * 1024;
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.raw(), &mut avail) }.is_err() {
            return None;
        }
        if avail == 0 {
            break;
        }
        let remaining = MAX_MODELS_BYTES.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        let to_read = (avail as usize).min(remaining).min(16 * 1024);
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

    let body_str = String::from_utf8(body).ok()?;
    let ranked = pick_ranked_gemini_models_from_list_json(&body_str);
    let chosen = ranked.first()?.clone();
    if let Ok(mut guard) = gemini_models_list_cache().lock() {
        *guard = ranked;
    }
    if let Ok(mut guard) = gemini_model_cache().lock() {
        *guard = Some(chosen.clone());
    }
    tracing::info!(model = %chosen, "Auto-detected Gemini model from /v1beta/models");
    Some(chosen)
}

fn pick_ranked_gemini_models_from_list_json(json: &str) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let needle = "\"name\"";
    while let Some(rel) = json[pos..].find(needle) {
        let name_key_idx = pos + rel;
        let after_key = name_key_idx + needle.len();
        let Some(colon_rel) = json[after_key..].find(':') else {
            break;
        };
        let after_colon = after_key + colon_rel + 1;
        let Some(q1_rel) = json[after_colon..].find('"') else {
            break;
        };
        let val_start = after_colon + q1_rel + 1;
        let Some(q2_rel) = json[val_start..].find('"') else {
            break;
        };
        let raw_name = &json[val_start..val_start + q2_rel];
        let next_pos = val_start + q2_rel + 1;

        // Bound this model object up to the next `"name"` entry.
        let obj_end = json[next_pos..]
            .find(needle)
            .map(|r| next_pos + r)
            .unwrap_or(json.len());
        let obj_slice = &json[name_key_idx..obj_end];

        if let Some(model_id) = raw_name.strip_prefix("models/") {
            if !model_id.is_empty()
                && obj_slice.contains("\"supportedGenerationMethods\"")
                && obj_slice.contains("\"generateContent\"")
            {
                candidates.push(model_id.to_owned());
            }
        }
        pos = next_pos;
    }

    if candidates.is_empty() {
        return Vec::new();
    }

    // Prioritize fast, stable general-purpose Flash models (explicitly avoiding thinking/pro/tts/image/audio/preview).
    let score = |m: &str| -> (u8, u32, u32, u8) {
        let lower = m.to_ascii_lowercase();
        let is_flash = lower.contains("flash");
        if !is_flash {
            return (0, 0, 0, 0);
        }
        let is_excluded_variant = lower.contains("audio")
            || lower.contains("tts")
            || lower.contains("image")
            || lower.contains("thinking")
            || lower.contains("pro")
            || lower.contains("embedding")
            || lower.contains("live")
            || lower.contains("vision")
            || lower.contains("omni")
            || lower.contains("8b");
        if is_excluded_variant {
            return (1, 0, 0, 0);
        }
        let is_preview = lower.contains("preview") || lower.contains("exp");

        // Top priority: `gemini-flash-lite-latest` (#1) -> `gemini-flash-latest` (#2) ->
        // other stable non-preview flash / flash-lite models (avoiding tts, image, preview, omni).
        match lower.as_str() {
            "gemini-flash-lite-latest" => return (10, 0, 0, 1),
            "gemini-flash-latest" => return (9, 0, 0, 1),
            "gemini-2.5-flash-lite" => return (8, 0, 0, 1),
            "gemini-2.5-flash" => return (7, 0, 0, 1),
            "gemini-2.0-flash" => return (6, 0, 0, 1),
            _ => {}
        }

        // Next: other stable non-preview flash / flash-lite models, preferring flash-lite for speed.
        let mut major = 0u32;
        let mut minor = 0u32;
        if let Some(rest) = lower.strip_prefix("gemini-") {
            let ver_token = rest.split('-').next().unwrap_or("");
            let mut parts = ver_token.split('.');
            major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        }
        let is_lite = lower.contains("lite");
        let tier = if is_preview {
            2
        } else if is_lite {
            5
        } else {
            4
        };
        let stability = if is_preview { 0 } else { 1 };
        (tier, major, minor, stability)
    };

    let mut ranked = candidates;
    ranked.sort_by(|a, b| score(b).cmp(&score(a)));
    ranked.dedup();
    ranked
}

fn execute_gemini_chat(req: &ChatRequest) -> ChatOutcome {
    let api_key = req.api_key.trim();
    if api_key.is_empty() {
        return ChatOutcome::Error(
            "API key belum diatur \u{2014} tambahkan di Settings \u{2192} Integrations (disimpan lokal & private)."
                .to_owned(),
        );
    }
    if api_key.chars().any(|c| c == '\r' || c == '\n') {
        return ChatOutcome::Error("Invalid characters in Gemini API key".to_owned());
    }
    if req.turns.is_empty() {
        return ChatOutcome::Error("Prompt is empty".to_owned());
    }

    let Some(initial_model) = resolve_gemini_model(&req.model, api_key) else {
        return ChatOutcome::Error("Could not auto-detect an available Gemini model".to_owned());
    };
    match execute_gemini_chat_with_model(req, api_key, &initial_model) {
        Err((404, _)) => {
            if let Some(detected) = detect_and_cache_gemini_model(api_key) {
                if detected != initial_model {
                    return match execute_gemini_chat_with_model(req, api_key, &detected) {
                        Ok(outcome) => outcome,
                        Err((_, msg)) => ChatOutcome::Error(msg),
                    };
                }
            }
            ChatOutcome::Error(format_http_error(404, &initial_model))
        }
        Err((code, first_msg)) if code == 503 || code == 408 || code == 502 => {
            if let Some(fallback) = next_fallback_gemini_model(&initial_model, api_key) {
                tracing::warn!(
                    primary = %initial_model,
                    fallback = %fallback,
                    code,
                    error = %first_msg,
                    "Gemini chat timed out, disconnected, or HTTP 503; retrying once with next fallback model"
                );
                return match execute_gemini_chat_with_model(req, api_key, &fallback) {
                    Ok(outcome) => {
                        if matches!(outcome, ChatOutcome::Reply(_)) {
                            set_cached_gemini_model(&fallback);
                        }
                        outcome
                    }
                    Err((_, msg)) => ChatOutcome::Error(msg),
                };
            }
            ChatOutcome::Error(first_msg)
        }
        Ok(outcome) => outcome,
        Err((_, msg)) => ChatOutcome::Error(msg),
    }
}

fn execute_gemini_chat_with_model(
    req: &ChatRequest,
    api_key: &str,
    model: &str,
) -> Result<ChatOutcome, (u32, String)> {
    let payload = build_gemini_chat_json(&req.turns);
    let payload_bytes = payload.as_bytes();

    let Some(session) = WinHttpHandle::new(unsafe {
        WinHttpOpen(
            w!("lyco-shell/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    }) else {
        return Ok(ChatOutcome::Error("Offline or network unavailable".to_owned()));
    };

    let _ = unsafe {
        WinHttpSetTimeouts(
            session.raw(),
            WINHTTP_CHAT_TIMEOUT_MS,
            WINHTTP_CHAT_TIMEOUT_MS,
            WINHTTP_CHAT_TIMEOUT_MS,
            WINHTTP_CHAT_TIMEOUT_MS,
        )
    };

    let Some(connect) = WinHttpHandle::new(unsafe {
        WinHttpConnect(
            session.raw(),
            w!("generativelanguage.googleapis.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    }) else {
        return Ok(ChatOutcome::Error(
            "Offline or could not connect to Gemini API".to_owned(),
        ));
    };

    let clean_model = model.trim().trim_start_matches("models/").trim();
    let encoded_model = encode_model_segment(clean_model);
    let path_str = format!("/v1beta/models/{encoded_model}:generateContent");
    tracing::info!(
        model = %clean_model,
        path = %path_str,
        body_bytes = payload_bytes.len(),
        "Sending Gemini chat generateContent request"
    );
    let mut path_utf16: Vec<u16> = path_str.encode_utf16().collect();
    path_utf16.push(0);

    let Some(request) = WinHttpHandle::new(unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            w!("POST"),
            PCWSTR(path_utf16.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    }) else {
        return Ok(ChatOutcome::Error(
            "Could not initialize HTTPS request".to_owned(),
        ));
    };

    let headers_str = format!(
        "Content-Type: application/json; charset=utf-8\r\nx-goog-api-key: {api_key}\r\n"
    );
    let headers_utf16: Vec<u16> = headers_str.encode_utf16().collect();
    let body_len = u32::try_from(payload_bytes.len()).unwrap_or(u32::MAX);

    if let Err(err) = unsafe {
        WinHttpSendRequest(
            request.raw(),
            Some(&headers_utf16),
            None,
            0,
            body_len,
            0,
        )
    } {
        tracing::warn!(model = %clean_model, path = %path_str, error = %err, "Gemini chat WinHttpSendRequest failed");
        return Ok(ChatOutcome::Error(format!(
            "Network error sending request ({err})"
        )));
    }

    let mut written_total: usize = 0;
    while written_total < payload_bytes.len() {
        let slice = &payload_bytes[written_total..];
        let to_write = u32::try_from(slice.len()).unwrap_or(u32::MAX);
        let mut written_now: u32 = 0;
        if let Err(err) = unsafe {
            WinHttpWriteData(
                request.raw(),
                Some(slice.as_ptr() as *const c_void),
                to_write,
                &mut written_now,
            )
        } {
            tracing::warn!(model = %clean_model, path = %path_str, error = %err, "Gemini chat WinHttpWriteData failed");
            return Ok(ChatOutcome::Error(format!(
                "Network error writing request body ({err})"
            )));
        }
        if written_now == 0 {
            break;
        }
        written_total = written_total.saturating_add(written_now as usize);
    }

    if let Err(err) = unsafe { WinHttpReceiveResponse(request.raw(), std::ptr::null_mut()) } {
        let code_u32 = err.code().0 as u32;
        tracing::warn!(
            model = %clean_model,
            path = %path_str,
            hresult = format_args!("0x{code_u32:08X}"),
            error = %err,
            "Gemini chat WinHttpReceiveResponse failed"
        );
        let msg = format!("Request timed out (14s) or network error ({err})");
        if code_u32 == 0x8007_2EE2 {
            return Err((408, msg));
        }
        return Err((502, msg));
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
    {
        return Ok(ChatOutcome::Error(
            "Could not read HTTP status from Gemini API".to_owned(),
        ));
    }

    let mut body: Vec<u8> = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.raw(), &mut avail) }.is_err() {
            return Err((
                502,
                "Connection interrupted while reading response".to_owned(),
            ));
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
            return Err((
                502,
                "Connection interrupted while reading response".to_owned(),
            ));
        }
        if bytes_read == 0 {
            break;
        }
        let valid_len = (bytes_read as usize).min(chunk.len());
        body.extend_from_slice(&chunk[..valid_len]);
    }

    if status_code != 200 {
        tracing::warn!(model = %clean_model, status_code, "Gemini chat returned non-200 HTTP status");
        return Err((status_code, format_http_error(status_code, clean_model)));
    }

    let Ok(body_str) = String::from_utf8(body) else {
        return Ok(ChatOutcome::Error(
            "Invalid UTF-8 response from Gemini API".to_owned(),
        ));
    };

    Ok(match parse_gemini_response_text(&body_str) {
        Ok(reply) => {
            let trimmed = reply.trim().to_owned();
            if trimmed.is_empty() {
                ChatOutcome::Error("Empty response returned by Gemini".to_owned())
            } else {
                ChatOutcome::Reply(trimmed)
            }
        }
        Err(reason) => {
            let normalized = reason
                .replace("Translation stopped", "Response stopped")
                .replace("No translation text", "No reply text");
            ChatOutcome::Error(normalized)
        }
    })
}

fn format_http_error(status_code: u32, model: &str) -> String {
    match status_code {
        400 => "Invalid request or unsupported model (HTTP 400)".to_owned(),
        401 | 403 => format!("Invalid or unauthorized API key (HTTP {status_code})"),
        404 => format!("Model '{model}' not found (HTTP 404)"),
        429 => "Rate limit reached \u{2014} try again shortly (HTTP 429)".to_owned(),
        500..=599 => format!("Gemini service unavailable (HTTP {status_code})"),
        _ => format!("Gemini API error (HTTP {status_code})"),
    }
}

fn encode_model_segment(model: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(model.len());
    for &b in model.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Builds the multi-turn JSON payload for Gemini `v1beta` `:generateContent`.
pub fn build_gemini_chat_json(turns: &[ChatTurnPayload]) -> String {
    let sys_prompt = "You are Gemini, a fast, helpful desktop assistant inside lyco-shell. Give clear, concise, well-structured answers.";
    let escaped_sys = encode_json_string(sys_prompt);

    let mut contents_json = String::with_capacity(turns.len() * 96);
    for (idx, turn) in turns.iter().enumerate() {
        if idx > 0 {
            contents_json.push(',');
        }
        let role = turn.role.api_name();
        let text = encode_json_string(&turn.text);
        contents_json.push_str(&format!(
            r#"{{"role":"{role}","parts":[{{"text":"{text}"}}]}}"#
        ));
    }

    format!(
        r#"{{"systemInstruction":{{"parts":[{{"text":"{escaped_sys}"}}]}},"contents":[{contents_json}]}}"#
    )
}

#[cfg(test)]
mod tests {
    use super::{
        CHAT_MAX_CONTEXT_MESSAGES, ChatOutcome, ChatRole, ChatState, ChatStatus, ChatUpdate,
        build_gemini_chat_json, strip_markdown_light,
    };

    #[test]
    fn multi_turn_context_caps_at_12_messages_and_ignores_stale_requests() {
        let mut st = ChatState::new();
        for i in 0..8 {
            st.paste_text(&format!("Question {i}"));
            let submitted = st.submit_prompt("12:35 PM".to_owned());
            assert!(submitted.is_some());
            if let Some((req_id, _)) = submitted {
                assert!(st.apply_update(
                    ChatUpdate {
                        request_id: req_id,
                        outcome: ChatOutcome::Reply(format!("**Answer {i}**")),
                    },
                    "12:35 PM".to_owned(),
                ));
            }
        }
        assert_eq!(st.messages.len(), 16);

        let bounded = st.build_bounded_context();
        assert_eq!(bounded.len(), CHAT_MAX_CONTEXT_MESSAGES);
        assert_eq!(bounded[0].role, ChatRole::User);

        let json = build_gemini_chat_json(&bounded);
        assert!(json.contains(r#""role":"user""#));
        assert!(json.contains(r#""role":"model""#));

        // Regenerate truncates the last model reply and bumps request_id.
        let old_id = st.active_request_id;
        let regen = st.regenerate_from(st.messages.len() - 1);
        assert!(regen.is_some());
        assert_eq!(st.status, ChatStatus::Loading);
        assert!(!st.apply_update(
            ChatUpdate {
                request_id: old_id,
                outcome: ChatOutcome::Reply("stale".to_owned()),
            },
            "12:36 PM".to_owned(),
        ));
    }

    #[test]
    fn strip_markdown_light_cleans_headings_bold_bullets_and_fences() {
        let md = "### Quick Summary\n- **First** item with `code`\n* Second [link](https://example.com)\n```rust\nlet x = 1;\n```";
        let cleaned = strip_markdown_light(md);
        assert!(cleaned.contains("Quick Summary"));
        assert!(!cleaned.contains("###"));
        assert!(cleaned.contains("\u{2022} First item with code"));
        assert!(cleaned.contains("\u{2022} Second link"));
        assert!(cleaned.contains("  let x = 1;"));
        assert!(!cleaned.contains("```"));
    }
}
