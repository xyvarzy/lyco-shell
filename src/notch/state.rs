use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::config::{
    BatteryDisplayMode, CompactDateFormat, LYRICS_OFFSET_MAX_MS, LYRICS_OFFSET_MIN_MS,
    LycoduckModeSetting, NotchConfig, WhatsAppNotifPrivacy,
};
use super::fullscreen::WindowOcclusion;
use super::ics::IcsUpdate;
use super::lyrics::{LyricsStatus, LyricsUpdate, active_line_index};
use super::notif::WhatsAppNotification;
use super::providers::power::{
    BatteryToastEvent, BatteryToastKind, DEFAULT_LOW_BATTERY_THRESHOLD_PCT,
};
use super::providers::{BatterySnapshot, DEFAULT_SPECTRUM_ACCENT_RGB, MediaSnapshot};
use super::tasks::{
    AgendaItem, AgendaItemKey, CalendarCell, CalendarViewMode, IcsEventInstance,
    TASK_COLOR_PALETTE, TaskStore, URGENCY_COOLDOWN_SECS, UrgencyPhase, build_calendar_cells,
    build_unified_timeline, build_urgent_items, current_wib_datetime, days_in_month, format_ymd,
    highest_urgency_phase, shift_month, today_wib_ymd, today_ymd,
};
use super::activity::{ActivityRange, ActivitySnapshot};
use super::quick_control::{QuickControlRowId, QuickControlSnapshot};
use super::sysmon::SysMonSnapshot;
use super::chat::{ChatHit, ChatState, ChatStatus};
use super::translate::{TranslateHit, TranslateState, TranslateStatus};
use crate::spotlight::indexer::IndexEntry;
use crate::spotlight::search::{SearchResult, query_entries};

/// Soft critically damped spring (`zeta = 1.0`, `c = 2 * sqrt(k)`) tuned for silky 144Hz
/// hover transitions: light takeoff, smooth deceleration, zero harsh snap or overshoot.
const DEFAULT_STIFFNESS: f32 = 155.0;
const DEFAULT_DAMPING: f32 = 24.90;
/// Tight per-tick `dt` clamp (20 ms) preventing first-frame or stall-induced size jumps.
pub const MAX_STEP_DT: f32 = 0.020;
const SETTLE_EPSILON: f32 = 0.01;
const SPECTRUM_SPEED_RAD_PER_SEC: f32 = 5.5;

/// Duration (seconds) of the cubic ease-out lyric transition (crossfade in `LyricsSingle`,
/// slide-up in `LyricsSplit`).
pub const LYRIC_ANIM_DURATION_SECS: f32 = 0.32;

/// Panic-free float clamp that handles inverted bounds (`min > max`) and `NaN` safely.
#[inline]
fn safe_clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if !min.is_finite() || !max.is_finite() {
        return if value.is_finite() { value } else { 0.0 };
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if !value.is_finite() {
        return lo;
    }
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

/// Cubic ease-out curve (`0.0..=1.0 -> 0.0..=1.0`) for slide, lyric fade & slide-up transitions.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Duration (seconds) of the horizontal slide transition between expanded notch tabs (260 ms).
pub const SLIDE_TRANSITION_DURATION_SECS: f32 = 0.26;
/// Duration (seconds) of the smooth slide+fade transition between Root Home and Home sub-views.
pub const HOME_SUBVIEW_ANIM_DURATION_SECS: f32 = 0.22;
/// Duration (seconds) of the Quick Control tile fill transition.
pub const QC_TILE_FILL_DURATION_SECS: f32 = 0.22;
/// Horizontal translation distance (DIPs) applied during a tab slide transition (48 px @ 100% DPI).
pub const SLIDE_OFFSET_DISTANCE_DIP: f32 = 48.0;

/// Grace window after shrinking `LyricsSplit -> MediaExpanded` so a brief cursor graze
/// across the shrinking right edge does not prematurely collapse the notch to `Compact`.
pub const SHRINK_LEAVE_GRACE_DURATION: Duration = Duration::from_millis(300);

/// Logical bottom corner radii (DIPs) animated smoothly via `NotchState::corner_radius`.
pub const COMPACT_CORNER_RADIUS_DIP: f32 = 17.0;
pub const EXPANDED_CORNER_RADIUS_DIP: f32 = 23.0;

/// Logical dimensions and opacity of the fullscreen peek handle at the top center edge.
pub const PEEK_WIDTH_DIP: f32 = 72.0;
pub const PEEK_HEIGHT_DIP: f32 = 4.0;
pub const PEEK_OPACITY: f32 = 0.35;
/// Minimum hit-zone height (in DIPs) for the fullscreen peek handle so hover-to-reveal is easy.
pub const PEEK_HIT_HEIGHT_DIP: f32 = 6.0;

/// Locked logical widths for `Compact` (identical between idle and active media)
/// per `BatteryDisplayMode` when a system battery is present.
pub const COMPACT_WIDTH_ICON_AND_PERCENT_DIP: f32 = 196.0;
pub const COMPACT_WIDTH_ICON_ONLY_DIP: f32 = 172.0;
pub const COMPACT_WIDTH_PERCENT_ONLY_DIP: f32 = 176.0;

/// Top padding (in DIPs) above the status strip inside `MediaExpanded` and `LyricsSplit`.
pub const TOP_STATUS_STRIP_TOP_PAD_DIP: f32 = 8.0;

/// Top status strip row height (in DIPs) rendered inside `MediaExpanded` and `LyricsSplit`.
pub const TOP_STATUS_STRIP_HEIGHT_DIP: f32 = 30.0;

/// Minimum logical width (DIPs) for any expanded notch tab so the symmetric 5-slot top bar
/// (`date/day   Home   < [7-tab + sparkle pill] >   Spotlight   battery/clock`) never overlaps or truncates.
pub const MIN_EXPANDED_HEADER_WIDTH_DIP: f32 = 524.0;

/// Total header height (in DIPs) reserved at the top of `MediaExpanded` and `LyricsSplit`.
pub const TOP_STATUS_STRIP_TOTAL_DIP: f32 =
    TOP_STATUS_STRIP_TOP_PAD_DIP + TOP_STATUS_STRIP_HEIGHT_DIP;

/// Extra height (in DIPs) added to `MediaExpanded` to keep top & bottom margins symmetrical.
pub const EXPANDED_STATUS_STRIP_EXTRA_H_DIP: f32 = 14.0;

/// Extra height (in DIPs) added to `MediaExpanded` for the bottom interactive duration/seek bar.
pub const EXPANDED_SEEK_BAR_EXTRA_H_DIP: f32 = 14.0;

/// Target logical dimensions for standalone `NotchMode::MediaExpanded` (`480 × 178`).
pub const EXPANDED_MEDIA_WIDTH_DIP: f32 = 480.0;
pub const EXPANDED_MEDIA_HEIGHT_DIP: f32 = 178.0;

/// Logical dimensions for the split media + synced lyrics panel (`NotchMode::LyricsSplit`),
/// including top status strip and compact bottom seek bar.
pub const LYRICS_SPLIT_WIDTH_DIP: f32 = 600.0;
pub const LYRICS_SPLIT_HEIGHT_DIP: f32 = 210.0;

/// Maximum logical width for single-line pinned lyrics (`NotchMode::LyricsSingle`), further
/// clamped to `45%` of the target monitor's logical width.
pub const LYRICS_SINGLE_MAX_WIDTH_DIP: f32 = 440.0;
pub const LYRICS_SINGLE_MONITOR_FRACTION: f32 = 0.45;
const DEFAULT_MONITOR_LOGICAL_WIDTH_DIP: f32 = 1920.0;
/// Fallback monitor height (DIPs) used when the active work area is unknown.
const DEFAULT_MONITOR_LOGICAL_HEIGHT_DIP: f32 = 1080.0;

/// Global UI scale multiplier applied on top of the per-monitor DPI scale so the whole notch
/// (pill, fonts, icons, spacing, and padding) grows proportionally on every slide
/// (Media, Todo, Timer, Notepad, Clipboard).
pub const UI_SCALE: f32 = 1.15;

/// Horizontal margin (in effective DIPs, per side) kept between an expanded pill and the active
/// monitor work area so the upscaled notch never overshoots the screen.
pub const EXPANDED_MONITOR_MARGIN_X_DIP: f32 = 24.0;

/// Vertical margin (in effective DIPs) kept between an expanded pill and the bottom edge of the
/// active monitor work area.
pub const EXPANDED_MONITOR_MARGIN_BOTTOM_DIP: f32 = 24.0;

/// Returns the effective render/layout scale for a raw per-monitor `dpi_scale`
/// (`dpi_scale * UI_SCALE`), sanitising non-finite or non-positive inputs to `1.0`.
///
/// `NotchRenderer` and every hit-test in `NotchWindow` must consume this exact value so the
/// rendered pill, its typography, and the clickable regions stay pixel-synchronised.
#[inline]
pub fn ui_scale(dpi_scale: f32) -> f32 {
    let base = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    base * UI_SCALE
}

/// Vertical detachment offset (in DIPs) below the top bezel when `floating_pill == true`.
pub const FLOATING_PILL_OFFSET_Y_DIP: f32 = 8.0;

/// Horizontal padding (in DIPs, per side) reserved around the maximum notch width
/// so top ear curves and spring overshoot are never clipped by the fixed-size HWND.
pub const CANVAS_PADDING_X_DIP: f32 = 32.0;

/// Vertical detachment offset (in DIPs) when the notch morphs into Spotlight mode.
pub const SPOTLIGHT_OFFSET_Y_DIP: f32 = 12.0;

/// Target logical width (in DIPs) when the notch morphs into Spotlight mode (`~2.7x` Compact).
pub const SPOTLIGHT_WIDTH_DIP: f32 = 540.0;

/// Target logical height (in DIPs) for the Spotlight search bar when query/results are empty.
pub const SPOTLIGHT_INPUT_HEIGHT_DIP: f32 = 54.0;

/// Logical height (in DIPs) of each Spotlight result row.
pub const SPOTLIGHT_ROW_HEIGHT_DIP: f32 = 44.0;

/// Vertical padding (in DIPs) above and below the Spotlight result list.
pub const SPOTLIGHT_RESULTS_PAD_DIP: f32 = 8.0;

/// Corner radius (in DIPs) of the Spotlight pill.
pub const SPOTLIGHT_CORNER_RADIUS_DIP: f32 = 16.0;

/// Maximum visible Spotlight rows rendered inside the morphed notch.
pub const SPOTLIGHT_MAX_VISIBLE_ROWS: usize = 8;

/// Floating panel geometry constants for `NotchMode::AskGemini` (`Ctrl + Alt + Space`).
pub const ASK_GEMINI_OFFSET_Y_DIP: f32 = 14.0;
pub const ASK_GEMINI_WIDTH_DIP: f32 = 520.0;
pub const ASK_GEMINI_CORNER_RADIUS_DIP: f32 = 18.0;
pub const ASK_GEMINI_INPUT_BASE_H_DIP: f32 = 46.0;
pub const ASK_GEMINI_INPUT_LINE_EXTRA_H_DIP: f32 = 17.0;
pub const ASK_GEMINI_FOOTER_H_DIP: f32 = 24.0;
pub const ASK_GEMINI_MIN_CHAT_H_DIP: f32 = 168.0;
pub const ASK_GEMINI_MAX_CHAT_H_DIP: f32 = 284.0;
pub const ASK_GEMINI_MAX_HEIGHT_DIP: f32 = ASK_GEMINI_INPUT_BASE_H_DIP
    + ASK_GEMINI_INPUT_LINE_EXTRA_H_DIP * 2.0
    + ASK_GEMINI_MAX_CHAT_H_DIP
    + ASK_GEMINI_FOOTER_H_DIP;

/// Logical dimensions for Slide 2 (`NotchSlide::Tasks`):
/// - Default 2-column TodoList: `508 × 208`
/// - Extended 3-column TodoList + Calendar: `740 × 208` (consistent height, smooth horizontal slide-left)
pub const TASKS_DEFAULT_WIDTH_DIP: f32 = 508.0;
pub const TASKS_DEFAULT_HEIGHT_DIP: f32 = 208.0;
pub const TASKS_CALENDAR_WIDTH_DIP: f32 = 740.0;
pub const TASKS_CALENDAR_HEIGHT_DIP: f32 = 208.0;

/// Logical dimensions for the 2-column Home Quick Control slide (consistent across root Home
/// and Wi-Fi / Bluetooth full-swap sub-views so Notch width/height never jumps).
pub const HOME_SLIDE_WIDTH_DIP: f32 = 560.0;
const HOME_MIXER_EXTENSION_DIP: f32 = 160.0;
const HOME_MIXER_PANEL_WIDTH_DIP: f32 = 336.0;
const HOME_MIXER_TRACK_WIDTH_DIP: f32 = 136.0;
const HOME_LIST_SCROLLBAR_GUTTER_DIP: f32 = 6.0;
const HOME_ROW_REORDER_SECS: f32 = 0.20;
pub const HOME_SLIDE_HEIGHT_DIP: f32 = 236.0;

/// Logical dimensions for the utility carousel slides (`Timer`, `Notepad`, `Clipboard`, `Translate`).
pub const TIMER_SLIDE_WIDTH_DIP: f32 = 440.0;
pub const TIMER_SLIDE_HEIGHT_DIP: f32 = 212.0;
pub const NOTEPAD_SLIDE_WIDTH_DIP: f32 = 480.0;
pub const NOTEPAD_SLIDE_HEIGHT_DIP: f32 = 222.0;
pub const CLIPBOARD_SLIDE_WIDTH_DIP: f32 = 480.0;
pub const CLIPBOARD_SLIDE_HEIGHT_DIP: f32 = 240.0;
pub const CLIPBOARD_SLIDE_POPULATED_HEIGHT_DIP: f32 = 268.0;
pub const TRANSLATE_SLIDE_WIDTH_DIP: f32 = 560.0;
pub const TRANSLATE_SLIDE_HEIGHT_DIP: f32 = 276.0;
/// Logical dimensions for the Screen Time (Activity Monitor) slide.
pub const SCREEN_TIME_SLIDE_WIDTH_DIP: f32 = 560.0;
pub const SCREEN_TIME_SYSMON_WIDTH_DIP: f32 = 740.0;
pub const SCREEN_TIME_SLIDE_HEIGHT_DIP: f32 = 276.0;
/// Descending icon sizes (DIP) for the Top 5 apps in Screen Time (`32 -> 26 -> 22 -> 18 -> 15`).
pub const SCREEN_TIME_ICON_SIZES_DIP: [f32; 5] = [32.0, 26.0, 22.0, 18.0, 15.0];

/// Logical dimensions and timing constants for `NotchMode::UrgencyPeek`.
pub const URGENCY_PEEK_WIDTH_DIP: f32 = 348.0;
pub const URGENCY_PEEK_CORNER_RADIUS_DIP: f32 = 19.0;
pub const URGENCY_PEEK_MAX_ROWS: usize = 4;
pub const URGENCY_PEEK_DURATION_MS: u64 = 7_000;
/// Inline `"Done · Update di Google Tasks"` mini notice duration (~5.5 seconds, pauses on hover).
pub const GOOGLE_TASKS_NOTICE_DURATION_MS: u64 = 5_500;
/// Extra horizontal breathing room added to `Compact` when urgent deadlines are active (`● N`).
pub const COMPACT_URGENCY_EXTRA_WIDTH_DIP: f32 = 28.0;

/// Logical dimensions and auto-hide timing for `NotchMode::WhatsAppToast` (Dynamic Island notification pill).
pub const WHATSAPP_TOAST_WIDTH_COUNT_DIP: f32 = 244.0;
pub const WHATSAPP_TOAST_WIDTH_DETAIL_DIP: f32 = 316.0;
pub const WHATSAPP_TOAST_HEIGHT_COUNT_DIP: f32 = 40.0;
pub const WHATSAPP_TOAST_HEIGHT_DETAIL_DIP: f32 = 50.0;
pub const WHATSAPP_TOAST_CORNER_RADIUS_DIP: f32 = 22.0;
pub const WHATSAPP_TOAST_DURATION_MS: u64 = 4_500;
/// Logical dimensions and auto-hide timing for battery Dynamic Island event toasts.
pub const BATTERY_TOAST_WIDTH_DIP: f32 = 248.0;
pub const BATTERY_TOAST_HEIGHT_DIP: f32 = 40.0;
pub const BATTERY_TOAST_DURATION_MS: u64 = 3_500;
/// Logical dimensions and timing for the persistent Timer Done Dynamic Island popup.
pub const TIMER_TOAST_WIDTH_DIP: f32 = 292.0;
pub const TIMER_TOAST_HEIGHT_DIP: f32 = 52.0;
pub const TIMER_TOAST_CORNER_RADIUS_DIP: f32 = 24.0;
/// Duration (seconds) of each active horizontal shake burst (`0.50s`).
pub const TIMER_TOAST_SHAKE_SECS: f32 = 0.50;
/// Repeat cycle (seconds): `0.50s` active burst + `0.45s` quiet pause = `0.95s` cycle.
pub const TIMER_TOAST_SHAKE_CYCLE_SECS: f32 = 0.95;
/// Initial horizontal shake amplitude (DIP) for the Timer Done popup (`±7.0 px` @ 100% DPI).
pub const TIMER_TOAST_SHAKE_AMP_DIP: f32 = 7.0;
/// Slow sine breathing cycle duration (seconds) for the WhatsApp toast green aura.
pub const WHATSAPP_TOAST_BREATH_CYCLE_SECS: f32 = 2.2;

/// Quick countdown presets (seconds) shown on the Timer slide: 5m / 15m / 25m.
pub const TIMER_PRESETS_SECS: [u32; 3] = [300, 900, 1500];
/// Symmetrical custom duration adjuster deltas (seconds): `-5m -1m -30s -5s | +5s +30s +1m +5m`.
pub const TIMER_ADJUST_DELTAS_SECS: [i32; 8] = [-300, -60, -30, -5, 5, 30, 60, 300];
/// Maximum allowed custom timer duration (180 minutes).
pub const TIMER_MAX_SECS: u32 = 99 * 3600 + 59 * 60 + 59;
/// Maximum number of recent clipboard text entries kept in memory.
pub const CLIPBOARD_HISTORY_MAX: usize = 12;
/// Maximum number of path-only entries kept in the temporary File Shelf.
pub const FILE_SHELF_MAX: usize = 12;
/// Maximum characters kept in the notepad buffer (autosaved to `notepad.txt`).
pub const NOTEPAD_MAX_CHARS: usize = 4000;

/// Bottom padding (in DIPs) reserved below the maximum notch height for spring overshoot.
pub const CANVAS_PADDING_BOTTOM_DIP: f32 = 24.0;

/// Returns the fixed logical canvas dimensions `(width_dip, height_dip)` sized for the
/// largest configured notch state plus overshoot/ear/floating-offset margins.
///
/// The result already includes [`UI_SCALE`], because every pill/slide is rendered at
/// `dpi_scale * UI_SCALE` while the HWND size is derived from this canvas times the raw
/// `dpi_scale` — so the upscaled content always stays fully inside the swapchain.
pub fn canvas_logical_size(cfg: &NotchConfig) -> (f32, f32) {
    let max_spotlight_h = SPOTLIGHT_INPUT_HEIGHT_DIP
        + SPOTLIGHT_RESULTS_PAD_DIP * 2.0
        + (SPOTLIGHT_MAX_VISIBLE_ROWS as f32) * SPOTLIGHT_ROW_HEIGHT_DIP;
    let max_w = cfg
        .compact_width
        .max(COMPACT_WIDTH_ICON_AND_PERCENT_DIP)
        .max(cfg.expanded_width)
        .max(EXPANDED_MEDIA_WIDTH_DIP)
        .max(cfg.spotlight_width)
        .max(SPOTLIGHT_WIDTH_DIP)
        .max(LYRICS_SPLIT_WIDTH_DIP)
        .max(TASKS_DEFAULT_WIDTH_DIP)
        .max(TASKS_CALENDAR_WIDTH_DIP)
        .max(HOME_SLIDE_WIDTH_DIP + HOME_MIXER_EXTENSION_DIP)
        .max(TIMER_SLIDE_WIDTH_DIP)
        .max(NOTEPAD_SLIDE_WIDTH_DIP)
        .max(CLIPBOARD_SLIDE_WIDTH_DIP)
        .max(TRANSLATE_SLIDE_WIDTH_DIP)
        .max(SCREEN_TIME_SLIDE_WIDTH_DIP)
        .max(URGENCY_PEEK_WIDTH_DIP)
        .max(ASK_GEMINI_WIDTH_DIP)
        .max(64.0);
    let max_h = cfg
        .compact_height
        .max(cfg.expanded_height + EXPANDED_STATUS_STRIP_EXTRA_H_DIP + EXPANDED_SEEK_BAR_EXTRA_H_DIP)
        .max(EXPANDED_MEDIA_HEIGHT_DIP)
        .max(cfg.spotlight_height)
        .max(max_spotlight_h)
        .max(LYRICS_SPLIT_HEIGHT_DIP)
        .max(TASKS_CALENDAR_HEIGHT_DIP)
        .max(HOME_SLIDE_HEIGHT_DIP)
        .max(TIMER_SLIDE_HEIGHT_DIP)
        .max(NOTEPAD_SLIDE_HEIGHT_DIP)
        .max(CLIPBOARD_SLIDE_HEIGHT_DIP)
        .max(CLIPBOARD_SLIDE_POPULATED_HEIGHT_DIP)
        .max(TRANSLATE_SLIDE_HEIGHT_DIP)
        .max(SCREEN_TIME_SLIDE_HEIGHT_DIP)
        .max(ASK_GEMINI_MAX_HEIGHT_DIP)
        .max(32.0);
    let max_offset_y = FLOATING_PILL_OFFSET_Y_DIP
        .max(SPOTLIGHT_OFFSET_Y_DIP)
        .max(ASK_GEMINI_OFFSET_Y_DIP);
    (
        (max_w + CANVAS_PADDING_X_DIP * 2.0) * UI_SCALE,
        (max_h + max_offset_y + CANVAS_PADDING_BOTTOM_DIP) * UI_SCALE,
    )
}

/// Physical-pixel bounding rectangle of the active notch pill or interactive sub-controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl PillRect {
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn center(self) -> (f32, f32) {
        (
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }

    pub fn contains_px(self, x: i32, y: i32) -> bool {
        let fx = x as f32;
        let fy = y as f32;
        fx >= self.left && fx <= self.right && fy >= self.top && fy <= self.bottom
    }
}

/// Interactive control buttons rendered inside `MediaExpanded` and `LyricsSplit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaButton {
    Previous,
    PlayPause,
    Next,
    LyricsToggle,
    LyricsMinimizeSingle,
}

/// Physical-pixel layout of the `MediaExpanded` view shared between `NotchRenderer` and `NotchWindow`.
/// Formats a playback duration in milliseconds as `"m:ss"` (or `"h:mm:ss"` when >= 1 hour).
pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Computes a safe `[0.0, 1.0]` playback progress ratio, returning `0.0` when `duration_ms == 0`.
pub fn compute_seek_ratio(position_ms: u64, duration_ms: u64) -> f32 {
    if duration_ms == 0 {
        return 0.0;
    }
    safe_clamp_f32((position_ms as f64 / duration_ms as f64) as f32, 0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedMediaLayout {
    pub art_rect: PillRect,
    pub title_rect: PillRect,
    pub artist_rect: PillRect,
    pub prev_rect: PillRect,
    pub play_pause_rect: PillRect,
    pub next_rect: PillRect,
    pub lyrics_rect: PillRect,
    pub elapsed_rect: PillRect,
    pub duration_rect: PillRect,
    pub seek_bar_rect: PillRect,
    pub seek_hit_rect: PillRect,
}

impl ExpandedMediaLayout {
    /// Computes physical-pixel regions for standalone `MediaExpanded` (`lyrics_progress = 0.0`).
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        Self::compute_with_progress(pill, dpi_scale, 0.0)
    }

    /// Computes physical-pixel regions interpolated continuously by `lyrics_progress` (`0.0` =
    /// full-width `MediaExpanded` with transport controls centered on the panel, `1.0` = left
    /// 50% media pane inside `LyricsSplit` with transport controls centered in the media column).
    pub fn compute_with_progress(pill: PillRect, dpi_scale: f32, lyrics_progress: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let t = safe_clamp_f32(lyrics_progress, 0.0, 1.0);

        let pad_left = (36.0 - 12.0 * t) * s;
        let pad_right = (36.0 - 18.0 * t) * s;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;

        // Bottom interactive seek bar strip (`[elapsed]  [===o---]  [duration]`).
        let seek_band_h = 20.0 * s;
        let bottom_margin = 12.0 * s;
        let seek_cy = (pill.bottom - bottom_margin - seek_band_h * 0.5).max(content_top + 48.0 * s);
        let time_w = (38.0 - 4.0 * t) * s;
        let time_gap = 8.0 * s;
        let track_h = 4.0 * s;
        let hit_h = 18.0 * s;

        let elapsed_rect = PillRect {
            left: pill.left + pad_left,
            top: seek_cy - 8.0 * s,
            right: pill.left + pad_left + time_w,
            bottom: seek_cy + 8.0 * s,
        };
        let duration_rect = PillRect {
            left: (pill.right - pad_right - time_w).max(elapsed_rect.right + 16.0 * s),
            top: seek_cy - 8.0 * s,
            right: (pill.right - pad_right).max(elapsed_rect.right + 16.0 * s),
            bottom: seek_cy + 8.0 * s,
        };
        let track_left = elapsed_rect.right + time_gap;
        let track_right = (duration_rect.left - time_gap).max(track_left + 12.0 * s);
        let seek_bar_rect = PillRect {
            left: track_left,
            top: seek_cy - track_h * 0.5,
            right: track_right,
            bottom: seek_cy + track_h * 0.5,
        };
        let seek_hit_rect = PillRect {
            left: track_left - 4.0 * s,
            top: seek_cy - hit_h * 0.5,
            right: track_right + 4.0 * s,
            bottom: seek_cy + hit_h * 0.5,
        };

        let media_bottom = (seek_cy - seek_band_h * 0.5 - 2.0 * s).max(content_top + 48.0 * s);
        let content_h = (media_bottom - content_top).max(48.0 * s);
        let art_max = (90.0 - 6.0 * t) * s;
        let art_min = (56.0 - 2.0 * t) * s;
        let art_pad = (12.0 + 2.0 * t) * s;
        let art_size = safe_clamp_f32(content_h - art_pad, art_min, art_max);
        let art_left = pill.left + pad_left;
        let art_top = content_top + (content_h - art_size) * 0.5;
        let art_rect = PillRect {
            left: art_left,
            top: art_top,
            right: art_left + art_size,
            bottom: art_top + art_size,
        };

        let col_left = art_rect.right + (16.0 - 2.0 * t) * s;
        let col_right = (pill.right - pad_right).max(col_left + 40.0 * s);

        let lyrics_btn = 26.0 * s;
        let lyrics_rect = PillRect {
            left: (col_right - lyrics_btn).max(col_left),
            top: art_rect.top,
            right: col_right,
            bottom: art_rect.top + lyrics_btn,
        };

        let text_right = (lyrics_rect.left - 8.0 * s).max(col_left + 24.0 * s);

        let title_h = 22.0 * s;
        let artist_h = 18.0 * s;
        let main_btn = (36.0 - 2.0 * t) * s;
        let side_btn = (30.0 - 2.0 * t) * s;
        let btn_gap = (14.0 - 2.0 * t) * s;

        let title_top = art_rect.top + 1.0 * s;
        let title_rect = PillRect {
            left: col_left,
            top: title_top,
            right: text_right,
            bottom: title_top + title_h,
        };

        let artist_top = title_rect.bottom + 2.0 * s;
        let artist_rect = PillRect {
            left: col_left,
            top: artist_top,
            right: text_right,
            bottom: artist_top + artist_h,
        };

        // At `t = 0.0` (`MediaExpanded`), center transport controls on the entire media panel
        // (aligned with top status date & bottom pagination dots); interpolate smoothly to
        // `(col_left + col_right) * 0.5` inside the left media pane as `t -> 1.0` (`LyricsSplit`).
        let panel_center_x = (pill.left + pill.right) * 0.5;
        let col_center_x = (col_left + col_right) * 0.5;
        let raw_center_x = panel_center_x + (col_center_x - panel_center_x) * t;
        let half_group_w = main_btn * 0.5 + btn_gap + side_btn;
        let min_cx = col_left + half_group_w;
        let max_cx = (col_right - half_group_w).max(min_cx);
        let center_x = safe_clamp_f32(raw_center_x, min_cx, max_cx);

        let center_y = (art_rect.bottom - main_btn * 0.5)
            .max(artist_rect.bottom + main_btn * 0.5 + 2.0 * s);

        let play_pause_rect = PillRect {
            left: center_x - main_btn * 0.5,
            top: center_y - main_btn * 0.5,
            right: center_x + main_btn * 0.5,
            bottom: center_y + main_btn * 0.5,
        };

        let prev_cx = play_pause_rect.left - btn_gap - side_btn * 0.5;
        let prev_rect = PillRect {
            left: prev_cx - side_btn * 0.5,
            top: center_y - side_btn * 0.5,
            right: prev_cx + side_btn * 0.5,
            bottom: center_y + side_btn * 0.5,
        };

        let next_cx = play_pause_rect.right + btn_gap + side_btn * 0.5;
        let next_rect = PillRect {
            left: next_cx - side_btn * 0.5,
            top: center_y - side_btn * 0.5,
            right: next_cx + side_btn * 0.5,
            bottom: center_y + side_btn * 0.5,
        };

        Self {
            art_rect,
            title_rect,
            artist_rect,
            prev_rect,
            play_pause_rect,
            next_rect,
            lyrics_rect,
            elapsed_rect,
            duration_rect,
            seek_bar_rect,
            seek_hit_rect,
        }
    }

    /// Maps a physical client X coordinate onto `[0.0, 1.0]` along the seek bar track.
    pub fn seek_ratio_for_x(self, client_x: i32) -> f32 {
        let w = self.seek_bar_rect.width();
        if w <= 1.0 {
            return 0.0;
        }
        safe_clamp_f32((client_x as f32 - self.seek_bar_rect.left) / w, 0.0, 1.0)
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<MediaButton> {
        if self.lyrics_rect.width() > 0.0 && self.lyrics_rect.contains_px(x, y) {
            Some(MediaButton::LyricsToggle)
        } else if self.prev_rect.contains_px(x, y) {
            Some(MediaButton::Previous)
        } else if self.play_pause_rect.contains_px(x, y) {
            Some(MediaButton::PlayPause)
        } else if self.next_rect.contains_px(x, y) {
            Some(MediaButton::Next)
        } else {
            None
        }
    }
}

/// Physical-pixel layout of `NotchMode::LyricsSplit` shared 1:1 between `NotchRenderer` and `NotchWindow`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LyricsSplitLayout {
    pub media: ExpandedMediaLayout,
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    pub minimize_rect: PillRect,
    pub prev_line_rect: PillRect,
    pub active_line_rect: PillRect,
    pub next_line_rect: PillRect,
    pub status_rect: PillRect,
}

impl LyricsSplitLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        Self::compute_with_progress(pill, dpi_scale, 1.0)
    }

    /// Computes split layout continuously driven by `lyrics_progress` (`0.0..=1.0`):
    /// - `divider_x` slides smoothly from `pill.right` (`t = 0.0`) to `pill.left + pill.width() * 0.5` (`t = 1.0`).
    /// - Left media pane (`media`) shrinks/grows smoothly with `divider_x`, keeping seek bar and
    ///   media controls interpolated 1:1 between render and hit-test.
    /// - Right lyrics pane slides in smoothly from `divider_x + 20 * s` without squishing text.
    pub fn compute_with_progress(pill: PillRect, dpi_scale: f32, lyrics_progress: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let t = safe_clamp_f32(lyrics_progress, 0.0, 1.0);

        let divider_x = pill.left + pill.width() * (1.0 - 0.5 * t);
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let divider_top = content_top + 6.0 * s;
        let divider_bottom = (pill.bottom - 30.0 * s).max(divider_top);

        let left_pill = PillRect {
            left: pill.left,
            top: pill.top,
            right: divider_x,
            bottom: pill.bottom,
        };
        let media = ExpandedMediaLayout::compute_with_progress(left_pill, s, t);

        let right_left = divider_x + 20.0 * s;
        let nominal_right_w = ((LYRICS_SPLIT_WIDTH_DIP * 0.5) - 56.0).max(80.0) * s;
        let right_right = (pill.right - 36.0 * s).max(right_left + nominal_right_w);

        let icon_btn = 28.0 * s;
        let top_y = content_top + 4.0 * s;

        let minimize_rect = PillRect {
            left: (right_right - icon_btn).max(right_left),
            top: top_y,
            right: right_right,
            bottom: top_y + icon_btn,
        };

        // Keep 3-line lyrics block vertically centered below the top-right minimize button
        // with safe inter-line spacing so a 2-line wrapped active lyric never overlaps prev/next.
        let lyrics_top = minimize_rect.bottom + 4.0 * s;
        let lyrics_bottom = (pill.bottom - 14.0 * s).max(lyrics_top + 60.0 * s);
        let line_gap = 6.0 * s;
        let usable_h = (lyrics_bottom - lyrics_top - line_gap * 2.0).max(48.0 * s);
        let dim_h = usable_h * 0.25;
        let active_h = usable_h * 0.50;

        let prev_line_rect = PillRect {
            left: right_left,
            top: lyrics_top,
            right: right_right,
            bottom: lyrics_top + dim_h,
        };
        let active_line_rect = PillRect {
            left: right_left,
            top: prev_line_rect.bottom + line_gap,
            right: right_right,
            bottom: prev_line_rect.bottom + line_gap + active_h,
        };
        let next_line_rect = PillRect {
            left: right_left,
            top: active_line_rect.bottom + line_gap,
            right: right_right,
            bottom: lyrics_bottom,
        };
        let status_rect = PillRect {
            left: right_left,
            top: lyrics_top,
            right: right_right,
            bottom: lyrics_bottom,
        };

        Self {
            media,
            divider_x,
            divider_top,
            divider_bottom,
            minimize_rect,
            prev_line_rect,
            active_line_rect,
            next_line_rect,
            status_rect,
        }
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<MediaButton> {
        if self.minimize_rect.contains_px(x, y) {
            Some(MediaButton::LyricsMinimizeSingle)
        } else {
            self.media.hit_test(x, y)
        }
    }
}

/// Carousel slide pages available inside the expanded notch.
/// Note: Ask Gemini (`NotchMode::AskGemini`) acts as the rightmost tab (index 8)
/// immediately to the right of `Translate` in the navigation cycle and top icon bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotchSlide {
    Home,
    #[default]
    Media,
    Tasks,
    Timer,
    Notepad,
    Clipboard,
    ScreenTime,
    Translate,
}

impl NotchSlide {
    /// Total number of carousel pages inside `MediaExpanded` (Ask Gemini follows at index 8).
    pub const COUNT: usize = 8;
    /// Canonical left-to-right page order (includes `Home` at index 0 for carousel offsets).
    pub const ALL: [NotchSlide; Self::COUNT] = [
        Self::Home,
        Self::Media,
        Self::Tasks,
        Self::Timer,
        Self::Notepad,
        Self::Clipboard,
        Self::ScreenTime,
        Self::Translate,
    ];
    /// Number of tab slides shown inside the centered segmented-pill navigation bar (excludes `Home`).
    pub const PILL_COUNT: usize = 7;
    /// Left-to-right order of slides inside the centered segmented-pill (`<` / `>` cycle order).
    pub const PILL_SLIDES: [NotchSlide; Self::PILL_COUNT] = [
        Self::Media,
        Self::Tasks,
        Self::Timer,
        Self::Notepad,
        Self::Clipboard,
        Self::ScreenTime,
        Self::Translate,
    ];

    /// Index inside `Self::PILL_SLIDES` (`None` for `Home`, which lives in the top-left header).
    pub const fn pill_index(self) -> Option<usize> {
        match self {
            Self::Home => None,
            Self::Media => Some(0),
            Self::Tasks => Some(1),
            Self::Timer => Some(2),
            Self::Notepad => Some(3),
            Self::Clipboard => Some(4),
            Self::ScreenTime => Some(5),
            Self::Translate => Some(6),
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Media => 1,
            Self::Tasks => 2,
            Self::Timer => 3,
            Self::Notepad => 4,
            Self::Clipboard => 5,
            Self::ScreenTime => 6,
            Self::Translate => 7,
        }
    }

    pub const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Home,
            1 => Self::Media,
            2 => Self::Tasks,
            3 => Self::Timer,
            4 => Self::Notepad,
            5 => Self::Clipboard,
            6 => Self::ScreenTime,
            7 => Self::Translate,
            _ => Self::Media,
        }
    }

    pub const fn target_offset(self) -> f32 {
        self.index() as f32
    }
}

/// Lycoduck Home animation mood/time mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LycoduckMode {
    /// Morning (`06:00–11:59`) -> `morning_sheet.webp` / `Good Morning`.
    WakeUp,
    /// Afternoon (`12:00–17:59`) -> `afternoon_sheet.webp` / `Good Afternoon`.
    Productive,
    /// Evening/Night (`18:00–05:59`) -> `evening_sheet.webp` / `Good Evening`.
    Sleep,
}

impl LycoduckMode {
    pub const ALL: [Self; 3] = [Self::WakeUp, Self::Productive, Self::Sleep];

    pub const fn from_hour(hour: u16) -> Self {
        match hour {
            6..=11 => Self::WakeUp,
            12..=17 => Self::Productive,
            _ => Self::Sleep,
        }
    }

    pub const fn from_setting(setting: LycoduckModeSetting) -> Option<Self> {
        match setting {
            LycoduckModeSetting::Auto => None,
            LycoduckModeSetting::WakeUp => Some(Self::WakeUp),
            LycoduckModeSetting::Productive => Some(Self::Productive),
            LycoduckModeSetting::Sleep => Some(Self::Sleep),
        }
    }

    pub const fn greeting(self) -> &'static str {
        self.greeting_for_lang(false)
    }

    pub const fn greeting_for_lang(self, is_id: bool) -> &'static str {
        if is_id {
            match self {
                Self::WakeUp => "Selamat Pagi",
                Self::Productive => "Selamat Siang",
                Self::Sleep => "Selamat Malam",
            }
        } else {
            match self {
                Self::WakeUp => "Good Morning",
                Self::Productive => "Good Afternoon",
                Self::Sleep => "Good Evening",
            }
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::WakeUp => 0,
            Self::Productive => 1,
            Self::Sleep => 2,
        }
    }
}

/// Active view inside `NotchSlide::Home` (root 2-column Quick Control vs full-swap sub-views).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeSubView {
    #[default]
    Root,
    Wifi,
    Bluetooth,
    AudioOutput,
}

/// Interactive horizontal slider inside `NotchSlide::Home`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSliderKind {
    Brightness,
    Volume,
}

/// Contextual popover state opened by clicking `(i)` or right-clicking a Wi-Fi network row.
#[derive(Debug, Clone, PartialEq)]
pub struct WifiContextMenuState {
    pub ssid: String,
    pub profile_name: String,
    pub has_profile: bool,
    pub connected: bool,
    pub secured: bool,
    pub is_wpa3: bool,
    pub signal_quality: u8,
    pub anchor_y: f32,
}

/// Physical-pixel geometry for the floating Wi-Fi network contextual menu (`Forget` / `Properties`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WifiContextMenuRects {
    pub menu_rect: PillRect,
    pub header_rect: PillRect,
    pub detail_rect: PillRect,
    pub forget_rect: Option<PillRect>,
    pub properties_rect: PillRect,
}

/// Interactive items on the `NotchSlide::Home` page (root Home and Wi-Fi / Bluetooth / Audio sub-views).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeCardHit {
    AskQuestion,
    WifiToggle,
    WifiChevron,
    BluetoothToggle,
    BluetoothChevron,
    DndToggle,
    PowerModeCycle,
    BrightnessSlider,
    VolumeMuteToggle,
    VolumeSlider,
    VolumeChevron,
    Settings,
    // Reusable sub-view controls (Wi-Fi, Bluetooth, Audio Output):
    SubViewBack,
    SubViewToggle,
    SubViewRefresh,
    AudioMixerToggle,
    SubViewFooterSettings,
    WifiRow(usize),
    WifiInfo(usize),
    WifiDisconnect(usize),
    WifiPasswordInput,
    WifiPasswordReveal,
    WifiPasswordConnect,
    WifiContextForget,
    WifiContextProperties,
    BluetoothRow(usize),
    AudioOutputRow(usize),
    AudioAppMute(usize),
    AudioAppVolume(usize),
}

/// Physical-pixel layout for the 2-column Root `NotchSlide::Home` page:
/// - Left column: Prominent Lycoduck mascot, greeting + larger bold nickname, aligned clock + date,
///   and borderless 2-line `Have any question?` / `Ctrl + Alt + Space` trigger.
/// - Right column: 2×2 Quick Control grid (Wi-Fi split, Bluetooth split, DND, Battery/Performance),
///   2 sliders (Brightness, Volume + `>` Audio Output switch), and Settings button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomePaneLayout {
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    // Left column:
    pub mascot_rect: PillRect,
    pub greeting_rect: PillRect,
    pub nickname_rect: PillRect,
    pub clock_rect: PillRect,
    pub weekday_rect: PillRect,
    pub day_month_rect: PillRect,
    pub question_card: PillRect,
    pub question_title_rect: PillRect,
    pub question_shortcut_rect: PillRect,
    // Right column (2×2 grid):
    pub wifi_tile_rect: PillRect,
    pub wifi_toggle_rect: PillRect,
    pub wifi_chevron_rect: PillRect,
    pub bt_tile_rect: PillRect,
    pub bt_toggle_rect: PillRect,
    pub bt_chevron_rect: PillRect,
    pub dnd_tile_rect: PillRect,
    pub power_tile_rect: PillRect,
    // Right column (2 sliders):
    pub brightness_icon_rect: PillRect,
    pub brightness_track_rect: PillRect,
    pub brightness_hit_rect: PillRect,
    pub brightness_pct_rect: PillRect,
    pub volume_mute_rect: PillRect,
    pub volume_track_rect: PillRect,
    pub volume_hit_rect: PillRect,
    pub volume_pct_rect: PillRect,
    pub volume_chevron_rect: PillRect,
    // Right column (bottom action):
    pub settings_rect: PillRect,
}

/// Maps the Root Home layout and its input coordinates to the pill's current body.
#[derive(Debug, Clone, Copy)]
pub struct HomeRootFrame {
    pub layout_pill: PillRect,
    pub scale_x: f32,
    pub scale_y: f32,
    pub origin_x: f32,
    pub origin_y: f32,
}

impl HomeRootFrame {
    pub fn map_point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.origin_x + x * self.scale_x,
            self.origin_y + y * self.scale_y,
        )
    }

    pub fn layout_x(self, client_x: i32) -> f32 {
        (client_x as f32 - self.origin_x) / self.scale_x
    }

    pub fn layout_point(self, x: i32, y: i32) -> (i32, i32) {
        (
            self.layout_x(x).round() as i32,
            ((y as f32 - self.origin_y) / self.scale_y).round() as i32,
        )
    }
}

impl HomePaneLayout {
    pub fn compute(pill: PillRect, has_nickname: bool, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let pad_x = 18.0 * s;
        let pad_bottom = 12.0 * s;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s + 5.0 * s;
        let content_bottom = (pill.bottom - pad_bottom).max(content_top + 140.0 * s);
        let content_left = pill.left + pad_x;
        let content_right = (pill.right - pad_x).max(content_left + 280.0 * s);
        let usable_w = content_right - content_left;

        let col_gap = 16.0 * s;
        let left_col_w = ((usable_w - col_gap) * 0.43).clamp(184.0 * s, 228.0 * s);
        let left_col_left = content_left;
        let left_col_right = left_col_left + left_col_w;
        let divider_top = content_top + 4.0 * s;
        let divider_bottom = content_bottom - 4.0 * s;
        let right_col_left = left_col_right + col_gap;
        let divider_x = (left_col_right + right_col_left) * 0.5;
        let right_col_right = content_right;
        let right_col_w = (right_col_right - right_col_left).max(160.0 * s);

        // ── Left Column (Option A — Clean Vertical Stack, single left-aligned axis) ──
        let mascot_size = 78.0 * s;
        let mascot_top = content_top + 1.0 * s;
        let mascot_rect = PillRect {
            left: left_col_left,
            top: mascot_top,
            right: left_col_left + mascot_size,
            bottom: mascot_top + mascot_size,
        };

        let greet_left = (mascot_rect.right + 10.0 * s).min(left_col_right);
        let (greeting_rect, nickname_rect) = if has_nickname {
            let g_h = 16.5 * s;
            let n_h = 25.0 * s;
            let total_h = g_h + 1.5 * s + n_h;
            let g_top = mascot_top + (mascot_size - total_h) * 0.5;
            let n_top = g_top + g_h + 1.5 * s;
            (
                PillRect {
                    left: greet_left,
                    top: g_top,
                    right: left_col_right,
                    bottom: g_top + g_h,
                },
                PillRect {
                    left: greet_left,
                    top: n_top,
                    right: left_col_right,
                    bottom: (n_top + n_h).min(mascot_rect.bottom + 2.0 * s),
                },
            )
        } else {
            let g_top = mascot_top + (mascot_size - 22.0 * s) * 0.5;
            (
                PillRect {
                    left: greet_left,
                    top: g_top,
                    right: left_col_right,
                    bottom: g_top + 22.0 * s,
                },
                PillRect {
                    left: greet_left,
                    top: g_top,
                    right: greet_left,
                    bottom: g_top,
                },
            )
        };

        // Middle group: Clock + compact 1-line date directly underneath on the same left axis.
        let clock_top = mascot_rect.bottom + 7.0 * s;
        let clock_h = 33.0 * s;
        let clock_bottom = clock_top + clock_h;
        let clock_rect = PillRect {
            left: left_col_left,
            top: clock_top,
            right: left_col_right,
            bottom: clock_bottom,
        };

        let date_top = clock_bottom + 1.0 * s;
        let date_h = 15.0 * s;
        let weekday_rect = PillRect {
            left: left_col_left,
            top: date_top,
            right: left_col_right,
            bottom: date_top + date_h,
        };
        let day_month_rect = PillRect {
            left: left_col_left,
            top: weekday_rect.bottom,
            right: left_col_right,
            bottom: weekday_rect.bottom,
        };

        // Bottom group: Clean borderless 2-line clickable `Have any question?` / `Ctrl + Alt + Space`.
        let q_title_h = 17.5 * s;
        let q_sub_h = 13.5 * s;
        let question_h = q_title_h + q_sub_h;
        let q_top = (content_bottom - question_h).max(weekday_rect.bottom + 8.0 * s);
        let question_card = PillRect {
            left: left_col_left,
            top: q_top,
            right: left_col_right,
            bottom: content_bottom,
        };
        let question_title_rect = PillRect {
            left: question_card.left,
            top: question_card.top,
            right: question_card.right,
            bottom: question_card.top + q_title_h,
        };
        let question_shortcut_rect = PillRect {
            left: question_card.left,
            top: question_title_rect.bottom,
            right: question_card.right,
            bottom: question_card.bottom,
        };

        // ── Right Column: 2×2 Quick Control Grid ──
        let tile_gap = 7.0 * s;
        let tile_h = 40.0 * s;
        let tile_w = ((right_col_w - tile_gap) * 0.5).max(70.0 * s);
        let chev_w = (28.0 * s).min(tile_w * 0.30);

        let r1_top = content_top + 2.0 * s;
        let r1_bottom = r1_top + tile_h;
        let c1_left = right_col_left;
        let c1_right = c1_left + tile_w;
        let c2_left = c1_right + tile_gap;
        let c2_right = right_col_right;

        let wifi_tile_rect = PillRect {
            left: c1_left,
            top: r1_top,
            right: c1_right,
            bottom: r1_bottom,
        };
        let wifi_toggle_rect = PillRect {
            left: c1_left,
            top: r1_top,
            right: (c1_right - chev_w).max(c1_left + 16.0 * s),
            bottom: r1_bottom,
        };
        let wifi_chevron_rect = PillRect {
            left: wifi_toggle_rect.right,
            top: r1_top,
            right: c1_right,
            bottom: r1_bottom,
        };

        let bt_tile_rect = PillRect {
            left: c2_left,
            top: r1_top,
            right: c2_right,
            bottom: r1_bottom,
        };
        let bt_toggle_rect = PillRect {
            left: c2_left,
            top: r1_top,
            right: (c2_right - chev_w).max(c2_left + 16.0 * s),
            bottom: r1_bottom,
        };
        let bt_chevron_rect = PillRect {
            left: bt_toggle_rect.right,
            top: r1_top,
            right: c2_right,
            bottom: r1_bottom,
        };

        let r2_top = r1_bottom + tile_gap;
        let r2_bottom = r2_top + tile_h;
        let dnd_tile_rect = PillRect {
            left: c1_left,
            top: r2_top,
            right: c1_right,
            bottom: r2_bottom,
        };
        let power_tile_rect = PillRect {
            left: c2_left,
            top: r2_top,
            right: c2_right,
            bottom: r2_bottom,
        };

        // ── Right Column: 2 Sliders (Brightness & Volume + `>` Audio Output Switch) ──
        let slider_h = 24.0 * s;
        let slider_gap = 5.0 * s;
        let icon_w = 20.0 * s;
        let pct_w = 32.0 * s;
        let vol_chev_w = 22.0 * s;
        let track_h = 7.0 * s;
        let track_left = right_col_left + icon_w + 7.0 * s;
        let br_track_right = (right_col_right - pct_w - 6.0 * s).max(track_left + 40.0 * s);
        let vol_track_right =
            (right_col_right - vol_chev_w - 3.0 * s - pct_w - 5.0 * s).max(track_left + 40.0 * s);

        let br_top = r2_bottom + 9.0 * s;
        let br_bottom = br_top + slider_h;
        let br_cy = (br_top + br_bottom) * 0.5;
        let brightness_icon_rect = PillRect {
            left: right_col_left,
            top: br_top,
            right: right_col_left + icon_w,
            bottom: br_bottom,
        };
        let brightness_track_rect = PillRect {
            left: track_left,
            top: br_cy - track_h * 0.5,
            right: br_track_right,
            bottom: br_cy + track_h * 0.5,
        };
        let brightness_hit_rect = PillRect {
            left: track_left - 4.0 * s,
            top: br_top,
            right: br_track_right + 4.0 * s,
            bottom: br_bottom,
        };
        let brightness_pct_rect = PillRect {
            left: right_col_right - pct_w,
            top: br_top,
            right: right_col_right,
            bottom: br_bottom,
        };

        let vol_top = br_bottom + slider_gap;
        let vol_bottom = vol_top + slider_h;
        let vol_cy = (vol_top + vol_bottom) * 0.5;
        let volume_mute_rect = PillRect {
            left: right_col_left,
            top: vol_top,
            right: right_col_left + icon_w,
            bottom: vol_bottom,
        };
        let volume_track_rect = PillRect {
            left: track_left,
            top: vol_cy - track_h * 0.5,
            right: vol_track_right,
            bottom: vol_cy + track_h * 0.5,
        };
        let volume_hit_rect = PillRect {
            left: track_left - 4.0 * s,
            top: vol_top,
            right: vol_track_right + 4.0 * s,
            bottom: vol_bottom,
        };
        let volume_chevron_rect = PillRect {
            left: right_col_right - vol_chev_w,
            top: vol_top + 1.0 * s,
            right: right_col_right,
            bottom: vol_bottom - 1.0 * s,
        };
        let volume_pct_rect = PillRect {
            left: volume_chevron_rect.left - 3.0 * s - pct_w,
            top: vol_top,
            right: volume_chevron_rect.left - 3.0 * s,
            bottom: vol_bottom,
        };

        let settings_h = 21.0 * s;
        let settings_rect = PillRect {
            left: (right_col_right - 164.0 * s).max(right_col_left),
            top: (content_bottom - settings_h).max(vol_bottom + 3.0 * s),
            right: right_col_right,
            bottom: content_bottom,
        };

        Self {
            divider_x,
            divider_top,
            divider_bottom,
            mascot_rect,
            greeting_rect,
            nickname_rect,
            clock_rect,
            weekday_rect,
            day_month_rect,
            question_card,
            question_title_rect,
            question_shortcut_rect,
            wifi_tile_rect,
            wifi_toggle_rect,
            wifi_chevron_rect,
            bt_tile_rect,
            bt_toggle_rect,
            bt_chevron_rect,
            dnd_tile_rect,
            power_tile_rect,
            brightness_icon_rect,
            brightness_track_rect,
            brightness_hit_rect,
            brightness_pct_rect,
            volume_mute_rect,
            volume_track_rect,
            volume_hit_rect,
            volume_pct_rect,
            volume_chevron_rect,
            settings_rect,
        }
    }

    /// Maps a client X coordinate along the given slider track to `[0..=100]`.
    pub fn slider_percent_for_x(self, kind: HomeSliderKind, layout_x: f32) -> u8 {
        let track = match kind {
            HomeSliderKind::Brightness => self.brightness_track_rect,
            HomeSliderKind::Volume => self.volume_track_rect,
        };
        let w = track.width();
        if w <= 1.0 {
            return 0;
        }
        let ratio = safe_clamp_f32((layout_x - track.left) / w, 0.0, 1.0);
        (ratio * 100.0).round().clamp(0.0, 100.0) as u8
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<HomeCardHit> {
        if self.question_card.contains_px(x, y) {
            return Some(HomeCardHit::AskQuestion);
        }
        if self.wifi_chevron_rect.contains_px(x, y) {
            return Some(HomeCardHit::WifiChevron);
        }
        if self.wifi_toggle_rect.contains_px(x, y) {
            return Some(HomeCardHit::WifiToggle);
        }
        if self.bt_chevron_rect.contains_px(x, y) {
            return Some(HomeCardHit::BluetoothChevron);
        }
        if self.bt_toggle_rect.contains_px(x, y) {
            return Some(HomeCardHit::BluetoothToggle);
        }
        if self.dnd_tile_rect.contains_px(x, y) {
            return Some(HomeCardHit::DndToggle);
        }
        if self.power_tile_rect.contains_px(x, y) {
            return Some(HomeCardHit::PowerModeCycle);
        }
        if self.brightness_hit_rect.contains_px(x, y) || self.brightness_icon_rect.contains_px(x, y) {
            return Some(HomeCardHit::BrightnessSlider);
        }
        if self.volume_mute_rect.contains_px(x, y) {
            return Some(HomeCardHit::VolumeMuteToggle);
        }
        if self.volume_chevron_rect.contains_px(x, y) {
            return Some(HomeCardHit::VolumeChevron);
        }
        if self.volume_hit_rect.contains_px(x, y) {
            return Some(HomeCardHit::VolumeSlider);
        }
        if self.settings_rect.contains_px(x, y) {
            return Some(HomeCardHit::Settings);
        }
        None
    }
}

/// Geometry of a single Wi-Fi / Bluetooth / Audio Output list row inside [`HomeSubViewLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeSubViewRowRects {
    pub row_rect: PillRect,
    pub main_rect: PillRect,
    pub info_rect: Option<PillRect>,
    pub action_rect: Option<PillRect>,
    pub password_input_rect: Option<PillRect>,
    pub password_reveal_rect: Option<PillRect>,
    pub password_connect_rect: Option<PillRect>,
}

#[derive(Debug, Clone, Copy)]
pub enum HomeAudioRowKind {
    Outputs,
    Output(usize),
    NoOutputs,
    Mixer,
    Session(usize),
    NoSessions,
}

#[derive(Debug, Clone, Copy)]
pub struct HomeAudioRow {
    pub kind: HomeAudioRowKind,
    pub rect: PillRect,
}

impl HomeAudioRow {
    pub fn mixer_controls(self, scale: f32) -> (PillRect, PillRect, PillRect) {
        let mute = PillRect {
            left: self.rect.left + 4.0 * scale,
            right: self.rect.left + 28.0 * scale,
            top: self.rect.top + 2.0 * scale,
            bottom: self.rect.bottom - 2.0 * scale,
        };
        let slider_right = self.rect.right - 43.0 * scale;
        let slider = PillRect {
            left: (slider_right - HOME_MIXER_TRACK_WIDTH_DIP * scale)
                .max(mute.right + 10.0 * scale),
            right: slider_right,
            ..self.rect
        };
        let track = PillRect {
            top: slider.center().1 - 2.0 * scale,
            bottom: slider.center().1 + 2.0 * scale,
            ..slider
        };
        (mute, slider, track)
    }
}

/// Reusable physical-pixel layout for the Full-Home-Swap Wi-Fi & Bluetooth sub-views
/// (occupies the exact same outer Notch Home pill dimensions `HOME_SLIDE_WIDTH_DIP × HOME_SLIDE_HEIGHT_DIP`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeSubViewLayout {
    pub back_rect: PillRect,
    pub title_rect: PillRect,
    pub refresh_rect: PillRect,
    pub mixer_toggle_rect: PillRect,
    pub toggle_rect: PillRect,
    pub header_divider_y: f32,
    pub body_rect: PillRect,
    pub footer_divider_y: f32,
    pub footer_link_rect: PillRect,
    pub row_height: f32,
    pub row_gap: f32,
    pub wifi_expand_extra_h: f32,
    pub scale: f32,
}

impl HomeSubViewLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let pad_x = 18.0 * s;
        let pad_bottom = 10.0 * s;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s + 4.0 * s;
        let content_bottom = (pill.bottom - pad_bottom).max(content_top + 120.0 * s);
        let content_left = pill.left + pad_x;
        let content_right = (pill.right - pad_x).max(content_left + 200.0 * s);

        // Header (1 row): `‹` back + Title on left, Refresh + On/Off toggle switch on right.
        let header_h = 28.0 * s;
        let header_cy = content_top + header_h * 0.5;
        let back_size = 24.0 * s;
        let back_rect = PillRect {
            left: content_left,
            top: header_cy - back_size * 0.5,
            right: content_left + back_size,
            bottom: header_cy + back_size * 0.5,
        };
        let toggle_w = 36.0 * s;
        let toggle_h = 20.0 * s;
        let header_right = content_right - HOME_LIST_SCROLLBAR_GUTTER_DIP * s;
        let toggle_rect = PillRect {
            left: header_right - toggle_w,
            top: header_cy - toggle_h * 0.5,
            right: header_right,
            bottom: header_cy + toggle_h * 0.5,
        };
        let refresh_size = 22.0 * s;
        let refresh_rect = PillRect {
            left: (toggle_rect.left - 8.0 * s - refresh_size).max(back_rect.right + 20.0 * s),
            top: header_cy - refresh_size * 0.5,
            right: (toggle_rect.left - 8.0 * s).max(back_rect.right + 20.0 * s),
            bottom: header_cy + refresh_size * 0.5,
        };
        let mixer_toggle_rect = PillRect {
            left: (refresh_rect.left - 8.0 * s - refresh_size).max(back_rect.right + 20.0 * s),
            right: (refresh_rect.left - 8.0 * s).max(back_rect.right + 20.0 * s),
            ..refresh_rect
        };
        let title_rect = PillRect {
            left: back_rect.right + 8.0 * s,
            top: content_top,
            right: (mixer_toggle_rect.left - 8.0 * s).max(back_rect.right + 24.0 * s),
            bottom: content_top + header_h,
        };
        let header_divider_y = (content_top + header_h + 4.0 * s).round();

        // Footer (1 thin row): `Open Network Settings ›` or `Open Bluetooth Settings ›`.
        let footer_h = 22.0 * s;
        let footer_link_rect = PillRect {
            left: content_left,
            top: content_bottom - footer_h,
            right: content_right,
            bottom: content_bottom,
        };
        let footer_divider_y = (footer_link_rect.top - 3.0 * s).round();

        // Scrollable Body between header divider and footer divider.
        let body_top = header_divider_y + 4.0 * s;
        let body_bottom = (footer_divider_y - 4.0 * s).max(body_top + 40.0 * s);
        let body_rect = PillRect {
            left: content_left,
            top: body_top,
            right: content_right,
            bottom: body_bottom,
        };

        Self {
            back_rect,
            title_rect,
            refresh_rect,
            mixer_toggle_rect,
            toggle_rect,
            header_divider_y,
            body_rect,
            footer_divider_y,
            footer_link_rect,
            row_height: 34.0 * s,
            row_gap: 4.0 * s,
            wifi_expand_extra_h: 38.0 * s,
            scale: s,
        }
    }

    /// Computes exact physical rects for every visible row and the total content height (`max_scroll_px`).
    pub fn compute_rows(&self, state: &NotchState) -> (Vec<HomeSubViewRowRects>, f32) {
        self.compute_rows_for(state, state.home_subview)
    }

    /// Computes exact physical rects for a specific [`HomeSubView`] (also used during slide+fade
    /// transitions to render the outgoing sub-view cleanly).
    pub fn compute_rows_for(
        &self,
        state: &NotchState,
        subview: HomeSubView,
    ) -> (Vec<HomeSubViewRowRects>, f32) {
        let s = self.scale;
        let list_right = self.body_rect.right - HOME_LIST_SCROLLBAR_GUTTER_DIP * s; // room for subtle scrollbar
        let mut rows = Vec::new();
        let mut y = self.body_rect.top - state.home_subview_scroll_px.max(0.0);
        let mut total_h = 0.0_f32;

        match subview {
            HomeSubView::Wifi if state.qc.wifi_radio_on => {
                for (idx, net) in state.qc.wifi_networks.iter().enumerate() {
                    if idx > 0 {
                        y += self.row_gap;
                        total_h += self.row_gap;
                    }
                    let expanded = !net.connected
                        && state
                            .wifi_expanded_ssid
                            .as_deref()
                            .is_some_and(|es| es == net.ssid);
                    let row_y = y + state.home_row_offset(subview, idx) * s;
                    let row_h = if expanded {
                        self.row_height + self.wifi_expand_extra_h
                    } else {
                        self.row_height
                    };
                    let row_rect = PillRect {
                        left: self.body_rect.left,
                        top: row_y,
                        right: list_right,
                        bottom: row_y + row_h,
                    };
                    let main_rect = PillRect {
                        left: row_rect.left,
                        top: row_y,
                        right: row_rect.right,
                        bottom: row_y + self.row_height,
                    };
                    let cy = row_y + self.row_height * 0.5;
                    let info_size = 20.0 * s;
                    let info_rect = Some(PillRect {
                        left: row_rect.right - 6.0 * s - info_size,
                        top: cy - info_size * 0.5,
                        right: row_rect.right - 6.0 * s,
                        bottom: cy + info_size * 0.5,
                    });
                    let action_rect = if net.connected {
                        let btn_w = 68.0 * s;
                        let btn_h = 22.0 * s;
                        let right = info_rect.map(|r| r.left - 5.0 * s).unwrap_or(row_rect.right - 8.0 * s);
                        Some(PillRect {
                            left: (right - btn_w).max(row_rect.left + 80.0 * s),
                            top: cy - btn_h * 0.5,
                            right,
                            bottom: cy + btn_h * 0.5,
                        })
                    } else {
                        None
                    };
                    let (password_input_rect, password_reveal_rect, password_connect_rect) =
                        if expanded {
                            let exp_top = row_y + self.row_height + 2.0 * s;
                            let exp_h = 28.0 * s;
                            let connect_w = 70.0 * s;
                            let connect_rect = PillRect {
                                left: (row_rect.right - 8.0 * s - connect_w)
                                    .max(row_rect.left + 120.0 * s),
                                top: exp_top,
                                right: row_rect.right - 8.0 * s,
                                bottom: exp_top + exp_h,
                            };
                            let input_right = (connect_rect.left - 6.0 * s).max(row_rect.left + 60.0 * s);
                            let reveal_w = 24.0 * s;
                            let input_rect = PillRect {
                                left: row_rect.left + 10.0 * s,
                                top: exp_top,
                                right: input_right,
                                bottom: exp_top + exp_h,
                            };
                            let reveal_rect = PillRect {
                                left: (input_rect.right - reveal_w - 2.0 * s).max(input_rect.left),
                                top: exp_top,
                                right: input_rect.right - 2.0 * s,
                                bottom: exp_top + exp_h,
                            };
                            (Some(input_rect), Some(reveal_rect), Some(connect_rect))
                        } else {
                            (None, None, None)
                        };
                    rows.push(HomeSubViewRowRects {
                        row_rect,
                        main_rect,
                        info_rect,
                        action_rect,
                        password_input_rect,
                        password_reveal_rect,
                        password_connect_rect,
                    });
                    y += row_h;
                    total_h += row_h;
                }
            }
            HomeSubView::Bluetooth if state.qc.bt_radio_on => {
                for idx in 0..state.qc.bt_devices.len() {
                    if idx > 0 {
                        y += self.row_gap;
                        total_h += self.row_gap;
                    }
                    let row_y = y + state.home_row_offset(subview, idx) * s;
                    let row_rect = PillRect {
                        left: self.body_rect.left,
                        top: row_y,
                        right: list_right,
                        bottom: row_y + self.row_height,
                    };
                    rows.push(HomeSubViewRowRects {
                        row_rect,
                        main_rect: row_rect,
                        info_rect: None,
                        action_rect: None,
                        password_input_rect: None,
                        password_reveal_rect: None,
                        password_connect_rect: None,
                    });
                    y += self.row_height;
                    total_h += self.row_height;
                }
            }
            _ => {}
        }

        let max_scroll = (total_h - self.body_rect.height()).max(0.0);
        (rows, max_scroll)
    }

    pub fn audio_columns(&self, state: &NotchState) -> (PillRect, Option<PillRect>) {
        let progress = state.home_mixer_progress();
        let gap = 12.0 * self.scale;
        let body = self.body_rect;
        let mixer_width =
            (HOME_MIXER_PANEL_WIDTH_DIP * self.scale).min((body.width() - gap) * 0.50) * progress;
        let mixer = PillRect {
            left: body.right - mixer_width,
            ..body
        };
        let outputs = PillRect {
            right: mixer.left - gap * progress,
            ..body
        };
        (
            outputs,
            (mixer.width() >= 150.0 * self.scale).then_some(mixer),
        )
    }

    pub fn audio_rows(&self, state: &NotchState, mixer: bool) -> (Vec<HomeAudioRow>, f32) {
        let (outputs, mixer_body) = self.audio_columns(state);
        let (body, scroll, heading, empty, count, make_row): (
            _,
            _,
            _,
            _,
            _,
            fn(usize) -> HomeAudioRowKind,
        ) = if mixer {
            let Some(body) = mixer_body else {
                return (Vec::new(), 0.0);
            };
            (
                body,
                state.home_mixer_scroll_px,
                HomeAudioRowKind::Mixer,
                HomeAudioRowKind::NoSessions,
                state.qc.audio_sessions.len(),
                HomeAudioRowKind::Session,
            )
        } else {
            (
                outputs,
                state.home_subview_scroll_px,
                HomeAudioRowKind::Outputs,
                HomeAudioRowKind::NoOutputs,
                state.qc.audio_devices.len(),
                HomeAudioRowKind::Output,
            )
        };

        let heading_height = if mixer { 18.0 * self.scale } else { 22.0 * self.scale };
        let row_height = if mixer {
            24.0 * self.scale
        } else {
            self.row_height
        };
        let row_gap = if mixer { 2.0 * self.scale } else { self.row_gap };
        let stride = row_height + row_gap;
        let content_height = heading_height + row_gap + count.max(1) as f32 * stride;
        let max_scroll = (content_height - body.height()).max(0.0);
        let top = body.top - scroll.clamp(0.0, max_scroll);
        let rect = |y, height| PillRect {
            top: y,
            bottom: y + height,
            right: body.right - HOME_LIST_SCROLLBAR_GUTTER_DIP * self.scale,
            ..body
        };
        let mut rows = vec![HomeAudioRow {
            kind: heading,
            rect: rect(top, heading_height),
        }];
        for idx in 0..count.max(1) {
            let offset = if mixer || count == 0 {
                0.0
            } else {
                state.home_row_offset(HomeSubView::AudioOutput, idx) * self.scale
            };
            rows.push(HomeAudioRow {
                kind: if count == 0 { empty } else { make_row(idx) },
                rect: rect(
                    top + heading_height + row_gap + idx as f32 * stride + offset,
                    row_height,
                ),
            });
        }
        (rows, max_scroll)
    }

    fn home_row_positions(&self, state: &NotchState) -> (Vec<f32>, f32) {
        if state.home_subview == HomeSubView::AudioOutput {
            let (rows, max) = self.audio_rows(state, false);
            return (
                rows.into_iter()
                    .filter_map(|row| {
                        matches!(row.kind, HomeAudioRowKind::Output(_)).then_some(row.rect.top)
                    })
                    .collect(),
                max,
            );
        }
        let (rows, max) = self.compute_rows(state);
        (rows.iter().map(|row| row.row_rect.top).collect(), max)
    }

    /// Computes exact rects for the floating Wi-Fi network info/context menu (`Forget` & `Properties`).
    pub fn wifi_context_menu_rects(&self, menu: &WifiContextMenuState) -> WifiContextMenuRects {
        let s = self.scale;
        let menu_w = 186.0 * s;
        let pad = 7.0 * s;
        let header_h = 16.0 * s;
        let detail_h = 13.0 * s;
        let btn_h = 24.0 * s;
        let can_forget = menu.has_profile || menu.connected;
        let actions_h = if can_forget { btn_h * 2.0 + 3.0 * s } else { btn_h };
        let menu_h = pad + header_h + detail_h + 6.0 * s + actions_h + pad;

        let right = self.body_rect.right - 8.0 * s;
        let left = (right - menu_w).max(self.body_rect.left + 8.0 * s);
        let min_top = self.body_rect.top + 2.0 * s;
        let max_top = (self.body_rect.bottom - menu_h - 2.0 * s).max(min_top);
        let top = (menu.anchor_y - menu_h * 0.35).clamp(min_top, max_top);

        let menu_rect = PillRect {
            left,
            top,
            right,
            bottom: top + menu_h,
        };
        let header_rect = PillRect {
            left: left + pad,
            top: top + pad,
            right: right - pad,
            bottom: top + pad + header_h,
        };
        let detail_rect = PillRect {
            left: left + pad,
            top: header_rect.bottom,
            right: right - pad,
            bottom: header_rect.bottom + detail_h,
        };
        let mut ay = detail_rect.bottom + 6.0 * s;
        let forget_rect = if can_forget {
            let rc = PillRect {
                left: left + pad,
                top: ay,
                right: right - pad,
                bottom: ay + btn_h,
            };
            ay += btn_h + 3.0 * s;
            Some(rc)
        } else {
            None
        };
        let properties_rect = PillRect {
            left: left + pad,
            top: ay,
            right: right - pad,
            bottom: ay + btn_h,
        };

        WifiContextMenuRects {
            menu_rect,
            header_rect,
            detail_rect,
            forget_rect,
            properties_rect,
        }
    }

    pub fn hit_test(&self, state: &NotchState, x: i32, y: i32) -> Option<HomeCardHit> {
        if state.home_subview == HomeSubView::Wifi {
            if let Some(ref menu) = state.wifi_context_menu {
                let m = self.wifi_context_menu_rects(menu);
                if m.forget_rect.is_some_and(|rc| rc.contains_px(x, y)) {
                    return Some(HomeCardHit::WifiContextForget);
                }
                if m.properties_rect.contains_px(x, y) {
                    return Some(HomeCardHit::WifiContextProperties);
                }
                if m.menu_rect.contains_px(x, y) {
                    return None;
                }
            }
        }
        if self.back_rect.contains_px(x, y) {
            return Some(HomeCardHit::SubViewBack);
        }
        let is_audio = state.home_subview == HomeSubView::AudioOutput;
        if is_audio && self.mixer_toggle_rect.contains_px(x, y) {
            return Some(HomeCardHit::AudioMixerToggle);
        }
        if self.toggle_rect.contains_px(x, y) {
            return Some(HomeCardHit::SubViewToggle);
        }
        if self.refresh_rect.contains_px(x, y) {
            return Some(HomeCardHit::SubViewRefresh);
        }
        if self.footer_link_rect.contains_px(x, y) {
            return Some(HomeCardHit::SubViewFooterSettings);
        }
        if !self.body_rect.contains_px(x, y) {
            return None;
        }
        if is_audio {
            let (outputs, mixer) = self.audio_columns(state);
            let in_mixer = state.home_mixer_open && mixer.is_some_and(|r| r.contains_px(x, y));
            if !in_mixer && !outputs.contains_px(x, y) {
                return None;
            }
            let (rows, _) = self.audio_rows(state, in_mixer);
            let items = &rows[1..];
            let view = if in_mixer {
                HomeSubView::Root
            } else {
                state.home_subview
            };
            let row = state
                .home_row_paint_order(view, items.len())
                .rev()
                .map(|idx| items[idx])
                .find(|row| row.rect.contains_px(x, y))?;
            return match row.kind {
                HomeAudioRowKind::Output(idx) => Some(HomeCardHit::AudioOutputRow(idx)),
                HomeAudioRowKind::Session(idx) => {
                    let (mute, slider, _) = row.mixer_controls(self.scale);
                    if mute.contains_px(x, y) {
                        Some(HomeCardHit::AudioAppMute(idx))
                    } else if slider.contains_px(x, y) {
                        Some(HomeCardHit::AudioAppVolume(idx))
                    } else {
                        None
                    }
                }
                _ => None,
            };
        }
        let (rows, _) = self.compute_rows(state);
        for idx in state
            .home_row_paint_order(state.home_subview, rows.len())
            .rev()
        {
            let r = &rows[idx];
            if !r.row_rect.contains_px(x, y) {
                continue;
            }
            match state.home_subview {
                HomeSubView::Wifi => {
                    if r.password_connect_rect
                        .is_some_and(|rc| rc.contains_px(x, y))
                    {
                        return Some(HomeCardHit::WifiPasswordConnect);
                    }
                    if r.password_reveal_rect
                        .is_some_and(|rc| rc.contains_px(x, y))
                    {
                        return Some(HomeCardHit::WifiPasswordReveal);
                    }
                    if r.password_input_rect.is_some_and(|rc| rc.contains_px(x, y)) {
                        return Some(HomeCardHit::WifiPasswordInput);
                    }
                    if r.info_rect.is_some_and(|rc| rc.contains_px(x, y)) {
                        return Some(HomeCardHit::WifiInfo(idx));
                    }
                    if r.action_rect.is_some_and(|rc| rc.contains_px(x, y)) {
                        return Some(HomeCardHit::WifiDisconnect(idx));
                    }
                    if r.main_rect.contains_px(x, y) {
                        return Some(HomeCardHit::WifiRow(idx));
                    }
                }
                HomeSubView::Bluetooth => {
                    return Some(HomeCardHit::BluetoothRow(idx));
                }
                HomeSubView::Root | HomeSubView::AudioOutput => {}
            }
        }
        None
    }

    /// Hit-tests which Wi-Fi row index `(idx, row_center_y)` contains `(x, y)` (for right-click menu).
    pub fn hit_test_wifi_row_index(&self, state: &NotchState, x: i32, y: i32) -> Option<(usize, f32)> {
        if state.home_subview != HomeSubView::Wifi || !self.body_rect.contains_px(x, y) {
            return None;
        }
        let (rows, _) = self.compute_rows(state);
        for idx in state.home_row_paint_order(state.home_subview, rows.len()).rev() {
            let r = &rows[idx];
            if r.row_rect.contains_px(x, y) {
                return Some((idx, r.main_rect.center().1));
            }
        }
        None
    }
}

/// Interactive hit-test targets inside the Screen Time slide header (`Today · Week`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenTimeHit {
    RangeToday,
    RangeWeek,
    ToggleSysMon,
}

/// Physical-pixel layout for the Activity Monitor (Screen Time + expandable left System Monitor) slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenTimePaneLayout {
    pub sysmon_panel_rect: PillRect,
    pub sysmon_divider_x: f32,
    pub sysmon_btn_rect: PillRect,
    pub clock_icon_center: (f32, f32),
    pub title_rect: PillRect,
    pub today_rect: PillRect,
    pub dot_rect: PillRect,
    pub week_rect: PillRect,
    pub left_col_rect: PillRect,
    pub right_col_rect: PillRect,
    pub icon_col_width: f32,
    pub row_rects: [PillRect; 5],
}

impl ScreenTimePaneLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let sm_t = safe_clamp_f32(state.sysmon_progress, 0.0, 1.0);
        let pad_x = 34.0 * s;
        let left = pill.left + pad_x;
        let outer_right = (pill.right - pad_x).max(left + 160.0 * s);
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;

        let header_top = content_top + 2.0 * s;
        let header_h = 22.0 * s;
        let header_bottom = header_top + header_h;
        let header_cy = (header_top + header_bottom) * 0.5;
        let body_top = header_bottom + 6.0 * s;
        let body_bottom = (pill.bottom - 12.0 * s).max(body_top + 60.0 * s);

        // Expandable right System Monitor column (`0 -> 200 DIP` + `18 DIP` divider gap),
        // matching the extended left Activity column (`200 DIP`) so the center TOTAL donut sits
        // at the exact horizontal center of the Notch (`pill.center_x`).
        let sysmon_w = 200.0 * s * sm_t;
        let sysmon_gap = 18.0 * s * sm_t;
        let right = (outer_right - sysmon_w - sysmon_gap).max(left + 120.0 * s);
        let sysmon_divider_x = right + 9.0 * s * sm_t;
        let sysmon_panel_rect = PillRect {
            left: (right + sysmon_gap).min(outer_right),
            top: header_top,
            right: outer_right,
            bottom: body_bottom,
        };

        let clock_icon_center = (left, header_cy);

        let btn_size = 22.0 * s;
        let sysmon_btn_rect = PillRect {
            left: (right - btn_size).max(left),
            top: header_cy - btn_size * 0.5,
            right,
            bottom: header_cy + btn_size * 0.5,
        };

        let week_rect = PillRect {
            left: right,
            top: header_top,
            right,
            bottom: header_bottom,
        };
        let dot_rect = week_rect;
        let today_rect = week_rect;
        let title_rect = PillRect {
            left,
            top: header_top,
            right: (sysmon_btn_rect.left - 8.0 * s).max(left + 60.0 * s),
            bottom: header_bottom,
        };

        // Shortened left Activity list (`46%` in normal mode, `200 DIP` in extended mode) so the
        // app bars stay compact and the TOTAL donut chart centers symmetrically at `notch_center_x`.
        let body_w = (right - left).max(120.0 * s);
        let col_gap = (16.0 + 2.0 * sm_t) * s;
        let normal_left_w = ((body_w - col_gap) * 0.46).max(80.0 * s);
        let ext_left_w = (200.0 * s).min((body_w - col_gap) * 0.46);
        let left_w = (normal_left_w + (ext_left_w - normal_left_w) * sm_t).max(80.0 * s);
        let left_col_rect = PillRect {
            left,
            top: body_top,
            right: left + left_w,
            bottom: body_bottom,
        };
        let right_col_rect = PillRect {
            left: (left_col_rect.right + col_gap).min(right),
            top: body_top,
            right,
            bottom: body_bottom,
        };

        // Weighted row heights giving larger icons extra breathing room while fitting cleanly in `body_h`.
        let weights: [f32; 5] = [44.0, 39.0, 35.0, 32.0, 29.0];
        let weight_sum: f32 = weights.iter().sum();
        let row_gap = 4.5 * s;
        let avail_h = (left_col_rect.height() - row_gap * 4.0).max(50.0 * s);
        let empty = PillRect {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let mut row_rects = [empty; 5];
        let mut cur_y = left_col_rect.top;
        for i in 0..5 {
            let h = avail_h * (weights[i] / weight_sum);
            row_rects[i] = PillRect {
                left: left_col_rect.left,
                top: cur_y,
                right: left_col_rect.right,
                bottom: cur_y + h,
            };
            cur_y += h + row_gap;
        }

        Self {
            sysmon_panel_rect,
            sysmon_divider_x,
            sysmon_btn_rect,
            clock_icon_center,
            title_rect,
            today_rect,
            dot_rect,
            week_rect,
            left_col_rect,
            right_col_rect,
            icon_col_width: 36.0 * s,
            row_rects,
        }
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<ScreenTimeHit> {
        if self.sysmon_btn_rect.contains_px(x, y) {
            return Some(ScreenTimeHit::ToggleSysMon);
        }
        None
    }
}

/// Interactive carousel navigation targets (`‹`, `›`, and the top-center tab icons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideNavHit {
    Prev,
    Next,
    Dot(NotchSlide),
}

/// Physical-pixel layout for the expanded notch's top-center segmented-pill tab switcher
/// flanked by `<` and `>` arrow buttons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideNavLayout {
    pub prev_rect: PillRect,
    pub next_rect: PillRect,
    /// Outer translucent capsule enclosing the 7 in-Notch slide tabs.
    pub capsule_rect: PillRect,
    /// Hit rects for the 7 carousel slide icons, ordered by `NotchSlide::PILL_SLIDES`.
    pub icon_rects: [PillRect; NotchSlide::PILL_COUNT],
}

impl SlideNavLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let strip_top = pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * s;
        let strip_bottom = strip_top + TOP_STATUS_STRIP_HEIGHT_DIP * s;
        let strip_cy = (strip_top + strip_bottom) * 0.5;
        let cx = pill.left + pill.width() * 0.5;

        // Compact segmented-pill capsule: 27 DIP tall, 2.5 DIP inner padding, 7 items × (26.5 × 22 DIP), 1.5 DIP gap.
        // Total capsule width = 199.5 DIP; with flanking `<` / `>` arrows (22 DIP + 3.5 DIP gap each) = 250.5 DIP.
        let capsule_h = 27.0 * s;
        let capsule_pad = 2.5 * s;
        let icon_hit_w = 26.5 * s;
        let icon_hit_h = 22.0 * s;
        let icon_gap = 1.5 * s;

        let slides_w = icon_hit_w * NotchSlide::PILL_COUNT as f32
            + icon_gap * (NotchSlide::PILL_COUNT as f32 - 1.0);
        let capsule_w = slides_w + capsule_pad * 2.0;

        let capsule_left = cx - capsule_w * 0.5;
        let capsule_top = strip_cy - capsule_h * 0.5;
        let capsule_rect = PillRect {
            left: capsule_left,
            top: capsule_top,
            right: capsule_left + capsule_w,
            bottom: capsule_top + capsule_h,
        };

        let icons_start_x = capsule_left + capsule_pad;
        let icon_hit_top = strip_cy - icon_hit_h * 0.5;
        let icon_hit_bottom = icon_hit_top + icon_hit_h;

        let empty = PillRect {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let mut icon_rects = [empty; NotchSlide::PILL_COUNT];
        for (i, rect) in icon_rects.iter_mut().enumerate() {
            let x0 = icons_start_x + i as f32 * (icon_hit_w + icon_gap);
            *rect = PillRect {
                left: x0,
                top: icon_hit_top,
                right: x0 + icon_hit_w,
                bottom: icon_hit_bottom,
            };
        }

        // `<` and `>` buttons flanking outside the capsule (22×22 DIP hitbox each).
        let arrow_size = 22.0 * s;
        let arrow_gap = 3.5 * s;
        let prev_rect = PillRect {
            left: capsule_rect.left - arrow_gap - arrow_size,
            top: strip_cy - arrow_size * 0.5,
            right: capsule_rect.left - arrow_gap,
            bottom: strip_cy + arrow_size * 0.5,
        };
        let next_rect = PillRect {
            left: capsule_rect.right + arrow_gap,
            top: strip_cy - arrow_size * 0.5,
            right: capsule_rect.right + arrow_gap + arrow_size,
            bottom: strip_cy + arrow_size * 0.5,
        };

        Self {
            prev_rect,
            next_rect,
            capsule_rect,
            icon_rects,
        }
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<SlideNavHit> {
        if self.prev_rect.contains_px(x, y) {
            return Some(SlideNavHit::Prev);
        }
        if self.next_rect.contains_px(x, y) {
            return Some(SlideNavHit::Next);
        }
        for (i, rect) in self.icon_rects.iter().enumerate() {
            if rect.contains_px(x, y) {
                return Some(SlideNavHit::Dot(NotchSlide::PILL_SLIDES[i]));
            }
        }
        None
    }
}

/// Hit rectangle for the compact back chevron (`‹`) shown on the left of the Spotlight search bar
/// when Spotlight was opened from inside an expanded Notch tab.
pub fn spotlight_back_btn_rect(pill: PillRect, dpi_scale: f32) -> PillRect {
    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let input_h = SPOTLIGHT_INPUT_HEIGHT_DIP * s;
    let cy = pill.top + input_h * 0.5;
    let size = 24.0 * s;
    let left = pill.left + 10.0 * s;
    PillRect {
        left,
        top: cy - size * 0.5,
        right: left + size,
        bottom: cy + size * 0.5,
    }
}

/// Hit rectangle for the close (`×`) button on the right of the Spotlight search bar,
/// matching the visual geometry and placement of Ask Gemini's close button.
pub fn spotlight_close_btn_rect(pill: PillRect, dpi_scale: f32) -> PillRect {
    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let input_h = SPOTLIGHT_INPUT_HEIGHT_DIP * s;
    let cy = pill.top + input_h * 0.5;
    let size = 24.0 * s;
    let right = (pill.right - 14.0 * s).max(pill.left + size);
    PillRect {
        left: right - size,
        top: cy - size * 0.5,
        right,
        bottom: cy + size * 0.5,
    }
}

/// Hit rectangle for the compact Home icon button placed in the top-left
/// expanded notch header, immediately to the right of the date & weekday stack
/// (exact horizontal mirror of `gemini_corner_btn_rect_for_blend`).
pub fn home_corner_btn_rect(pill: PillRect, dpi_scale: f32) -> PillRect {
    home_corner_btn_rect_for_blend(pill, 0.0, dpi_scale)
}

/// Interpolated Home icon button rect: smoothly glides between edge-hugging `NotchSlide::Home`
/// placement (`home_blend = 1.0`) and non-Home placement (`home_blend = 0.0`) relative to the
/// live per-frame `pill` width.
pub fn home_corner_btn_rect_for_blend(
    pill: PillRect,
    home_blend: f32,
    dpi_scale: f32,
) -> PillRect {
    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let b = safe_clamp_f32(home_blend, 0.0, 1.0);
    let strip_top = pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * s;
    let strip_bottom = strip_top + TOP_STATUS_STRIP_HEIGHT_DIP * s;
    let strip_cy = (strip_top + strip_bottom) * 0.5;
    let size = 20.0 * s;
    let left_inset = 84.0 + (16.0 - 84.0) * b;
    let left = (pill.left + left_inset * s).min(pill.right - size);
    let top = strip_cy - size * 0.5;
    PillRect {
        left,
        top,
        right: left + size,
        bottom: top + size,
    }
}

/// Slide-aware Home icon button rect: on `NotchSlide::Home` (where date & weekday are hidden
/// and the panel is narrower), hugs the left edge cleanly as an exact mirror of
/// `gemini_corner_btn_rect_for_slide`.
pub fn home_corner_btn_rect_for_slide(
    pill: PillRect,
    slide: NotchSlide,
    dpi_scale: f32,
) -> PillRect {
    home_corner_btn_rect_for_blend(
        pill,
        if slide == NotchSlide::Home { 1.0 } else { 0.0 },
        dpi_scale,
    )
}

/// Interpolated Settings (Gear) icon button rect, always anchored immediately to the right
/// of `home_corner_btn_rect_for_blend` relative to the live per-frame `pill` width
/// (`[Home] [Settings]`).
pub fn settings_corner_btn_rect_for_blend(
    pill: PillRect,
    home_blend: f32,
    dpi_scale: f32,
) -> PillRect {
    let home = home_corner_btn_rect_for_blend(pill, home_blend, dpi_scale);
    let shift = home.width() * 1.2;
    PillRect {
        left: home.left + shift,
        right: home.right + shift,
        ..home
    }
}

/// Settings sits immediately to the right of Home in the expanded header (`[Home] [Settings]`).
pub fn settings_corner_btn_rect_for_slide(
    pill: PillRect,
    slide: NotchSlide,
    dpi_scale: f32,
) -> PillRect {
    settings_corner_btn_rect_for_blend(
        pill,
        if slide == NotchSlide::Home { 1.0 } else { 0.0 },
        dpi_scale,
    )
}

/// Interpolated Gemini / AI Bar icon button rect, smoothly gliding between `NotchSlide::Home`
/// (`home_blend = 1.0`) and non-Home (`home_blend = 0.0`) relative to the live per-frame `pill`
/// (exact horizontal mirror of `home_corner_btn_rect_for_blend`).
pub fn gemini_corner_btn_rect_for_blend(
    pill: PillRect,
    home_blend: f32,
    dpi_scale: f32,
) -> PillRect {
    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let b = safe_clamp_f32(home_blend, 0.0, 1.0);
    let strip_top = pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * s;
    let strip_bottom = strip_top + TOP_STATUS_STRIP_HEIGHT_DIP * s;
    let strip_cy = (strip_top + strip_bottom) * 0.5;
    let size = 20.0 * s;
    let right_inset = 84.0 + (16.0 - 84.0) * b;
    let right = (pill.right - right_inset * s).max(pill.left + size);
    let top = strip_cy - size * 0.5;
    PillRect {
        left: right - size,
        top,
        right,
        bottom: top + size,
    }
}

/// Slide-aware Gemini / AI Bar icon button rect (exact horizontal mirror of
/// `home_corner_btn_rect_for_slide`).
pub fn gemini_corner_btn_rect_for_slide(
    pill: PillRect,
    slide: NotchSlide,
    dpi_scale: f32,
) -> PillRect {
    gemini_corner_btn_rect_for_blend(
        pill,
        if slide == NotchSlide::Home { 1.0 } else { 0.0 },
        dpi_scale,
    )
}

/// Hit rectangle for the compact Search (Spotlight) icon button placed in the top-right
/// expanded notch header, immediately to the left of `gemini_corner_btn_rect_for_blend`.
pub fn spotlight_corner_btn_rect(pill: PillRect, dpi_scale: f32) -> PillRect {
    spotlight_corner_btn_rect_for_blend(pill, 0.0, dpi_scale)
}

/// Interpolated Search (Spotlight) icon button rect, always anchored immediately to the left
/// of `gemini_corner_btn_rect_for_blend` relative to the live per-frame `pill` width
/// (`[Search] [Gemini]`).
pub fn spotlight_corner_btn_rect_for_blend(
    pill: PillRect,
    home_blend: f32,
    dpi_scale: f32,
) -> PillRect {
    let gemini = gemini_corner_btn_rect_for_blend(pill, home_blend, dpi_scale);
    let shift = gemini.width() * 1.2;
    PillRect {
        left: gemini.left - shift,
        right: gemini.right - shift,
        ..gemini
    }
}

/// Slide-aware Search (Spotlight) icon button rect: sits immediately to the left of Gemini
/// (`[Search] [Gemini]`) as an exact horizontal mirror of `settings_corner_btn_rect_for_slide`.
pub fn spotlight_corner_btn_rect_for_slide(
    pill: PillRect,
    slide: NotchSlide,
    dpi_scale: f32,
) -> PillRect {
    spotlight_corner_btn_rect_for_blend(
        pill,
        if slide == NotchSlide::Home { 1.0 } else { 0.0 },
        dpi_scale,
    )
}

/// Physical-pixel layout for the floating Spotlight-style `NotchMode::AskGemini` panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AskGeminiLayout {
    pub input_bar_rect: PillRect,
    pub back_btn_rect: PillRect,
    pub sparkle_center: (f32, f32),
    pub input_text_rect: PillRect,
    pub hotkey_badge_rect: PillRect,
    pub show_hotkey_badge: bool,
    pub close_btn_rect: PillRect,
    pub divider_y: f32,
    pub chat_viewport_rect: PillRect,
    pub footer_rect: PillRect,
}

impl AskGeminiLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let extra_lines = state.chat.input_line_estimate().saturating_sub(1) as f32;
        let input_h =
            (ASK_GEMINI_INPUT_BASE_H_DIP + extra_lines * ASK_GEMINI_INPUT_LINE_EXTRA_H_DIP) * s;
        let footer_h = ASK_GEMINI_FOOTER_H_DIP * s;

        let input_bottom = (pill.top + input_h).min(pill.bottom);
        let input_bar_rect = PillRect {
            left: pill.left,
            top: pill.top,
            right: pill.right,
            bottom: input_bottom,
        };

        let first_line_cy = pill.top + (ASK_GEMINI_INPUT_BASE_H_DIP * 0.5) * s;
        let back_d = 22.0 * s;
        let back_btn_rect = PillRect {
            left: pill.left + 10.0 * s,
            top: first_line_cy - back_d * 0.5,
            right: pill.left + 10.0 * s + back_d,
            bottom: first_line_cy + back_d * 0.5,
        };
        let sparkle_center = (pill.left + 44.0 * s, first_line_cy);

        let close_d = 24.0 * s;
        let close_right = (pill.right - 14.0 * s).max(pill.left + close_d);
        let close_btn_rect = PillRect {
            left: close_right - close_d,
            top: first_line_cy - close_d * 0.5,
            right: close_right,
            bottom: first_line_cy + close_d * 0.5,
        };

        let show_hotkey_badge = state.chat.input_char_count() <= 30
            && !state.chat.input_text.contains('\n')
            && pill.width() >= 360.0 * s;
        let badge_w = 108.0 * s;
        let badge_h = 20.0 * s;
        let badge_right = (close_btn_rect.left - 8.0 * s).max(pill.left + 72.0 * s);
        let hotkey_badge_rect = PillRect {
            left: (badge_right - badge_w).max(pill.left + 64.0 * s),
            top: first_line_cy - badge_h * 0.5,
            right: badge_right,
            bottom: first_line_cy + badge_h * 0.5,
        };

        let text_left = pill.left + 62.0 * s;
        let text_right = if show_hotkey_badge {
            (hotkey_badge_rect.left - 10.0 * s).max(text_left + 40.0 * s)
        } else {
            (close_btn_rect.left - 10.0 * s).max(text_left + 40.0 * s)
        };
        let v_pad = 15.0 * s;
        let input_text_rect = PillRect {
            left: text_left,
            top: pill.top + v_pad,
            right: text_right,
            bottom: (input_bottom - 12.0 * s).max(pill.top + v_pad + 16.0 * s),
        };

        let divider_y = input_bottom;
        let footer_top = (pill.bottom - footer_h).max(divider_y);
        let chat_viewport_rect = PillRect {
            left: pill.left + 18.0 * s,
            top: (divider_y + 4.0 * s).min(footer_top),
            right: (pill.right - 18.0 * s).max(pill.left + 36.0 * s),
            bottom: footer_top,
        };
        let footer_rect = PillRect {
            left: pill.left + 18.0 * s,
            top: footer_top,
            right: (pill.right - 18.0 * s).max(pill.left + 36.0 * s),
            bottom: pill.bottom,
        };

        Self {
            input_bar_rect,
            back_btn_rect,
            sparkle_center,
            input_text_rect,
            hotkey_badge_rect,
            show_hotkey_badge,
            close_btn_rect,
            divider_y,
            chat_viewport_rect,
            footer_rect,
        }
    }

    pub fn hit_test_chrome(&self, x: i32, y: i32) -> Option<ChatHit> {
        if self.close_btn_rect.contains_px(x, y) {
            return Some(ChatHit::Close);
        }
        if self.input_bar_rect.contains_px(x, y) {
            return Some(ChatHit::InputBox);
        }
        None
    }
}

/// Interactive click targets inside the Timer slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerSegment {
    Hours,
    Minutes,
    Seconds,
}

impl TimerSegment {
    pub const ALL: [Self; 3] = [Self::Hours, Self::Minutes, Self::Seconds];

    pub const fn index(self) -> usize {
        match self {
            Self::Hours => 0,
            Self::Minutes => 1,
            Self::Seconds => 2,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Hours => Self::Minutes,
            Self::Minutes => Self::Seconds,
            Self::Seconds => Self::Hours,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Hours => Self::Seconds,
            Self::Minutes => Self::Hours,
            Self::Seconds => Self::Minutes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerHit {
    Segment(TimerSegment),
    Preset(u32),
    Adjust(i32),
    StartPause,
    Reset,
}

/// Physical-pixel layout for the Timer slide: big `HH:MM:SS` editable display, symmetrical adjuster
/// row (`-5m -1m -30s -5s | +5s +30s +1m +5m`), light preset row (`5m 15m 25m`), and
/// Start/Pause/Resume + Reset/Stop controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimerPaneLayout {
    pub display_rect: PillRect,
    pub segment_rects: [PillRect; 3],
    pub colon_rects: [PillRect; 2],
    pub progress_rect: PillRect,
    pub adjust_rects: [PillRect; 8],
    pub adjust_divider_x: f32,
    pub adjust_divider_top: f32,
    pub adjust_divider_bottom: f32,
    pub preset_rects: [PillRect; 3],
    pub start_pause_rect: PillRect,
    pub reset_rect: PillRect,
}

impl TimerPaneLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let cx = pill.left + pill.width() * 0.5;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;

        let display_rect = PillRect {
            left: pill.left + 36.0 * s,
            top: content_top + 4.0 * s,
            right: pill.right - 36.0 * s,
            bottom: content_top + 52.0 * s,
        };
        let seg_w = 62.0 * s;
        let colon_w = 16.0 * s;
        let seg_total_w = seg_w * 3.0 + colon_w * 2.0;
        let seg_start_x = cx - seg_total_w * 0.5;
        let seg_top = display_rect.top + 2.0 * s;
        let seg_bottom = display_rect.bottom - 2.0 * s;
        let segment_rects = [
            PillRect {
                left: seg_start_x,
                top: seg_top,
                right: seg_start_x + seg_w,
                bottom: seg_bottom,
            },
            PillRect {
                left: seg_start_x + seg_w + colon_w,
                top: seg_top,
                right: seg_start_x + seg_w * 2.0 + colon_w,
                bottom: seg_bottom,
            },
            PillRect {
                left: seg_start_x + (seg_w + colon_w) * 2.0,
                top: seg_top,
                right: seg_start_x + seg_w * 3.0 + colon_w * 2.0,
                bottom: seg_bottom,
            },
        ];
        let colon_rects = [
            PillRect {
                left: segment_rects[0].right,
                top: seg_top,
                right: segment_rects[1].left,
                bottom: seg_bottom,
            },
            PillRect {
                left: segment_rects[1].right,
                top: seg_top,
                right: segment_rects[2].left,
                bottom: seg_bottom,
            },
        ];
        let progress_w = 180.0 * s;
        let progress_rect = PillRect {
            left: cx - progress_w * 0.5,
            top: display_rect.bottom + 4.0 * s,
            right: cx + progress_w * 0.5,
            bottom: display_rect.bottom + 6.0 * s,
        };

        let empty = PillRect {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };

        // Symmetrical adjuster row: `-5m  -1m  -30s  -5s  |  +5s  +30s  +1m  +5m`
        let adj_w = 40.0 * s;
        let adj_h = 22.0 * s;
        let adj_gap = 4.0 * s;
        let div_gap = 12.0 * s;
        let half_group_w = adj_w * 4.0 + adj_gap * 3.0;
        let adjust_top = progress_rect.bottom + 10.0 * s;
        let mut adjust_rects = [empty; 8];
        let left_start = cx - div_gap * 0.5 - half_group_w;
        for i in 0..4 {
            let x0 = left_start + i as f32 * (adj_w + adj_gap);
            adjust_rects[i] = PillRect {
                left: x0,
                top: adjust_top,
                right: x0 + adj_w,
                bottom: adjust_top + adj_h,
            };
        }
        let right_start = cx + div_gap * 0.5;
        for i in 0..4 {
            let x0 = right_start + i as f32 * (adj_w + adj_gap);
            adjust_rects[i + 4] = PillRect {
                left: x0,
                top: adjust_top,
                right: x0 + adj_w,
                bottom: adjust_top + adj_h,
            };
        }

        // Light preset row: `5m  15m  25m`
        let preset_w = 60.0 * s;
        let preset_h = 22.0 * s;
        let preset_gap = 10.0 * s;
        let preset_top = adjust_top + adj_h + 8.0 * s;
        let presets_total = preset_w * 3.0 + preset_gap * 2.0;
        let mut preset_rects = [empty; 3];
        for (i, rect) in preset_rects.iter_mut().enumerate() {
            let x0 = cx - presets_total * 0.5 + i as f32 * (preset_w + preset_gap);
            *rect = PillRect {
                left: x0,
                top: preset_top,
                right: x0 + preset_w,
                bottom: preset_top + preset_h,
            };
        }

        // Main actions: primary (`Start`/`Pause`/`Resume`/`Restart`) + red accent (`Reset`/`Stop`).
        let ctrl_h = 28.0 * s;
        let ctrl_top = preset_top + preset_h + 10.0 * s;
        let start_w = 108.0 * s;
        let reset_w = 88.0 * s;
        let ctrl_gap = 12.0 * s;
        let ctrl_total = start_w + ctrl_gap + reset_w;
        let start_pause_rect = PillRect {
            left: cx - ctrl_total * 0.5,
            top: ctrl_top,
            right: cx - ctrl_total * 0.5 + start_w,
            bottom: ctrl_top + ctrl_h,
        };
        let reset_rect = PillRect {
            left: start_pause_rect.right + ctrl_gap,
            top: ctrl_top,
            right: start_pause_rect.right + ctrl_gap + reset_w,
            bottom: ctrl_top + ctrl_h,
        };

        Self {
            display_rect,
            segment_rects,
            colon_rects,
            progress_rect,
            adjust_rects,
            adjust_divider_x: cx,
            adjust_divider_top: adjust_top + 4.0 * s,
            adjust_divider_bottom: adjust_top + adj_h - 4.0 * s,
            preset_rects,
            start_pause_rect,
            reset_rect,
        }
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<TimerHit> {
        for (seg, rect) in TimerSegment::ALL.into_iter().zip(self.segment_rects) {
            if rect.contains_px(x, y) {
                return Some(TimerHit::Segment(seg));
            }
        }
        for (i, rect) in self.adjust_rects.iter().enumerate() {
            if rect.contains_px(x, y) {
                return Some(TimerHit::Adjust(
                    TIMER_ADJUST_DELTAS_SECS.get(i).copied().unwrap_or(30),
                ));
            }
        }
        for (i, rect) in self.preset_rects.iter().enumerate() {
            if rect.contains_px(x, y) {
                return Some(TimerHit::Preset(
                    TIMER_PRESETS_SECS.get(i).copied().unwrap_or(300),
                ));
            }
        }
        if self.start_pause_rect.contains_px(x, y) {
            return Some(TimerHit::StartPause);
        }
        if self.reset_rect.contains_px(x, y) {
            return Some(TimerHit::Reset);
        }
        None
    }
}

/// Physical-pixel layout for the Notepad slide (title + multiline text body card).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotepadPaneLayout {
    pub title_rect: PillRect,
    pub body_rect: PillRect,
}

impl NotepadPaneLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let pad_x = 36.0 * s;
        Self {
            title_rect: PillRect {
                left: pill.left + pad_x,
                top: content_top,
                right: pill.right - pad_x,
                bottom: content_top,
            },
            body_rect: PillRect {
                left: pill.left + pad_x,
                top: content_top + 6.0 * s,
                right: pill.right - pad_x,
                bottom: pill.bottom - 12.0 * s,
            },
        }
    }
}

/// Physical-pixel layout for the Clipboard slide (title + Clear button + file/image tile grid + text rows).
#[derive(Debug, Clone, PartialEq)]
pub struct ClipboardPaneLayout {
    pub title_rect: PillRect,
    pub clear_rect: PillRect,
    pub file_shelf_label_rect: PillRect,
    /// Shelf body reserved for the dashed "drag & drop files" empty state.
    ///
    /// Only meaningful while `file_shelf` is empty; populated shelves reuse the same
    /// vertical band for the file/image card grid instead.
    pub file_shelf_empty_rect: PillRect,
    /// Bounding box of the populated file/image card grid (for scroll hit-testing & drop highlight).
    pub file_shelf_grid_rect: PillRect,
    pub file_shelf_cols: usize,
    pub file_shelf_visible_rows: usize,
    pub file_row_rects: Vec<(usize, PillRect)>,
    pub file_remove_rects: Vec<(usize, PillRect)>,
    /// `(history_index, row_rect)` pairs for the currently visible window of text entries.
    pub row_rects: Vec<(usize, PillRect)>,
}

impl ClipboardPaneLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let pad_x = 36.0 * s;
        let title_rect = PillRect {
            left: pill.left + pad_x,
            top: content_top + 4.0 * s,
            right: pill.right - (pad_x + 66.0 * s),
            bottom: content_top + 26.0 * s,
        };
        let clear_rect = PillRect {
            left: pill.right - (pad_x + 54.0 * s),
            top: content_top + 4.0 * s,
            right: pill.right - pad_x,
            bottom: content_top + 26.0 * s,
        };

        let file_shelf_label_rect = PillRect {
            left: pill.left + pad_x,
            top: content_top + 30.0 * s,
            right: pill.right - pad_x,
            bottom: content_top + 45.0 * s,
        };
        // Dashed empty-state card sitting under the shelf label so the drop hint is centred
        // on the shelf body instead of floating inside the clipboard list below it.
        let file_shelf_empty_rect = PillRect {
            left: pill.left + pad_x,
            top: content_top + 51.0 * s,
            right: pill.right - pad_x,
            bottom: content_top + 91.0 * s,
        };

        // Compact vertical card grid (`~96-104 DIP` wide × `98 DIP` tall, 4 per row) for file/image items.
        let grid_top = content_top + 48.0 * s;
        let avail_w = (pill.right - pill.left - pad_x * 2.0).max(88.0 * s);
        let card_gap_x = 12.0 * s;
        let card_gap_y = 8.0 * s;
        let file_shelf_cols = 4usize;
        let card_w = ((avail_w - card_gap_x * (file_shelf_cols - 1) as f32)
            / file_shelf_cols as f32)
            .clamp(84.0 * s, 104.0 * s);
        let card_h = 98.0 * s;
        let grid_total_w =
            card_w * file_shelf_cols as f32 + card_gap_x * (file_shelf_cols - 1) as f32;
        let grid_left = pill.left + pad_x + ((avail_w - grid_total_w) * 0.5).max(0.0);

        let rows_bottom = pill.bottom - 12.0 * s;
        let can_fit_two_rows = state.clipboard_history.is_empty()
            && state.file_shelf.len() > file_shelf_cols
            && (rows_bottom - grid_top) >= card_h * 2.0 + card_gap_y;
        let file_shelf_visible_rows = if state.file_shelf.is_empty() {
            0
        } else if can_fit_two_rows {
            2
        } else {
            1
        };

        let max_visible_cards = file_shelf_cols * file_shelf_visible_rows;
        let start_idx = state
            .file_shelf_scroll
            .min(state.file_shelf.len().saturating_sub(1));
        let card_count = max_visible_cards.min(state.file_shelf.len().saturating_sub(start_idx));
        let mut file_row_rects = Vec::with_capacity(card_count);
        let mut file_remove_rects = Vec::with_capacity(card_count);
        let mut actual_rows = 0usize;
        for i in 0..card_count {
            let idx = start_idx + i;
            let row_i = i / file_shelf_cols;
            let col_i = i % file_shelf_cols;
            actual_rows = actual_rows.max(row_i + 1);
            let x0 = grid_left + col_i as f32 * (card_w + card_gap_x);
            let y0 = grid_top + row_i as f32 * (card_h + card_gap_y);
            let card = PillRect {
                left: x0,
                top: y0,
                right: x0 + card_w,
                bottom: y0 + card_h,
            };
            let rm_sz = 18.0 * s;
            let rm_pad = 4.0 * s;
            let remove = PillRect {
                left: card.right - rm_pad - rm_sz,
                top: card.top + rm_pad,
                right: card.right - rm_pad,
                bottom: card.top + rm_pad + rm_sz,
            };
            file_row_rects.push((idx, card));
            file_remove_rects.push((idx, remove));
        }

        let grid_bottom = if actual_rows == 0 {
            file_shelf_empty_rect.bottom
        } else {
            grid_top
                + actual_rows as f32 * card_h
                + actual_rows.saturating_sub(1) as f32 * card_gap_y
        };
        let file_shelf_grid_rect = PillRect {
            left: pill.left + pad_x,
            top: grid_top,
            right: pill.right - pad_x,
            bottom: grid_bottom,
        };

        // Text history rows sit compactly below the empty shelf card or below the populated tile grid.
        let rows_top = if state.file_shelf.is_empty() {
            content_top + 96.0 * s
        } else {
            grid_bottom + 8.0 * s
        };
        let row_h = 28.0 * s;
        let visible = ((rows_bottom - rows_top) / row_h).floor().max(0.0) as usize;
        let mut row_rects = Vec::with_capacity(visible);
        for i in 0..visible {
            let idx = state.clipboard_scroll.saturating_add(i);
            if idx >= state.clipboard_history.len() {
                break;
            }
            let y0 = rows_top + i as f32 * row_h;
            row_rects.push((
                idx,
                PillRect {
                    left: pill.left + pad_x,
                    top: y0,
                    right: pill.right - pad_x,
                    bottom: y0 + row_h - 3.0 * s,
                },
            ));
        }

        Self {
            title_rect,
            clear_rect,
            file_shelf_label_rect,
            file_shelf_empty_rect,
            file_shelf_grid_rect,
            file_shelf_cols,
            file_shelf_visible_rows,
            file_row_rects,
            file_remove_rects,
            row_rects,
        }
    }

    pub fn hit_test_row(&self, x: i32, y: i32) -> Option<usize> {
        self.row_rects
            .iter()
            .find(|(_, rect)| rect.contains_px(x, y))
            .map(|(idx, _)| *idx)
    }

    pub fn hit_test_file_row(&self, x: i32, y: i32) -> Option<usize> {
        self.file_row_rects
            .iter()
            .find(|(_, rect)| rect.contains_px(x, y))
            .map(|(idx, _)| *idx)
    }

    pub fn hit_test_file_remove(&self, x: i32, y: i32) -> Option<usize> {
        self.file_remove_rects
            .iter()
            .find(|(_, rect)| rect.contains_px(x, y))
            .map(|(idx, _)| *idx)
    }
}

/// Physical-pixel layout for the side-by-side Gemini Translate slide, shared 1:1 between
/// `NotchRenderer` and `NotchWindow` hit-testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TranslatePaneLayout {
    pub logo_rect: PillRect,
    pub title_rect: PillRect,
    pub badge_rect: PillRect,
    pub close_btn_rect: PillRect,
    pub source_pill_rect: PillRect,
    pub source_prev_rect: PillRect,
    pub source_label_rect: PillRect,
    pub source_next_rect: PillRect,
    pub swap_btn_rect: PillRect,
    pub target_pill_rect: PillRect,
    pub target_prev_rect: PillRect,
    pub target_label_rect: PillRect,
    pub target_next_rect: PillRect,
    pub input_card_rect: PillRect,
    pub input_text_rect: PillRect,
    pub char_counter_rect: PillRect,
    pub output_card_rect: PillRect,
    pub output_text_rect: PillRect,
    pub copy_btn_rect: PillRect,
    pub footer_rect: PillRect,
}

impl TranslatePaneLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let pad_x = 34.0 * s;
        let left = pill.left + pad_x;
        let right = (pill.right - pad_x).max(left + 120.0 * s);
        let cx = (left + right) * 0.5;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;

        // Language selector bar starts directly below the top status strip (no redundant title).
        let header_top = content_top;
        let header_bottom = content_top;
        let header_cy = content_top;

        let logo_rect = PillRect {
            left,
            top: header_cy,
            right: left,
            bottom: header_cy,
        };
        let close_btn_rect = PillRect {
            left: right,
            top: header_cy,
            right,
            bottom: header_cy,
        };
        let badge_rect = PillRect {
            left: right,
            top: header_cy,
            right,
            bottom: header_cy,
        };
        let title_rect = PillRect {
            left,
            top: header_top,
            right: left,
            bottom: header_bottom,
        };

        // 2. Language selector bar: `[ < Source > ]  [ ⇄ ]  [ < Target > ]`
        let bar_top = content_top + 6.0 * s;
        let bar_h = 26.0 * s;
        let bar_bottom = bar_top + bar_h;
        let swap_w = 34.0 * s;
        let swap_gap = 8.0 * s;
        let arrow_w = 26.0 * s;

        let swap_btn_rect = PillRect {
            left: cx - swap_w * 0.5,
            top: bar_top,
            right: cx + swap_w * 0.5,
            bottom: bar_bottom,
        };
        let source_pill_rect = PillRect {
            left,
            top: bar_top,
            right: (swap_btn_rect.left - swap_gap).max(left + arrow_w * 2.0 + 16.0 * s),
            bottom: bar_bottom,
        };
        let source_prev_rect = PillRect {
            left: source_pill_rect.left,
            top: bar_top,
            right: source_pill_rect.left + arrow_w,
            bottom: bar_bottom,
        };
        let source_next_rect = PillRect {
            left: (source_pill_rect.right - arrow_w).max(source_prev_rect.right),
            top: bar_top,
            right: source_pill_rect.right,
            bottom: bar_bottom,
        };
        let source_label_rect = PillRect {
            left: source_prev_rect.right,
            top: bar_top,
            right: source_next_rect.left.max(source_prev_rect.right),
            bottom: bar_bottom,
        };

        let target_left = swap_btn_rect.right + swap_gap;
        let target_pill_rect = PillRect {
            left: target_left,
            top: bar_top,
            right: right.max(target_left + arrow_w * 2.0 + 16.0 * s),
            bottom: bar_bottom,
        };
        let target_prev_rect = PillRect {
            left: target_pill_rect.left,
            top: bar_top,
            right: target_pill_rect.left + arrow_w,
            bottom: bar_bottom,
        };
        let target_next_rect = PillRect {
            left: (target_pill_rect.right - arrow_w).max(target_prev_rect.right),
            top: bar_top,
            right: target_pill_rect.right,
            bottom: bar_bottom,
        };
        let target_label_rect = PillRect {
            left: target_prev_rect.right,
            top: bar_top,
            right: target_next_rect.left.max(target_prev_rect.right),
            bottom: bar_bottom,
        };

        // 3. Main side-by-side cards (left input card + right output card).
        let cards_top = bar_bottom + 6.0 * s;
        let cards_bottom = (pill.bottom - 26.0 * s).max(cards_top + 64.0 * s);
        let card_gap = 10.0 * s;
        let card_pad_x = 11.0 * s;
        let card_pad_top = 9.0 * s;

        let input_card_rect = PillRect {
            left,
            top: cards_top,
            right: (cx - card_gap * 0.5).max(left + 60.0 * s),
            bottom: cards_bottom,
        };
        let input_text_rect = PillRect {
            left: input_card_rect.left + card_pad_x,
            top: input_card_rect.top + card_pad_top,
            right: (input_card_rect.right - card_pad_x).max(input_card_rect.left + card_pad_x + 12.0 * s),
            bottom: (input_card_rect.bottom - 24.0 * s).max(input_card_rect.top + card_pad_top + 16.0 * s),
        };
        let char_counter_rect = PillRect {
            left: (input_card_rect.right - 88.0 * s).max(input_card_rect.left + 8.0 * s),
            top: (input_card_rect.bottom - 22.0 * s).max(input_card_rect.top),
            right: (input_card_rect.right - 10.0 * s).max(input_card_rect.left + 12.0 * s),
            bottom: (input_card_rect.bottom - 4.0 * s).max(input_card_rect.top + 4.0 * s),
        };

        let output_left = cx + card_gap * 0.5;
        let output_card_rect = PillRect {
            left: output_left,
            top: cards_top,
            right: right.max(output_left + 60.0 * s),
            bottom: cards_bottom,
        };
        let output_text_rect = PillRect {
            left: output_card_rect.left + card_pad_x,
            top: output_card_rect.top + card_pad_top,
            right: (output_card_rect.right - card_pad_x).max(output_card_rect.left + card_pad_x + 12.0 * s),
            bottom: (output_card_rect.bottom - 28.0 * s).max(output_card_rect.top + card_pad_top + 16.0 * s),
        };
        let copy_w = 56.0 * s;
        let copy_h = 20.0 * s;
        let copy_right = (output_card_rect.right - 8.0 * s).max(output_card_rect.left + copy_w);
        let copy_bottom = (output_card_rect.bottom - 6.0 * s).max(output_card_rect.top + copy_h);
        let copy_btn_rect = PillRect {
            left: copy_right - copy_w,
            top: copy_bottom - copy_h,
            right: copy_right,
            bottom: copy_bottom,
        };

        // 4. Footer row along the bottom edge with safe clearance so descenders never clip.
        let footer_top = cards_bottom + 2.0 * s;
        let footer_rect = PillRect {
            left,
            top: footer_top,
            right: (right - 20.0 * s).max(left + 40.0 * s),
            bottom: (pill.bottom - 6.0 * s).max(footer_top + 14.0 * s),
        };

        Self {
            logo_rect,
            title_rect,
            badge_rect,
            close_btn_rect,
            source_pill_rect,
            source_prev_rect,
            source_label_rect,
            source_next_rect,
            swap_btn_rect,
            target_pill_rect,
            target_prev_rect,
            target_label_rect,
            target_next_rect,
            input_card_rect,
            input_text_rect,
            char_counter_rect,
            output_card_rect,
            output_text_rect,
            copy_btn_rect,
            footer_rect,
        }
    }

    /// Computes `(dropdown_rect, row_height_px, visible_rows)` for the open Translate language dropdown,
    /// positioned directly below `side`'s selector pill and clamped inside `pill` so it never clips.
    pub fn dropdown_geometry(
        self,
        pill: PillRect,
        side: super::translate::TranslateDropdown,
        dpi_scale: f32,
    ) -> (PillRect, f32, usize) {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let anchor = match side {
            super::translate::TranslateDropdown::Source => self.source_pill_rect,
            super::translate::TranslateDropdown::Target => self.target_pill_rect,
        };
        let row_h = 21.0 * s;
        let pad_v = 4.0 * s;
        let top = anchor.bottom + 4.0 * s;
        let max_bottom = (pill.bottom - 8.0 * s).max(top + row_h + pad_v * 2.0);
        let total = super::translate::TranslateState::dropdown_indices(side).len();
        let max_fit = (((max_bottom - top - pad_v * 2.0) / row_h).floor().max(1.0)) as usize;
        let visible_rows = total.min(max_fit);
        let h = visible_rows as f32 * row_h + pad_v * 2.0;
        let rect = PillRect {
            left: anchor.left,
            top,
            right: anchor.right,
            bottom: (top + h).min(max_bottom),
        };
        (rect, row_h, visible_rows)
    }

    pub fn hit_test_dropdown(
        self,
        pill: PillRect,
        tr: &super::translate::TranslateState,
        dpi_scale: f32,
        x: i32,
        y: i32,
    ) -> Option<usize> {
        let side = tr.open_dropdown?;
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let (rect, row_h, _visible_rows) = self.dropdown_geometry(pill, side, dpi_scale);
        if !rect.contains_px(x, y) {
            return None;
        }
        let inner_top = rect.top + 4.0 * s;
        if (y as f32) < inner_top || (y as f32) >= rect.bottom - 4.0 * s {
            return None;
        }
        let content_y = (y as f32 - inner_top) + tr.dropdown_scroll_current.max(0.0);
        let row_offset = (content_y / row_h).floor().max(0.0) as usize;
        let range = super::translate::TranslateState::dropdown_indices(side);
        let lang_idx = range.start + row_offset;
        if range.contains(&lang_idx) {
            Some(lang_idx)
        } else {
            None
        }
    }

    pub fn hit_test(self, x: i32, y: i32) -> Option<TranslateHit> {
        if self.source_prev_rect.contains_px(x, y) {
            Some(TranslateHit::SourcePrev)
        } else if self.source_next_rect.contains_px(x, y) {
            Some(TranslateHit::SourceNext)
        } else if self.source_label_rect.contains_px(x, y) {
            Some(TranslateHit::SourceLabel)
        } else if self.swap_btn_rect.contains_px(x, y) {
            Some(TranslateHit::SwapLanguages)
        } else if self.target_prev_rect.contains_px(x, y) {
            Some(TranslateHit::TargetPrev)
        } else if self.target_next_rect.contains_px(x, y) {
            Some(TranslateHit::TargetNext)
        } else if self.target_label_rect.contains_px(x, y) {
            Some(TranslateHit::TargetLabel)
        } else if self.copy_btn_rect.contains_px(x, y) {
            Some(TranslateHit::CopyOutput)
        } else if self.input_card_rect.contains_px(x, y) {
            Some(TranslateHit::InputCard)
        } else {
            None
        }
    }
}

/// Interactive click targets inside the Urgency Peek Banner (`NotchMode::UrgencyPeek`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrgencyPeekHit {
    CheckItem(AgendaItemKey),
    OpenGoogleTasks,
    OpenTasksTab,
}

/// Physical-pixel layout for `NotchMode::UrgencyPeek` shared 1:1 between `NotchRenderer` and `NotchWindow`.
#[derive(Debug, Clone, PartialEq)]
pub struct UrgencyPeekLayout {
    pub header_rect: PillRect,
    /// `(item_key, full_row_rect, checkbox_hit_rect, hx_badge_rect, title_rect)`
    pub rows: Vec<(AgendaItemKey, PillRect, PillRect, PillRect, PillRect)>,
    pub more_rect: Option<PillRect>,
    pub notice_bar_rect: Option<PillRect>,
    pub notice_prefix_rect: Option<PillRect>,
    pub google_tasks_link_rect: Option<PillRect>,
}

impl UrgencyPeekLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let pad_x = 16.0 * s;
        let left = pill.left + pad_x;
        let right = (pill.right - pad_x).max(left + 80.0 * s);
        let mut cursor_y = pill.top + 9.0 * s;

        let visible_count = state.urgent_items_cache.len().min(URGENCY_PEEK_MAX_ROWS);
        let header_h = if visible_count > 0 || state.google_tasks_notice_remaining_ms == 0 {
            22.0 * s
        } else {
            0.0
        };
        let header_rect = PillRect {
            left,
            top: cursor_y,
            right,
            bottom: cursor_y + header_h,
        };
        if header_h > 0.0 {
            cursor_y += header_h + 4.0 * s;
        }

        let row_h = 24.0 * s;
        let row_gap = 2.0 * s;
        let check_w = 22.0 * s;
        let badge_w = 34.0 * s;
        let mut rows = Vec::with_capacity(visible_count);
        for item in state.urgent_items_cache.iter().take(visible_count) {
            let row_rect = PillRect {
                left,
                top: cursor_y,
                right,
                bottom: cursor_y + row_h,
            };
            let check_rect = PillRect {
                left,
                top: cursor_y,
                right: (left + check_w).min(right),
                bottom: cursor_y + row_h,
            };
            let badge_left = check_rect.right + 2.0 * s;
            let badge_rect = PillRect {
                left: badge_left,
                top: cursor_y + 3.0 * s,
                right: (badge_left + badge_w).min(right),
                bottom: cursor_y + row_h - 3.0 * s,
            };
            let title_rect = PillRect {
                left: (badge_rect.right + 7.0 * s).min(right),
                top: cursor_y,
                right,
                bottom: cursor_y + row_h,
            };
            rows.push((
                item.key.clone(),
                row_rect,
                check_rect,
                badge_rect,
                title_rect,
            ));
            cursor_y += row_h + row_gap;
        }

        let more_rect = if state.urgent_items_cache.len() > URGENCY_PEEK_MAX_ROWS {
            let mh = 17.0 * s;
            let r = PillRect {
                left: left + check_w + 2.0 * s,
                top: cursor_y,
                right,
                bottom: cursor_y + mh,
            };
            cursor_y += mh + 2.0 * s;
            Some(r)
        } else {
            None
        };

        let (notice_bar_rect, notice_prefix_rect, google_tasks_link_rect) =
            if state.google_tasks_notice_remaining_ms > 0 {
                let nh = 22.0 * s;
                let top = cursor_y + 1.0 * s;
                let bar = PillRect {
                    left,
                    top,
                    right,
                    bottom: top + nh,
                };
                let cx = (left + right) * 0.5;
                let split_x = cx + 10.0 * s;
                let prefix = PillRect {
                    left: bar.left + 6.0 * s,
                    top,
                    right: (split_x - 1.5 * s).max(bar.left + 6.0 * s),
                    bottom: top + nh,
                };
                let link = PillRect {
                    left: split_x + 2.0 * s,
                    top,
                    right: (split_x + 86.0 * s).min(bar.right - 4.0 * s),
                    bottom: top + nh,
                };
                (Some(bar), Some(prefix), Some(link))
            } else {
                (None, None, None)
            };

        Self {
            header_rect,
            rows,
            more_rect,
            notice_bar_rect,
            notice_prefix_rect,
            google_tasks_link_rect,
        }
    }

    pub fn hit_test(&self, pill: PillRect, x: i32, y: i32) -> Option<UrgencyPeekHit> {
        if !pill.contains_px(x, y) {
            return None;
        }
        if let Some(link) = self.google_tasks_link_rect {
            if link.contains_px(x, y) {
                return Some(UrgencyPeekHit::OpenGoogleTasks);
            }
        }
        for (key, _, check_rect, _, _) in &self.rows {
            if check_rect.contains_px(x, y) {
                return Some(UrgencyPeekHit::CheckItem(key.clone()));
            }
        }
        Some(UrgencyPeekHit::OpenTasksTab)
    }
}

/// Interactive click targets inside Slide 2 (`NotchSlide::Tasks`) and its Calendar pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TasksHit {
    ToggleAdd,
    ToggleEdit,
    ToggleCalendar,
    OpenGoogleCalendar,
    OpenGoogleTasks,
    SetCalendarView(CalendarViewMode),
    CheckAgendaItem(AgendaItemKey),
    DeleteLocalTask(u64),
    SelectColor(usize),
    ToggleNoDate,
    DatePrev,
    DateNext,
    ConfirmAdd,
    CalendarPrevMonth,
    CalendarNextMonth,
    SelectCalendarCell(i32, u32, u32),
}

/// Physical-pixel layout for Slide 2 (`NotchSlide::Tasks`):
/// - 2-column default (`calendar_progress == 0.0`): Left KPI/actions + Right dark task card.
/// - 3-column extended (`calendar_progress -> 1.0`): Left + Task card slide left, Calendar reveals right.
#[derive(Debug, Clone, PartialEq)]
pub struct TasksPaneLayout {
    pub header_brand_rect: PillRect,
    pub gcal_link_rect: PillRect,
    pub header_center_rect: PillRect,
    pub week_btn_rect: PillRect,
    pub month_btn_rect: PillRect,
    pub kpi_rect: PillRect,
    pub calendar_icon_rect: PillRect,
    pub kpi_subtitle_rect: PillRect,
    pub add_btn_rect: PillRect,
    pub edit_btn_rect: PillRect,
    pub task_card_rect: PillRect,
    pub input_rect: Option<PillRect>,
    pub swatch_rects: Vec<PillRect>,
    pub date_prev_rect: Option<PillRect>,
    pub date_label_rect: Option<PillRect>,
    pub date_next_rect: Option<PillRect>,
    pub save_btn_rect: Option<PillRect>,
    /// `(item_key, row_rect, check_rect, del_rect, is_local_id)`
    pub row_rects: Vec<(AgendaItemKey, PillRect, PillRect, PillRect, Option<u64>)>,
    pub notice_bar_rect: Option<PillRect>,
    pub notice_prefix_rect: Option<PillRect>,
    pub google_tasks_link_rect: Option<PillRect>,
    pub divider_x: f32,
    pub cal_prev_rect: PillRect,
    pub cal_title_rect: PillRect,
    pub cal_next_rect: PillRect,
    pub cal_cells: Vec<(CalendarCell, PillRect)>,
    pub cal_active_week_row: usize,
    pub cal_grid_top: f32,
    pub cal_grid_bottom: f32,
}

impl TasksPaneLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let cal_t = safe_clamp_f32(state.calendar_progress, 0.0, 1.0);
        let pad_x = 24.0 * s;
        let strip_bottom =
            pill.top + (TOP_STATUS_STRIP_TOP_PAD_DIP + TOP_STATUS_STRIP_HEIGHT_DIP) * s;
        let header_center_rect = PillRect {
            left: pill.left + pad_x,
            top: pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * s,
            right: (pill.right - pad_x).max(pill.left + pad_x + 40.0 * s),
            bottom: strip_bottom,
        };

        // Content area begins cleanly below the unified top status strip with compact margins.
        let body_top = strip_bottom + 6.0 * s;
        let body_bottom = (pill.bottom - 12.0 * s).max(body_top + 60.0 * s);

        // Left column: `Todo List` title, `X/Y` + side-by-side Calendar toggle & Google Calendar
        // launch button (`↗`), `Task Done Today`, and `+ Add Task` / `Edit Task`.
        let left_x = pill.left + pad_x;
        let left_w = 176.0 * s;
        let left_right = (left_x + left_w).min(pill.right - pad_x);

        let header_brand_rect = PillRect {
            left: left_x,
            top: body_top + 1.0 * s,
            right: left_right.max(left_x + 40.0 * s),
            bottom: body_top + 22.0 * s,
        };

        let kpi_top = header_brand_rect.bottom + 4.0 * s;
        let kpi_rect = PillRect {
            left: left_x,
            top: kpi_top,
            right: left_x + 88.0 * s,
            bottom: kpi_top + 40.0 * s,
        };
        let cal_btn_d = 30.0 * s;
        let gcal_d = 24.0 * s;
        let cal_gcal_gap = 6.0 * s;
        let cal_btn_top = kpi_top + 5.0 * s;
        let cal_btn_cy = cal_btn_top + cal_btn_d * 0.5;
        let cal_btn_left = (kpi_rect.right + 6.0 * s)
            .min(left_right - cal_btn_d - cal_gcal_gap - gcal_d)
            .max(left_x);
        let calendar_icon_rect = PillRect {
            left: cal_btn_left,
            top: cal_btn_top,
            right: cal_btn_left + cal_btn_d,
            bottom: cal_btn_top + cal_btn_d,
        };
        let gcal_left = calendar_icon_rect.right + cal_gcal_gap;
        let gcal_link_rect = PillRect {
            left: gcal_left,
            top: cal_btn_cy - gcal_d * 0.5,
            right: (gcal_left + gcal_d).min(left_right),
            bottom: cal_btn_cy + gcal_d * 0.5,
        };
        let kpi_subtitle_rect = PillRect {
            left: left_x,
            top: kpi_rect.bottom + 2.0 * s,
            right: left_right,
            bottom: kpi_rect.bottom + 20.0 * s,
        };

        let pill_btn_h = 28.0 * s;
        let pill_btn_gap = 8.0 * s;
        let pill_btn_w = ((left_right - left_x - pill_btn_gap) * 0.5).max(40.0 * s);
        let btn_top = (body_bottom - pill_btn_h - 4.0 * s).max(kpi_subtitle_rect.bottom + 8.0 * s);
        let add_btn_rect = PillRect {
            left: left_x,
            top: btn_top,
            right: left_x + pill_btn_w,
            bottom: btn_top + pill_btn_h,
        };
        let edit_btn_rect = PillRect {
            left: add_btn_rect.right + pill_btn_gap,
            top: btn_top,
            right: left_right,
            bottom: btn_top + pill_btn_h,
        };

        // Middle/Right rounded dark Task Card: stays anchored beside left column and slides left
        // naturally as `pill` widens from 540 -> 790 DIP.
        let card_left = left_right + 14.0 * s;
        let cal_reserve = (232.0 * s) * cal_t;
        let card_right = (pill.right - pad_x - cal_reserve).max(card_left + 120.0 * s);
        let task_card_rect = PillRect {
            left: card_left,
            top: body_top,
            right: card_right,
            bottom: body_bottom,
        };

        let inner_left = task_card_rect.left + 10.0 * s;
        let inner_right = (task_card_rect.right - 10.0 * s).max(inner_left + 40.0 * s);
        let mut cursor_y = task_card_rect.top + 8.0 * s;

        let mut input_rect = None;
        let mut swatch_rects = Vec::new();
        let mut date_prev_rect = None;
        let mut date_label_rect = None;
        let mut date_next_rect = None;
        let mut save_btn_rect = None;

        if state.is_adding_task {
            let input_h = 24.0 * s;
            input_rect = Some(PillRect {
                left: inner_left,
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + input_h,
            });
            cursor_y += input_h + 5.0 * s;

            let ctrl_h = 18.0 * s;
            let swatch_d = 11.0 * s;
            let swatch_gap = 5.0 * s;
            let mut sx = inner_left;
            for _ in 0..TASK_COLOR_PALETTE.len() {
                swatch_rects.push(PillRect {
                    left: sx,
                    top: cursor_y + (ctrl_h - swatch_d) * 0.5,
                    right: sx + swatch_d,
                    bottom: cursor_y + (ctrl_h + swatch_d) * 0.5,
                });
                sx += swatch_d + swatch_gap;
            }

            let save_w = 36.0 * s;
            let save_r = PillRect {
                left: (inner_right - save_w).max(sx + 4.0 * s),
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + ctrl_h,
            };
            save_btn_rect = Some(save_r);

            let date_step_w = 13.0 * s;
            let date_lbl_w = 60.0 * s;
            let d_next = PillRect {
                left: (save_r.left - 4.0 * s - date_step_w).max(sx),
                top: cursor_y,
                right: (save_r.left - 4.0 * s).max(sx),
                bottom: cursor_y + ctrl_h,
            };
            let d_lbl = PillRect {
                left: (d_next.left - date_lbl_w).max(sx),
                top: cursor_y,
                right: d_next.left,
                bottom: cursor_y + ctrl_h,
            };
            let d_prev = PillRect {
                left: (d_lbl.left - date_step_w).max(sx),
                top: cursor_y,
                right: d_lbl.left,
                bottom: cursor_y + ctrl_h,
            };
            date_prev_rect = Some(d_prev);
            date_label_rect = Some(d_lbl);
            date_next_rect = Some(d_next);

            cursor_y += ctrl_h + 6.0 * s;
        }

        // Reserve bottom bar inside task_card_rect when inline `"Done · Update di Google Tasks"` notice is active.
        let has_notice = state.google_tasks_notice_remaining_ms > 0;
        let notice_reserve = if has_notice { 24.0 * s } else { 0.0 };
        let rows_bottom_limit = task_card_rect.bottom - 6.0 * s - notice_reserve;

        // Scrollable unified agenda rows (Local Todo + `.ics` events) inside the dark card
        let row_gap = 4.0 * s;
        let check_w = 24.0 * s;
        let del_w = 18.0 * s;
        let mut row_rects = Vec::new();
        let all_visible = state.visible_agenda_items();
        let scroll = state
            .task_scroll_offset
            .min(all_visible.len().saturating_sub(1));
        for item in all_visible.iter().skip(scroll) {
            let has_second_line = item.time_range.is_some() || (!item.due_date.is_empty() && state.selected_date.is_none());
            let row_h = if has_second_line { 34.0 * s } else { 28.0 * s };
            if cursor_y + row_h > rows_bottom_limit {
                break;
            }
            let row_rect = PillRect {
                left: inner_left,
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + row_h,
            };
            let check_rect = PillRect {
                left: inner_left,
                top: cursor_y,
                right: (inner_left + check_w).min(inner_right),
                bottom: cursor_y + row_h,
            };
            let del_rect = PillRect {
                left: (inner_right - del_w).max(inner_left),
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + row_h,
            };
            let local_id = match item.key {
                AgendaItemKey::Local(id) => Some(id),
                AgendaItemKey::Ics(_) => None,
            };
            row_rects.push((item.key.clone(), row_rect, check_rect, del_rect, local_id));
            cursor_y += row_h + row_gap;
        }

        let (notice_bar_rect, notice_prefix_rect, google_tasks_link_rect) = if has_notice {
            let nh = 20.0 * s;
            let ntop = (task_card_rect.bottom - nh - 5.0 * s).max(task_card_rect.top + 4.0 * s);
            let bar = PillRect {
                left: inner_left,
                top: ntop,
                right: inner_right,
                bottom: ntop + nh,
            };
            let cx = (bar.left + bar.right) * 0.5;
            let split_x = cx + 10.0 * s;
            let prefix = PillRect {
                left: bar.left + 4.0 * s,
                top: ntop,
                right: (split_x - 1.5 * s).max(bar.left + 4.0 * s),
                bottom: ntop + nh,
            };
            let link = PillRect {
                left: split_x + 2.0 * s,
                top: ntop,
                right: (split_x + 84.0 * s).min(bar.right - 4.0 * s),
                bottom: ntop + nh,
            };
            (Some(bar), Some(prefix), Some(link))
        } else {
            (None, None, None)
        };

        // Right-column Calendar panel (slides into view as `calendar_progress` -> 1.0)
        // Header row houses `‹ Month ›` on the left and `Week | Month` segmented toggle on the right,
        // strictly bounded inside `pill.right - pad_x` so `Month` is never clipped.
        let divider_x = task_card_rect.right + 12.0 * s;
        let cal_left = divider_x + 12.0 * s;
        let cal_right = (pill.right - pad_x).max(cal_left + 140.0 * s);
        let nav_h = 20.0 * s;
        let week_w = 38.0 * s;
        let month_w = 46.0 * s;
        let month_btn_rect = PillRect {
            left: (cal_right - month_w).max(cal_left),
            top: body_top + 1.0 * s,
            right: cal_right,
            bottom: body_top + nav_h - 1.0 * s,
        };
        let week_btn_rect = PillRect {
            left: (month_btn_rect.left - week_w).max(cal_left),
            top: body_top + 1.0 * s,
            right: month_btn_rect.left,
            bottom: body_top + nav_h - 1.0 * s,
        };

        let nav_w = 16.0 * s;
        let nav_right = (week_btn_rect.left - 6.0 * s).max(cal_left + nav_w * 2.0 + 24.0 * s);
        let cal_prev_rect = PillRect {
            left: cal_left,
            top: body_top,
            right: cal_left + nav_w,
            bottom: body_top + nav_h,
        };
        let cal_next_rect = PillRect {
            left: (nav_right - nav_w).max(cal_prev_rect.right),
            top: body_top,
            right: nav_right,
            bottom: body_top + nav_h,
        };
        let cal_title_rect = PillRect {
            left: cal_prev_rect.right + 2.0 * s,
            top: body_top,
            right: (cal_next_rect.left - 2.0 * s).max(cal_prev_rect.right + 2.0 * s),
            bottom: body_top + nav_h,
        };

        let (_, _, today_d) = today_ymd();
        let anchor_day = state
            .selected_date
            .as_deref()
            .and_then(|s| s.split('-').nth(2))
            .and_then(|d| d.parse::<u32>().ok())
            .unwrap_or(today_d);
        // Always build the full 6-row Month grid so `Month <-> Week` animates the active
        // week row gliding smoothly up to the top while other rows fade out.
        let cells = build_calendar_cells(
            state.calendar_year,
            state.calendar_month,
            anchor_day,
            CalendarViewMode::Month,
        );
        let active_week_row = cells
            .iter()
            .position(|c| c.in_current_month && c.day == anchor_day)
            .map(|idx| idx / 7)
            .unwrap_or(0);

        let grid_top = body_top + nav_h + 15.0 * s;
        let grid_w = (cal_right - cal_left).max(70.0 * s);
        let cell_w = grid_w / 7.0;
        let row_count = ((cells.len() + 6) / 7).max(1) as f32;
        let month_cell_h = ((body_bottom - grid_top) / row_count).max(16.0 * s);
        let week_t = ease_out_cubic(safe_clamp_f32(state.calendar_week_progress, 0.0, 1.0));

        let mut cal_cells = Vec::with_capacity(cells.len());
        for (i, cell) in cells.into_iter().enumerate() {
            let row = i / 7;
            let col = (i % 7) as f32;
            let x0 = cal_left + col * cell_w;
            let month_y0 = grid_top + (row as f32) * month_cell_h;
            let (y0, cell_h) = if row == active_week_row {
                let y = month_y0 + (grid_top - month_y0) * week_t;
                let h = month_cell_h + ((body_bottom - grid_top) - month_cell_h) * week_t;
                (y, h)
            } else {
                (month_y0, month_cell_h)
            };
            cal_cells.push((
                cell,
                PillRect {
                    left: x0,
                    top: y0,
                    right: x0 + cell_w,
                    bottom: y0 + cell_h,
                },
            ));
        }

        Self {
            header_brand_rect,
            gcal_link_rect,
            header_center_rect,
            week_btn_rect,
            month_btn_rect,
            kpi_rect,
            calendar_icon_rect,
            kpi_subtitle_rect,
            add_btn_rect,
            edit_btn_rect,
            task_card_rect,
            input_rect,
            swatch_rects,
            date_prev_rect,
            date_label_rect,
            date_next_rect,
            save_btn_rect,
            row_rects,
            notice_bar_rect,
            notice_prefix_rect,
            google_tasks_link_rect,
            divider_x,
            cal_prev_rect,
            cal_title_rect,
            cal_next_rect,
            cal_cells,
            cal_active_week_row: active_week_row,
            cal_grid_top: grid_top,
            cal_grid_bottom: body_bottom,
        }
    }

    pub fn hit_test(&self, state: &NotchState, x: i32, y: i32) -> Option<TasksHit> {
        if let Some(link) = self.google_tasks_link_rect {
            if link.contains_px(x, y) {
                return Some(TasksHit::OpenGoogleTasks);
            }
        }
        if self.gcal_link_rect.contains_px(x, y) {
            return Some(TasksHit::OpenGoogleCalendar);
        }
        if self.calendar_icon_rect.contains_px(x, y) {
            return Some(TasksHit::ToggleCalendar);
        }
        if self.add_btn_rect.contains_px(x, y) {
            return Some(TasksHit::ToggleAdd);
        }
        if self.edit_btn_rect.contains_px(x, y) {
            return Some(TasksHit::ToggleEdit);
        }
        if state.calendar_progress > 0.05 {
            if self.week_btn_rect.contains_px(x, y) {
                return Some(TasksHit::SetCalendarView(CalendarViewMode::Week));
            }
            if self.month_btn_rect.contains_px(x, y) {
                return Some(TasksHit::SetCalendarView(CalendarViewMode::Month));
            }
            if self.cal_prev_rect.contains_px(x, y) {
                return Some(TasksHit::CalendarPrevMonth);
            }
            if self.cal_next_rect.contains_px(x, y) {
                return Some(TasksHit::CalendarNextMonth);
            }
            for (idx, &(cell, rect)) in self.cal_cells.iter().enumerate() {
                if state.calendar_view_mode == CalendarViewMode::Week
                    && (idx / 7) != self.cal_active_week_row
                {
                    continue;
                }
                if rect.contains_px(x, y) {
                    return Some(TasksHit::SelectCalendarCell(cell.year, cell.month, cell.day));
                }
            }
        }
        if let Some(r) = self.save_btn_rect {
            if r.contains_px(x, y) {
                return Some(TasksHit::ConfirmAdd);
            }
        }
        if let Some(r) = self.date_label_rect {
            if r.contains_px(x, y) {
                return Some(TasksHit::ToggleNoDate);
            }
        }
        if let Some(r) = self.date_prev_rect {
            if r.contains_px(x, y) {
                return Some(TasksHit::DatePrev);
            }
        }
        if let Some(r) = self.date_next_rect {
            if r.contains_px(x, y) {
                return Some(TasksHit::DateNext);
            }
        }
        for (idx, r) in self.swatch_rects.iter().enumerate() {
            if r.contains_px(x, y) {
                return Some(TasksHit::SelectColor(idx));
            }
        }
        for (key, row_rect, check_rect, del_rect, local_id) in &self.row_rects {
            if state.is_editing_tasks {
                if let Some(id) = local_id {
                    if del_rect.contains_px(x, y) {
                        return Some(TasksHit::DeleteLocalTask(*id));
                    }
                }
            }
            if check_rect.contains_px(x, y) || (local_id.is_some() && row_rect.contains_px(x, y)) {
                return Some(TasksHit::CheckAgendaItem(key.clone()));
            }
        }
        None
    }
}

/// Effective retraction policy when the notch enters `NotchMode::Hidden`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HiddenBehavior {
    /// Slim visible peek bar (`72×4`, opacity `0.35`) with hover-to-reveal hit-zone.
    PeekBar,
    /// Retracted to `(0, 0, opacity 0.0)` while retaining a slim invisible hover-to-reveal strip.
    InvisibleHoverable,
    /// Fully retracted to `(0, 0, opacity 0.0)` with an empty hit region and hover disabled.
    CompletelyHidden,
}

/// Resolves whether a given monitor occlusion state should retract the notch, and with which policy.
pub fn resolve_occlusion_hidden_behavior(
    occlusion: WindowOcclusion,
    cfg: &NotchConfig,
) -> Option<HiddenBehavior> {
    if !cfg.enabled {
        return Some(HiddenBehavior::CompletelyHidden);
    }

    match occlusion {
        WindowOcclusion::None => None,
        WindowOcclusion::Maximized => cfg.auto_hide_maximized.then_some(HiddenBehavior::PeekBar),
        WindowOcclusion::Fullscreen => {
            if !cfg.auto_hide_fullscreen {
                // Keep top peek bar behavior identical to maximized windows instead of
                // dropping back into the full compact notch capsule.
                cfg.auto_hide_maximized.then_some(HiddenBehavior::PeekBar)
            } else if !cfg.allow_hover_on_fullscreen {
                Some(HiddenBehavior::CompletelyHidden)
            } else if cfg.effective_show_bar_on_fullscreen() {
                Some(HiddenBehavior::PeekBar)
            } else {
                Some(HiddenBehavior::InvisibleHoverable)
            }
        }
    }
}

/// Visual and interaction mode of the notch surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchMode {
    Hidden,
    Compact,
    UrgencyPeek,
    WhatsAppToast,
    MediaExpanded,
    LyricsSplit,
    LyricsSingle,
    Spotlight,
    AskGemini,
    Utility(u8),
}

/// Critically/slightly underdamped 1D harmonic spring for smooth notch transitions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring1D {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring1D {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        let clamped_dt = dt.min(MAX_STEP_DT);
        let displacement = self.value - self.target;
        let acceleration = -self.stiffness * displacement - self.damping * self.velocity;

        self.velocity += acceleration * clamped_dt;
        self.value += self.velocity * clamped_dt;
    }

    pub fn is_settled(&self, epsilon: f32) -> bool {
        let eps = epsilon.abs();
        (self.value - self.target).abs() <= eps && self.velocity.abs() <= eps
    }

    fn snap_if_settled(&mut self, epsilon: f32) {
        if self.is_settled(epsilon) {
            self.value = self.target;
            self.velocity = 0.0;
        }
    }
}

/// Formats the current local system time as `"HH:MM"` (24-hour) using Win32 `GetLocalTime`.
pub fn format_local_clock_hhmm() -> String {
    let st = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

/// Formats date components into `"{DAY_UPPER}, {day} {Mon} {year}"` (e.g. `"WEDNESDAY, 23 Dec 2026"`).
pub fn format_date_from_parts(day_of_week: u16, day: u16, month: u16, year: u16) -> String {
    const DAYS: [&str; 7] = [
        "SUNDAY",
        "MONDAY",
        "TUESDAY",
        "WEDNESDAY",
        "THURSDAY",
        "FRIDAY",
        "SATURDAY",
    ];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];

    let day_name = DAYS.get(day_of_week as usize).copied().unwrap_or("SUNDAY");
    let month_name = month
        .checked_sub(1)
        .and_then(|idx| MONTHS.get(idx as usize))
        .copied()
        .unwrap_or("Jan");
    format!("{day_name}, {day} {month_name} {year}")
}

/// Formats the current local system date as `"{DAY_UPPER}, {day} {Mon} {year}"` via Win32 `GetLocalTime`.
pub fn format_local_date_str() -> String {
    let st = unsafe { GetLocalTime() };
    format_date_from_parts(st.wDayOfWeek, st.wDay, st.wMonth, st.wYear)
}

/// Formats short compact date components according to [`CompactDateFormat`]:
/// - `DayMonthShort` -> `"01 Jan"` (`{day} {Mon}`)
/// - `DayMonthNumeric` -> `"01/01"` (`{day:02}/{month:02}`)
/// - `None` -> `""` (hidden)
pub fn format_compact_date_from_parts(day: u16, month: u16, fmt: CompactDateFormat) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];

    match fmt {
        CompactDateFormat::DayMonthShort => {
            let month_name = month
                .checked_sub(1)
                .and_then(|idx| MONTHS.get(idx as usize))
                .copied()
                .unwrap_or("Jan");
            format!("{day} {month_name}")
        }
        CompactDateFormat::DayMonthNumeric => format!("{day:02}/{month:02}"),
        CompactDateFormat::None => String::new(),
    }
}

/// Formats the current local compact date pair `(short, numeric)` via Win32 `GetLocalTime`.
pub fn format_local_compact_dates() -> (String, String) {
    let st = unsafe { GetLocalTime() };
    (
        format_compact_date_from_parts(st.wDay, st.wMonth, CompactDateFormat::DayMonthShort),
        format_compact_date_from_parts(st.wDay, st.wMonth, CompactDateFormat::DayMonthNumeric),
    )
}

/// Formats the two-line expanded header date `(FullWeekday, "DD/MM/YYYY")` via Win32 `GetLocalTime`.
pub fn format_local_header_dates() -> (String, String) {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let st = unsafe { GetLocalTime() };
    let weekday = WEEKDAYS
        .get(st.wDayOfWeek as usize)
        .copied()
        .unwrap_or("Monday")
        .to_owned();
    let dmy = format!("{:02}/{:02}/{:04}", st.wDay, st.wMonth, st.wYear);
    (weekday, dmy)
}

/// Returns a dynamic local greeting string based on the 24-hour clock hour (`0..=23`):
/// - `06:00–11:59` -> `"Good Morning"` (`WakeUp`)
/// - `12:00–17:59` -> `"Good Afternoon"` (`Productive`)
/// - `18:00–05:59` -> `"Good Evening"` (`Sleep`)
pub fn format_home_greeting_from_hour(hour: u16) -> &'static str {
    LycoduckMode::from_hour(hour).greeting()
}

/// Returns the default `LycoduckMode` for the current local system hour.
pub fn current_local_lycoduck_mode() -> LycoduckMode {
    let st = unsafe { GetLocalTime() };
    LycoduckMode::from_hour(st.wHour)
}

/// Formats Home page date components as `"{Weekday}, {day} {Month}"` (e.g. `"Saturday, 26 December"`).
pub fn format_home_date_from_parts(day_of_week: u16, day: u16, month: u16) -> String {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let weekday = WEEKDAYS.get(day_of_week as usize).copied().unwrap_or("Monday");
    let month_name = month
        .checked_sub(1)
        .and_then(|idx| MONTHS.get(idx as usize))
        .copied()
        .unwrap_or("January");
    format!("{weekday}, {day} {month_name}")
}

/// Returns a localized dynamic greeting string based on the 24-hour clock hour (`0..=23`):
/// - English: `06–11` Good Morning, `12–17` Good Afternoon, `18–05` Good Evening
/// - Indonesian: `06–11` Selamat Pagi, `12–14` Selamat Siang, `15–17` Selamat Sore, `18–05` Selamat Malam
pub fn format_home_greeting_from_hour_lang(hour: u16, is_id: bool) -> &'static str {
    if is_id {
        match hour {
            6..=11 => "Selamat Pagi",
            12..=14 => "Selamat Siang",
            15..=17 => "Selamat Sore",
            _ => "Selamat Malam",
        }
    } else {
        LycoduckMode::from_hour(hour).greeting()
    }
}

/// Formats localized weekday name (`0` = Sunday/Minggu .. `6` = Saturday/Sabtu).
pub fn format_home_weekday_from_part(day_of_week: u16, is_id: bool) -> &'static str {
    const EN_DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const ID_DAYS: [&str; 7] = [
        "Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu",
    ];
    let table = if is_id { &ID_DAYS } else { &EN_DAYS };
    table.get(day_of_week as usize).copied().unwrap_or(table[1])
}

/// Formats localized day and full month as `"{day} {Month}"` (e.g. `"26 December"` or `"26 Desember"`).
pub fn format_home_day_month_from_parts_lang(day: u16, month: u16, is_id: bool) -> String {
    const EN_MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const ID_MONTHS: [&str; 12] = [
        "Januari",
        "Februari",
        "Maret",
        "April",
        "Mei",
        "Juni",
        "Juli",
        "Agustus",
        "September",
        "Oktober",
        "November",
        "Desember",
    ];
    let table = if is_id { &ID_MONTHS } else { &EN_MONTHS };
    let month_name = month
        .checked_sub(1)
        .and_then(|idx| table.get(idx as usize))
        .copied()
        .unwrap_or(table[0]);
    format!("{day} {month_name}")
}

/// Formats day and full month as `"{day} {Month}"` (e.g. `"26 December"`).
pub fn format_home_day_month_from_parts(day: u16, month: u16) -> String {
    format_home_day_month_from_parts_lang(day, month, false)
}

/// Formats the current local Home greeting, long date, and day-month (EN + ID) via Win32 `GetLocalTime`.
pub fn format_local_home_header() -> (String, String, String, String, String, String) {
    let st = unsafe { GetLocalTime() };
    (
        format_home_greeting_from_hour(st.wHour).to_owned(),
        format_home_date_from_parts(st.wDayOfWeek, st.wDay, st.wMonth),
        format_home_day_month_from_parts_lang(st.wDay, st.wMonth, false),
        format_home_greeting_from_hour_lang(st.wHour, true).to_owned(),
        format_home_weekday_from_part(st.wDayOfWeek, true).to_owned(),
        format_home_day_month_from_parts_lang(st.wDay, st.wMonth, true),
    )
}

/// Animated runtime state of `lyco-notch`.
#[derive(Debug, Clone, PartialEq)]
pub struct NotchState {
    pub mode: NotchMode,
    pub hidden_behavior: HiddenBehavior,
    pub overview_active: bool,
    pub floating_pill: bool,
    /// Smoothly animated hanging-mode factor (`1.0` = docked flush at top with concave ears,
    /// `0.0` = detached floating pill with rounded top corners).
    pub hanging_progress: f32,
    /// `true` when the active monitor is occluded in TopBar / PeekBar mode (e.g. maximized window),
    /// suppressing the floating top gap so hovering from the top bar never flickers.
    pub is_maximized_topbar: bool,
    pub width: Spring1D,
    pub height: Spring1D,
    pub offset_y: Spring1D,
    pub corner_radius: Spring1D,
    pub opacity: Spring1D,
    pub faulted: bool,
    pub media: MediaSnapshot,
    pub media_art_revision: u64,
    pub hovered_button: Option<MediaButton>,
    pub is_seeking: bool,
    pub seek_hover: bool,
    pub seek_preview_ms: Option<u64>,
    pub spectrum_phase: f32,
    pub spectrum_accent_rgb: [f32; 3],
    /// Smoothly lerped album-art dominant color for the Media tab background radial gradient.
    pub media_ambient_rgb: [f32; 3],
    /// Smooth fade (`0.0..=1.0`) for the Media tab album-art radial gradient (resets to `0.0` when no art).
    pub media_ambient_alpha: f32,
    /// True while the pointer is hovering inside the expanded notch or Ask Gemini panel.
    pub expanded_hovered: bool,
    /// Smooth fade (`0.0..=1.0`) for the subtle bottom-right shortcut hint on hover.
    pub expanded_hover_alpha: f32,
    /// True while the pointer hovers the compact top-right Search (Spotlight) icon button.
    pub spotlight_corner_hovered: bool,
    pub gemini_corner_hovered: bool,
    pub spotlight_tooltip_alpha: f32,
    pub gemini_tooltip_alpha: f32,
    pub settings_corner_hovered: bool,
    pub home_corner_hovered: bool,
    pub clock_text: String,
    pub date_text: String,
    pub compact_date_short: String,
    pub compact_date_numeric: String,
    pub header_weekday: String,
    pub header_date_dmy: String,
    pub home_greeting: String,
    pub home_date_long: String,
    pub home_day_month: String,
    pub home_greeting_id: String,
    pub home_weekday_id: String,
    pub home_day_month_id: String,
    pub home_default_lycoduck_mode: LycoduckMode,
    /// Temporary manual preview override (`Wake Up` / `Productive` / `Sleep`); `None` follows system clock.
    pub home_lycoduck_override: Option<LycoduckMode>,
    pub hovered_home_card: Option<HomeCardHit>,
    /// Quick Control system snapshot rendered in `NotchSlide::Home` (Root & Sub-Views).
    pub qc: QuickControlSnapshot,
    /// Active page inside `NotchSlide::Home` (`Root`, `Wifi`, `Bluetooth`, or `AudioOutput`).
    pub home_subview: HomeSubView,
    /// Outgoing Home sub-view during slide+fade transition (`None` when settled).
    pub prev_home_subview: Option<HomeSubView>,
    /// Linear transition progress (`0.0..=1.0`, `1.0` when settled) for Root Home ↔ Sub-View.
    pub home_subview_anim_progress: f32,
    /// Transition direction (`+1.0` entering sub-view, `-1.0` returning to Root Home).
    pub home_subview_anim_dir: f32,
    /// Animated Quick Control tile fill (`0.0` = Off, `1.0` = On).
    pub qc_wifi_fill: f32,
    pub qc_bt_fill: f32,
    pub qc_dnd_fill: f32,
    pub qc_power_fill: f32,
    /// Floating contextual menu (`Forget` / `Properties`) opened via `(i)` or right-click on Wi-Fi row.
    pub wifi_context_menu: Option<WifiContextMenuState>,
    /// Vertical scroll offset (physical px) inside the Wi-Fi / Bluetooth / Audio sub-view body.
    pub home_subview_scroll_px: f32,
    /// Active Quick Control slider currently being dragged (`Brightness` or `Volume`).
    pub home_dragging_slider: Option<HomeSliderKind>,
    pub home_audio_drag: Option<crate::win32::system_status::AudioSessionKey>,
    pub home_mixer_open: bool,
    pub home_mixer_scroll_px: f32,
    home_mixer_extension: Spring1D,
    home_collapse_from_height: Option<f32>,
    home_row_offsets: HashMap<QuickControlRowId, f32>,
    home_reorder_progress: f32,
    /// SSID whose inline password box is currently expanded inside `HomeSubView::Wifi`.
    pub wifi_expanded_ssid: Option<String>,
    /// Passphrase typed into the inline Wi-Fi password input box.
    pub wifi_password_input: String,
    /// True while the inline Wi-Fi password input holds keyboard focus (holds hover-collapse).
    pub wifi_password_focused: bool,
    /// True when the user toggled the eye icon to reveal the Wi-Fi password plaintext.
    pub wifi_password_revealed: bool,
    /// Blink phase for the Wi-Fi password input caret.
    pub wifi_password_caret_visible: bool,
    /// Wall-clock start instant for the 24 fps Home Lycoduck sprite sheet (drift-free).
    pub home_anim_started_at: Instant,
    /// Timestamp when the Home slide was most recently entered or expanded (for staggered entrance).
    pub home_enter_started_at: Instant,
    pub battery: BatterySnapshot,
    pub lyrics_enabled: bool,
    pub lyrics_pinned_single: bool,
    pub lyrics_progress: f32,
    pub suppress_hover_expand_until_leave: bool,
    pub shrink_leave_grace_until: Option<Instant>,
    pub lyrics_status: LyricsStatus,
    pub lyrics_track_key: Option<String>,
    pub lyrics_active_line: Option<usize>,
    pub last_lyric_index: Option<usize>,
    pub prev_lyric_text: String,
    pub lyric_anim_progress: f32,
    pub lyric_anim_direction: i8,
    /// Wall-clock timestamp of the latest lyric line change (drives one-line pill marquee scroll).
    pub lyric_line_changed_at: Instant,
    pub monitor_logical_width: f32,
    pub monitor_logical_height: f32,
    pub spotlight_query: String,
    pub spotlight_cursor: usize,
    pub spotlight_results: Vec<SearchResult>,
    pub spotlight_selected_index: usize,
    pub spotlight_hovered_index: Option<usize>,
    pub spotlight_caret_visible: bool,
    pub spotlight_context_menu_open: bool,
    pub spotlight_max_results: usize,
    pub spotlight_opened_from_notch: bool,
    pub spotlight_back_hovered: bool,
    pub spotlight_close_hovered: bool,
    /// Smooth linear transition timeline (`0.0` = closed, `1.0` = Spotlight open) rendered with `ease_out_cubic`.
    pub spotlight_progress: f32,
    pub active_slide: NotchSlide,
    pub slide_offset: f32,
    /// Outgoing slide rendered during a horizontal tab transition (`None` when settled).
    pub prev_slide: Option<NotchSlide>,
    /// Linear transition progress (`0.0..=1.0`, `1.0` when settled) over `SLIDE_TRANSITION_DURATION_SECS`.
    pub slide_anim_progress: f32,
    /// Navigation direction (`+1.0` = moving right / next, `-1.0` = moving left / prev).
    pub slide_direction: f32,
    pub hovered_slide_nav: Option<SlideNavHit>,
    pub calendar_toggle_hovered: bool,
    pub add_task_hovered: bool,
    pub edit_task_hovered: bool,
    pub tasks: TaskStore,
    pub show_calendar: bool,
    pub calendar_view_mode: CalendarViewMode,
    pub calendar_progress: f32,
    pub show_sysmon: bool,
    pub sysmon_progress: f32,
    pub sysmon: SysMonSnapshot,
    /// Smooth `0.0` (`Month`) -> `1.0` (`Week`) transition timeline for the Todo calendar.
    pub calendar_week_progress: f32,
    pub is_adding_task: bool,
    pub is_editing_tasks: bool,
    pub task_scroll_offset: usize,
    pub new_task_title: String,
    pub new_task_color_index: usize,
    pub new_task_due_date: String,
    pub new_task_no_date: bool,
    pub calendar_year: i32,
    pub calendar_month: u32,
    pub selected_date: Option<String>,
    /// Read-only Google Calendar `.ics` occurrences normalized to WIB (`UTC+07:00`).
    pub ics_events: Vec<IcsEventInstance>,
    pub ics_synced_once: bool,
    /// Sorted uncompleted urgent deadlines (`<= H-7` in WIB, smallest `H-x` first).
    pub urgent_items_cache: Vec<AgendaItem>,
    pub highest_urgency: UrgencyPhase,
    pub last_auto_peek_at: Option<Instant>,
    pub peek_remaining_ms: u64,
    pub hovered_peek_hit: Option<UrgencyPeekHit>,
    /// Remaining duration (ms) for inline `"Done · Update di Google Tasks"` mini notice (pauses on hover).
    pub google_tasks_notice_remaining_ms: u64,
    pub google_tasks_link_hovered: bool,
    pub gcal_header_link_hovered: bool,
    /// Timer slide: total countdown duration selected via presets (seconds).
    pub timer_total_secs: u32,
    /// Timer slide: last computed remaining seconds (authoritative while paused).
    pub timer_remaining_secs: u32,
    pub timer_running: bool,
    /// Absolute deadline while running; remaining time is derived lazily so no busy tick is needed.
    pub timer_deadline: Option<Instant>,
    pub timer_finished: bool,
    pub timer_finished_at: Option<Instant>,
    /// One-shot flag consumed by `window.rs` to play the non-blocking completion alarm once.
    pub timer_alarm_pending: bool,
    /// Subtle 1 Hz blink toggle used when the countdown timer is paused in Idle/Compact mode.
    pub idle_timer_blink_phase: bool,
    pub hovered_timer_btn: Option<TimerHit>,
    /// Active inline-edited segment (`Hours` / `Minutes` / `Seconds`) when the Timer display is focused.
    pub timer_edit_segment: Option<TimerSegment>,
    pub timer_edit_hours: u8,
    pub timer_edit_mins: u8,
    pub timer_edit_secs: u8,
    /// Pending typed digits (`0..=2` ASCII digits) for the focused Timer segment.
    pub timer_edit_buf: String,
    /// Snapshot of `timer_remaining_secs` before entering inline edit mode so `Esc` restores it.
    pub timer_edit_orig_secs: u32,
    /// Notepad slide: multiline text buffer, autosaved (debounced) to `%APPDATA%\lyco-shell\notepad.txt`.
    pub notepad_text: String,
    /// Valid UTF-8 byte index of the active typing caret inside `notepad_text` (`0..=notepad_text.len()`).
    pub notes_cursor: usize,
    /// Optional UTF-8 byte anchor for active text selection (`anchor != notes_cursor`).
    pub notes_selection_anchor: Option<usize>,
    /// Monotonic revision bumped on every `notepad_text` edit for DirectWrite layout caching.
    pub notepad_revision: u64,
    /// `true` when `notepad_text` has unsaved changes awaiting debounced disk flush.
    pub notes_dirty: bool,
    /// Timestamp of the most recent edit to `notepad_text` (for debounce tracking).
    pub notes_last_edit: Option<Instant>,
    pub notepad_editing: bool,
    pub notepad_body_hovered: bool,
    /// Vertical scroll offset (in physical pixels) for the Notepad text viewport.
    pub notepad_scroll_y: f32,
    /// When `true`, `draw_notepad_slide` auto-scrolls the viewport to keep the caret visible.
    pub notepad_follow_caret: bool,
    /// Clipboard slide: most-recent-first text history (max `CLIPBOARD_HISTORY_MAX`).
    pub clipboard_history: Vec<String>,
    pub clipboard_scroll: usize,
    pub clipboard_hovered: Option<usize>,
    /// `(history_index, copied_at)` feedback badge shown briefly after re-copying an entry.
    pub clipboard_copied: Option<(usize, Instant)>,
    /// Path-only File Shelf entries; file contents are never loaded into memory.
    pub file_shelf: Vec<FileShelfItem>,
    pub file_shelf_scroll: usize,
    pub file_shelf_hovered: Option<usize>,
    pub file_shelf_remove_hovered: Option<usize>,
    pub file_shelf_feedback: Option<(String, Instant)>,
    pub drag_hover_active: bool,
    pub drag_drop_hold_until: Option<Instant>,
    pub drag_restore_mode: Option<NotchMode>,
    pub drag_restore_slide: Option<NotchSlide>,
    /// Gemini Translate slide state (languages, multiline text editor, undo/redo, async status).
    pub translate: TranslateState,
    /// Ask Gemini floating multi-turn chat state (`Alt + Shift + Space`).
    pub chat: ChatState,
    /// Continuous transition progress (`0.0` = notch surface, `1.0` = Ask Gemini floating panel).
    pub ask_gemini_progress: f32,
    /// `true` when cross-fading between an expanded notch slide (`MediaExpanded`/`LyricsSplit`) and `AskGemini`.
    pub ask_gemini_from_expanded: bool,
    /// Hover state for the minimalist `‹` back-to-notch chevron on the left of the Ask Gemini header.
    pub ask_gemini_back_hovered: bool,
    /// Latest incoming WhatsApp notification displayed in `NotchMode::WhatsAppToast`.
    pub whatsapp_toast: Option<WhatsAppNotification>,
    /// Remaining auto-hide duration (ms) for `NotchMode::WhatsAppToast` (pauses on hover).
    pub whatsapp_toast_remaining_ms: u64,
    /// Smooth cross-fade progress (`0.0` = Idle/Compact, `1.0` = WhatsAppToast).
    pub whatsapp_toast_progress: f32,
    /// Whether the pointer is hovering over the WhatsApp toast pill.
    pub whatsapp_toast_hovered: bool,
    /// `true` when the active WhatsApp toast woke the notch from `NotchMode::Hidden`
    /// (renders flush/non-floating at `y = 0` and restores the previous hidden state afterward).
    pub whatsapp_toast_from_hidden: bool,
    /// Previous `HiddenBehavior` to restore when the toast dismisses or expires.
    pub whatsapp_toast_restore_behavior: Option<HiddenBehavior>,
    /// Active battery event toast (`Charging`, `OnBattery`, `LowBattery`), reusing the
    /// Dynamic Island toast pill animation, hover-pause, and hidden-mode wake flow.
    pub active_battery_toast: Option<BatteryToastEvent>,
    /// Previous raw `ACLineStatus` (`0` = battery, `1` = AC) seeded at startup to avoid fake toasts.
    pub prev_ac_line_status: Option<u8>,
    /// Dynamic Windows DC low-battery level threshold (defaults to `20%`).
    pub low_battery_threshold_pct: u8,
    /// One-shot guard preventing repeated `Low Battery` toasts while below threshold on battery.
    pub low_battery_warned: bool,
    /// Active Timer Done toast payload (`Some(total_duration_secs)`).
    pub active_timer_toast: Option<u32>,
    /// Elapsed seconds since the Timer Done toast appeared (drives damped horizontal shake).
    pub timer_toast_elapsed_secs: f32,
    /// Wall-clock start instant for the active Timer Done toast (keeps shake phase drift-free).
    pub timer_toast_started_at: Option<Instant>,
    /// Continuous breathing phase clock (seconds, modulo `2.2s`) for WhatsApp green aura.
    pub whatsapp_toast_breath_secs: f32,
    /// Local Windows Screen Time (Activity Monitor) usage snapshot (Today + rolling 7-day Week).
    pub activity: ActivitySnapshot,
    /// Selected Screen Time filter (`Today` or `Week`).
    pub activity_range: ActivityRange,
    /// Hover target inside the Screen Time header (`Today · Week`).
    pub hovered_screen_time_hit: Option<ScreenTimeHit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileShelfItem {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: Option<u64>,
    pub is_folder: bool,
    /// Lowercase dot-prefixed format badge (e.g. `".png"`, `".mp4"`, `".exe"`, `".winmd"`).
    pub ext_badge: Option<String>,
    /// `true` when the item is a previewable image (`.png`, `.jpg`, `.jpeg`, `.webp`, `.bmp`, etc.).
    pub is_image: bool,
    /// `true` when backed by a temporary clipboard image file owned by `lyco-shell`.
    pub is_temp_clipboard_image: bool,
}

pub fn file_shelf_path_key(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

pub fn is_previewable_image_ext(ext_dot_lower: &str) -> bool {
    matches!(
        ext_dot_lower,
        ".png" | ".jpg" | ".jpeg" | ".webp" | ".bmp" | ".gif" | ".tif" | ".tiff" | ".ico"
    )
}

impl NotchState {
    pub fn new(cfg: &NotchConfig) -> Self {
        let (mode, hidden_behavior, initial_w, initial_h, initial_r, initial_opacity) =
            if cfg.enabled {
                (
                    NotchMode::Compact,
                    HiddenBehavior::PeekBar,
                    cfg.compact_width,
                    cfg.compact_height,
                    COMPACT_CORNER_RADIUS_DIP,
                    1.0,
                )
            } else {
                (
                    NotchMode::Hidden,
                    HiddenBehavior::CompletelyHidden,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                )
            };

        let (compact_date_short, compact_date_numeric) = format_local_compact_dates();
        let (header_weekday, header_date_dmy) = format_local_header_dates();
        let (
            home_greeting,
            home_date_long,
            home_day_month,
            home_greeting_id,
            home_weekday_id,
            home_day_month_id,
        ) = format_local_home_header();
        let home_default_lycoduck_mode = current_local_lycoduck_mode();
        let (today_y, today_m, today_d) = today_ymd();
        let today_iso = format_ymd(today_y, today_m, today_d);
        let tasks = TaskStore::load();
        let urgent_items_cache = build_urgent_items(&tasks, &[], today_wib_ymd());
        let highest_urgency = highest_urgency_phase(&urgent_items_cache);

        let initial_offset_y = if cfg.enabled && cfg.floating_pill {
            FLOATING_PILL_OFFSET_Y_DIP
        } else {
            0.0
        };

        let initial_notepad_text = load_notepad_text();
        let initial_notes_cursor = initial_notepad_text.len();

        Self {
            mode,
            hidden_behavior,
            overview_active: false,
            floating_pill: cfg.floating_pill,
            hanging_progress: if cfg.floating_pill { 0.0 } else { 1.0 },
            is_maximized_topbar: false,
            width: Spring1D::new(initial_w, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            height: Spring1D::new(initial_h, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            offset_y: Spring1D::new(initial_offset_y, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            corner_radius: Spring1D::new(initial_r, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            opacity: Spring1D::new(initial_opacity, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            faulted: false,
            media: MediaSnapshot::default(),
            media_art_revision: 0,
            hovered_button: None,
            is_seeking: false,
            seek_hover: false,
            seek_preview_ms: None,
            spectrum_phase: 0.0,
            spectrum_accent_rgb: DEFAULT_SPECTRUM_ACCENT_RGB,
            media_ambient_rgb: DEFAULT_SPECTRUM_ACCENT_RGB,
            media_ambient_alpha: 0.0,
            expanded_hovered: false,
            expanded_hover_alpha: 0.0,
            spotlight_corner_hovered: false,
            gemini_corner_hovered: false,
            spotlight_tooltip_alpha: 0.0,
            gemini_tooltip_alpha: 0.0,
            settings_corner_hovered: false,
            home_corner_hovered: false,
            clock_text: format_local_clock_hhmm(),
            date_text: format_local_date_str(),
            compact_date_short,
            compact_date_numeric,
            header_weekday,
            header_date_dmy,
            home_greeting,
            home_date_long,
            home_day_month,
            home_greeting_id,
            home_weekday_id,
            home_day_month_id,
            home_default_lycoduck_mode,
            home_lycoduck_override: LycoduckMode::from_setting(cfg.lycoduck_mode),
            hovered_home_card: None,
            qc: QuickControlSnapshot::default(),
            home_subview: HomeSubView::Root,
            prev_home_subview: None,
            home_subview_anim_progress: 1.0,
            home_subview_anim_dir: 1.0,
            qc_wifi_fill: 0.0,
            qc_bt_fill: 0.0,
            qc_dnd_fill: 0.0,
            qc_power_fill: 0.0,
            wifi_context_menu: None,
            home_subview_scroll_px: 0.0,
            home_dragging_slider: None,
            home_audio_drag: None,
            home_mixer_open: false,
            home_mixer_scroll_px: 0.0,
            home_mixer_extension: Spring1D::new(0.0, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            home_collapse_from_height: None,
            home_row_offsets: HashMap::new(),
            home_reorder_progress: 1.0,
            wifi_expanded_ssid: None,
            wifi_password_input: String::new(),
            wifi_password_focused: false,
            wifi_password_revealed: false,
            wifi_password_caret_visible: true,
            home_anim_started_at: Instant::now(),
            home_enter_started_at: Instant::now(),
            battery: BatterySnapshot::default(),
            lyrics_enabled: false,
            lyrics_pinned_single: false,
            lyrics_progress: 0.0,
            suppress_hover_expand_until_leave: false,
            shrink_leave_grace_until: None,
            lyrics_status: LyricsStatus::Idle,
            lyrics_track_key: None,
            lyrics_active_line: None,
            last_lyric_index: None,
            prev_lyric_text: String::new(),
            lyric_anim_progress: 1.0,
            lyric_anim_direction: 1,
            lyric_line_changed_at: Instant::now(),
            monitor_logical_width: DEFAULT_MONITOR_LOGICAL_WIDTH_DIP,
            monitor_logical_height: DEFAULT_MONITOR_LOGICAL_HEIGHT_DIP,
            spotlight_query: String::new(),
            spotlight_cursor: 0,
            spotlight_results: Vec::new(),
            spotlight_selected_index: 0,
            spotlight_hovered_index: None,
            spotlight_caret_visible: true,
            spotlight_context_menu_open: false,
            spotlight_max_results: SPOTLIGHT_MAX_VISIBLE_ROWS,
            spotlight_opened_from_notch: false,
            spotlight_back_hovered: false,
            spotlight_close_hovered: false,
            spotlight_progress: 0.0,
            active_slide: NotchSlide::Media,
            slide_offset: NotchSlide::Media.target_offset(),
            prev_slide: None,
            slide_anim_progress: 1.0,
            slide_direction: 1.0,
            hovered_slide_nav: None,
            calendar_toggle_hovered: false,
            add_task_hovered: false,
            edit_task_hovered: false,
            tasks,
            show_calendar: false,
            calendar_view_mode: CalendarViewMode::Month,
            calendar_progress: 0.0,
            show_sysmon: false,
            sysmon_progress: 0.0,
            sysmon: SysMonSnapshot::default(),
            calendar_week_progress: 0.0,
            is_adding_task: false,
            is_editing_tasks: false,
            task_scroll_offset: 0,
            new_task_title: String::new(),
            new_task_color_index: 0,
            new_task_due_date: today_iso,
            new_task_no_date: false,
            calendar_year: today_y,
            calendar_month: today_m,
            selected_date: None,
            ics_events: Vec::new(),
            ics_synced_once: false,
            urgent_items_cache,
            highest_urgency,
            last_auto_peek_at: None,
            peek_remaining_ms: 0,
            hovered_peek_hit: None,
            google_tasks_notice_remaining_ms: 0,
            google_tasks_link_hovered: false,
            gcal_header_link_hovered: false,
            timer_total_secs: TIMER_PRESETS_SECS[0],
            timer_remaining_secs: TIMER_PRESETS_SECS[0],
            timer_running: false,
            timer_deadline: None,
            timer_finished: false,
            timer_finished_at: None,
            timer_alarm_pending: false,
            idle_timer_blink_phase: false,
            hovered_timer_btn: None,
            timer_edit_segment: None,
            timer_edit_hours: 0,
            timer_edit_mins: (TIMER_PRESETS_SECS[0] / 60) as u8,
            timer_edit_secs: (TIMER_PRESETS_SECS[0] % 60) as u8,
            timer_edit_buf: String::new(),
            timer_edit_orig_secs: TIMER_PRESETS_SECS[0],
            notepad_text: initial_notepad_text,
            notes_cursor: initial_notes_cursor,
            notes_selection_anchor: None,
            notepad_revision: 0,
            notes_dirty: false,
            notes_last_edit: None,
            notepad_editing: false,
            notepad_body_hovered: false,
            notepad_scroll_y: 0.0,
            notepad_follow_caret: true,
            clipboard_history: Vec::new(),
            clipboard_scroll: 0,
            clipboard_hovered: None,
            clipboard_copied: None,
            file_shelf: Vec::new(),
            file_shelf_scroll: 0,
            file_shelf_hovered: None,
            file_shelf_remove_hovered: None,
            file_shelf_feedback: None,
            drag_hover_active: false,
            drag_drop_hold_until: None,
            drag_restore_mode: None,
            drag_restore_slide: None,
            translate: TranslateState::new(),
            chat: ChatState::new(),
            ask_gemini_progress: 0.0,
            ask_gemini_from_expanded: false,
            ask_gemini_back_hovered: false,
            whatsapp_toast: None,
            whatsapp_toast_remaining_ms: 0,
            whatsapp_toast_progress: 0.0,
            whatsapp_toast_hovered: false,
            whatsapp_toast_from_hidden: false,
            whatsapp_toast_restore_behavior: None,
            active_battery_toast: None,
            prev_ac_line_status: None,
            low_battery_threshold_pct: DEFAULT_LOW_BATTERY_THRESHOLD_PCT,
            low_battery_warned: false,
            active_timer_toast: None,
            timer_toast_elapsed_secs: 0.0,
            timer_toast_started_at: None,
            whatsapp_toast_breath_secs: 0.0,
            activity: ActivitySnapshot::default(),
            activity_range: ActivityRange::Today,
            hovered_screen_time_hit: None,
        }
    }

    /// Returns the locked logical width for `NotchMode::Compact` (identical for idle and active media).
    ///
    /// - Desktop without battery: `cfg.compact_width` (`164.0`)
    /// - `IconAndPercent`: `196.0`
    /// - `Icon`: `172.0`
    /// - `Percent`: `176.0`
    /// - `None`: compact width tailored to whether the left zone (media/date) is visible.
    pub fn compact_target_width_dip(&self, cfg: &NotchConfig) -> f32 {
        let bat_visible = self.battery.present && cfg.battery_display != BatteryDisplayMode::None;
        let left_visible = self.media.has_session
            || (self.battery.present && cfg.compact_date_format != CompactDateFormat::None);
        let base = if !bat_visible {
            if !left_visible {
                92.0
            } else if self.media.has_session {
                122.0
            } else {
                132.0
            }
        } else {
            let desired = match cfg.battery_display {
                BatteryDisplayMode::IconAndPercent => COMPACT_WIDTH_ICON_AND_PERCENT_DIP,
                BatteryDisplayMode::Icon => COMPACT_WIDTH_ICON_ONLY_DIP,
                BatteryDisplayMode::Percent => COMPACT_WIDTH_PERCENT_ONLY_DIP,
                BatteryDisplayMode::None => 132.0,
            };
            if cfg.compact_date_format == CompactDateFormat::None && !self.media.has_session {
                match cfg.battery_display {
                    BatteryDisplayMode::IconAndPercent => 140.0,
                    BatteryDisplayMode::Icon => 112.0,
                    BatteryDisplayMode::Percent => 120.0,
                    BatteryDisplayMode::None => 92.0,
                }
            } else {
                cfg.compact_width.max(desired)
            }
        };
        let with_urgency = if self.urgent_items_cache.is_empty() {
            base
        } else {
            base + COMPACT_URGENCY_EXTRA_WIDTH_DIP
        };
        if self.has_active_idle_timer() {
            if self.timer_remaining_now() >= 3600 {
                with_urgency + 26.0
            } else {
                with_urgency + 12.0
            }
        } else {
            with_urgency
        }
    }

    /// Updates `battery` snapshot. Returns `true` if any battery field changed.
    pub fn update_battery(&mut self, next: BatterySnapshot) -> bool {
        if self.battery != next {
            self.battery = next;
            true
        } else {
            false
        }
    }

    /// Re-syncs the `Compact` width spring target whenever media or battery presence changes.
    pub fn sync_compact_width(&mut self, cfg: &NotchConfig) {
        if self.mode == NotchMode::Compact {
            self.width.set_target(self.compact_target_width_dip(cfg));
        }
    }

    /// Active monitor work area expressed in effective-DIP units (`monitor DIP / UI_SCALE`),
    /// i.e. the largest pill that still fits on screen once pill DIP values are multiplied by
    /// the effective layout scale (`dpi_scale * UI_SCALE`).
    fn monitor_usable_logical_size_dip(&self) -> (f32, f32) {
        let mon_w = if self.monitor_logical_width.is_finite() && self.monitor_logical_width > 0.0 {
            self.monitor_logical_width
        } else {
            DEFAULT_MONITOR_LOGICAL_WIDTH_DIP
        };
        let mon_h = if self.monitor_logical_height.is_finite() && self.monitor_logical_height > 0.0 {
            self.monitor_logical_height
        } else {
            DEFAULT_MONITOR_LOGICAL_HEIGHT_DIP
        };
        (mon_w / UI_SCALE, mon_h / UI_SCALE)
    }

    /// Clamps a requested pill size (in effective DIPs) to the active monitor work area so an
    /// expanded pill never overshoots the screen after the global [`UI_SCALE`] upscale.
    fn clamp_pill_size_dip(&self, width_dip: f32, height_dip: f32, top_dip: f32) -> (f32, f32) {
        let (mon_w, mon_h) = self.monitor_usable_logical_size_dip();
        let max_w_dip = (mon_w - EXPANDED_MONITOR_MARGIN_X_DIP * 2.0).max(1.0);
        let max_h_dip = (mon_h - top_dip.max(0.0) - EXPANDED_MONITOR_MARGIN_BOTTOM_DIP).max(1.0);
        (
            safe_clamp_f32(width_dip, 0.0, max_w_dip),
            safe_clamp_f32(height_dip, 0.0, max_h_dip),
        )
    }

    /// Computes the logical width for `NotchMode::LyricsSingle`, clamped to `45%` of the
    /// active monitor's logical width and at least `cfg.compact_width`.
    pub fn lyrics_single_width_dip(&self, cfg: &NotchConfig) -> f32 {
        let (mon_w, _) = self.monitor_usable_logical_size_dip();
        let max_by_monitor = (mon_w * LYRICS_SINGLE_MONITOR_FRACTION).max(cfg.compact_width);
        LYRICS_SINGLE_MAX_WIDTH_DIP
            .min(max_by_monitor)
            .max(cfg.compact_width)
    }

    /// Returns `true` when one-line lyrics (`NotchMode::LyricsSingle`) should be displayed.
    ///
    /// - `Ready(lines)` (non-empty): `true` (widens smoothly to show the active lyric line).
    /// - `Loading`: preserves current mode (`true` only if already in `LyricsSingle`) so
    ///   skipping tracks never flickers collapse → re-expand while the fetch is in flight.
    /// - `NotFound` / `OfflineUnavailable` / `Idle` / empty `Ready`: `false`, falling back
    ///   smoothly to normal idle `Compact` width without clearing `lyrics_pinned_single`.
    pub fn should_show_lyrics_single(&self) -> bool {
        if !self.lyrics_enabled || !self.lyrics_pinned_single || !self.media.has_session {
            return false;
        }
        match &self.lyrics_status {
            LyricsStatus::Ready(lines) => !lines.is_empty(),
            LyricsStatus::Loading => self.mode == NotchMode::LyricsSingle,
            LyricsStatus::Idle | LyricsStatus::NotFound | LyricsStatus::OfflineUnavailable => false,
        }
    }

    /// Returns the un-hovered resting mode under the 2-flag lyrics state machine.
    ///
    /// If `lyrics_pinned_single` is active but no media session is playing or the current track
    /// has no available lyrics (`NotFound` / `OfflineUnavailable` / empty), temporarily displays
    /// normal idle `Compact` without clearing the pinned flag.
    pub fn resting_mode(&self) -> NotchMode {
        if self.should_show_lyrics_single() {
            NotchMode::LyricsSingle
        } else {
            NotchMode::Compact
        }
    }

    /// Returns the expanded hover mode under the 2-flag lyrics state machine.
    ///
    /// Only enters `NotchMode::LyricsSplit` when `active_slide == NotchSlide::Media`;
    /// otherwise expands directly into `NotchMode::MediaExpanded` so utility slides
    /// (such as `Timer`, `Tasks`, `Notepad`, `Clipboard`, `Translate`) always use their
    /// own deterministic dimensions instead of inheriting `LyricsSplit` width/height.
    pub fn hover_expand_mode(&self) -> NotchMode {
        if self.lyrics_enabled && self.active_slide == NotchSlide::Media {
            NotchMode::LyricsSplit
        } else {
            NotchMode::MediaExpanded
        }
    }

    /// Enables synced lyrics and opens `NotchMode::LyricsSplit` immediately.
    pub fn enable_lyrics_and_open_split(&mut self, cfg: &NotchConfig) {
        self.lyrics_enabled = true;
        self.active_slide = NotchSlide::Media;
        self.set_mode(NotchMode::LyricsSplit, cfg);
    }

    /// Pins single-line lyrics (`lyrics_pinned_single = true`) and shrinks to `LyricsSingle`
    /// (or `Compact` temporarily if no media session is active).
    ///
    /// Sets `suppress_hover_expand_until_leave = true` so subsequent `WM_MOUSEMOVE` events while
    /// the cursor is still over the shrinking notch do not immediately bounce back to `LyricsSplit`.
    ///
    /// Enforces invariant: `lyrics_pinned_single` can never become `true` when `lyrics_enabled == false`.
    pub fn pin_lyrics_single(&mut self, cfg: &NotchConfig) {
        if !self.lyrics_enabled {
            self.lyrics_pinned_single = false;
            return;
        }
        self.lyrics_pinned_single = true;
        self.suppress_hover_expand_until_leave = true;
        let next = self.resting_mode();
        self.set_mode(next, cfg);
    }

    /// Two-way toggle for one-line lyrics (`^` <-> `v`) from inside `LyricsSplit`:
    /// - OFF (`^`) -> ON (`v`): enables `lyrics_pinned_single` via `pin_lyrics_single`.
    /// - ON (`v`) -> OFF (`^`): disables `lyrics_pinned_single` only, keeping `LyricsSplit`
    ///   (extended lyrics panel) open; Notch will return to normal idle `Compact` on collapse.
    pub fn toggle_lyrics_single(&mut self, cfg: &NotchConfig) {
        if !self.lyrics_enabled {
            self.lyrics_pinned_single = false;
            return;
        }
        if self.lyrics_pinned_single {
            self.lyrics_pinned_single = false;
            self.suppress_hover_expand_until_leave = false;
        } else {
            self.pin_lyrics_single(cfg);
        }
    }

    /// Toggles synced lyrics from the media pane's `LyricsToggle` button:
    /// - When `lyrics_enabled == false`: enables lyrics and opens `LyricsSplit`.
    /// - When `lyrics_enabled == true`: closes lyrics and returns to `MediaExpanded` with a 300ms shrink grace.
    pub fn toggle_lyrics(&mut self, cfg: &NotchConfig) {
        if self.lyrics_enabled {
            self.close_lyrics(cfg);
        } else {
            self.enable_lyrics_and_open_split(cfg);
        }
    }

    /// Disables synced lyrics, resets both flags, arms a 300ms shrink leave-grace window,
    /// and returns to `NotchMode::MediaExpanded`.
    pub fn close_lyrics(&mut self, cfg: &NotchConfig) {
        self.lyrics_enabled = false;
        self.lyrics_pinned_single = false;
        self.suppress_hover_expand_until_leave = false;
        self.shrink_leave_grace_until = Some(Instant::now() + SHRINK_LEAVE_GRACE_DURATION);
        self.set_mode(NotchMode::MediaExpanded, cfg);
    }

    /// Handles hover entry from resting modes (`Compact` or `LyricsSingle`).
    /// No-op when `cfg.expand_on_hover == false` (click-to-expand mode).
    pub fn on_hover_enter(&mut self, cfg: &NotchConfig) {
        if !cfg.expand_on_hover
            || self.suppress_hover_expand_until_leave
            || self.is_home_subview_collapsing()
        {
            return;
        }
        if matches!(self.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
            let next = self.hover_expand_mode();
            self.set_mode(next, cfg);
        }
    }

    /// Handles left-click on the resting pill (`Compact` or `LyricsSingle`) when
    /// `cfg.expand_on_hover == false`. Returns `true` if the click expanded the notch.
    pub fn on_compact_click(&mut self, cfg: &NotchConfig) -> bool {
        if cfg.expand_on_hover {
            return false;
        }
        if matches!(self.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
            self.suppress_hover_expand_until_leave = false;
            let next = self.hover_expand_mode();
            self.set_mode(next, cfg);
            true
        } else {
            false
        }
    }

    /// True when the compact/idle notch or persistent Timer Done alert must stay visible
    /// (flush hanging mode) even when a normal maximized window is behind it:
    /// 1. Minimized/compact lyrics mode is actively showing lyrics, OR
    /// 2. A countdown timer is actively running (`timer_running`), OR
    /// 3. The persistent Timer Done toast (`active_timer_toast`) is awaiting user dismissal.
    pub fn should_stay_visible_on_maximized(&self) -> bool {
        self.should_show_lyrics_single()
            || self.timer_running
            || self.active_timer_toast.is_some()
    }

    /// Resolves occlusion hidden behavior for the current state and config.
    /// True fullscreen ALWAYS honors `resolve_occlusion_hidden_behavior` (`auto_hide_fullscreen`).
    /// Maximized windows stay visible in non-floating compact/idle mode when
    /// [`Self::should_stay_visible_on_maximized`] is `true`.
    pub fn effective_hidden_behavior(
        &self,
        occlusion: WindowOcclusion,
        cfg: &NotchConfig,
    ) -> Option<HiddenBehavior> {
        if occlusion == WindowOcclusion::Maximized && self.should_stay_visible_on_maximized() {
            return None;
        }
        resolve_occlusion_hidden_behavior(occlusion, cfg)
    }

    /// Returns `true` when a maximized window is detected on the target monitor so the Notch
    /// smoothly switches to `hanging` mode (flush at the top edge with concave ears), regardless
    /// of whether `auto_hide_maximized` folds it into a peek bar or keeps it visible.
    /// True fullscreen (`WindowOcclusion::Fullscreen`) is handled separately by `auto_hide_fullscreen`.
    pub fn should_force_non_floating_on_maximized(
        &self,
        occlusion: WindowOcclusion,
        _hidden_behavior: Option<HiddenBehavior>,
    ) -> bool {
        occlusion == WindowOcclusion::Maximized || occlusion == WindowOcclusion::Fullscreen
    }

    /// Handles cursor exit from the notch, resetting `suppress_hover_expand_until_leave` and
    /// collapsing expanded modes (`MediaExpanded` or `LyricsSplit`) back to the resting/occluded state.
    pub fn on_mouse_leave(&mut self, cfg: &NotchConfig, occlusion: WindowOcclusion) {
        self.suppress_hover_expand_until_leave = false;
        self.shrink_leave_grace_until = None;
        if self.is_home_subview_open() {
            return;
        }
        if matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            if let Some(behavior) = self.effective_hidden_behavior(occlusion, cfg) {
                self.set_hidden_with_behavior(behavior, cfg);
            } else {
                let next = self.resting_mode();
                self.set_mode(next, cfg);
            }
        }
    }

    /// Resolves whether pointer exit should wait for a delayed timer (`Some(delay_ms)`)
    /// or collapse immediately (`None` when `auto_collapse_delay_ms == 0`).
    pub fn collapse_delay_ms(cfg: &NotchConfig) -> Option<u64> {
        let ms = cfg.effective_auto_collapse_delay_ms();
        if ms == 0 { None } else { Some(ms) }
    }

    /// Updates `lyrics_active_line` from interpolated playback time plus `offset_ms`
    /// (clamped to `-5000..=5000` ms). Returns `true` if the active line index changed,
    /// capturing `prev_lyric_text` and resetting `lyric_anim_progress = 0.0` for smooth
    /// crossfade (`LyricsSingle`) and slide-up (`LyricsSplit`) transitions.
    pub fn sync_lyrics_line(&mut self, now: Instant, offset_ms: i64) -> bool {
        let clamped_offset = offset_ms.clamp(LYRICS_OFFSET_MIN_MS, LYRICS_OFFSET_MAX_MS);
        let next = match self.lyrics_status {
            LyricsStatus::Ready(ref lines) if self.media.has_session => {
                let pos_ms = self
                    .media
                    .interpolated_position_ms(now)
                    .saturating_add_signed(clamped_offset);
                active_line_index(lines, pos_ms)
            }
            _ => None,
        };
        if self.lyrics_active_line != next {
            let prev_idx = self.lyrics_active_line;
            self.prev_lyric_text = match (&self.lyrics_status, prev_idx) {
                (LyricsStatus::Ready(lines), Some(i)) => lines
                    .get(i)
                    .map(|l| l.text.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            self.last_lyric_index = prev_idx;
            self.lyric_anim_direction = match (prev_idx, next) {
                (Some(old_i), Some(new_i)) if new_i < old_i => -1,
                _ => 1,
            };
            self.lyric_anim_progress = 0.0;
            self.lyric_line_changed_at = now;
            self.lyrics_active_line = next;
            true
        } else {
            false
        }
    }

    /// Applies an asynchronous [`LyricsUpdate`] if it still matches `lyrics_track_key`.
    pub fn apply_lyrics_update(
        &mut self,
        update: LyricsUpdate,
        now: Instant,
        offset_ms: i64,
    ) -> bool {
        if self.lyrics_track_key.as_deref() != Some(update.track_key.as_str()) {
            return false;
        }
        self.lyrics_status = update.status;
        self.sync_lyrics_line(now, offset_ms);
        true
    }

    /// Suppresses the notch smoothly to `(0, 0, 0)` while `lyco-shell`'s Overview (`Win+Tab`)
    /// is active, and restores it smoothly according to `occlusion` when Overview closes.
    pub fn set_overview_active(
        &mut self,
        active: bool,
        cfg: &NotchConfig,
        occlusion: WindowOcclusion,
    ) {
        self.overview_active = active;
        if active {
            self.set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, cfg);
        } else if let Some(behavior) = self.effective_hidden_behavior(occlusion, cfg) {
            self.set_hidden_with_behavior(behavior, cfg);
        } else {
            let next = self.resting_mode();
            self.set_mode(next, cfg);
        }
    }

    /// Returns the pre-formatted short date label for `Compact` idle mode.
    pub fn compact_date_text(&self, fmt: CompactDateFormat) -> &str {
        match fmt {
            CompactDateFormat::DayMonthShort => &self.compact_date_short,
            CompactDateFormat::DayMonthNumeric => &self.compact_date_numeric,
            CompactDateFormat::None => "",
        }
    }

    /// Updates `clock_text` (and refreshes `date_text` & compact dates on minute rollover).
    /// Returns `true` on change.
    pub fn update_clock_text(&mut self, next: String) -> bool {
        if self.clock_text != next {
            self.clock_text = next;
            self.date_text = format_local_date_str();
            let (short, numeric) = format_local_compact_dates();
            self.compact_date_short = short;
            self.compact_date_numeric = numeric;
            let (weekday, dmy) = format_local_header_dates();
            self.header_weekday = weekday;
            self.header_date_dmy = dmy;
            let (
                home_greeting,
                home_date_long,
                home_day_month,
                home_greeting_id,
                home_weekday_id,
                home_day_month_id,
            ) = format_local_home_header();
            self.home_greeting = home_greeting;
            self.home_date_long = home_date_long;
            self.home_day_month = home_day_month;
            self.home_greeting_id = home_greeting_id;
            self.home_weekday_id = home_weekday_id;
            self.home_day_month_id = home_day_month_id;
            self.home_default_lycoduck_mode = current_local_lycoduck_mode();
            true
        } else {
            false
        }
    }

    /// Transitions to `NotchMode::Hidden` using the specified retraction `behavior`.
    pub fn set_hidden_with_behavior(&mut self, behavior: HiddenBehavior, cfg: &NotchConfig) {
        self.hidden_behavior = if cfg.enabled {
            behavior
        } else {
            HiddenBehavior::CompletelyHidden
        };
        self.set_mode(NotchMode::Hidden, cfg);
    }

    pub fn set_mode(&mut self, mode: NotchMode, cfg: &NotchConfig) {
        let prev_mode = self.mode;
        let was_spotlight = prev_mode == NotchMode::Spotlight;
        // Never allow `LyricsSplit` dimensions to apply to non-Media slides (e.g. `Timer`).
        let mode = if mode == NotchMode::LyricsSplit && self.active_slide != NotchSlide::Media {
            NotchMode::MediaExpanded
        } else {
            mode
        };
        if mode == NotchMode::AskGemini && prev_mode != NotchMode::AskGemini {
            self.ask_gemini_from_expanded =
                matches!(prev_mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit);
        } else if prev_mode == NotchMode::AskGemini && mode != NotchMode::AskGemini {
            self.ask_gemini_from_expanded =
                matches!(mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit);
        }
        if mode == NotchMode::MediaExpanded
            && !matches!(prev_mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit)
            && self.active_slide == NotchSlide::Home
        {
            self.home_enter_started_at = Instant::now();
        }
        let collapsing = cfg.enabled
            && !self.faulted
            && matches!(
                mode,
                NotchMode::Compact | NotchMode::LyricsSingle | NotchMode::Hidden
            );
        if collapsing && self.is_home_subview_open() {
            self.begin_home_subview_collapse();
        } else if mode == NotchMode::AskGemini && self.is_home_subview_open() {
            self.freeze_home_subview_for_exit();
        } else if prev_mode == NotchMode::AskGemini
            && mode != NotchMode::AskGemini
            && self.active_slide == NotchSlide::Home
            && self.home_subview != HomeSubView::Root
        {
            self.finish_home_subview_exit();
        } else if !collapsing && self.is_home_subview_collapsing() {
            // An explicit open or a different presentation interrupts the outgoing animation.
            self.finish_home_subview_exit();
        }
        self.mode = mode;
        self.floating_pill = cfg.floating_pill;
        if !matches!(mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            self.hovered_button = None;
            self.hovered_slide_nav = None;
            self.calendar_toggle_hovered = false;
            self.gcal_header_link_hovered = false;
            self.is_seeking = false;
            self.seek_hover = false;
            self.seek_preview_ms = None;
            self.is_adding_task = false;
            self.is_editing_tasks = false;
            self.new_task_title.clear();
            self.notepad_editing = false;
            self.notes_selection_anchor = None;
            self.flush_notepad_if_dirty();
            self.translate.editing = false;
            self.translate.anchor_char_idx = None;
            self.translate.hovered_hit = None;
            self.hovered_screen_time_hit = None;
            let fading_out_home = (collapsing || mode == NotchMode::AskGemini)
                && self.is_home_subview_leaving_tab();
            if !self.is_home_subview_collapsing() && !fading_out_home {
                self.reset_home_subview();
            }
        }
        if mode != NotchMode::UrgencyPeek {
            self.hovered_peek_hit = None;
            self.peek_remaining_ms = 0;
        }
        if mode != NotchMode::WhatsAppToast {
            self.whatsapp_toast_hovered = false;
            self.whatsapp_toast_remaining_ms = 0;
            self.active_battery_toast = None;
            self.active_timer_toast = None;
            if mode != NotchMode::Hidden {
                self.whatsapp_toast_from_hidden = false;
                self.whatsapp_toast_restore_behavior = None;
            }
        }
        if mode != NotchMode::AskGemini {
            self.chat.hovered_hit = None;
            self.chat.anchor_char_idx = None;
            self.ask_gemini_back_hovered = false;
        }
        if was_spotlight && mode != NotchMode::Spotlight {
            self.clear_spotlight();
        }

        let (target_width, target_height, target_radius, target_opacity) = match mode {
            NotchMode::Hidden => {
                if !cfg.enabled {
                    (0.0, 0.0, 0.0, 0.0)
                } else {
                    match self.hidden_behavior {
                        HiddenBehavior::PeekBar => {
                            (PEEK_WIDTH_DIP, PEEK_HEIGHT_DIP, PEEK_HEIGHT_DIP, PEEK_OPACITY)
                        }
                        HiddenBehavior::InvisibleHoverable | HiddenBehavior::CompletelyHidden => {
                            (0.0, 0.0, 0.0, 0.0)
                        }
                    }
                }
            }
            NotchMode::Compact => (
                self.compact_target_width_dip(cfg),
                cfg.compact_height,
                COMPACT_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::UrgencyPeek => (
                URGENCY_PEEK_WIDTH_DIP,
                self.urgency_peek_target_height_dip(),
                URGENCY_PEEK_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::WhatsAppToast => {
                let (w, h) = self.whatsapp_toast_target_size_dip(cfg);
                let r = if self.active_timer_toast.is_some() {
                    TIMER_TOAST_CORNER_RADIUS_DIP
                } else {
                    WHATSAPP_TOAST_CORNER_RADIUS_DIP
                };
                (w, h, r, 1.0)
            }
            NotchMode::LyricsSingle => (
                self.lyrics_single_width_dip(cfg),
                cfg.compact_height,
                COMPACT_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::MediaExpanded | NotchMode::Utility(_) => match self.active_slide {
                NotchSlide::Home => (
                    HOME_SLIDE_WIDTH_DIP,
                    HOME_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Tasks => {
                    if self.show_calendar {
                        (
                            TASKS_CALENDAR_WIDTH_DIP,
                            TASKS_CALENDAR_HEIGHT_DIP,
                            EXPANDED_CORNER_RADIUS_DIP,
                            1.0,
                        )
                    } else {
                        (
                            TASKS_DEFAULT_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                            TASKS_DEFAULT_HEIGHT_DIP,
                            EXPANDED_CORNER_RADIUS_DIP,
                            1.0,
                        )
                    }
                }
                NotchSlide::Timer => (
                    TIMER_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                    TIMER_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Notepad => (
                    NOTEPAD_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                    NOTEPAD_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Clipboard => (
                    CLIPBOARD_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                    if self.file_shelf.is_empty() {
                        CLIPBOARD_SLIDE_HEIGHT_DIP
                    } else {
                        CLIPBOARD_SLIDE_POPULATED_HEIGHT_DIP
                    },
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Translate => (
                    TRANSLATE_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                    TRANSLATE_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::ScreenTime => {
                    if self.show_sysmon {
                        (
                            SCREEN_TIME_SYSMON_WIDTH_DIP,
                            SCREEN_TIME_SLIDE_HEIGHT_DIP,
                            EXPANDED_CORNER_RADIUS_DIP,
                            1.0,
                        )
                    } else {
                        (
                            SCREEN_TIME_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                            SCREEN_TIME_SLIDE_HEIGHT_DIP,
                            EXPANDED_CORNER_RADIUS_DIP,
                            1.0,
                        )
                    }
                }
                NotchSlide::Media => (
                    cfg.expanded_width
                        .max(EXPANDED_MEDIA_WIDTH_DIP)
                        .max(MIN_EXPANDED_HEADER_WIDTH_DIP),
                    (cfg.expanded_height
                        + EXPANDED_STATUS_STRIP_EXTRA_H_DIP
                        + EXPANDED_SEEK_BAR_EXTRA_H_DIP)
                        .max(EXPANDED_MEDIA_HEIGHT_DIP),
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
            },
            NotchMode::LyricsSplit => (
                LYRICS_SPLIT_WIDTH_DIP,
                LYRICS_SPLIT_HEIGHT_DIP,
                EXPANDED_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::Spotlight => (
                SPOTLIGHT_WIDTH_DIP,
                self.spotlight_target_height_dip(),
                SPOTLIGHT_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::AskGemini => (
                ASK_GEMINI_WIDTH_DIP,
                self.ask_gemini_target_height_dip(),
                ASK_GEMINI_CORNER_RADIUS_DIP,
                1.0,
            ),
        };

        let target_offset_y = match mode {
            NotchMode::Spotlight => SPOTLIGHT_OFFSET_Y_DIP,
            NotchMode::AskGemini => ASK_GEMINI_OFFSET_Y_DIP,
            NotchMode::WhatsAppToast if self.whatsapp_toast_from_hidden => 0.0,
            _ => self.effective_floating_offset_y_dip(),
        };

        self.width.set_target(target_width);
        self.height.set_target(target_height);
        self.offset_y.set_target(target_offset_y);
        self.corner_radius.set_target(target_radius);
        self.opacity.set_target(target_opacity);
    }

    /// Switches the active expanded carousel slide and updates dimensions.
    pub fn set_slide(&mut self, slide: NotchSlide, cfg: &NotchConfig) {
        if self.active_slide == slide {
            return;
        }
        let dir = if slide.index() > self.active_slide.index() {
            1.0
        } else {
            -1.0
        };
        self.set_slide_with_direction(slide, dir, cfg);
    }

    /// Switches the active expanded carousel slide with an explicit horizontal direction
    /// (`+1.0` moving right / next, `-1.0` moving left / prev) so wrap-around animates naturally.
    pub fn set_slide_with_direction(
        &mut self,
        slide: NotchSlide,
        direction: f32,
        cfg: &NotchConfig,
    ) {
        if self.active_slide == slide {
            return;
        }
        let leaving_home = self.is_home_subview_open();
        if leaving_home {
            self.freeze_home_subview_for_exit();
        } else if self.is_home_subview_leaving_tab() {
            if slide == NotchSlide::Home
                && matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit)
            {
                // Reverse before Home disappears. Transfer the visible extension back to the Mixer.
                self.width.value = (self.width.value - self.home_mixer_extension.value).max(0.0);
                self.update_home_mixer_target();
            } else {
                self.finish_home_subview_exit();
            }
        }
        self.prev_slide = Some(self.active_slide);
        self.slide_direction = if direction < 0.0 { -1.0 } else { 1.0 };
        self.slide_anim_progress = 0.0;
        self.active_slide = slide;
        if slide == NotchSlide::Home {
            self.home_enter_started_at = Instant::now();
        }
        self.hovered_button = None;
        self.is_seeking = false;
        self.seek_hover = false;
        self.seek_preview_ms = None;
        if slide != NotchSlide::Tasks {
            self.is_adding_task = false;
            self.is_editing_tasks = false;
            self.new_task_title.clear();
        }
        if slide != NotchSlide::Timer && self.timer_edit_segment.is_some() {
            self.timer_commit_edit();
        }
        if slide != NotchSlide::Notepad {
            self.notepad_editing = false;
            self.notes_selection_anchor = None;
            self.flush_notepad_if_dirty();
        }
        if slide != NotchSlide::Translate {
            self.translate.editing = false;
            self.translate.anchor_char_idx = None;
            self.translate.hovered_hit = None;
            self.translate.close_dropdown();
        }
        if slide != NotchSlide::ScreenTime {
            self.hovered_screen_time_hit = None;
        }
        if slide != NotchSlide::Home {
            self.hovered_home_card = None;
            if !leaving_home && !self.is_home_subview_collapsing() {
                self.reset_home_subview();
            }
        }
        if matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            let next_mode = self.hover_expand_mode();
            self.set_mode(next_mode, cfg);
        }
    }

    pub fn next_slide(&mut self, cfg: &NotchConfig) {
        let next = match self.active_slide.pill_index() {
            Some(pi) => NotchSlide::PILL_SLIDES[(pi + 1) % NotchSlide::PILL_COUNT],
            None => NotchSlide::PILL_SLIDES[0],
        };
        self.set_slide_with_direction(next, 1.0, cfg);
    }

    pub fn prev_slide(&mut self, cfg: &NotchConfig) {
        let prev = match self.active_slide.pill_index() {
            Some(pi) => {
                NotchSlide::PILL_SLIDES[(pi + NotchSlide::PILL_COUNT - 1) % NotchSlide::PILL_COUNT]
            }
            None => NotchSlide::PILL_SLIDES[NotchSlide::PILL_COUNT - 1],
        };
        self.set_slide_with_direction(prev, -1.0, cfg);
    }

    /// Returns `true` when the inline HH/MM/SS Timer duration input holds keyboard focus.
    pub fn is_timer_editing(&self) -> bool {
        self.mode == NotchMode::MediaExpanded
            && self.active_slide == NotchSlide::Timer
            && !self.timer_running
            && self.timer_edit_segment.is_some()
    }

    /// Returns `(hours, minutes, seconds)` for the Timer slide display (live edit values while
    /// focused, otherwise derived from `timer_remaining_now()`).
    pub fn timer_display_hms(&self) -> (u8, u8, u8) {
        if self.timer_edit_segment.is_some() {
            return (
                self.timer_edit_hours,
                self.timer_edit_mins,
                self.timer_edit_secs,
            );
        }
        let remaining = self.timer_remaining_now().min(TIMER_MAX_SECS);
        let hrs = (remaining / 3600).min(99) as u8;
        let mins = ((remaining % 3600) / 60) as u8;
        let secs = (remaining % 60) as u8;
        (hrs, mins, secs)
    }

    fn timer_flush_active_segment_buf(&mut self) {
        let Some(seg) = self.timer_edit_segment else {
            return;
        };
        if !self.timer_edit_buf.is_empty() {
            let raw = self.timer_edit_buf.parse::<u8>().unwrap_or(0);
            match seg {
                TimerSegment::Hours => self.timer_edit_hours = raw.min(99),
                TimerSegment::Minutes => self.timer_edit_mins = raw.min(59),
                TimerSegment::Seconds => self.timer_edit_secs = raw.min(59),
            }
            self.timer_edit_buf.clear();
        }
    }

    /// Enters or switches inline edit mode on `segment` when the Timer is stopped/idle.
    /// Returns `false` if the Timer is currently running.
    pub fn timer_begin_edit(&mut self, segment: TimerSegment) -> bool {
        if self.timer_running {
            return false;
        }
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
        self.active_timer_toast = None;
        if self.timer_edit_segment.is_none() {
            let remaining = self.timer_remaining_now().min(TIMER_MAX_SECS);
            self.timer_edit_orig_secs = remaining;
            self.timer_edit_hours = (remaining / 3600).min(99) as u8;
            self.timer_edit_mins = ((remaining % 3600) / 60) as u8;
            self.timer_edit_secs = (remaining % 60) as u8;
            self.timer_edit_buf.clear();
        } else {
            self.timer_flush_active_segment_buf();
        }
        self.timer_edit_segment = Some(segment);
        true
    }

    /// Moves keyboard focus to the next (`forward = true`) or previous (`forward = false`) segment.
    pub fn timer_edit_step_segment(&mut self, forward: bool) {
        let Some(seg) = self.timer_edit_segment else {
            return;
        };
        self.timer_flush_active_segment_buf();
        self.timer_edit_segment = Some(if forward { seg.next() } else { seg.prev() });
    }

    /// Appends an ASCII digit `'0'..='9'` into the focused Timer segment, clamping valid bounds
    /// (`00..=59` for minutes/seconds, `00..=99` for hours) and advancing to the next segment
    /// once 2 digits are entered.
    pub fn timer_edit_push_digit(&mut self, digit: char) -> bool {
        if !digit.is_ascii_digit() {
            return false;
        }
        let Some(seg) = self.timer_edit_segment else {
            return false;
        };
        if self.timer_edit_buf.len() >= 2 {
            self.timer_edit_buf.clear();
        }
        self.timer_edit_buf.push(digit);
        let raw = self.timer_edit_buf.parse::<u8>().unwrap_or(0);
        let clamped = match seg {
            TimerSegment::Hours => raw.min(99),
            TimerSegment::Minutes | TimerSegment::Seconds => raw.min(59),
        };
        match seg {
            TimerSegment::Hours => self.timer_edit_hours = clamped,
            TimerSegment::Minutes => self.timer_edit_mins = clamped,
            TimerSegment::Seconds => self.timer_edit_secs = clamped,
        }
        if self.timer_edit_buf.len() == 2 {
            self.timer_edit_buf.clear();
            match seg {
                TimerSegment::Hours => self.timer_edit_segment = Some(TimerSegment::Minutes),
                TimerSegment::Minutes => self.timer_edit_segment = Some(TimerSegment::Seconds),
                TimerSegment::Seconds => {}
            }
        }
        true
    }

    /// Handles `Backspace` inside the focused Timer segment.
    pub fn timer_edit_backspace(&mut self) -> bool {
        let Some(seg) = self.timer_edit_segment else {
            return false;
        };
        if !self.timer_edit_buf.is_empty() {
            self.timer_edit_buf.pop();
            let val = self.timer_edit_buf.parse::<u8>().unwrap_or(0);
            match seg {
                TimerSegment::Hours => self.timer_edit_hours = val.min(99),
                TimerSegment::Minutes => self.timer_edit_mins = val.min(59),
                TimerSegment::Seconds => self.timer_edit_secs = val.min(59),
            }
            return true;
        }
        let cur_val = match seg {
            TimerSegment::Hours => &mut self.timer_edit_hours,
            TimerSegment::Minutes => &mut self.timer_edit_mins,
            TimerSegment::Seconds => &mut self.timer_edit_secs,
        };
        if *cur_val > 0 {
            *cur_val = 0;
        } else {
            self.timer_edit_segment = Some(seg.prev());
        }
        true
    }

    /// Commits the edited HH:MM:SS duration (clamped to valid ranges), exits edit mode, and
    /// returns the committed total seconds.
    pub fn timer_commit_edit(&mut self) -> u32 {
        if self.timer_edit_segment.is_none() {
            return self.timer_remaining_secs;
        }
        self.timer_flush_active_segment_buf();
        let h = self.timer_edit_hours.min(99) as u32;
        let m = self.timer_edit_mins.min(59) as u32;
        let s = self.timer_edit_secs.min(59) as u32;
        let total = (h * 3600 + m * 60 + s).min(TIMER_MAX_SECS);
        self.timer_edit_segment = None;
        self.timer_edit_buf.clear();
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
        self.active_timer_toast = None;
        self.timer_total_secs = total;
        self.timer_remaining_secs = total;
        total
    }

    /// Cancels inline edit mode and restores the duration from before editing started.
    pub fn timer_cancel_edit(&mut self) {
        if self.timer_edit_segment.is_none() {
            return;
        }
        self.timer_edit_segment = None;
        self.timer_edit_buf.clear();
        self.timer_remaining_secs = self.timer_edit_orig_secs.min(TIMER_MAX_SECS);
        if self.timer_total_secs == 0 {
            self.timer_total_secs = self.timer_remaining_secs;
        }
    }

    /// Selects a quick preset and stops any running countdown or finished alert.
    pub fn timer_set_preset(&mut self, secs: u32) {
        let clamped = secs.min(TIMER_MAX_SECS);
        self.timer_edit_segment = None;
        self.timer_edit_buf.clear();
        self.timer_running = false;
        self.timer_deadline = None;
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
        self.active_timer_toast = None;
        self.timer_total_secs = clamped;
        self.timer_remaining_secs = clamped;
    }

    /// Adjusts the timer by `delta` signed seconds when stopped/reset (clamped `0..=TIMER_MAX_SECS`).
    /// Returns `false` if the timer is currently running.
    pub fn timer_adjust_secs(&mut self, delta: i32) -> bool {
        if self.timer_running {
            return false;
        }
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
        self.active_timer_toast = None;
        let next = (self.timer_remaining_secs as i64)
            .saturating_add(delta as i64)
            .max(0)
            .min(TIMER_MAX_SECS as i64) as u32;
        self.timer_remaining_secs = next;
        self.timer_total_secs = next;
        true
    }

    /// Start / pause / resume / restart toggle.
    pub fn timer_toggle(&mut self) {
        if self.timer_running {
            self.timer_remaining_secs = self.timer_remaining_now();
            self.timer_running = false;
            self.timer_deadline = None;
            return;
        }
        if self.timer_finished {
            self.timer_finished = false;
            self.timer_finished_at = None;
            self.timer_alarm_pending = false;
            self.active_timer_toast = None;
            self.timer_remaining_secs = self.timer_total_secs;
        }
        if self.timer_remaining_secs > 0 {
            self.timer_finished = false;
            self.timer_finished_at = None;
            self.timer_alarm_pending = false;
            self.active_timer_toast = None;
            self.timer_deadline =
                Some(Instant::now() + Duration::from_secs(self.timer_remaining_secs as u64));
            self.timer_running = true;
        }
    }

    pub fn timer_reset(&mut self) {
        self.timer_running = false;
        self.timer_deadline = None;
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
        self.active_timer_toast = None;
        self.timer_remaining_secs = self.timer_total_secs;
    }

    /// Consumes the one-shot completion alarm trigger so audio plays once per countdown.
    pub fn take_timer_alarm(&mut self) -> bool {
        let pending = self.timer_alarm_pending;
        self.timer_alarm_pending = false;
        pending
    }

    fn timer_remaining_at(&self, now: Instant) -> u32 {
        if self.timer_running {
            if let Some(deadline) = self.timer_deadline {
                let secs = deadline.saturating_duration_since(now).as_secs_f32().ceil();
                return safe_clamp_f32(secs, 0.0, u32::MAX as f32) as u32;
            }
        }
        self.timer_remaining_secs
    }

    /// Remaining whole seconds for display (derived lazily from the deadline while running).
    pub fn timer_remaining_now(&self) -> u32 {
        self.timer_remaining_at(Instant::now())
    }

    /// Refreshes the cached remaining seconds; auto-stops at zero and arms the finished alert.
    /// Returns `true` when the displayed value changed.
    pub fn timer_tick(&mut self, now: Instant) -> bool {
        if !self.timer_running {
            return false;
        }
        let remaining = self.timer_remaining_at(now);
        let changed = remaining != self.timer_remaining_secs;
        self.timer_remaining_secs = remaining;
        if remaining == 0 {
            self.timer_running = false;
            self.timer_deadline = None;
            self.timer_finished = true;
            self.timer_finished_at = Some(now);
            self.timer_alarm_pending = true;
        }
        changed
    }

    /// Returns `true` when the countdown timer is actively running or paused mid-countdown
    /// (not finished and not reset back to `timer_total_secs`).
    pub fn has_active_idle_timer(&self) -> bool {
        if self.timer_finished {
            return false;
        }
        if self.timer_running {
            return self.timer_remaining_now() > 0;
        }
        self.timer_remaining_secs > 0 && self.timer_remaining_secs < self.timer_total_secs
    }

    /// `MM:SS` countdown label (or `HH:MM:SS` when >= 1 hour) for the Idle/Compact notch.
    pub fn idle_timer_display_text(&self) -> String {
        let remaining = self.timer_remaining_now();
        if remaining >= 3600 {
            let hrs = remaining / 3600;
            let mins = (remaining % 3600) / 60;
            let secs = remaining % 60;
            format!("{hrs:02}:{mins:02}:{secs:02}")
        } else {
            format!("{:02}:{:02}", remaining / 60, remaining % 60)
        }
    }

    /// `MM:SS` countdown label (or `HH:MM:SS` when >= 60 minutes) for the Timer slide.
    pub fn timer_display_text(&self) -> String {
        let remaining = self.timer_remaining_now();
        if remaining >= 3600 {
            let hrs = remaining / 3600;
            let mins = (remaining % 3600) / 60;
            let secs = remaining % 60;
            format!("{hrs}:{mins:02}:{secs:02}")
        } else {
            format!("{:02}:{:02}", remaining / 60, remaining % 60)
        }
    }

    /// Lightweight animation cadence while the Timer page is visible and counting down or ringing.
    pub fn should_animate_timer(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && (self.timer_running || self.timer_finished)
            && self.mode == NotchMode::MediaExpanded
            && self.active_slide == NotchSlide::Timer
    }

    /// Lightweight animation cadence while the Ask Gemini panel is waiting for a Gemini API reply.
    pub fn should_animate_chat(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.mode == NotchMode::AskGemini
            && self.chat.status == ChatStatus::Loading
    }

    /// Computes dynamic target height (in DIPs) for `NotchMode::AskGemini`:
    /// - Empty session: sleek Spotlight-style floating input bar + thin footer (`~80..114` DIP).
    /// - Active conversation: expands smoothly to fit recent messages (`~268..418` DIP).
    pub fn ask_gemini_target_height_dip(&self) -> f32 {
        let extra_lines = self.chat.input_line_estimate().saturating_sub(1) as f32;
        let input_h =
            ASK_GEMINI_INPUT_BASE_H_DIP + extra_lines * ASK_GEMINI_INPUT_LINE_EXTRA_H_DIP;
        if !self.chat.has_conversation() {
            return input_h + ASK_GEMINI_FOOTER_H_DIP;
        }

        let mut est_chat_h = 16.0f32;
        for msg in &self.chat.messages {
            let line_count = msg
                .display_text
                .lines()
                .map(|l| ((l.chars().count().max(1) + 55) / 56) as f32)
                .sum::<f32>()
                .max(1.0);
            match msg.role {
                super::chat::ChatRole::User => {
                    est_chat_h += 38.0 + line_count * 17.0;
                }
                super::chat::ChatRole::Model => {
                    est_chat_h += 62.0 + line_count * 17.5;
                }
            }
        }
        if self.chat.status == ChatStatus::Loading {
            est_chat_h += 54.0;
        }

        let clamped_chat_h = safe_clamp_f32(
            est_chat_h,
            ASK_GEMINI_MIN_CHAT_H_DIP,
            ASK_GEMINI_MAX_CHAT_H_DIP,
        );
        input_h + clamped_chat_h + ASK_GEMINI_FOOTER_H_DIP
    }

    pub fn sync_ask_gemini_height(&mut self) {
        if self.mode == NotchMode::AskGemini {
            self.height.set_target(self.ask_gemini_target_height_dip());
        }
    }

    /// Lightweight animation cadence while the Translate page is waiting for a Gemini API response.
    pub fn should_animate_translate(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.mode == NotchMode::MediaExpanded
            && self.active_slide == NotchSlide::Translate
            && self.translate.status == TranslateStatus::Loading
    }

    fn snap_notepad_byte(&self, pos: usize) -> usize {
        let mut c = pos.min(self.notepad_text.len());
        while c > 0 && !self.notepad_text.is_char_boundary(c) {
            c -= 1;
        }
        c
    }

    fn clamp_notepad_cursor(&mut self) {
        self.notes_cursor = self.snap_notepad_byte(self.notes_cursor);
        if let Some(a) = self.notes_selection_anchor {
            self.notes_selection_anchor = Some(self.snap_notepad_byte(a));
        }
    }

    /// Returns the active selected UTF-8 byte range `(start, end)` when `anchor != cursor`.
    pub fn notepad_selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.snap_notepad_byte(self.notes_selection_anchor?);
        let cur = self.snap_notepad_byte(self.notes_cursor);
        if anchor == cur {
            None
        } else {
            Some((anchor.min(cur), anchor.max(cur)))
        }
    }

    /// Returns the currently selected text slice, if any.
    pub fn notepad_selected_text(&self) -> Option<&str> {
        let (start, end) = self.notepad_selection_range()?;
        self.notepad_text.get(start..end)
    }

    /// UTF-16 code-unit offset of `notes_cursor` for DirectWrite `HitTestTextPosition`.
    pub fn notepad_cursor_utf16_offset(&self) -> u32 {
        let c = self.snap_notepad_byte(self.notes_cursor);
        self.notepad_text[..c]
            .chars()
            .map(|ch| ch.len_utf16() as u32)
            .sum()
    }

    /// UTF-16 `(start, length)` selection range for DirectWrite `HitTestTextRange`.
    pub fn notepad_selection_utf16_range(&self) -> Option<(u32, u32)> {
        let (start, end) = self.notepad_selection_range()?;
        let start_u16: u32 = self.notepad_text[..start]
            .chars()
            .map(|ch| ch.len_utf16() as u32)
            .sum();
        let len_u16: u32 = self.notepad_text[start..end]
            .chars()
            .map(|ch| ch.len_utf16() as u32)
            .sum();
        if len_u16 > 0 {
            Some((start_u16, len_u16))
        } else {
            None
        }
    }

    /// Selects the entire notepad buffer (`Ctrl+A`).
    pub fn notepad_select_all(&mut self) -> bool {
        let len = self.notepad_text.len();
        if len == 0 {
            let changed = self.notes_selection_anchor.is_some();
            self.notes_selection_anchor = None;
            self.notes_cursor = 0;
            return changed;
        }
        let changed = self.notes_selection_anchor != Some(0) || self.notes_cursor != len;
        self.notes_selection_anchor = Some(0);
        self.notes_cursor = len;
        changed
    }

    /// Deletes the active selection if non-empty and moves caret to selection start.
    pub fn notepad_delete_selection(&mut self) -> bool {
        self.clamp_notepad_cursor();
        let Some((start, end)) = self.notepad_selection_range() else {
            self.notes_selection_anchor = None;
            return false;
        };
        self.notepad_text.drain(start..end);
        self.notes_cursor = start;
        self.notes_selection_anchor = None;
        self.notepad_revision = self.notepad_revision.wrapping_add(1);
        self.notes_dirty = true;
        self.notes_last_edit = Some(Instant::now());
        true
    }

    /// Pastes clipboard text at `notes_cursor` (replacing any active selection).
    pub fn notepad_paste_text(&mut self, clip: &str) -> bool {
        self.clamp_notepad_cursor();
        let normalized = clip.replace("\r\n", "\n").replace('\r', "\n");
        let had_sel = self.notepad_delete_selection();
        if normalized.is_empty() {
            return had_sel;
        }
        let existing_chars = self.notepad_text.chars().count();
        let remaining = NOTEPAD_MAX_CHARS.saturating_sub(existing_chars);
        if remaining == 0 {
            return had_sel;
        }
        let to_insert: String = normalized.chars().take(remaining).collect();
        if to_insert.is_empty() {
            return had_sel;
        }
        let cur = self.notes_cursor;
        self.notepad_text.insert_str(cur, &to_insert);
        self.notes_cursor = cur + to_insert.len();
        self.notes_selection_anchor = None;
        self.notepad_follow_caret = true;
        self.notepad_revision = self.notepad_revision.wrapping_add(1);
        self.notes_dirty = true;
        self.notes_last_edit = Some(Instant::now());
        true
    }

    /// Moves the notepad caret backward by 1 character (or 1 word when `ctrl` is held).
    /// When `shift` is held, extends/adjusts `notes_selection_anchor`.
    pub fn notepad_move_left(&mut self, ctrl: bool, shift: bool) -> bool {
        self.clamp_notepad_cursor();
        let cur = self.notes_cursor;
        if !shift {
            if let Some((start, _)) = self.notepad_selection_range() {
                self.notes_cursor = start;
                self.notes_selection_anchor = None;
                return true;
            }
            self.notes_selection_anchor = None;
        } else if self.notes_selection_anchor.is_none() {
            self.notes_selection_anchor = Some(cur);
        }
        if cur == 0 {
            if shift && self.notes_selection_anchor == Some(0) {
                self.notes_selection_anchor = None;
            }
            return false;
        }
        let next = if ctrl {
            let before = &self.notepad_text[..cur];
            let trimmed = before.trim_end();
            trimmed
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0)
        } else {
            self.notepad_text[..cur]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0)
        };
        if next != cur {
            self.notes_cursor = next;
            self.notepad_follow_caret = true;
            if shift && self.notes_selection_anchor == Some(next) {
                self.notes_selection_anchor = None;
            }
            true
        } else {
            false
        }
    }

    /// Moves the notepad caret forward by 1 character (or 1 word when `ctrl` is held).
    /// When `shift` is held, extends/adjusts `notes_selection_anchor`.
    pub fn notepad_move_right(&mut self, ctrl: bool, shift: bool) -> bool {
        self.clamp_notepad_cursor();
        let cur = self.notes_cursor;
        let len = self.notepad_text.len();
        if !shift {
            if let Some((_, end)) = self.notepad_selection_range() {
                self.notes_cursor = end;
                self.notes_selection_anchor = None;
                return true;
            }
            self.notes_selection_anchor = None;
        } else if self.notes_selection_anchor.is_none() {
            self.notes_selection_anchor = Some(cur);
        }
        if cur >= len {
            if shift && self.notes_selection_anchor == Some(len) {
                self.notes_selection_anchor = None;
            }
            return false;
        }
        let next = if ctrl {
            let after = &self.notepad_text[cur..];
            let mut offset = 0usize;
            for (i, ch) in after.char_indices() {
                if !ch.is_whitespace() {
                    offset = i;
                    break;
                }
                offset = i + ch.len_utf8();
            }
            let rest = &after[offset..];
            let word_end = rest
                .char_indices()
                .find(|(_, c)| c.is_whitespace())
                .map(|(i, _)| i)
                .unwrap_or(rest.len());
            (cur + offset + word_end).min(len)
        } else {
            self.notepad_text[cur..]
                .chars()
                .next()
                .map(|ch| cur + ch.len_utf8())
                .unwrap_or(len)
        };
        if next != cur {
            self.notes_cursor = next;
            self.notepad_follow_caret = true;
            if shift && self.notes_selection_anchor == Some(next) {
                self.notes_selection_anchor = None;
            }
            true
        } else {
            false
        }
    }

    /// Moves the notepad caret to the start of the current line (or start of text with `ctrl`).
    pub fn notepad_move_home(&mut self, ctrl: bool, shift: bool) -> bool {
        self.clamp_notepad_cursor();
        let cur = self.notes_cursor;
        let had_sel = self.notes_selection_anchor.is_some();
        if !shift {
            self.notes_selection_anchor = None;
        } else if self.notes_selection_anchor.is_none() {
            self.notes_selection_anchor = Some(cur);
        }
        let next = if ctrl {
            0
        } else {
            self.notepad_text[..cur]
                .rfind('\n')
                .map(|i| i + 1)
                .unwrap_or(0)
        };
        if next != cur {
            self.notes_cursor = next;
            self.notepad_follow_caret = true;
            if shift && self.notes_selection_anchor == Some(next) {
                self.notes_selection_anchor = None;
            }
            true
        } else {
            !shift && had_sel
        }
    }

    /// Moves the notepad caret to the end of the current line (or end of text with `ctrl`).
    pub fn notepad_move_end(&mut self, ctrl: bool, shift: bool) -> bool {
        self.clamp_notepad_cursor();
        let cur = self.notes_cursor;
        let len = self.notepad_text.len();
        let had_sel = self.notes_selection_anchor.is_some();
        if !shift {
            self.notes_selection_anchor = None;
        } else if self.notes_selection_anchor.is_none() {
            self.notes_selection_anchor = Some(cur);
        }
        let next = if ctrl {
            len
        } else {
            self.notepad_text[cur..]
                .find('\n')
                .map(|i| cur + i)
                .unwrap_or(len)
        };
        if next != cur {
            self.notes_cursor = next;
            self.notepad_follow_caret = true;
            if shift && self.notes_selection_anchor == Some(next) {
                self.notes_selection_anchor = None;
            }
            true
        } else {
            !shift && had_sel
        }
    }

    /// Inserts a printable character at `notes_cursor` (replacing any active selection; debounced autosave).
    pub fn notepad_push_char(&mut self, ch: char) -> bool {
        self.clamp_notepad_cursor();
        let had_sel = self.notepad_delete_selection();
        if self.notepad_text.chars().count() < NOTEPAD_MAX_CHARS {
            let cur = self.notes_cursor;
            self.notepad_text.insert(cur, ch);
            self.notes_cursor = cur + ch.len_utf8();
            self.notes_selection_anchor = None;
            self.notepad_follow_caret = true;
            self.notepad_revision = self.notepad_revision.wrapping_add(1);
            self.notes_dirty = true;
            self.notes_last_edit = Some(Instant::now());
            return true;
        }
        had_sel
    }

    pub fn notepad_newline(&mut self) -> bool {
        self.notepad_push_char('\n')
    }

    /// Backspace before `notes_cursor` (or deletes active selection; with `ctrl` deletes preceding word).
    pub fn notepad_backspace(&mut self, ctrl: bool) -> bool {
        self.clamp_notepad_cursor();
        if self.notepad_delete_selection() {
            return true;
        }
        let cur = self.notes_cursor;
        if cur == 0 {
            return false;
        }
        let start = if ctrl {
            let trimmed = self.notepad_text[..cur].trim_end();
            trimmed
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0)
        } else {
            self.notepad_text[..cur]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0)
        };
        if start < cur {
            self.notepad_text.drain(start..cur);
            self.notes_cursor = start;
            self.notepad_follow_caret = true;
            self.notepad_revision = self.notepad_revision.wrapping_add(1);
            self.notes_dirty = true;
            self.notes_last_edit = Some(Instant::now());
            return true;
        }
        false
    }

    /// Delete after `notes_cursor` (or deletes active selection; with `ctrl` deletes following word).
    pub fn notepad_delete(&mut self, ctrl: bool) -> bool {
        self.clamp_notepad_cursor();
        if self.notepad_delete_selection() {
            return true;
        }
        let cur = self.notes_cursor;
        let len = self.notepad_text.len();
        if cur >= len {
            return false;
        }
        let end = if ctrl {
            let after = &self.notepad_text[cur..];
            let mut offset = 0usize;
            for (i, ch) in after.char_indices() {
                if !ch.is_whitespace() {
                    offset = i;
                    break;
                }
                offset = i + ch.len_utf8();
            }
            let rest = &after[offset..];
            let word_end = rest
                .char_indices()
                .find(|(_, c)| c.is_whitespace())
                .map(|(i, _)| i)
                .unwrap_or(rest.len());
            (cur + offset + word_end).min(len)
        } else {
            self.notepad_text[cur..]
                .chars()
                .next()
                .map(|ch| cur + ch.len_utf8())
                .unwrap_or(len)
        };
        if end > cur {
            self.notepad_text.drain(cur..end);
            self.notepad_revision = self.notepad_revision.wrapping_add(1);
            self.notes_dirty = true;
            self.notes_last_edit = Some(Instant::now());
            return true;
        }
        false
    }

    /// Flushes `notepad_text` to disk only if it has unsaved changes.
    pub fn flush_notepad_if_dirty(&mut self) {
        if !self.notes_dirty {
            return;
        }
        self.notes_dirty = false;
        self.notes_last_edit = None;
        self.save_notepad();
    }

    fn save_notepad(&self) {
        let Some(path) = notepad_txt_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&path, &self.notepad_text);
    }

    /// Inserts the latest clipboard text at the front (deduplicated, capped).
    /// Returns `true` when the history changed.
    pub fn push_clipboard_text(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.clipboard_history.first().is_some_and(|s| s == trimmed) {
            return false;
        }
        let entry: String = trimmed.chars().take(512).collect();
        self.clipboard_history.retain(|s| s != &entry);
        self.clipboard_history.insert(0, entry);
        self.clipboard_history.truncate(CLIPBOARD_HISTORY_MAX);
        self.clipboard_scroll = 0;
        true
    }

    pub fn push_file_shelf_path(&mut self, path: PathBuf) -> bool {
        self.push_file_shelf_item_inner(path, None, false)
    }

    pub fn push_clipboard_image_path(&mut self, path: PathBuf, display_name: String) -> bool {
        self.push_file_shelf_item_inner(path, Some(display_name), true)
    }

    fn push_file_shelf_item_inner(
        &mut self,
        path: PathBuf,
        display_name_override: Option<String>,
        is_temp_clipboard_image: bool,
    ) -> bool {
        let path_key = file_shelf_path_key(&path);
        if self
            .file_shelf
            .iter()
            .any(|item| file_shelf_path_key(&item.path) == path_key)
        {
            return false;
        }
        let name = display_name_override
            .filter(|n| !n.trim().is_empty())
            .or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let metadata = std::fs::metadata(&path).ok();
        let is_folder = metadata.as_ref().is_some_and(|meta| meta.is_dir());
        let size_bytes = metadata
            .as_ref()
            .filter(|meta| meta.is_file())
            .map(std::fs::Metadata::len);
        let ext_badge = if is_folder {
            None
        } else {
            path.extension()
                .map(|ext| format!(".{}", ext.to_string_lossy().to_ascii_lowercase()))
                .filter(|ext| ext.len() > 1 && ext.len() <= 10)
        };
        let is_image = is_temp_clipboard_image
            || ext_badge
                .as_deref()
                .is_some_and(is_previewable_image_ext);
        self.file_shelf.insert(
            0,
            FileShelfItem {
                path,
                name,
                size_bytes,
                is_folder,
                ext_badge,
                is_image,
                is_temp_clipboard_image,
            },
        );
        while self.file_shelf.len() > FILE_SHELF_MAX {
            if let Some(evicted) = self.file_shelf.pop()
                && evicted.is_temp_clipboard_image
            {
                let _ = std::fs::remove_file(&evicted.path);
            }
        }
        self.file_shelf_scroll = 0;
        self.file_shelf_hovered = None;
        self.file_shelf_remove_hovered = None;
        self.file_shelf_feedback = None;
        true
    }

    pub fn remove_file_shelf_item(&mut self, index: usize) -> bool {
        if index >= self.file_shelf.len() {
            return false;
        }
        let removed = self.file_shelf.remove(index);
        if removed.is_temp_clipboard_image {
            let _ = std::fs::remove_file(&removed.path);
        }
        self.file_shelf_scroll = self
            .file_shelf_scroll
            .min(self.file_shelf.len().saturating_sub(1));
        self.file_shelf_hovered = None;
        self.file_shelf_remove_hovered = None;
        true
    }

    pub fn clear_file_shelf(&mut self) {
        for item in self.file_shelf.drain(..) {
            if item.is_temp_clipboard_image {
                let _ = std::fs::remove_file(&item.path);
            }
        }
        self.file_shelf_scroll = 0;
        self.file_shelf_hovered = None;
        self.file_shelf_remove_hovered = None;
        self.file_shelf_feedback = None;
    }

    pub fn toggle_calendar(&mut self, cfg: &NotchConfig) {
        self.show_calendar = !self.show_calendar;
        if !self.show_calendar {
            self.selected_date = None;
        }
        if self.mode == NotchMode::MediaExpanded && self.active_slide == NotchSlide::Tasks {
            self.set_mode(NotchMode::MediaExpanded, cfg);
        }
    }

    pub fn toggle_sysmon(&mut self, cfg: &NotchConfig) {
        self.show_sysmon = !self.show_sysmon;
        if self.mode == NotchMode::MediaExpanded && self.active_slide == NotchSlide::ScreenTime {
            self.set_mode(NotchMode::MediaExpanded, cfg);
        }
    }

    pub fn set_adding_task(&mut self, adding: bool, cfg: &NotchConfig) {
        self.is_adding_task = adding;
        if adding {
            self.new_task_title.clear();
            self.new_task_no_date = false;
            if let Some(ref sel) = self.selected_date {
                self.new_task_due_date = sel.clone();
            } else {
                let (y, m, d) = today_wib_ymd();
                self.new_task_due_date = format_ymd(y, m, d);
            }
        } else {
            self.new_task_title.clear();
        }
        if self.mode == NotchMode::MediaExpanded && self.active_slide == NotchSlide::Tasks {
            self.set_mode(NotchMode::MediaExpanded, cfg);
        }
    }

    pub fn toggle_new_task_no_date(&mut self) {
        self.new_task_no_date = !self.new_task_no_date;
        if !self.new_task_no_date && self.new_task_due_date.trim().is_empty() {
            let (y, m, d) = today_wib_ymd();
            self.new_task_due_date = format_ymd(y, m, d);
        }
    }

    pub fn shift_new_task_date(&mut self, delta_days: i32) {
        self.new_task_no_date = false;
        let parts: Vec<&str> = self.new_task_due_date.split('-').collect();
        let (mut y, mut m, mut d) = if parts.len() == 3 {
            (
                parts[0].parse::<i32>().unwrap_or(self.calendar_year),
                parts[1].parse::<u32>().unwrap_or(self.calendar_month),
                parts[2].parse::<u32>().unwrap_or(1),
            )
        } else {
            today_ymd()
        };
        if delta_days > 0 {
            let max_d = days_in_month(y, m);
            if d < max_d {
                d += 1;
            } else {
                let (ny, nm) = shift_month(y, m, 1);
                y = ny;
                m = nm;
                d = 1;
            }
        } else if delta_days < 0 {
            if d > 1 {
                d -= 1;
            } else {
                let (ny, nm) = shift_month(y, m, -1);
                y = ny;
                m = nm;
                d = days_in_month(ny, nm);
            }
        }
        self.new_task_due_date = format_ymd(y, m, d);
    }

    pub fn confirm_add_task(&mut self, cfg: &NotchConfig) {
        let color = TASK_COLOR_PALETTE
            .get(self.new_task_color_index)
            .copied()
            .unwrap_or(TASK_COLOR_PALETTE[0])
            .to_owned();
        let title = std::mem::take(&mut self.new_task_title);
        let due = if self.new_task_no_date {
            String::new()
        } else {
            self.new_task_due_date.clone()
        };
        let _ = self.tasks.add_task(title, due, color);
        self.is_adding_task = false;
        self.refresh_urgency_cache(cfg);
        if self.mode == NotchMode::MediaExpanded && self.active_slide == NotchSlide::Tasks {
            self.set_mode(NotchMode::MediaExpanded, cfg);
        }
    }

    pub fn visible_tasks(&self) -> Vec<&super::tasks::TaskItem> {
        if let Some(ref sel) = self.selected_date {
            self.tasks.tasks_for_date(sel)
        } else {
            self.tasks.items.iter().collect()
        }
    }

    /// Returns the merged timeline of local Todo items and read-only `.ics` occurrences.
    pub fn visible_agenda_items(&self) -> Vec<AgendaItem> {
        build_unified_timeline(
            &self.tasks,
            &self.ics_events,
            self.selected_date.as_deref(),
            today_wib_ymd(),
        )
    }

    /// Recomputes `urgent_items_cache` and `highest_urgency` against current WIB date.
    pub fn refresh_urgency_cache(&mut self, cfg: &NotchConfig) {
        let today = today_wib_ymd();
        if self.tasks.prune_old_completed_ics(today) {
            self.tasks.save();
        }
        self.urgent_items_cache = build_urgent_items(&self.tasks, &self.ics_events, today);
        self.highest_urgency = highest_urgency_phase(&self.urgent_items_cache);
        self.sync_compact_width(cfg);

        if self.mode == NotchMode::UrgencyPeek {
            if self.urgent_items_cache.is_empty() && self.google_tasks_notice_remaining_ms == 0 {
                let next = self.resting_mode();
                self.set_mode(next, cfg);
            } else {
                self.height.set_target(self.urgency_peek_target_height_dip());
            }
        }
    }

    /// Applies an incoming snapshot from the `lyco-ics` background worker.
    pub fn apply_ics_update(&mut self, update: IcsUpdate, cfg: &NotchConfig) {
        self.ics_synced_once = true;
        if update.fetch_ok || !update.had_url {
            self.ics_events = update.events;
        }
        self.refresh_urgency_cache(cfg);
    }

    /// Checks off a local Todo item or an `.ics` occurrence; checking an `.ics` occurrence
    /// persists its UID key in `completed_ics_uids` and shows the `"Done · Update di Google Tasks"` notice.
    pub fn check_agenda_item(
        &mut self,
        key: &AgendaItemKey,
        allow_toggle_local: bool,
        cfg: &NotchConfig,
    ) -> bool {
        let changed = match key {
            AgendaItemKey::Local(id) => {
                if allow_toggle_local {
                    self.tasks.toggle_done(*id)
                } else {
                    self.tasks.set_local_completed(*id, true)
                }
            }
            AgendaItemKey::Ics(comp_key) => {
                let marked = self.tasks.mark_ics_completed(comp_key);
                if marked {
                    self.google_tasks_notice_remaining_ms = GOOGLE_TASKS_NOTICE_DURATION_MS;
                }
                marked
            }
        };
        if changed {
            self.refresh_urgency_cache(cfg);
        }
        changed
    }

    /// Logical height (in DIPs) for `NotchMode::UrgencyPeek`.
    pub fn urgency_peek_target_height_dip(&self) -> f32 {
        let rows = self.urgent_items_cache.len().min(URGENCY_PEEK_MAX_ROWS);
        let has_notice = self.google_tasks_notice_remaining_ms > 0;
        if rows == 0 && has_notice {
            return 42.0;
        }
        let mut h = 9.0 + 22.0 + 4.0;
        h += (rows as f32) * 26.0;
        if self.urgent_items_cache.len() > URGENCY_PEEK_MAX_ROWS {
            h += 19.0;
        }
        if has_notice {
            h += 24.0;
        }
        h + 9.0
    }

    pub fn is_in_auto_peek_cooldown(&self, now: Instant) -> bool {
        self.last_auto_peek_at
            .is_some_and(|at| now.saturating_duration_since(at).as_secs() < URGENCY_COOLDOWN_SECS)
    }

    /// Opens the Urgency Peek Banner if urgent deadlines exist and no modal/expanded interaction is active.
    pub fn open_urgency_peek(&mut self, cfg: &NotchConfig) -> bool {
        if !cfg.enabled
            || self.faulted
            || self.overview_active
            || self.urgent_items_cache.is_empty()
        {
            return false;
        }
        if matches!(
            self.mode,
            NotchMode::Spotlight
                | NotchMode::AskGemini
                | NotchMode::MediaExpanded
                | NotchMode::LyricsSplit
                | NotchMode::WhatsAppToast
        ) {
            return false;
        }
        if self.mode == NotchMode::Hidden && self.hidden_behavior == HiddenBehavior::CompletelyHidden
        {
            return false;
        }
        self.peek_remaining_ms = URGENCY_PEEK_DURATION_MS;
        self.set_mode(NotchMode::UrgencyPeek, cfg);
        true
    }

    /// Evaluates startup or wake-from-sleep urgency peek trigger with WIB anti-backlog & 10m cooldown.
    pub fn try_trigger_startup_or_wake_peek(&mut self, now: Instant, cfg: &NotchConfig) -> bool {
        self.refresh_urgency_cache(cfg);
        let wib = current_wib_datetime();
        let in_cd = self.is_in_auto_peek_cooldown(now);
        let (should_fire, dirty) =
            self.tasks
                .schedule
                .on_startup_or_wake(&wib.date_iso(), wib.hour, wib.minute, in_cd);
        if dirty {
            self.tasks.save();
        }
        if should_fire && self.open_urgency_peek(cfg) {
            self.last_auto_peek_at = Some(now);
            true
        } else {
            false
        }
    }

    /// Evaluates daily WIB `12:00` and `18:00` urgency peek triggers on clock ticks.
    pub fn try_trigger_scheduled_slot_peek(&mut self, now: Instant, cfg: &NotchConfig) -> bool {
        self.refresh_urgency_cache(cfg);
        let wib = current_wib_datetime();
        let in_cd = self.is_in_auto_peek_cooldown(now);
        let (should_fire, dirty) =
            self.tasks
                .schedule
                .on_clock_tick(&wib.date_iso(), wib.hour, wib.minute, in_cd);
        if dirty {
            self.tasks.save();
        }
        if should_fire && self.open_urgency_peek(cfg) {
            self.last_auto_peek_at = Some(now);
            true
        } else {
            false
        }
    }

    /// Advances the Urgency Peek auto-close timer and inline `"Google Tasks"` notice timer,
    /// pausing both while the pointer hovers inside the notch (`cursor_inside == true`).
    pub fn tick_urgency_timers(
        &mut self,
        dt_ms: u64,
        cursor_inside: bool,
        occlusion: WindowOcclusion,
        cfg: &NotchConfig,
    ) -> bool {
        if cursor_inside || dt_ms == 0 {
            return false;
        }
        let mut changed = false;

        if self.google_tasks_notice_remaining_ms > 0 {
            self.google_tasks_notice_remaining_ms =
                self.google_tasks_notice_remaining_ms.saturating_sub(dt_ms);
            if self.google_tasks_notice_remaining_ms == 0 {
                self.google_tasks_link_hovered = false;
                changed = true;
                if self.mode == NotchMode::UrgencyPeek {
                    self.height.set_target(self.urgency_peek_target_height_dip());
                }
            }
        }

        if self.mode == NotchMode::UrgencyPeek {
            if self.peek_remaining_ms > 0 {
                self.peek_remaining_ms = self.peek_remaining_ms.saturating_sub(dt_ms);
            }
            if self.peek_remaining_ms == 0 && self.google_tasks_notice_remaining_ms == 0 {
                if let Some(behavior) = self.effective_hidden_behavior(occlusion, cfg) {
                    self.set_hidden_with_behavior(behavior, cfg);
                } else {
                    let next = self.resting_mode();
                    self.set_mode(next, cfg);
                }
                changed = true;
            }
        }

        changed
    }

    /// Computes target logical `(width_dip, height_dip)` for `NotchMode::WhatsAppToast`
    /// (also used by battery and Timer Done Dynamic Island event toasts).
    pub fn whatsapp_toast_target_size_dip(&self, cfg: &NotchConfig) -> (f32, f32) {
        if self.active_timer_toast.is_some() {
            return (TIMER_TOAST_WIDTH_DIP, TIMER_TOAST_HEIGHT_DIP);
        }
        if self.active_battery_toast.is_some() {
            return (BATTERY_TOAST_WIDTH_DIP, BATTERY_TOAST_HEIGHT_DIP);
        }
        match cfg.whatsapp_notif_privacy {
            WhatsAppNotifPrivacy::CountOnly => (
                WHATSAPP_TOAST_WIDTH_COUNT_DIP,
                WHATSAPP_TOAST_HEIGHT_COUNT_DIP,
            ),
            WhatsAppNotifPrivacy::SenderOnly | WhatsAppNotifPrivacy::Full => (
                WHATSAPP_TOAST_WIDTH_DETAIL_DIP,
                WHATSAPP_TOAST_HEIGHT_DETAIL_DIP,
            ),
        }
    }

    /// Evaluates a new `BatterySnapshot` against previous `ACLineStatus` and dynamic
    /// Windows DC low-battery threshold, returning a one-shot [`BatteryToastEvent`] if triggered.
    pub fn evaluate_battery_toast(&mut self, next: BatterySnapshot) -> Option<BatteryToastEvent> {
        if !next.present {
            self.prev_ac_line_status = None;
            self.low_battery_warned = false;
            return None;
        }

        let prev_ac = self.prev_ac_line_status.replace(next.ac_line_status);

        // ACLineStatus transitions: 0 (battery) -> 1 (AC) = Charging; 1 -> 0 = On Battery.
        if let Some(prev) = prev_ac {
            if prev == 0 && next.ac_line_status == 1 {
                self.low_battery_warned = false;
                return Some(BatteryToastEvent {
                    kind: BatteryToastKind::Charging,
                    percent: next.percent,
                });
            }
            if prev == 1 && next.ac_line_status == 0 {
                return Some(BatteryToastEvent {
                    kind: BatteryToastKind::OnBattery,
                    percent: next.percent,
                });
            }
        }

        // Reset low-battery warning once plugged in or charged above threshold.
        if next.is_charging || next.percent > self.low_battery_threshold_pct {
            self.low_battery_warned = false;
            return None;
        }

        // Trigger Low Battery warning once when discharging at or below threshold.
        if !self.low_battery_warned && next.percent <= self.low_battery_threshold_pct {
            self.low_battery_warned = true;
            return Some(BatteryToastEvent {
                kind: BatteryToastKind::LowBattery,
                percent: next.percent,
            });
        }

        None
    }

    /// Displays a battery event toast reusing the Dynamic Island toast pill (including
    /// waking temporarily from `Hidden` in flush/non-floating style).
    pub fn show_battery_toast(&mut self, event: BatteryToastEvent, cfg: &NotchConfig) -> bool {
        if !cfg.enabled
            || !cfg.battery_alerts_enabled
            || self.faulted
            || self.overview_active
            || self.active_timer_toast.is_some()
        {
            return false;
        }
        if !matches!(
            self.mode,
            NotchMode::Hidden
                | NotchMode::Compact
                | NotchMode::LyricsSingle
                | NotchMode::WhatsAppToast
        ) {
            return false;
        }
        if self.mode == NotchMode::Hidden {
            self.whatsapp_toast_from_hidden = true;
            self.whatsapp_toast_restore_behavior = Some(self.hidden_behavior);
        } else if self.mode != NotchMode::WhatsAppToast {
            self.whatsapp_toast_from_hidden = false;
            self.whatsapp_toast_restore_behavior = None;
        }
        self.active_timer_toast = None;
        self.active_battery_toast = Some(event);
        self.whatsapp_toast_remaining_ms = BATTERY_TOAST_DURATION_MS;
        self.set_mode(NotchMode::WhatsAppToast, cfg);
        true
    }

    /// Displays the Timer Done Dynamic Island popup (with red aura & damped shake),
    /// waking temporarily from `Hidden` in flush/non-floating style while never overwriting
    /// active keyboard editing in Translate, Ask Gemini, Notepad, Tasks, or Spotlight.
    pub fn show_timer_toast(&mut self, total_secs: u32, cfg: &NotchConfig) -> bool {
        if !cfg.enabled || self.faulted || self.overview_active {
            return false;
        }
        if !matches!(
            self.mode,
            NotchMode::Hidden
                | NotchMode::Compact
                | NotchMode::LyricsSingle
                | NotchMode::WhatsAppToast
        ) {
            return false;
        }
        if self.mode == NotchMode::Hidden {
            self.whatsapp_toast_from_hidden = true;
            self.whatsapp_toast_restore_behavior = Some(self.hidden_behavior);
        } else if self.mode != NotchMode::WhatsAppToast {
            self.whatsapp_toast_from_hidden = false;
            self.whatsapp_toast_restore_behavior = None;
        }
        self.active_battery_toast = None;
        self.active_timer_toast = Some(total_secs);
        self.timer_toast_elapsed_secs = 0.0;
        self.timer_toast_started_at = Some(Instant::now());
        // Persistent until clicked or stopped from Timer tab (`remaining_ms = 0`, auto-hide disabled).
        self.whatsapp_toast_remaining_ms = 0;
        self.set_mode(NotchMode::WhatsAppToast, cfg);
        true
    }

    /// Horizontal pulse/burst damped-sine shake offset (DIP) for the ringing Timer Done popup:
    /// `±7.0 DIP` initial amplitude over a `0.50s` burst, followed by a `0.45s` pause (`0.95s` cycle),
    /// returning to exact `0.0` between bursts and when stopped.
    /// Driven by real wall-clock `Instant::elapsed()` so cadence stays rock-steady across cycles.
    pub fn timer_toast_shake_offset_dip(&self) -> f32 {
        if self.mode != NotchMode::WhatsAppToast || self.active_timer_toast.is_none() {
            return 0.0;
        }
        let elapsed = self
            .timer_toast_started_at
            .map_or(self.timer_toast_elapsed_secs, |t| t.elapsed().as_secs_f32());
        let cycle = elapsed.max(0.0) % TIMER_TOAST_SHAKE_CYCLE_SECS;
        if cycle < TIMER_TOAST_SHAKE_SECS {
            (cycle * 52.0).sin() * (-cycle * 2.2).exp() * TIMER_TOAST_SHAKE_AMP_DIP
        } else {
            0.0
        }
    }

    /// `true` while the persistent Timer Done shake animation needs smooth high-FPS cadence
    /// (`ANIM_SPRING_INTERVAL_MS`) so later shake bursts never drop to 30 fps after springs settle.
    pub fn should_animate_timer_toast_shake(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.mode == NotchMode::WhatsAppToast
            && self.active_timer_toast.is_some()
    }

    /// `true` while the active toast needs continuous frame ticks (WhatsApp breathing green aura
    /// or persistent Timer Done gentle damped horizontal shake).
    pub fn should_animate_toast_effects(&self) -> bool {
        if self.faulted || self.overview_active || self.mode != NotchMode::WhatsAppToast {
            return false;
        }
        if self.active_timer_toast.is_some() {
            return true;
        }
        self.active_battery_toast.is_none()
    }

    /// Displays an incoming WhatsApp notification as a Dynamic Island toast when the notch is
    /// idle/collapsed or hidden (auto-hide). Never overwrites expanded tabs, Translate, Ask Gemini,
    /// Spotlight, UrgencyPeek, or a ringing Timer Done alert.
    pub fn show_whatsapp_toast(&mut self, notif: WhatsAppNotification, cfg: &NotchConfig) -> bool {
        if !cfg.enabled || self.faulted || self.overview_active || self.active_timer_toast.is_some()
        {
            return false;
        }
        if !matches!(
            self.mode,
            NotchMode::Hidden
                | NotchMode::Compact
                | NotchMode::LyricsSingle
                | NotchMode::WhatsAppToast
        ) {
            return false;
        }
        if self.mode == NotchMode::Hidden {
            self.whatsapp_toast_from_hidden = true;
            self.whatsapp_toast_restore_behavior = Some(self.hidden_behavior);
        } else if self.mode != NotchMode::WhatsAppToast {
            self.whatsapp_toast_from_hidden = false;
            self.whatsapp_toast_restore_behavior = None;
        }
        self.active_timer_toast = None;
        self.active_battery_toast = None;
        self.whatsapp_toast = Some(notif);
        self.whatsapp_toast_breath_secs = 0.0;
        self.whatsapp_toast_remaining_ms = WHATSAPP_TOAST_DURATION_MS;
        self.set_mode(NotchMode::WhatsAppToast, cfg);
        true
    }

    /// Restores the notch back to its pre-toast state (preserving `Hidden` + its `HiddenBehavior`
    /// if the toast woke a hidden notch).
    fn restore_after_whatsapp_toast(&mut self, occlusion: WindowOcclusion, cfg: &NotchConfig) {
        let restore_hidden = self.whatsapp_toast_restore_behavior.take();
        if let Some(behavior) = restore_hidden {
            if self.effective_hidden_behavior(occlusion, cfg).is_some() {
                self.set_hidden_with_behavior(behavior, cfg);
            } else {
                let next = self.resting_mode();
                self.set_mode(next, cfg);
            }
        } else if let Some(behavior) = self.effective_hidden_behavior(occlusion, cfg) {
            self.set_hidden_with_behavior(behavior, cfg);
        } else {
            let next = self.resting_mode();
            self.set_mode(next, cfg);
        }
    }

    /// Advances the WhatsApp toast auto-hide timer (pauses while hovered) and returns smoothly
    /// to hidden (if woken from hide) or idle (`Compact` / active timer / `LyricsSingle`).
    pub fn tick_whatsapp_toast_timer(
        &mut self,
        dt_ms: u64,
        hover_paused: bool,
        occlusion: WindowOcclusion,
        cfg: &NotchConfig,
    ) -> bool {
        // Timer Done toast is persistent until clicked or stopped from the Timer tab.
        if self.mode != NotchMode::WhatsAppToast
            || self.active_timer_toast.is_some()
            || hover_paused
            || dt_ms == 0
        {
            return false;
        }
        if self.whatsapp_toast_remaining_ms > 0 {
            self.whatsapp_toast_remaining_ms =
                self.whatsapp_toast_remaining_ms.saturating_sub(dt_ms);
        }
        if self.whatsapp_toast_remaining_ms == 0 {
            self.restore_after_whatsapp_toast(occlusion, cfg);
            return true;
        }
        false
    }

    /// Dismisses the active toast (e.g. on click), returning `(is_whatsapp, is_timer, aumid)`:
    /// - WhatsApp toast: focuses/launches WhatsApp Desktop.
    /// - Timer Done toast: closes toast and resets/stops the finished timer state.
    /// - Battery toast: simply closes.
    pub fn dismiss_whatsapp_toast(
        &mut self,
        occlusion: WindowOcclusion,
        cfg: &NotchConfig,
    ) -> (bool, bool, Option<String>) {
        let is_timer = self.active_timer_toast.is_some();
        let is_battery = self.active_battery_toast.is_some();
        let aumid = if is_timer || is_battery {
            None
        } else {
            self.whatsapp_toast.as_ref().and_then(|n| n.aumid.clone())
        };
        if is_timer {
            self.timer_reset();
        }
        self.active_timer_toast = None;
        self.active_battery_toast = None;
        self.whatsapp_toast_remaining_ms = 0;
        self.whatsapp_toast_hovered = false;
        self.suppress_hover_expand_until_leave = true;
        self.restore_after_whatsapp_toast(occlusion, cfg);
        (!is_battery && !is_timer, is_timer, aumid)
    }

    /// Computes the target logical height (in DIPs) for `NotchMode::Spotlight` based on
    /// current search result count (`54.0` when empty, growing smoothly up to `max_results`).
    pub fn spotlight_target_height_dip(&self) -> f32 {
        let rows = self
            .spotlight_results
            .len()
            .min(self.spotlight_max_results.max(1).min(SPOTLIGHT_MAX_VISIBLE_ROWS));
        if rows == 0 {
            SPOTLIGHT_INPUT_HEIGHT_DIP
        } else {
            SPOTLIGHT_INPUT_HEIGHT_DIP
                + SPOTLIGHT_RESULTS_PAD_DIP * 2.0
                + (rows as f32) * SPOTLIGHT_ROW_HEIGHT_DIP
        }
    }

    /// Updates Spotlight query text, re-ranks results against `entries`, and animates height.
    pub fn set_spotlight_query(
        &mut self,
        query: String,
        entries: &[IndexEntry],
        _cfg: &NotchConfig,
    ) {
        let limit = self
            .spotlight_max_results
            .max(1)
            .min(SPOTLIGHT_MAX_VISIBLE_ROWS);
        self.spotlight_query = query;
        let char_len = self.spotlight_query.chars().count();
        self.spotlight_cursor = self.spotlight_cursor.min(char_len);
        self.spotlight_results = query_entries(&self.spotlight_query, entries, limit);
        self.spotlight_selected_index = 0;
        self.spotlight_hovered_index = None;
        self.spotlight_caret_visible = true;
        if self.mode == NotchMode::Spotlight {
            self.height.set_target(self.spotlight_target_height_dip());
        }
    }

    /// Returns the UTF-8 byte offset corresponding to `spotlight_cursor` (always on a valid char boundary).
    pub fn spotlight_cursor_byte_idx(&self) -> usize {
        let clamped = self
            .spotlight_cursor
            .min(self.spotlight_query.chars().count());
        self.spotlight_query
            .char_indices()
            .nth(clamped)
            .map(|(byte_idx, _)| byte_idx)
            .unwrap_or(self.spotlight_query.len())
    }

    /// Returns the UTF-16 code-unit offset of `spotlight_cursor` for DirectWrite hit-testing.
    pub fn spotlight_cursor_utf16_offset(&self) -> u32 {
        let byte_idx = self.spotlight_cursor_byte_idx();
        self.spotlight_query[..byte_idx].encode_utf16().count() as u32
    }

    /// Moves Spotlight caret left by 1 character (if `> 0`). Returns `true` if moved.
    pub fn spotlight_move_cursor_left(&mut self) -> bool {
        self.spotlight_caret_visible = true;
        if self.spotlight_cursor > 0 {
            self.spotlight_cursor -= 1;
            true
        } else {
            false
        }
    }

    /// Moves Spotlight caret right by 1 character (if `< len`). Returns `true` if moved.
    pub fn spotlight_move_cursor_right(&mut self) -> bool {
        self.spotlight_caret_visible = true;
        let char_len = self.spotlight_query.chars().count();
        if self.spotlight_cursor < char_len {
            self.spotlight_cursor += 1;
            true
        } else {
            false
        }
    }

    /// Jumps Spotlight caret to the start (`0`).
    pub fn spotlight_move_cursor_home(&mut self) -> bool {
        self.spotlight_caret_visible = true;
        if self.spotlight_cursor != 0 {
            self.spotlight_cursor = 0;
            true
        } else {
            false
        }
    }

    /// Jumps Spotlight caret to the end (`len`).
    pub fn spotlight_move_cursor_end(&mut self) -> bool {
        self.spotlight_caret_visible = true;
        let char_len = self.spotlight_query.chars().count();
        if self.spotlight_cursor != char_len {
            self.spotlight_cursor = char_len;
            true
        } else {
            false
        }
    }

    /// Inserts `ch` at `spotlight_cursor`, advances the caret, and re-runs Spotlight search.
    pub fn spotlight_insert_char(
        &mut self,
        ch: char,
        max_chars: usize,
        entries: &[IndexEntry],
        cfg: &NotchConfig,
    ) -> bool {
        let char_len = self.spotlight_query.chars().count();
        if char_len >= max_chars {
            return false;
        }
        let cursor = self.spotlight_cursor.min(char_len);
        let byte_idx = self
            .spotlight_query
            .char_indices()
            .nth(cursor)
            .map(|(b, _)| b)
            .unwrap_or(self.spotlight_query.len());
        let mut next_query = self.spotlight_query.clone();
        next_query.insert(byte_idx, ch);
        self.spotlight_cursor = cursor + 1;
        self.set_spotlight_query(next_query, entries, cfg);
        true
    }

    /// Deletes 1 character before `spotlight_cursor` (or clears all when `clear_all` is true).
    pub fn spotlight_backspace(
        &mut self,
        clear_all: bool,
        entries: &[IndexEntry],
        cfg: &NotchConfig,
    ) -> bool {
        self.spotlight_caret_visible = true;
        if clear_all {
            if self.spotlight_query.is_empty() {
                return false;
            }
            self.spotlight_cursor = 0;
            self.set_spotlight_query(String::new(), entries, cfg);
            return true;
        }
        let char_len = self.spotlight_query.chars().count();
        let cursor = self.spotlight_cursor.min(char_len);
        if cursor == 0 {
            return false;
        }
        let prev_char_idx = cursor - 1;
        let start_byte = self
            .spotlight_query
            .char_indices()
            .nth(prev_char_idx)
            .map(|(b, _)| b)
            .unwrap_or(0);
        let end_byte = self
            .spotlight_query
            .char_indices()
            .nth(cursor)
            .map(|(b, _)| b)
            .unwrap_or(self.spotlight_query.len());
        let mut next_query = self.spotlight_query.clone();
        next_query.replace_range(start_byte..end_byte, "");
        self.spotlight_cursor = prev_char_idx;
        self.set_spotlight_query(next_query, entries, cfg);
        true
    }

    /// Deletes 1 character at/after `spotlight_cursor` (`VK_DELETE`).
    pub fn spotlight_delete(&mut self, entries: &[IndexEntry], cfg: &NotchConfig) -> bool {
        self.spotlight_caret_visible = true;
        let char_len = self.spotlight_query.chars().count();
        let cursor = self.spotlight_cursor.min(char_len);
        if cursor >= char_len {
            return false;
        }
        let start_byte = self
            .spotlight_query
            .char_indices()
            .nth(cursor)
            .map(|(b, _)| b)
            .unwrap_or(self.spotlight_query.len());
        let end_byte = self
            .spotlight_query
            .char_indices()
            .nth(cursor + 1)
            .map(|(b, _)| b)
            .unwrap_or(self.spotlight_query.len());
        let mut next_query = self.spotlight_query.clone();
        next_query.replace_range(start_byte..end_byte, "");
        self.spotlight_cursor = cursor;
        self.set_spotlight_query(next_query, entries, cfg);
        true
    }

    /// Moves `spotlight_selected_index` by `delta` (`-1` up, `+1` down) with wrap-around.
    pub fn spotlight_move_selection(&mut self, delta: i32) {
        let count = self
            .spotlight_results
            .len()
            .min(SPOTLIGHT_MAX_VISIBLE_ROWS);
        if count == 0 {
            self.spotlight_selected_index = 0;
            return;
        }
        if delta < 0 {
            self.spotlight_selected_index = if self.spotlight_selected_index == 0 {
                count - 1
            } else {
                self.spotlight_selected_index - 1
            };
        } else if delta > 0 {
            self.spotlight_selected_index = (self.spotlight_selected_index + 1) % count;
        }
    }

    /// Resets transient Spotlight query and selection state.
    pub fn clear_spotlight(&mut self) {
        self.spotlight_query.clear();
        self.spotlight_cursor = 0;
        self.spotlight_results.clear();
        self.spotlight_selected_index = 0;
        self.spotlight_hovered_index = None;
        self.spotlight_caret_visible = true;
        self.spotlight_context_menu_open = false;
    }

    /// Hit-tests a Spotlight result row in physical client coordinates.
    pub fn hit_test_spotlight_row(
        &self,
        canvas_width_px: f32,
        dpi_scale: f32,
        client_x: i32,
        client_y: i32,
    ) -> Option<usize> {
        if self.mode != NotchMode::Spotlight || self.spotlight_results.is_empty() {
            return None;
        }
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let pill = self.current_pill_rect(canvas_width_px, scale);
        let x = client_x as f32;
        let y = client_y as f32;
        let pad_x = 10.0 * scale;
        if x < pill.left + pad_x || x > pill.right - pad_x {
            return None;
        }
        let rows_top = pill.top + (SPOTLIGHT_INPUT_HEIGHT_DIP + SPOTLIGHT_RESULTS_PAD_DIP) * scale;
        if y < rows_top {
            return None;
        }
        let row_h = (SPOTLIGHT_ROW_HEIGHT_DIP * scale).max(1.0);
        let idx = ((y - rows_top) / row_h).floor() as isize;
        let visible_rows = self
            .spotlight_results
            .len()
            .min(SPOTLIGHT_MAX_VISIBLE_ROWS);
        if idx >= 0 && (idx as usize) < visible_rows {
            Some(idx as usize)
        } else {
            None
        }
    }

    /// Merges an incoming `MediaSnapshot` from `lyco-smtc`.
    ///
    /// Bumps `media_art_revision` only when a new decoded thumbnail arrives, when the active
    /// session closes, or when the track identity `(title, artist, album)` changes without art.
    pub fn apply_media_snapshot(&mut self, mut incoming: MediaSnapshot) {
        if !incoming.has_session {
            if self.media.has_session || self.media.thumbnail.is_some() {
                self.media_art_revision = self.media_art_revision.wrapping_add(1);
            }
            self.media = MediaSnapshot::default();
            self.spectrum_accent_rgb = DEFAULT_SPECTRUM_ACCENT_RGB;
            return;
        }

        let same_track = self.media.has_session
            && self.media.title == incoming.title
            && self.media.artist == incoming.artist
            && self.media.album == incoming.album;

        if incoming.thumbnail.is_some() {
            self.media_art_revision = self.media_art_revision.wrapping_add(1);
            self.spectrum_accent_rgb = incoming
                .accent_rgb
                .map(|[r, g, b]| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0])
                .unwrap_or(DEFAULT_SPECTRUM_ACCENT_RGB);
            // When starting from hidden/no-art, snap directly to the new cover's color so the
            // very first glow frame matches the rendered artwork instead of lerping from default.
            if self.media_ambient_alpha < 0.05 {
                self.media_ambient_rgb = self.spectrum_accent_rgb;
            }
        } else if same_track {
            // Preserve existing decoded thumbnail & accent for identical track (e.g. Play/Pause toggle).
            incoming.thumbnail = self.media.thumbnail.take();
            if incoming.accent_rgb.is_none() {
                incoming.accent_rgb = self.media.accent_rgb;
            }
        } else {
            // Track changed to one without an embedded thumbnail; clear stale artwork & accent.
            self.media_art_revision = self.media_art_revision.wrapping_add(1);
            self.spectrum_accent_rgb = DEFAULT_SPECTRUM_ACCENT_RGB;
        }

        // Keep smooth monotonic interpolation anchor while playing the same track unless
        // SMTC reports a real seek/jump (> 1.5s drift) or play/pause state changes.
        const SEEK_RESYNC_THRESHOLD_MS: u64 = 1_500;
        if same_track && self.media.is_playing && incoming.is_playing {
            if let Some(incoming_at) = incoming.timeline_updated_at {
                let est_ms = self.media.interpolated_position_ms(incoming_at);
                if est_ms.abs_diff(incoming.position_ms) <= SEEK_RESYNC_THRESHOLD_MS {
                    incoming.position_ms = self.media.position_ms;
                    incoming.timeline_updated_at = self.media.timeline_updated_at;
                }
            }
        }

        self.media = incoming;
    }

    /// Returns the target hanging-mode factor (`1.0` = docked flush at top with concave ears,
    /// `0.0` = detached floating pill with rounded top corners).
    pub fn target_hanging_progress(&self) -> f32 {
        let force_flush_wa = self.whatsapp_toast_from_hidden
            && matches!(self.mode, NotchMode::WhatsAppToast | NotchMode::Hidden);
        if force_flush_wa {
            return 1.0;
        }
        let detached = (self.floating_pill && !self.is_maximized_topbar)
            || matches!(self.mode, NotchMode::Spotlight | NotchMode::AskGemini);
        if detached { 0.0 } else { 1.0 }
    }

    /// Returns the effective vertical detachment offset (in DIPs) below the top bezel.
    ///
    /// Always `0.0` when `Hidden` or when opened from TopBar / maximized mode so the pill
    /// stays flush with the top edge without creating a flicker gap.
    pub fn effective_floating_offset_y_dip(&self) -> f32 {
        if self.floating_pill && self.mode != NotchMode::Hidden && !self.is_maximized_topbar {
            FLOATING_PILL_OFFSET_Y_DIP
        } else {
            0.0
        }
    }

    /// Computes the current physical-pixel bounding box of the notch pill, horizontally
    /// centered at the top edge (`y = 0` when docked/maximized, or `y = 8 * dpi_scale` when floating).
    ///
    /// `dpi_scale` is the **effective** layout scale (`raw monitor DPI * UI_SCALE`) — the same
    /// value the renderer draws with — so render and every hit-test share this exact rectangle.
    /// The requested size is clamped to the active monitor work area to prevent overshoot.
    pub fn current_pill_rect(&self, canvas_width_px: f32, dpi_scale: f32) -> PillRect {
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let cw = canvas_width_px.max(0.0);
        let top_dip = if (self.is_maximized_topbar && self.mode == NotchMode::Hidden)
            || (self.whatsapp_toast_from_hidden
                && matches!(self.mode, NotchMode::WhatsAppToast | NotchMode::Hidden))
        {
            0.0
        } else {
            self.offset_y.value.max(0.0)
        };
        let requested_w = self.width.value.max(0.0);
        let requested_h = self.height.value.max(0.0);
        let (base_width_dip, height_dip) = self.clamp_pill_size_dip(requested_w, requested_h, top_dip);
        let mixer_ext_dip = if self.mode == NotchMode::MediaExpanded
            && self.active_slide == NotchSlide::Home
        {
            self.mixer_extension_for(base_width_dip, height_dip, top_dip)
        } else {
            0.0
        };
        let total_w = (base_width_dip + mixer_ext_dip) * scale;
        let pill_h = height_dip * scale;
        let shake_dx_px = self.timer_toast_shake_offset_dip() * scale;
        let left = (cw - total_w) * 0.5 + shake_dx_px;
        let top = top_dip * scale;
        PillRect {
            left,
            top,
            right: left + total_w,
            bottom: top + pill_h,
        }
    }

    // Clamp symmetric mixer extension to the remaining horizontal monitor work area.
    fn mixer_extension_for(&self, width: f32, height: f32, top: f32) -> f32 {
        let (max_width, _) =
            self.clamp_pill_size_dip(width + HOME_MIXER_EXTENSION_DIP, height, top);
        self.home_mixer_extension
            .value
            .clamp(0.0, HOME_MIXER_EXTENSION_DIP)
            .min((max_width - width).max(0.0))
    }

    fn slide_body_frame(
        &self,
        target_width_dip: f32,
        target_height_dip: f32,
        pill: PillRect,
        scale: f32,
    ) -> Option<HomeRootFrame> {
        let (width, height) = self.clamp_pill_size_dip(
            target_width_dip,
            target_height_dip,
            self.offset_y.target.max(0.0),
        );
        let layout_width = width * scale;
        let layout_height = height * scale;
        let header_height = TOP_STATUS_STRIP_TOTAL_DIP * scale;
        let body_height = pill.height() - header_height;
        if pill.width() <= 1.0
            || body_height <= 1.0
            || layout_width <= 1.0
            || layout_height - header_height <= 1.0
        {
            return None;
        }
        let scale_x = pill.width() / layout_width;
        let scale_y = body_height / (layout_height - header_height);
        Some(HomeRootFrame {
            layout_pill: PillRect {
                left: 0.0,
                top: 0.0,
                right: layout_width,
                bottom: layout_height,
            },
            scale_x,
            scale_y,
            origin_x: pill.left,
            // Anchor the body below the live header without resizing the tab bar.
            origin_y: pill.top + header_height * (1.0 - scale_y),
        })
    }

    pub fn home_root_frame(&self, pill: PillRect, scale: f32) -> Option<HomeRootFrame> {
        self.slide_body_frame(HOME_SLIDE_WIDTH_DIP, HOME_SLIDE_HEIGHT_DIP, pill, scale)
    }

    pub fn timer_slide_frame(&self, pill: PillRect, scale: f32) -> Option<HomeRootFrame> {
        self.slide_body_frame(
            TIMER_SLIDE_WIDTH_DIP.max(MIN_EXPANDED_HEADER_WIDTH_DIP),
            TIMER_SLIDE_HEIGHT_DIP,
            pill,
            scale,
        )
    }

    pub fn home_target_pill_rect(&self, canvas_width: f32, scale: f32, audio: bool) -> PillRect {
        let top = if self.is_home_subview_collapsing() {
            self.offset_y.value
        } else {
            self.offset_y.target
        }
        .max(0.0);
        let (width, height) =
            self.clamp_pill_size_dip(HOME_SLIDE_WIDTH_DIP, HOME_SLIDE_HEIGHT_DIP, top);
        let extension = if audio {
            self.mixer_extension_for(width, height, top)
        } else {
            0.0
        };
        let total_w = (width + extension) * scale;
        let left = (canvas_width - total_w) * 0.5;
        let top_px = (top * scale).round();
        PillRect {
            left,
            right: left + total_w,
            top: top_px,
            bottom: top_px + height * scale,
        }
    }

    /// Hit-test rectangle used for hover retention (`WM_NCHITTEST` and collapse guards).
    ///
    /// When `floating_pill == true` and the notch is expanded (`MediaExpanded` or `LyricsSplit`),
    /// bridges the top gap (`top = 0.0`) across the pill's horizontal span so resting in the
    /// gap above the floating pill never triggers a false `WM_MOUSELEAVE` / flicker loop.
    pub fn hover_hit_rect(&self, canvas_width_px: f32, dpi_scale: f32) -> PillRect {
        let mut rect = self.current_pill_rect(canvas_width_px, dpi_scale);
        if self.floating_pill
            && matches!(
                self.mode,
                NotchMode::MediaExpanded
                    | NotchMode::LyricsSplit
                    | NotchMode::UrgencyPeek
                    | NotchMode::WhatsAppToast
            )
        {
            rect.top = 0.0;
        }
        rect
    }

    /// Returns whether a media transport button is currently actionable according to SMTC controls.
    pub fn is_media_button_enabled(&self, button: MediaButton) -> bool {
        match button {
            MediaButton::LyricsMinimizeSingle | MediaButton::LyricsToggle => true,
            MediaButton::Previous => self.media.has_session && self.media.can_previous,
            MediaButton::PlayPause => self.media.has_session,
            MediaButton::Next => self.media.has_session && self.media.can_next,
        }
    }

    /// Hit-tests interactive media and lyrics controls in physical client coordinates.
    pub fn hit_test_media_button(
        &self,
        canvas_width_px: f32,
        dpi_scale: f32,
        client_x: i32,
        client_y: i32,
    ) -> Option<MediaButton> {
        if self.faulted {
            return None;
        }
        let pill = self.current_pill_rect(canvas_width_px, dpi_scale);
        match self.mode {
            NotchMode::MediaExpanded | NotchMode::LyricsSplit => {
                let split = LyricsSplitLayout::compute_with_progress(
                    pill,
                    dpi_scale,
                    self.lyrics_progress,
                );
                let btn = if self.lyrics_progress > 0.05 {
                    split.hit_test(client_x, client_y)?
                } else {
                    split.media.hit_test(client_x, client_y)?
                };
                if matches!(
                    btn,
                    MediaButton::LyricsMinimizeSingle | MediaButton::LyricsToggle
                ) || self.media.has_session
                {
                    Some(btn)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Returns whether interactive seeking is supported for the active media track.
    pub fn can_interactive_seek(&self) -> bool {
        self.media.has_session && self.media.duration_ms > 0 && self.media.can_seek
    }

    /// Returns the playback position (ms) to display on the seek bar: live drag preview
    /// while `is_seeking == true`, or interpolated SMTC position otherwise.
    pub fn displayed_position_ms(&self, now: Instant) -> u64 {
        if self.is_seeking {
            if let Some(preview) = self.seek_preview_ms {
                return if self.media.duration_ms > 0 {
                    preview.min(self.media.duration_ms)
                } else {
                    preview
                };
            }
        }
        self.media.interpolated_position_ms(now)
    }

    /// Returns the active [`ExpandedMediaLayout`] (for seek bar hit-testing) in
    /// `MediaExpanded` or `LyricsSplit`.
    pub fn seek_layout(&self, canvas_width_px: f32, dpi_scale: f32) -> Option<ExpandedMediaLayout> {
        let pill = self.current_pill_rect(canvas_width_px, dpi_scale);
        match self.mode {
            NotchMode::MediaExpanded | NotchMode::LyricsSplit => {
                Some(LyricsSplitLayout::compute_with_progress(pill, dpi_scale, self.lyrics_progress).media)
            }
            _ => None,
        }
    }

    /// Returns `true` when the expanded media seek bar should tick smoothly while playing.
    pub fn should_animate_seek_progress(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit)
            && self.active_slide == NotchSlide::Media
            && self.media.has_session
            && self.media.is_playing
            && self.media.duration_ms > 0
    }

    /// Returns `true` when the compact / single-line equalizer spectrum bars should animate.
    pub fn should_animate_spectrum(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.media.has_session
            && self.media.is_playing
            && (matches!(self.mode, NotchMode::Compact | NotchMode::LyricsSingle)
                || (matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit)
                    && self.active_slide == NotchSlide::Media))
    }

    /// Returns the active Lycoduck mode (config override if set, else system clock default).
    pub fn active_lycoduck_mode(&self) -> LycoduckMode {
        self.home_lycoduck_override
            .unwrap_or(self.home_default_lycoduck_mode)
    }

    /// Applies the persisted `lycoduck_mode` setting from `NotchConfig` (`Auto`, `WakeUp`,
    /// `Productive`, or `Sleep`) and resets the playback clock to frame 0 if the effective mode changed.
    pub fn apply_lycoduck_mode_setting(&mut self, setting: LycoduckModeSetting) {
        let prev = self.active_lycoduck_mode();
        self.home_lycoduck_override = LycoduckMode::from_setting(setting);
        if self.active_lycoduck_mode() != prev {
            self.home_anim_started_at = Instant::now();
        }
    }

    /// Smooth `[0.0, 1.0]` blend indicating how much the expanded header is in `NotchSlide::Home`
    /// geometry (`1.0` on Home / any Home sub-view, `0.0` on productive tabs, smoothly eased during
    /// slide transitions so Home / Search / Settings icons never jump or blink).
    pub fn home_header_blend(&self) -> f32 {
        let t = safe_clamp_f32(self.slide_anim_progress, 0.0, 1.0);
        if let Some(prev) = self.prev_slide {
            if t < 0.999 && prev != self.active_slide {
                let eased = ease_out_cubic(t);
                return if self.active_slide == NotchSlide::Home {
                    eased
                } else if prev == NotchSlide::Home {
                    1.0 - eased
                } else {
                    0.0
                };
            }
        }
        if self.active_slide == NotchSlide::Home {
            1.0
        } else {
            0.0
        }
    }

    pub fn home_corner_btn_rect(&self, pill: PillRect, dpi_scale: f32) -> PillRect {
        home_corner_btn_rect_for_blend(pill, self.home_header_blend(), dpi_scale)
    }

    pub fn settings_corner_btn_rect(&self, pill: PillRect, dpi_scale: f32) -> PillRect {
        settings_corner_btn_rect_for_blend(pill, self.home_header_blend(), dpi_scale)
    }

    pub fn spotlight_corner_btn_rect(&self, pill: PillRect, dpi_scale: f32) -> PillRect {
        spotlight_corner_btn_rect_for_blend(pill, self.home_header_blend(), dpi_scale)
    }

    pub fn gemini_corner_btn_rect(&self, pill: PillRect, dpi_scale: f32) -> PillRect {
        gemini_corner_btn_rect_for_blend(pill, self.home_header_blend(), dpi_scale)
    }

    /// Returns `true` when the Home page is currently visible in the expanded notch
    /// (including during a slide transition away from or into Home).
    pub fn is_home_visible(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.mode == NotchMode::MediaExpanded
            && (self.active_slide == NotchSlide::Home
                || (self.prev_slide == Some(NotchSlide::Home) && self.slide_anim_progress < 0.999))
    }

    pub fn is_home_subview_open(&self) -> bool {
        self.mode == NotchMode::MediaExpanded
            && self.active_slide == NotchSlide::Home
            && self.home_subview != HomeSubView::Root
    }

    pub fn is_home_subview_leaving_tab(&self) -> bool {
        !self.is_home_subview_collapsing()
            && self.home_subview != HomeSubView::Root
            && ((self.prev_slide == Some(NotchSlide::Home)
                && self.active_slide != NotchSlide::Home
                && self.slide_anim_progress < 1.0)
                || (self.mode == NotchMode::AskGemini
                    && self.ask_gemini_from_expanded
                    && self.active_slide == NotchSlide::Home
                    && self.ask_gemini_progress < 1.0))
    }

    pub fn is_home_subview_collapsing(&self) -> bool {
        self.home_collapse_from_height.is_some()
    }

    pub fn home_collapse_open_fraction(&self) -> Option<f32> {
        let from = self.home_collapse_from_height?;
        let range = (from - self.height.target).max(1.0);
        Some(((self.height.value - self.height.target) / range).clamp(0.0, 1.0))
    }

    fn freeze_home_subview_for_exit(&mut self) {
        // The pill spring owns the whole visible width. The outgoing Mixer keeps its own layout.
        self.width.value = self.current_pill_rect(0.0, 1.0).width();
        self.home_mixer_extension.target = self.home_mixer_extension.value;
        self.home_mixer_extension.velocity = 0.0;
        self.prev_home_subview = None;
        self.home_subview_anim_progress = 1.0;
    }

    fn begin_home_subview_collapse(&mut self) {
        self.home_collapse_from_height = Some(self.height.value);
        self.freeze_home_subview_for_exit();
        self.width.velocity = self.width.velocity.min(0.0);
        self.prev_slide = None;
        self.slide_anim_progress = 1.0;
        self.slide_offset = self.active_slide.target_offset();
        self.home_dragging_slider = None;
        self.home_audio_drag = None;
    }

    fn finish_home_subview_exit(&mut self) {
        self.home_collapse_from_height = None;
        self.reset_home_subview();
        self.home_mixer_extension.value = 0.0;
        self.home_mixer_extension.velocity = 0.0;
    }

    /// Returns `true` when the inline Wi-Fi password input inside `HomeSubView::Wifi` holds focus.
    /// Used by `NotchWindow` to hold hover-collapse while typing a Wi-Fi password.
    pub fn is_home_text_input_focused(&self) -> bool {
        self.is_home_subview_open()
            && self.home_subview == HomeSubView::Wifi
            && self.wifi_password_focused
    }

    pub fn home_mixer_progress(&self) -> f32 {
        (self.home_mixer_extension.value / HOME_MIXER_EXTENSION_DIP).clamp(0.0, 1.0)
    }

    pub fn toggle_home_mixer(&mut self) {
        self.home_mixer_open = !self.home_mixer_open;
        self.update_home_mixer_target();
    }

    fn update_home_mixer_target(&mut self) {
        self.home_mixer_extension
            .set_target(if self.home_mixer_open {
                HOME_MIXER_EXTENSION_DIP
            } else {
                0.0
            });
    }

    fn reset_home_mixer(&mut self) {
        self.home_mixer_open = false;
        self.home_mixer_scroll_px = 0.0;
        self.home_mixer_extension.set_target(0.0);
        self.home_row_offsets.clear();
    }

    fn row_id(
        qc: &QuickControlSnapshot,
        view: HomeSubView,
        idx: usize,
    ) -> Option<QuickControlRowId> {
        match view {
            HomeSubView::AudioOutput => qc
                .audio_devices
                .get(idx)
                .map(|d| QuickControlRowId::Audio(d.id.clone())),
            HomeSubView::Wifi => qc
                .wifi_networks
                .get(idx)
                .map(|n| QuickControlRowId::Wifi(n.ssid.clone())),
            HomeSubView::Bluetooth => qc
                .bt_devices
                .get(idx)
                .map(|d| QuickControlRowId::Bluetooth(d.address)),
            HomeSubView::Root => None,
        }
    }

    fn home_row_offset(&self, view: HomeSubView, idx: usize) -> f32 {
        if self.home_row_offsets.is_empty() || view != self.home_subview {
            return 0.0;
        }
        Self::row_id(&self.qc, view, idx)
            .and_then(|id| self.home_row_offsets.get(&id))
            .map_or(0.0, |offset| {
                offset * (1.0 - ease_out_cubic(self.home_reorder_progress))
            })
    }

    pub fn home_row_paint_order(
        &self,
        view: HomeSubView,
        len: usize,
    ) -> impl DoubleEndedIterator<Item = usize> {
        // Paint the promoted row on top as it crosses the rows making room for it.
        let first =
            usize::from(len > 0 && view == self.home_subview && !self.home_row_offsets.is_empty());
        (first..len).chain(0..first)
    }

    pub fn apply_quick_control_snapshot(
        &mut self,
        snap: QuickControlSnapshot,
        layout: HomeSubViewLayout,
    ) {
        let view = self.home_subview;
        let count = |qc: &QuickControlSnapshot| match view {
            HomeSubView::AudioOutput => qc.audio_devices.len(),
            HomeSubView::Wifi => qc.wifi_networks.len(),
            HomeSubView::Bluetooth => qc.bt_devices.len(),
            HomeSubView::Root => 0,
        };
        let ids = |qc: &QuickControlSnapshot| {
            (0..count(qc))
                .filter_map(|idx| Self::row_id(qc, view, idx))
                .collect::<Vec<_>>()
        };
        let old_ids = ids(&self.qc);
        let new_ids = ids(&snap);
        if old_ids == new_ids || !self.is_home_visible() {
            self.qc = snap;
            return;
        }

        let old_positions: HashMap<_, _> = old_ids
            .iter()
            .cloned()
            .zip(layout.home_row_positions(self).0)
            .collect();
        let active_at_top = match view {
            HomeSubView::AudioOutput => snap.audio_devices.first().is_some_and(|d| d.is_default),
            HomeSubView::Wifi => snap.wifi_networks.first().is_some_and(|n| n.connected),
            HomeSubView::Bluetooth => snap.bt_devices.first().is_some_and(|d| d.connected),
            HomeSubView::Root => false,
        };
        if active_at_top && new_ids.first() != old_ids.first() && !self.wifi_password_focused {
            self.home_subview_scroll_px = 0.0;
        }

        self.qc = snap;
        self.home_row_offsets.clear();
        let (_, max_scroll) = layout.home_row_positions(self);
        self.home_subview_scroll_px = self.home_subview_scroll_px.min(max_scroll);
        let (new_positions, _) = layout.home_row_positions(self);
        self.home_row_offsets = new_ids
            .into_iter()
            .zip(new_positions)
            .filter_map(|(id, new_y)| {
                let offset = (*old_positions.get(&id)? - new_y) / layout.scale;
                (offset.abs() > 0.05).then_some((id, offset))
            })
            .collect();
        self.home_reorder_progress = 0.0;
        self.hovered_home_card = None;
    }

    /// Switches to a Home sub-view (`Root`, `Wifi`, `Bluetooth`, or `AudioOutput`) with a smooth
    /// slide+fade transition, resetting scroll & transient Wi-Fi password / context menu state.
    pub fn set_home_subview(&mut self, subview: HomeSubView) {
        if self.home_subview != subview {
            self.prev_home_subview = Some(self.home_subview);
            self.home_subview_anim_dir = if subview == HomeSubView::Root { -1.0 } else { 1.0 };
            self.home_subview_anim_progress = 0.0;
            self.home_subview = subview;
            self.home_subview_scroll_px = 0.0;
            self.hovered_home_card = None;
            self.home_dragging_slider = None;
            self.home_audio_drag = None;
            self.reset_home_mixer();
            self.wifi_context_menu = None;
            self.wifi_expanded_ssid = None;
            self.wifi_password_input.clear();
            self.wifi_password_focused = false;
            self.wifi_password_revealed = false;
            self.wifi_password_caret_visible = true;
        }
    }

    /// Resets Home after its collapse settles or when navigating away from the slide.
    pub fn reset_home_subview(&mut self) {
        self.home_subview = HomeSubView::Root;
        self.prev_home_subview = None;
        self.home_subview_anim_progress = 1.0;
        self.home_subview_scroll_px = 0.0;
        self.home_dragging_slider = None;
        self.home_audio_drag = None;
        self.reset_home_mixer();
        self.wifi_context_menu = None;
        self.wifi_expanded_ssid = None;
        self.wifi_password_input.clear();
        self.wifi_password_focused = false;
        self.wifi_password_revealed = false;
        self.wifi_password_caret_visible = true;
    }

    #[inline]
    pub fn target_qc_tile_fills(&self) -> (f32, f32, f32, f32) {
        let wifi = if self.qc.wifi_radio_on { 1.0 } else { 0.0 };
        let bt = if self.qc.bt_radio_on { 1.0 } else { 0.0 };
        let dnd = if self.qc.dnd_enabled { 1.0 } else { 0.0 };
        let power = if self.qc.power_mode != crate::win32::system_status::PowerPerformanceMode::Balanced
            || self.battery.is_charging
        {
            1.0
        } else {
            0.0
        };
        (wifi, bt, dnd, power)
    }

    /// Snaps Quick Control tile fill levels directly to their current states (used on initial
    /// sample hydration so opening Home for the first time does not flash a fake sweep).
    pub fn snap_qc_tile_fills(&mut self) {
        let (w, b, d, p) = self.target_qc_tile_fills();
        self.qc_wifi_fill = w;
        self.qc_bt_fill = b;
        self.qc_dnd_fill = d;
        self.qc_power_fill = p;
    }

    /// Returns `true` when the lightweight lyrics timeline sync timer should run.
    pub fn should_sync_lyrics_timer(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && self.lyrics_enabled
            && self.media.has_session
            && self.media.is_playing
            && matches!(self.mode, NotchMode::LyricsSplit | NotchMode::LyricsSingle)
    }

    /// Advances `spectrum_phase` smoothly by `dt` seconds.
    pub fn advance_spectrum(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let clamped_dt = dt.min(MAX_STEP_DT);
        self.spectrum_phase =
            (self.spectrum_phase + clamped_dt * SPECTRUM_SPEED_RAD_PER_SEC) % std::f32::consts::TAU;
    }

    /// Advances all notch springs and lyric transition progress by `dt` seconds.
    /// Returns `true` while any animation is still active.
    pub fn tick(&mut self, dt: f32) -> bool {
        let clamped_dt = if dt.is_finite() && dt > 0.0 {
            dt.min(MAX_STEP_DT)
        } else {
            0.0
        };

        self.width.step(clamped_dt);
        self.home_mixer_extension.step(clamped_dt);
        let home_leaving_tab = self.is_home_subview_leaving_tab();
        if !self.is_home_subview_collapsing()
            && !home_leaving_tab
            && !self.home_row_offsets.is_empty()
        {
            self.home_reorder_progress =
                (self.home_reorder_progress + clamped_dt / HOME_ROW_REORDER_SECS).min(1.0);
            if self.home_reorder_progress >= 1.0 {
                self.home_row_offsets.clear();
            }
        }
        self.height.step(clamped_dt);
        self.offset_y.step(clamped_dt);
        self.corner_radius.step(clamped_dt);
        self.opacity.step(clamped_dt);

        if self.lyric_anim_progress < 1.0 && clamped_dt > 0.0 {
            self.lyric_anim_progress =
                (self.lyric_anim_progress + clamped_dt / LYRIC_ANIM_DURATION_SECS).min(1.0);
        }

        if self.home_subview_anim_progress < 1.0 && clamped_dt > 0.0 {
            self.home_subview_anim_progress = safe_clamp_f32(
                self.home_subview_anim_progress + clamped_dt / HOME_SUBVIEW_ANIM_DURATION_SECS,
                0.0,
                1.0,
            );
            if self.home_subview_anim_progress >= 1.0 {
                self.home_subview_anim_progress = 1.0;
                self.prev_home_subview = None;
            }
        } else if self.home_subview_anim_progress >= 1.0 {
            self.prev_home_subview = None;
        }

        if clamped_dt > 0.0 {
            if !self.is_home_visible() {
                self.snap_qc_tile_fills();
            } else {
                let (tw, tb, td, tp) = self.target_qc_tile_fills();
                let step = clamped_dt / QC_TILE_FILL_DURATION_SECS;
                let approach = |cur: &mut f32, target: f32| {
                    let diff = target - *cur;
                    if diff.abs() <= step {
                        *cur = target;
                    } else {
                        *cur = safe_clamp_f32(*cur + diff.signum() * step, 0.0, 1.0);
                    }
                };
                approach(&mut self.qc_wifi_fill, tw);
                approach(&mut self.qc_bt_fill, tb);
                approach(&mut self.qc_dnd_fill, td);
                approach(&mut self.qc_power_fill, tp);
            }
        }

        if clamped_dt > 0.0 {
            self.translate.tick_dropdown_anim(clamped_dt);
        }

        if self.translate.status == TranslateStatus::Loading && clamped_dt > 0.0 {
            self.translate.loading_phase = (self.translate.loading_phase + clamped_dt * 1.45) % 1.0;
        }
        if self.chat.status == ChatStatus::Loading && clamped_dt > 0.0 {
            self.chat.loading_phase = (self.chat.loading_phase + clamped_dt * 1.45) % 1.0;
        }
        if self.mode == NotchMode::WhatsAppToast && clamped_dt > 0.0 {
            if self.active_timer_toast.is_some() {
                self.timer_toast_elapsed_secs =
                    (self.timer_toast_elapsed_secs + clamped_dt) % TIMER_TOAST_SHAKE_CYCLE_SECS;
            } else if self.active_battery_toast.is_none() {
                self.whatsapp_toast_breath_secs = (self.whatsapp_toast_breath_secs + clamped_dt)
                    % WHATSAPP_TOAST_BREATH_CYCLE_SECS;
            }
        }

        let target_slide = self.active_slide.target_offset();
        let max_slide = (NotchSlide::COUNT - 1) as f32;
        if self.slide_anim_progress < 1.0 && clamped_dt > 0.0 {
            self.slide_anim_progress = safe_clamp_f32(
                self.slide_anim_progress + clamped_dt / SLIDE_TRANSITION_DURATION_SECS,
                0.0,
                1.0,
            );
            let eased = ease_out_cubic(self.slide_anim_progress);
            if let Some(prev) = self.prev_slide {
                let start = prev.target_offset();
                self.slide_offset = safe_clamp_f32(
                    start + (target_slide - start) * eased,
                    0.0,
                    max_slide,
                );
            } else {
                self.slide_offset = target_slide;
            }
            if self.slide_anim_progress >= 1.0 {
                self.slide_anim_progress = 1.0;
                self.prev_slide = None;
                self.slide_offset = target_slide;
            }
        } else if self.slide_anim_progress >= 1.0 {
            self.prev_slide = None;
            self.slide_offset = target_slide;
        }

        // Calendar only stays extended while the Tasks slide is active in MediaExpanded;
        // switching to any other tab smoothly collapses `calendar_progress` in lockstep with width.
        let target_cal = if self.show_calendar
            && self.active_slide == NotchSlide::Tasks
            && self.mode == NotchMode::MediaExpanded
        {
            1.0
        } else {
            0.0
        };
        if (self.calendar_progress - target_cal).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-10.0 * clamped_dt).exp(), 0.0, 1.0);
            self.calendar_progress = safe_clamp_f32(
                self.calendar_progress + (target_cal - self.calendar_progress) * alpha,
                0.0,
                1.0,
            );
            if (self.calendar_progress - target_cal).abs() <= 0.002 {
                self.calendar_progress = target_cal;
            }
        } else if (self.calendar_progress - target_cal).abs() <= 0.002 {
            self.calendar_progress = target_cal;
        }

        let target_sysmon = if self.show_sysmon
            && self.active_slide == NotchSlide::ScreenTime
            && self.mode == NotchMode::MediaExpanded
        {
            1.0
        } else {
            0.0
        };
        if (self.sysmon_progress - target_sysmon).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-10.0 * clamped_dt).exp(), 0.0, 1.0);
            self.sysmon_progress = safe_clamp_f32(
                self.sysmon_progress + (target_sysmon - self.sysmon_progress) * alpha,
                0.0,
                1.0,
            );
            if (self.sysmon_progress - target_sysmon).abs() <= 0.002 {
                self.sysmon_progress = target_sysmon;
            }
        } else if (self.sysmon_progress - target_sysmon).abs() <= 0.002 {
            self.sysmon_progress = target_sysmon;
        }

        let target_week = if self.calendar_view_mode == CalendarViewMode::Week {
            1.0
        } else {
            0.0
        };
        if (self.calendar_week_progress - target_week).abs() > 0.002 && clamped_dt > 0.0 {
            let step = (clamped_dt / 0.24).min(1.0);
            if target_week > self.calendar_week_progress {
                self.calendar_week_progress = (self.calendar_week_progress + step).min(1.0);
            } else {
                self.calendar_week_progress = (self.calendar_week_progress - step).max(0.0);
            }
            if (self.calendar_week_progress - target_week).abs() <= 0.002 {
                self.calendar_week_progress = target_week;
            }
        } else if (self.calendar_week_progress - target_week).abs() <= 0.002 {
            self.calendar_week_progress = target_week;
        }

        let target_lyrics = if self.mode == NotchMode::LyricsSplit {
            1.0
        } else {
            0.0
        };
        if (self.lyrics_progress - target_lyrics).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-10.0 * clamped_dt).exp(), 0.0, 1.0);
            self.lyrics_progress = safe_clamp_f32(
                self.lyrics_progress + (target_lyrics - self.lyrics_progress) * alpha,
                0.0,
                1.0,
            );
            if (self.lyrics_progress - target_lyrics).abs() <= 0.002 {
                self.lyrics_progress = target_lyrics;
            }
        } else if (self.lyrics_progress - target_lyrics).abs() <= 0.002 {
            self.lyrics_progress = target_lyrics;
        }

        let target_ask = if self.mode == NotchMode::AskGemini {
            1.0
        } else {
            0.0
        };
        if (self.ask_gemini_progress - target_ask).abs() > 0.002 && clamped_dt > 0.0 {
            // Smooth linear timeline so the renderer applies a single unified `ease_out_cubic`
            // curve without double-accelerating frame 1.
            let duration = if target_ask > 0.5 { 0.24 } else { 0.22 };
            let step = (clamped_dt / duration).min(1.0);
            if target_ask > self.ask_gemini_progress {
                self.ask_gemini_progress = (self.ask_gemini_progress + step).min(1.0);
            } else {
                self.ask_gemini_progress = (self.ask_gemini_progress - step).max(0.0);
            }
            if (self.ask_gemini_progress - target_ask).abs() <= 0.002 {
                self.ask_gemini_progress = target_ask;
            }
        } else if (self.ask_gemini_progress - target_ask).abs() <= 0.002 {
            self.ask_gemini_progress = target_ask;
        }

        if home_leaving_tab && !self.is_home_subview_leaving_tab() {
            self.finish_home_subview_exit();
        }

        let target_spot = if self.mode == NotchMode::Spotlight {
            1.0
        } else {
            0.0
        };
        if (self.spotlight_progress - target_spot).abs() > 0.002 && clamped_dt > 0.0 {
            let duration = 0.22;
            let step = (clamped_dt / duration).min(1.0);
            if target_spot > self.spotlight_progress {
                self.spotlight_progress = (self.spotlight_progress + step).min(1.0);
            } else {
                self.spotlight_progress = (self.spotlight_progress - step).max(0.0);
            }
            if (self.spotlight_progress - target_spot).abs() <= 0.002 {
                self.spotlight_progress = target_spot;
            }
        } else if (self.spotlight_progress - target_spot).abs() <= 0.002 {
            self.spotlight_progress = target_spot;
        }

        let target_hanging = self.target_hanging_progress();
        if (self.hanging_progress - target_hanging).abs() > 0.002 && clamped_dt > 0.0 {
            let duration = 0.22;
            let step = (clamped_dt / duration).min(1.0);
            if target_hanging > self.hanging_progress {
                self.hanging_progress = (self.hanging_progress + step).min(1.0);
            } else {
                self.hanging_progress = (self.hanging_progress - step).max(0.0);
            }
            if (self.hanging_progress - target_hanging).abs() <= 0.002 {
                self.hanging_progress = target_hanging;
            }
        } else if (self.hanging_progress - target_hanging).abs() <= 0.002 {
            self.hanging_progress = target_hanging;
        }

        let target_wa = if self.mode == NotchMode::WhatsAppToast {
            1.0
        } else {
            0.0
        };
        if (self.whatsapp_toast_progress - target_wa).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-12.0 * clamped_dt).exp(), 0.0, 1.0);
            self.whatsapp_toast_progress = safe_clamp_f32(
                self.whatsapp_toast_progress + (target_wa - self.whatsapp_toast_progress) * alpha,
                0.0,
                1.0,
            );
            if (self.whatsapp_toast_progress - target_wa).abs() <= 0.002 {
                self.whatsapp_toast_progress = target_wa;
            }
        } else if (self.whatsapp_toast_progress - target_wa).abs() <= 0.002 {
            self.whatsapp_toast_progress = target_wa;
        }

        // Smoothly lerp Media tab album-art ambient radial gradient color & visibility.
        let target_media_amb_a = if self.media.has_session && self.media.thumbnail.is_some() {
            1.0
        } else {
            0.0
        };
        if clamped_dt > 0.0 {
            if (self.media_ambient_alpha - target_media_amb_a).abs() > 0.003 {
                let a_step = safe_clamp_f32(1.0 - (-7.5 * clamped_dt).exp(), 0.0, 1.0);
                self.media_ambient_alpha = safe_clamp_f32(
                    self.media_ambient_alpha
                        + (target_media_amb_a - self.media_ambient_alpha) * a_step,
                    0.0,
                    1.0,
                );
                if (self.media_ambient_alpha - target_media_amb_a).abs() <= 0.003 {
                    self.media_ambient_alpha = target_media_amb_a;
                }
            }
            let c_step = safe_clamp_f32(1.0 - (-6.5 * clamped_dt).exp(), 0.0, 1.0);
            for ch in 0..3 {
                let diff = self.spectrum_accent_rgb[ch] - self.media_ambient_rgb[ch];
                if diff.abs() > 0.003 {
                    self.media_ambient_rgb[ch] =
                        safe_clamp_f32(self.media_ambient_rgb[ch] + diff * c_step, 0.0, 1.0);
                    if (self.spectrum_accent_rgb[ch] - self.media_ambient_rgb[ch]).abs() <= 0.003 {
                        self.media_ambient_rgb[ch] = self.spectrum_accent_rgb[ch];
                    }
                }
            }

            // Smooth fade for the subtle bottom-right shortcut hint on hover.
            let target_hover_a = if self.expanded_hovered
                && matches!(
                    self.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit | NotchMode::AskGemini
                ) {
                1.0
            } else {
                0.0
            };
            if (self.expanded_hover_alpha - target_hover_a).abs() > 0.003 {
                let h_step = safe_clamp_f32(1.0 - (-10.0 * clamped_dt).exp(), 0.0, 1.0);
                self.expanded_hover_alpha = safe_clamp_f32(
                    self.expanded_hover_alpha
                        + (target_hover_a - self.expanded_hover_alpha) * h_step,
                    0.0,
                    1.0,
                );
                if (self.expanded_hover_alpha - target_hover_a).abs() <= 0.003 {
                    self.expanded_hover_alpha = target_hover_a;
                }
            }

            // Smooth fade for the 2-line Search & Gemini header tooltips.
            let target_spot_tip =
                if self.spotlight_corner_hovered && self.mode == NotchMode::MediaExpanded {
                    1.0
                } else {
                    0.0
                };
            if (self.spotlight_tooltip_alpha - target_spot_tip).abs() > 0.003 {
                let speed = if target_spot_tip > self.spotlight_tooltip_alpha {
                    14.0
                } else {
                    12.0
                };
                let step = safe_clamp_f32(1.0 - (-speed * clamped_dt).exp(), 0.0, 1.0);
                self.spotlight_tooltip_alpha = safe_clamp_f32(
                    self.spotlight_tooltip_alpha
                        + (target_spot_tip - self.spotlight_tooltip_alpha) * step,
                    0.0,
                    1.0,
                );
                if (self.spotlight_tooltip_alpha - target_spot_tip).abs() <= 0.003 {
                    self.spotlight_tooltip_alpha = target_spot_tip;
                }
            }
            let target_gem_tip =
                if self.gemini_corner_hovered && self.mode == NotchMode::MediaExpanded {
                    1.0
                } else {
                    0.0
                };
            if (self.gemini_tooltip_alpha - target_gem_tip).abs() > 0.003 {
                let speed = if target_gem_tip > self.gemini_tooltip_alpha {
                    14.0
                } else {
                    12.0
                };
                let step = safe_clamp_f32(1.0 - (-speed * clamped_dt).exp(), 0.0, 1.0);
                self.gemini_tooltip_alpha = safe_clamp_f32(
                    self.gemini_tooltip_alpha
                        + (target_gem_tip - self.gemini_tooltip_alpha) * step,
                    0.0,
                    1.0,
                );
                if (self.gemini_tooltip_alpha - target_gem_tip).abs() <= 0.003 {
                    self.gemini_tooltip_alpha = target_gem_tip;
                }
            }
        }

        self.width.snap_if_settled(SETTLE_EPSILON);
        self.home_mixer_extension.snap_if_settled(SETTLE_EPSILON);
        self.height.snap_if_settled(SETTLE_EPSILON);
        self.offset_y.snap_if_settled(SETTLE_EPSILON);
        self.corner_radius.snap_if_settled(SETTLE_EPSILON);
        self.opacity.snap_if_settled(SETTLE_EPSILON);

        if self.is_home_subview_collapsing()
            && [
                self.width,
                self.height,
                self.offset_y,
                self.corner_radius,
                self.opacity,
            ]
            .into_iter()
            .all(|spring| spring.is_settled(SETTLE_EPSILON))
        {
            self.finish_home_subview_exit();
        }

        self.is_animating()
    }

    pub fn is_animating(&self) -> bool {
        let target_cal = if self.show_calendar
            && self.active_slide == NotchSlide::Tasks
            && self.mode == NotchMode::MediaExpanded
        {
            1.0
        } else {
            0.0
        };
        let target_lyrics = if self.mode == NotchMode::LyricsSplit {
            1.0
        } else {
            0.0
        };
        let target_ask = if self.mode == NotchMode::AskGemini {
            1.0
        } else {
            0.0
        };
        let target_wa = if self.mode == NotchMode::WhatsAppToast {
            1.0
        } else {
            0.0
        };
        let target_media_amb_a = if self.media.has_session && self.media.thumbnail.is_some() {
            1.0
        } else {
            0.0
        };
        let media_amb_anim = (self.media_ambient_alpha - target_media_amb_a).abs() > 0.003
            || (0..3)
                .any(|ch| (self.spectrum_accent_rgb[ch] - self.media_ambient_rgb[ch]).abs() > 0.003);
        let target_hover_a = if self.expanded_hovered
            && matches!(
                self.mode,
                NotchMode::MediaExpanded | NotchMode::LyricsSplit | NotchMode::AskGemini
            ) {
            1.0
        } else {
            0.0
        };
        let target_spot_tip =
            if self.spotlight_corner_hovered && self.mode == NotchMode::MediaExpanded {
                1.0
            } else {
                0.0
            };
        let target_gem_tip =
            if self.gemini_corner_hovered && self.mode == NotchMode::MediaExpanded {
                1.0
            } else {
                0.0
            };
        let hover_hint_anim = (self.expanded_hover_alpha - target_hover_a).abs() > 0.003
            || (self.spotlight_tooltip_alpha - target_spot_tip).abs() > 0.003
            || (self.gemini_tooltip_alpha - target_gem_tip).abs() > 0.003;
        let target_week = if self.calendar_view_mode == CalendarViewMode::Week {
            1.0
        } else {
            0.0
        };
        let cal_week_anim = (self.calendar_week_progress - target_week).abs() > 0.002;
        let (tw, tb, td, tp) = self.target_qc_tile_fills();
        let qc_fill_anim = self.is_home_visible()
            && ((self.qc_wifi_fill - tw).abs() > 0.002
                || (self.qc_bt_fill - tb).abs() > 0.002
                || (self.qc_dnd_fill - td).abs() > 0.002
                || (self.qc_power_fill - tp).abs() > 0.002);
        self.is_home_subview_collapsing()
            || !self.width.is_settled(SETTLE_EPSILON)
            || !self.home_mixer_extension.is_settled(SETTLE_EPSILON)
            || !self.home_row_offsets.is_empty()
            || !self.height.is_settled(SETTLE_EPSILON)
            || cal_week_anim
            || media_amb_anim
            || hover_hint_anim
            || qc_fill_anim
            || self.home_subview_anim_progress < 1.0
            || !self.offset_y.is_settled(SETTLE_EPSILON)
            || !self.corner_radius.is_settled(SETTLE_EPSILON)
            || !self.opacity.is_settled(SETTLE_EPSILON)
            || self.slide_anim_progress < 1.0
            || (self.slide_offset - self.active_slide.target_offset()).abs() > 0.002
            || (self.calendar_progress - target_cal).abs() > 0.002
            || (self.sysmon_progress
                - if self.show_sysmon
                    && self.active_slide == NotchSlide::ScreenTime
                    && self.mode == NotchMode::MediaExpanded
                {
                    1.0
                } else {
                    0.0
                })
            .abs()
                > 0.002
            || (self.lyrics_progress - target_lyrics).abs() > 0.002
            || (self.ask_gemini_progress - target_ask).abs() > 0.002
            || (self.spotlight_progress
                - if self.mode == NotchMode::Spotlight {
                    1.0
                } else {
                    0.0
                })
            .abs()
                > 0.002
            || (self.hanging_progress - self.target_hanging_progress()).abs() > 0.002
            || (self.whatsapp_toast_progress - target_wa).abs() > 0.002
            || self.lyric_anim_progress < 1.0
            || self.translate.is_dropdown_animating()
    }
}

fn notepad_txt_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let trimmed = appdata.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed).join("lyco-shell").join("notepad.txt"))
}

fn load_notepad_text() -> String {
    let Some(path) = notepad_txt_path() else {
        return String::new();
    };
    let Ok(contents) = fs::read_to_string(&path) else {
        return String::new();
    };
    contents.chars().take(NOTEPAD_MAX_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::{ExpandedMediaLayout, MediaButton, NotchMode, NotchState, Spring1D};
    use crate::notch::config::NotchConfig;
    use crate::notch::providers::{DecodedBitmap, MediaSnapshot};

    #[test]
    fn spring_converges_and_settles_at_target() {
        let mut spring = Spring1D::new(0.0, 320.0, 28.0);
        spring.set_target(360.0);
        assert!(!spring.is_settled(0.01));

        for _ in 0..240 {
            spring.step(1.0 / 60.0);
            if spring.is_settled(0.01) {
                break;
            }
        }

        assert!(spring.is_settled(0.01));
        assert!((spring.value - 360.0).abs() <= 0.01);
    }

    #[test]
    fn spring_clamps_large_dt_spike_without_exploding() {
        let mut spiked = Spring1D::new(210.0, 260.0, 32.25);
        spiked.set_target(420.0);
        spiked.step(5.0);

        let mut clamped = Spring1D::new(210.0, 260.0, 32.25);
        clamped.set_target(420.0);
        clamped.step(super::MAX_STEP_DT);

        assert!(spiked.value.is_finite());
        assert_eq!(spiked.value, clamped.value);
        assert_eq!(spiked.velocity, clamped.velocity);
    }

    #[test]
    fn notch_state_transitions_and_stops_animating() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        assert_eq!(state.mode, NotchMode::Compact);
        assert!(!state.is_animating());

        state.set_mode(NotchMode::MediaExpanded, &cfg);
        assert!(state.is_animating());

        let mut still_animating = true;
        for _ in 0..240 {
            still_animating = state.tick(1.0 / 60.0);
            if !still_animating {
                break;
            }
        }

        assert!(!still_animating);
        assert!(!state.is_animating());
        assert_eq!(
            state.width.value,
            cfg.expanded_width
                .max(super::EXPANDED_MEDIA_WIDTH_DIP)
                .max(super::MIN_EXPANDED_HEADER_WIDTH_DIP)
        );
        assert_eq!(
            state.height.value,
            (cfg.expanded_height
                + super::EXPANDED_STATUS_STRIP_EXTRA_H_DIP
                + super::EXPANDED_SEEK_BAR_EXTRA_H_DIP)
                .max(super::EXPANDED_MEDIA_HEIGHT_DIP)
                + 10.0
        );
        assert_eq!(state.opacity.value, 1.0);
    }

    #[test]
    fn current_pill_rect_centers_horizontally_at_top() {
        let cfg = NotchConfig::default();
        let state = NotchState::new(&cfg);
        let rect = state.current_pill_rect(700.0, 1.0);
        assert_eq!(rect.left, 268.0);
        assert_eq!(rect.right, 432.0);
        assert_eq!(rect.top, 0.0);
        assert_eq!(rect.bottom, 34.0);
        assert!(rect.contains_px(350, 16));
        assert!(!rect.contains_px(100, 16));
        assert!(!rect.contains_px(350, 80));
    }

    #[test]
    fn canvas_logical_size_grows_with_ui_scale() {
        let cfg = NotchConfig::default();
        let (w, h) = super::canvas_logical_size(&cfg);
        // The fixed canvas must stay larger than every upscaled slide so nothing gets clipped.
        assert!(w >= super::TASKS_CALENDAR_WIDTH_DIP * super::UI_SCALE);
        assert!(h >= super::CLIPBOARD_SLIDE_HEIGHT_DIP * super::UI_SCALE);
        // Widest slide (calendar) plus symmetric ear/overshoot padding, all scaled by `UI_SCALE`.
        let base_w = super::TASKS_CALENDAR_WIDTH_DIP + super::CANVAS_PADDING_X_DIP * 2.0;
        assert!((w - base_w * super::UI_SCALE).abs() < 0.5);
    }

    #[test]
    fn ui_scale_multiplies_dpi_and_sanitises_bad_input() {
        assert_eq!(super::ui_scale(1.0), super::UI_SCALE);
        assert_eq!(super::ui_scale(1.5), 1.5 * super::UI_SCALE);
        assert_eq!(super::ui_scale(0.0), super::UI_SCALE);
        assert_eq!(super::ui_scale(-2.0), super::UI_SCALE);
        assert_eq!(super::ui_scale(f32::NAN), super::UI_SCALE);
    }

    #[test]
    fn expanded_pill_rect_is_clamped_to_monitor_work_area() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        // 800x600 monitor at 100% DPI: the 790 DIP calendar slide would overshoot once upscaled.
        state.monitor_logical_width = 800.0;
        state.monitor_logical_height = 600.0;
        state.width.value = super::TASKS_CALENDAR_WIDTH_DIP;
        state.height.value = super::CLIPBOARD_SLIDE_HEIGHT_DIP;

        let scale = super::ui_scale(1.0);
        let rect = state.current_pill_rect(1200.0, scale);
        assert!(rect.width() <= 800.0, "pill width must not overshoot the monitor");
        assert!(rect.height() <= 600.0, "pill height must not overshoot the monitor");
        // The clamp is symmetric, so the pill stays horizontally centered in the canvas.
        assert!((rect.center().0 - 600.0).abs() < 0.01);
    }

    #[test]
    fn play_pause_toggle_preserves_cached_thumbnail_revision() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);

        state.apply_media_snapshot(MediaSnapshot {
            title: "Song A".to_owned(),
            artist: "Artist A".to_owned(),
            album: "Album A".to_owned(),
            is_playing: true,
            has_session: true,
            can_next: true,
            can_previous: true,
            thumbnail: Some(DecodedBitmap {
                width: 2,
                height: 2,
                data: vec![255; 16],
            }),
            accent_rgb: Some([255, 128, 64]),
            ..MediaSnapshot::default()
        });
        let rev_after_track = state.media_art_revision;
        assert_eq!(rev_after_track, 1);
        assert!(state.media.thumbnail.is_some());

        // Playback toggle sends `thumbnail: None` for the exact same track.
        state.apply_media_snapshot(MediaSnapshot {
            title: "Song A".to_owned(),
            artist: "Artist A".to_owned(),
            album: "Album A".to_owned(),
            is_playing: false,
            has_session: true,
            can_next: true,
            can_previous: true,
            thumbnail: None,
            accent_rgb: None,
            ..MediaSnapshot::default()
        });
        assert_eq!(state.media_art_revision, rev_after_track);
        assert!(state.media.thumbnail.is_some());

        // Late-arriving real thumbnail (e.g. YouTube replacing Chrome logo under same title) bumps revision.
        state.apply_media_snapshot(MediaSnapshot {
            title: "Song A".to_owned(),
            artist: "Artist A".to_owned(),
            album: "Album A".to_owned(),
            is_playing: true,
            has_session: true,
            can_next: true,
            can_previous: false,
            thumbnail: Some(DecodedBitmap {
                width: 2,
                height: 2,
                data: vec![128; 16],
            }),
            accent_rgb: Some([64, 200, 255]),
            ..MediaSnapshot::default()
        });
        assert_eq!(state.media_art_revision, rev_after_track + 1);
        assert!(state.is_media_button_enabled(MediaButton::Next));
        assert!(!state.is_media_button_enabled(MediaButton::Previous));
    }

    #[test]
    fn clock_text_formats_hhmm_and_detects_minute_change() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        assert_eq!(state.clock_text.len(), 5);
        assert_eq!(state.clock_text.as_bytes()[2], b':');

        let same = state.clock_text.clone();
        assert!(!state.update_clock_text(same));

        let next = if state.clock_text == "09:42" {
            "09:43"
        } else {
            "09:42"
        };
        assert!(state.update_clock_text(next.to_owned()));
        assert_eq!(state.clock_text, next);
        assert!(!state.update_clock_text(next.to_owned()));
    }

    #[test]
    fn hidden_mode_converges_to_fullscreen_peek_handle() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_hidden_with_behavior(super::HiddenBehavior::PeekBar, &cfg);
        for _ in 0..240 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(state.width.value, super::PEEK_WIDTH_DIP);
        assert_eq!(state.height.value, super::PEEK_HEIGHT_DIP);
        assert_eq!(state.opacity.value, super::PEEK_OPACITY);
    }

    #[test]
    fn fullscreen_without_hover_retracts_completely_to_zero() {
        let mut cfg = NotchConfig::default();
        cfg.allow_hover_on_fullscreen = false;
        cfg.show_bar_on_fullscreen = true; // must be ignored when allow_hover_on_fullscreen == false

        let behavior = super::resolve_occlusion_hidden_behavior(
            super::WindowOcclusion::Fullscreen,
            &cfg,
        );
        assert_eq!(behavior, Some(super::HiddenBehavior::CompletelyHidden));

        let mut state = NotchState::new(&cfg);
        if let Some(b) = behavior {
            state.set_hidden_with_behavior(b, &cfg);
        }
        for _ in 0..300 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(state.width.value, 0.0);
        assert_eq!(state.height.value, 0.0);
        assert_eq!(state.opacity.value, 0.0);
    }

    #[test]
    fn overview_active_retracts_to_zero_and_restores_on_close() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);

        state.set_overview_active(true, &cfg, super::WindowOcclusion::None);
        assert!(state.overview_active);
        assert_eq!(state.mode, NotchMode::Hidden);
        assert_eq!(state.hidden_behavior, super::HiddenBehavior::CompletelyHidden);
        assert_eq!(state.width.target, 0.0);
        assert_eq!(state.height.target, 0.0);
        assert_eq!(state.opacity.target, 0.0);

        for _ in 0..300 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(state.width.value, 0.0);
        assert_eq!(state.height.value, 0.0);
        assert_eq!(state.opacity.value, 0.0);

        // Closing Overview with no occlusion restores Compact smoothly.
        state.set_overview_active(false, &cfg, super::WindowOcclusion::None);
        assert!(!state.overview_active);
        assert_eq!(state.mode, NotchMode::Compact);
        assert_eq!(state.width.target, cfg.compact_width);
        assert_eq!(state.height.target, cfg.compact_height);
        assert_eq!(state.opacity.target, 1.0);

        // Closing Overview onto a maximized window restores PeekBar smoothly.
        state.set_overview_active(true, &cfg, super::WindowOcclusion::Maximized);
        state.set_overview_active(false, &cfg, super::WindowOcclusion::Maximized);
        assert!(!state.overview_active);
        assert_eq!(state.mode, NotchMode::Hidden);
        assert_eq!(state.hidden_behavior, super::HiddenBehavior::PeekBar);
        assert_eq!(state.width.target, super::PEEK_WIDTH_DIP);
        assert_eq!(state.height.target, super::PEEK_HEIGHT_DIP);
        assert_eq!(state.opacity.target, super::PEEK_OPACITY);
    }

    #[test]
    fn occlusion_policy_distinguishes_maximized_and_fullscreen_modes() {
        let mut cfg = NotchConfig::default();

        // 1. Restored normal window -> normal notch (`None`).
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::None, &cfg),
            None
        );

        // 2. Maximized window (not fullscreen) -> top peek bar (`PeekBar`).
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Maximized, &cfg),
            Some(super::HiddenBehavior::PeekBar)
        );

        // 3. Fullscreen with `auto_hide_fullscreen = true` -> completely hidden (`CompletelyHidden`).
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Fullscreen, &cfg),
            Some(super::HiddenBehavior::CompletelyHidden)
        );

        // 4. Fullscreen with `auto_hide_fullscreen = false` -> stays top peek bar (`PeekBar`), not notch.
        cfg.auto_hide_fullscreen = false;
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Fullscreen, &cfg),
            Some(super::HiddenBehavior::PeekBar)
        );

        // Re-enable `auto_hide_fullscreen` to verify hover/bar sub-options.
        cfg.auto_hide_fullscreen = true;
        cfg.allow_hover_on_fullscreen = true;
        cfg.show_bar_on_fullscreen = false;
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Fullscreen, &cfg),
            Some(super::HiddenBehavior::InvisibleHoverable)
        );

        cfg.show_bar_on_fullscreen = true;
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Fullscreen, &cfg),
            Some(super::HiddenBehavior::PeekBar)
        );

        cfg.auto_hide_maximized = false;
        assert_eq!(
            super::resolve_occlusion_hidden_behavior(super::WindowOcclusion::Maximized, &cfg),
            None
        );
    }

    #[test]
    fn expanded_media_buttons_hit_test_exclusively_in_expanded_mode() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.apply_media_snapshot(MediaSnapshot {
            title: "Track".to_owned(),
            artist: "Artist".to_owned(),
            album: String::new(),
            is_playing: true,
            has_session: true,
            can_next: true,
            can_previous: true,
            thumbnail: None,
            accent_rgb: None,
            ..MediaSnapshot::default()
        });

        state.set_mode(NotchMode::MediaExpanded, &cfg);
        for _ in 0..240 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }

        let pill = state.current_pill_rect(704.0, 1.0);
        let layout = ExpandedMediaLayout::compute(pill, 1.0);
        let (px, py) = layout.play_pause_rect.center();
        let (prev_x, prev_y) = layout.prev_rect.center();
        let (next_x, next_y) = layout.next_rect.center();

        assert_eq!(
            state.hit_test_media_button(704.0, 1.0, px as i32, py as i32),
            Some(MediaButton::PlayPause)
        );
        assert_eq!(
            state.hit_test_media_button(704.0, 1.0, prev_x as i32, prev_y as i32),
            Some(MediaButton::Previous)
        );
        assert_eq!(
            state.hit_test_media_button(704.0, 1.0, next_x as i32, next_y as i32),
            Some(MediaButton::Next)
        );

        state.set_mode(NotchMode::Compact, &cfg);
        assert_eq!(
            state.hit_test_media_button(704.0, 1.0, px as i32, py as i32),
            None
        );
    }

    #[test]
    fn lyrics_two_flag_state_machine_enforces_transitions_and_invariants() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.apply_media_snapshot(MediaSnapshot {
            title: "Night Dancer".to_owned(),
            artist: "imase".to_owned(),
            is_playing: true,
            has_session: true,
            ..MediaSnapshot::default()
        });

        // 1. `lyrics_enabled == false` prevents `lyrics_pinned_single` from becoming true.
        assert!(!state.lyrics_enabled);
        assert!(!state.lyrics_pinned_single);
        state.pin_lyrics_single(&cfg);
        assert!(!state.lyrics_pinned_single);

        // Hover while disabled opens MediaExpanded; leave returns to Compact.
        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);
        state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        assert_eq!(state.mode, NotchMode::Compact);

        // 2. Enabling lyrics opens LyricsSplit; with `pinned == false`, leave -> Compact,
        // and re-hover opens LyricsSplit directly (not MediaExpanded).
        state.on_hover_enter(&cfg);
        state.enable_lyrics_and_open_split(&cfg);
        assert!(state.lyrics_enabled);
        assert!(!state.lyrics_pinned_single);
        assert_eq!(state.mode, NotchMode::LyricsSplit);

        state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        assert_eq!(state.mode, NotchMode::Compact);

        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::LyricsSplit);

        // 3. Pinning single-line sets `lyrics_pinned_single = true`, suppresses immediate hover
        // bounce, and shrinks to LyricsSingle when valid lyrics are available (falling back to
        // Compact when lyrics are NotFound/unavailable without clearing `lyrics_pinned_single`).
        state.lyrics_status = super::LyricsStatus::Ready(vec![crate::notch::lyrics::LyricsLine {
            time_ms: 0,
            text: "Test lyric line".to_owned(),
        }]);
        state.pin_lyrics_single(&cfg);
        assert!(state.lyrics_enabled);
        assert!(state.lyrics_pinned_single);
        assert!(state.suppress_hover_expand_until_leave);
        assert_eq!(state.mode, NotchMode::LyricsSingle);

        // Track skip (`Loading`) while already in `LyricsSingle` preserves `LyricsSingle` (no flicker).
        state.lyrics_status = super::LyricsStatus::Loading;
        assert_eq!(state.resting_mode(), NotchMode::LyricsSingle);

        // When lyrics resolve as `NotFound`, resting mode falls back to normal idle `Compact`
        // while keeping `lyrics_pinned_single == true` for the next track.
        state.lyrics_status = super::LyricsStatus::NotFound;
        assert!(state.lyrics_pinned_single);
        assert_eq!(state.resting_mode(), NotchMode::Compact);

        // Restore ready lyrics for the hover/leave checks below.
        state.lyrics_status = super::LyricsStatus::Ready(vec![crate::notch::lyrics::LyricsLine {
            time_ms: 0,
            text: "Test lyric line".to_owned(),
        }]);

        // Immediate hover before cursor leaves must NOT bounce back to LyricsSplit.
        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::LyricsSingle);

        // Once cursor leaves, suppression resets and a subsequent hover opens LyricsSplit.
        state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        assert!(!state.suppress_hover_expand_until_leave);
        assert_eq!(state.mode, NotchMode::LyricsSingle);

        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::LyricsSplit);
        state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        assert_eq!(state.mode, NotchMode::LyricsSingle);

        // If media session ends while pinned, temporarily show Compact without clearing the flag.
        state.apply_media_snapshot(MediaSnapshot::default());
        assert!(state.lyrics_pinned_single);
        assert_eq!(state.resting_mode(), NotchMode::Compact);

        // 4. Toggling `LyricsToggle` from `LyricsSplit` resets both flags and returns to `MediaExpanded`.
        state.set_mode(NotchMode::LyricsSplit, &cfg);
        state.toggle_lyrics(&cfg);
        assert!(!state.lyrics_enabled);
        assert!(!state.lyrics_pinned_single);
        assert!(state.shrink_leave_grace_until.is_some());
        assert_eq!(state.mode, NotchMode::MediaExpanded);

        // Verify `LyricsToggle` hit-test is active inside `LyricsSplit` at 50% center split.
        state.toggle_lyrics(&cfg);
        assert!(state.lyrics_enabled);
        assert_eq!(state.mode, NotchMode::LyricsSplit);
        let split_pill = super::PillRect {
            left: 32.0,
            top: 0.0,
            right: 672.0,
            bottom: 180.0,
        };
        let split_layout = super::LyricsSplitLayout::compute(split_pill, 1.0);
        assert_eq!(split_layout.divider_x, 352.0);
        let (lx, ly) = split_layout.media.lyrics_rect.center();
        assert_eq!(
            split_layout.hit_test(lx as i32, ly as i32),
            Some(MediaButton::LyricsToggle)
        );
    }

    #[test]
    fn lyric_line_change_resets_anim_progress_and_preserves_prev_text() {
        use std::time::{Duration, Instant};

        use crate::notch::lyrics::{LyricsLine, LyricsStatus};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        let now = Instant::now();
        state.apply_media_snapshot(MediaSnapshot {
            title: "Song".to_owned(),
            artist: "Artist".to_owned(),
            is_playing: false,
            has_session: true,
            position_ms: 5_000,
            timeline_updated_at: Some(now),
            ..MediaSnapshot::default()
        });
        state.lyrics_status = LyricsStatus::Ready(vec![
            LyricsLine {
                time_ms: 4_000,
                text: "First lyric".to_owned(),
            },
            LyricsLine {
                time_ms: 10_000,
                text: "Second lyric".to_owned(),
            },
        ]);

        assert!(state.sync_lyrics_line(now, 0));
        assert_eq!(state.lyrics_active_line, Some(0));
        assert_eq!(state.lyric_anim_progress, 0.0);
        assert!(state.is_animating());

        // Advance past duration so animation settles.
        for _ in 0..20 {
            state.tick(0.020);
        }
        assert_eq!(state.lyric_anim_progress, 1.0);

        // Move to second line: previous text is captured and progress resets to 0.0.
        state.media.position_ms = 11_000;
        let later = now + Duration::from_millis(100);
        assert!(state.sync_lyrics_line(later, 0));
        assert_eq!(state.lyrics_active_line, Some(1));
        assert_eq!(state.last_lyric_index, Some(0));
        assert_eq!(state.prev_lyric_text, "First lyric");
        assert_eq!(state.lyric_anim_progress, 0.0);
        assert_eq!(state.lyric_anim_direction, 1);

        // Large dt spike is clamped to MAX_STEP_DT (20ms), never jumping straight to 1.0.
        state.tick(5.0);
        assert!(state.lyric_anim_progress > 0.0 && state.lyric_anim_progress < 0.2);
    }

    #[test]
    fn compact_width_is_locked_between_idle_and_media_per_battery_display() {
        let mut cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);

        // Desktop without battery -> 164.0
        assert_eq!(state.compact_target_width_dip(&cfg), cfg.compact_width);

        // Laptop with battery (`IconAndPercent`) -> 196.0 in both idle and active media
        assert!(state.update_battery(crate::notch::providers::BatterySnapshot::from_raw(
            0, 1, 80, 0
        )));
        state.sync_compact_width(&cfg);
        let idle_both = state.compact_target_width_dip(&cfg);
        assert_eq!(idle_both, super::COMPACT_WIDTH_ICON_AND_PERCENT_DIP);

        state.apply_media_snapshot(MediaSnapshot {
            title: "Song".to_owned(),
            artist: "Artist".to_owned(),
            is_playing: true,
            has_session: true,
            ..MediaSnapshot::default()
        });
        state.sync_compact_width(&cfg);
        assert_eq!(state.compact_target_width_dip(&cfg), idle_both);

        // `Icon` only -> 172.0 (same for idle & media)
        cfg.battery_display = crate::notch::config::BatteryDisplayMode::Icon;
        assert_eq!(
            state.compact_target_width_dip(&cfg),
            super::COMPACT_WIDTH_ICON_ONLY_DIP
        );

        // `Percent` only -> 176.0 (same for idle & media)
        cfg.battery_display = crate::notch::config::BatteryDisplayMode::Percent;
        assert_eq!(
            state.compact_target_width_dip(&cfg),
            super::COMPACT_WIDTH_PERCENT_ONLY_DIP
        );
    }

    #[test]
    fn date_formatter_matches_uppercase_day_and_short_month_spec() {
        assert_eq!(
            super::format_date_from_parts(3, 23, 12, 2026),
            "WEDNESDAY, 23 Dec 2026"
        );
        assert_eq!(
            super::format_date_from_parts(0, 1, 1, 2027),
            "SUNDAY, 1 Jan 2027"
        );
    }

    #[test]
    fn expand_on_hover_false_requires_click_and_floating_pill_offsets_y() {
        let mut cfg = NotchConfig::default();
        cfg.expand_on_hover = false;
        cfg.floating_pill = true;
        cfg.auto_collapse_delay_ms = 4000;

        let mut state = NotchState::new(&cfg);
        assert_eq!(state.mode, NotchMode::Compact);

        // Hover must NOT expand when `expand_on_hover == false`.
        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::Compact);

        // Floating pill shifts `top` down by `FLOATING_PILL_OFFSET_Y_DIP` (8.0).
        let rect = state.current_pill_rect(704.0, 1.0);
        assert_eq!(rect.top, super::FLOATING_PILL_OFFSET_Y_DIP);
        assert_eq!(
            rect.bottom,
            super::FLOATING_PILL_OFFSET_Y_DIP + cfg.compact_height
        );

        // Left-clicking the compact pill opens `MediaExpanded`.
        assert!(state.on_compact_click(&cfg));
        assert_eq!(state.mode, NotchMode::MediaExpanded);

        // Configured delay is exposed cleanly for the auto-collapse timer.
        assert_eq!(cfg.effective_auto_collapse_delay_ms(), 4000);
    }

    #[test]
    fn auto_collapse_delay_instant_zero_vs_timed_delays() {
        let mut cfg = NotchConfig::default();
        cfg.auto_collapse_delay_ms = 0;
        assert_eq!(NotchState::collapse_delay_ms(&cfg), None);

        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);

        // With `auto_collapse_delay_ms == 0`, pointer exit collapses immediately without a timer.
        if NotchState::collapse_delay_ms(&cfg).is_none() {
            state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        }
        assert_eq!(state.mode, NotchMode::Compact);

        // `1000` ms and `2000` ms return timed delays for the Win32 timer.
        cfg.auto_collapse_delay_ms = 1000;
        assert_eq!(NotchState::collapse_delay_ms(&cfg), Some(1000));

        cfg.auto_collapse_delay_ms = 2000;
        assert_eq!(NotchState::collapse_delay_ms(&cfg), Some(2000));
    }

    #[test]
    fn floating_pill_bridges_top_gap_on_hover_and_flushes_when_maximized() {
        let mut cfg = NotchConfig::default();
        cfg.floating_pill = true;

        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        for _ in 0..240 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }

        // Restored floating expanded pill has visual `top == 8.0`, but `hover_hit_rect` bridges to `0.0`.
        let visual = state.current_pill_rect(704.0, 1.0);
        assert_eq!(visual.top, super::FLOATING_PILL_OFFSET_Y_DIP);
        assert!(!visual.contains_px(352, 3));

        let hit = state.hover_hit_rect(704.0, 1.0);
        assert_eq!(hit.top, 0.0);
        assert!(hit.contains_px(352, 3));

        // When maximized (TopBar mode), effective floating Y offset smoothly transitions to `0.0`
        // (and `target_hanging_progress()` becomes `1.0` for concave hanging mode).
        state.is_maximized_topbar = true;
        assert_eq!(state.effective_floating_offset_y_dip(), 0.0);
        assert_eq!(state.target_hanging_progress(), 1.0);
        state.offset_y.set_target(state.effective_floating_offset_y_dip());
        for _ in 0..120 {
            if !state.tick(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(state.current_pill_rect(704.0, 1.0).top, 0.0);
    }

    #[test]
    fn spotlight_transition_query_selection_and_dynamic_height() {
        use crate::spotlight::indexer::{EntryKind, IndexEntry};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        assert_eq!(state.mode, NotchMode::Compact);
        assert_eq!(state.offset_y.target, 0.0);

        // Compact -> Spotlight (empty query): detaches downward to `SPOTLIGHT_OFFSET_Y_DIP`
        // with search-bar-only height (`SPOTLIGHT_INPUT_HEIGHT_DIP`).
        state.set_mode(NotchMode::Spotlight, &cfg);
        assert_eq!(state.mode, NotchMode::Spotlight);
        assert_eq!(state.width.target, super::SPOTLIGHT_WIDTH_DIP);
        assert_eq!(state.height.target, super::SPOTLIGHT_INPUT_HEIGHT_DIP);
        assert_eq!(state.offset_y.target, super::SPOTLIGHT_OFFSET_Y_DIP);

        // Typing a query populates ranked results and grows target height proportionally.
        let entries = vec![
            IndexEntry {
                title: "Chrome".to_owned(),
                path: r"C:\Apps\Chrome.lnk".to_owned(),
                kind: EntryKind::App,
                lower_title: "chrome".to_owned(),
                parent_dir: r"C:\Apps".to_owned(),
            },
            IndexEntry {
                title: "Chromium".to_owned(),
                path: r"C:\Apps\Chromium.lnk".to_owned(),
                kind: EntryKind::App,
                lower_title: "chromium".to_owned(),
                parent_dir: r"C:\Apps".to_owned(),
            },
        ];
        state.set_spotlight_query("chr".to_owned(), &entries, &cfg);
        assert_eq!(state.spotlight_results.len(), 2);
        assert_eq!(state.spotlight_selected_index, 0);
        let expected_h = super::SPOTLIGHT_INPUT_HEIGHT_DIP
            + super::SPOTLIGHT_RESULTS_PAD_DIP * 2.0
            + 2.0 * super::SPOTLIGHT_ROW_HEIGHT_DIP;
        assert_eq!(state.height.target, expected_h);

        // Up/Down selection wraps cleanly.
        state.spotlight_move_selection(1);
        assert_eq!(state.spotlight_selected_index, 1);
        state.spotlight_move_selection(1);
        assert_eq!(state.spotlight_selected_index, 0);
        state.spotlight_move_selection(-1);
        assert_eq!(state.spotlight_selected_index, 1);

        // Spotlight -> Compact clears query/results and returns offset_y back to 0.0.
        state.set_mode(NotchMode::Compact, &cfg);
        assert_eq!(state.mode, NotchMode::Compact);
        assert!(state.spotlight_query.is_empty());
        assert!(state.spotlight_results.is_empty());
        assert_eq!(state.offset_y.target, 0.0);
    }

    #[test]
    fn duration_formatting_ratio_and_playing_vs_paused_interpolation() {
        use std::time::{Duration, Instant};

        assert_eq!(super::format_duration_ms(0), "0:00");
        assert_eq!(super::format_duration_ms(84_000), "1:24");
        assert_eq!(super::format_duration_ms(225_000), "3:45");
        assert_eq!(super::format_duration_ms(3_661_000), "1:01:01");

        // Safe ratio calculation when duration_ms == 0 or position > duration.
        assert_eq!(super::compute_seek_ratio(5_000, 0), 0.0);
        assert!((super::compute_seek_ratio(90_000, 180_000) - 0.5).abs() < 1e-6);
        assert_eq!(super::compute_seek_ratio(250_000, 180_000), 1.0);

        // Interpolation advances when Playing and stays fixed when Paused.
        let base = Instant::now();
        let later = base + Duration::from_secs(5);
        let playing = MediaSnapshot {
            has_session: true,
            is_playing: true,
            position_ms: 10_000,
            duration_ms: 100_000,
            timeline_updated_at: Some(base),
            ..MediaSnapshot::default()
        };
        assert_eq!(playing.interpolated_position_ms(later), 15_000);

        let paused = MediaSnapshot {
            is_playing: false,
            ..playing
        };
        assert_eq!(paused.interpolated_position_ms(later), 10_000);
    }

    #[test]
    fn carousel_next_prev_slide_and_smooth_offset_convergence() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Media);
        assert_eq!(state.slide_offset, super::NotchSlide::Media.target_offset());

        // Next slide -> Tasks
        state.next_slide(&cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Tasks);
        let media_off = super::NotchSlide::Media.target_offset();
        let tasks_off = super::NotchSlide::Tasks.target_offset();
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.slide_offset.is_finite());
            assert!(state.slide_offset >= media_off && state.slide_offset <= tasks_off);
        }
        assert_eq!(state.slide_offset, tasks_off);

        // Prev slide -> back to Media
        state.prev_slide(&cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Media);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.slide_offset.is_finite());
            assert!(state.slide_offset >= media_off && state.slide_offset <= tasks_off);
        }
        assert_eq!(state.slide_offset, media_off);

        // Prev slide from Media -> Home (leftmost at index 0)
        state.prev_slide(&cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Home);
        assert_eq!(super::NotchSlide::Home.index(), 0);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.slide_offset.is_finite());
            assert!(state.slide_offset >= 0.0 && state.slide_offset <= media_off);
        }
        assert_eq!(state.slide_offset, 0.0);
    }

    #[test]
    fn home_root_layout_and_input_follow_the_live_pill() {
        use super::{
            HomeCardHit, HomePaneLayout, HomeSliderKind, NotchSlide, TOP_STATUS_STRIP_TOTAL_DIP,
        };

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        let scale = 1.5;
        let canvas = 1500.0;
        state.set_slide(NotchSlide::Home, &cfg);
        assert!(
            state
                .home_root_frame(state.current_pill_rect(canvas, scale), scale)
                .is_none()
        );
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        for _ in 0..9 {
            state.tick(0.016);
        }
        let live = state.current_pill_rect(canvas, scale);
        let frame = state.home_root_frame(live, scale).unwrap();
        assert!(frame.scale_x < 1.0 && frame.scale_y < 1.0);
        let header = TOP_STATUS_STRIP_TOTAL_DIP * scale;
        let (left, top) = frame.map_point(0.0, header);
        let (right, bottom) = frame.map_point(frame.layout_pill.right, frame.layout_pill.bottom);
        assert!((left - live.left).abs() < 0.01 && (right - live.right).abs() < 0.01);
        assert!((top - live.top - header).abs() < 0.01 && (bottom - live.bottom).abs() < 0.01);
        let layout = HomePaneLayout::compute(frame.layout_pill, true, scale);
        let (x, y) = layout.wifi_toggle_rect.center();
        let (x, y) = frame.map_point(x, y);
        let (x, y) = frame.layout_point(x.round() as i32, y.round() as i32);
        assert_eq!(layout.hit_test(x, y), Some(HomeCardHit::WifiToggle));
        let (x, y) = layout.volume_track_rect.center();
        let (x, _) = frame.map_point(x, y);
        let percent =
            layout.slider_percent_for_x(HomeSliderKind::Volume, frame.layout_x(x.round() as i32));
        assert!((49..=51).contains(&percent));

        for _ in 0..180 {
            state.tick(0.016);
        }
        let expanded = state
            .home_root_frame(state.current_pill_rect(canvas, scale), scale)
            .unwrap();
        assert_eq!((expanded.scale_x, expanded.scale_y), (1.0, 1.0));
        state.set_mode(NotchMode::Compact, &cfg);
        for _ in 0..9 {
            state.tick(0.016);
        }
        let closing = state
            .home_root_frame(state.current_pill_rect(canvas, scale), scale)
            .unwrap();
        assert!(closing.scale_x < 1.0 && closing.scale_y < 1.0);
    }

    #[test]
    fn home_slide_greeting_date_layout_and_visibility() {
        assert_eq!(super::format_home_greeting_from_hour(6), "Good Morning");
        assert_eq!(super::format_home_greeting_from_hour(11), "Good Morning");
        assert_eq!(super::format_home_greeting_from_hour(12), "Good Afternoon");
        assert_eq!(super::format_home_greeting_from_hour(17), "Good Afternoon");
        assert_eq!(super::format_home_greeting_from_hour(18), "Good Evening");
        assert_eq!(super::format_home_greeting_from_hour(5), "Good Evening");
        assert_eq!(
            super::LycoduckMode::from_hour(8),
            super::LycoduckMode::WakeUp
        );
        assert_eq!(
            super::LycoduckMode::from_hour(15),
            super::LycoduckMode::Productive
        );
        assert_eq!(
            super::LycoduckMode::from_hour(22),
            super::LycoduckMode::Sleep
        );
        assert_eq!(
            super::format_home_date_from_parts(6, 26, 12),
            "Saturday, 26 December"
        );

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        assert!(!state.is_home_visible());
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        assert!(!state.is_home_visible());
        state.set_slide(super::NotchSlide::Home, &cfg);
        assert!(state.is_home_visible());

        let pill = super::PillRect {
            left: 0.0,
            top: 0.0,
            right: super::HOME_SLIDE_WIDTH_DIP,
            bottom: super::HOME_SLIDE_HEIGHT_DIP,
        };
        let layout = super::HomePaneLayout::compute(pill, true, 1.0);
        let (qx, qy) = layout.question_card.center();
        assert_eq!(
            layout.hit_test(qx as i32, qy as i32),
            Some(super::HomeCardHit::AskQuestion)
        );
        let (wx, wy) = layout.wifi_chevron_rect.center();
        assert_eq!(
            layout.hit_test(wx as i32, wy as i32),
            Some(super::HomeCardHit::WifiChevron)
        );
        let (bx, by) = layout.bt_toggle_rect.center();
        assert_eq!(
            layout.hit_test(bx as i32, by as i32),
            Some(super::HomeCardHit::BluetoothToggle)
        );
        let (sx, sy) = layout.settings_rect.center();
        assert_eq!(
            layout.hit_test(sx as i32, sy as i32),
            Some(super::HomeCardHit::Settings)
        );
        assert!((layout.question_card.bottom - layout.settings_rect.bottom).abs() < 0.01);
        assert_eq!(
            layout.divider_x,
            (layout.day_month_rect.right + layout.wifi_tile_rect.left) * 0.5
        );
        assert_eq!(layout.settings_rect.right, layout.bt_tile_rect.right);
        assert!(layout.settings_rect.left > layout.wifi_tile_rect.left);
        assert!(layout.settings_rect.height() <= 21.0);
        assert!(layout.mascot_rect.right < layout.greeting_rect.left);
        assert!(layout.mascot_rect.bottom < layout.clock_rect.top);
        assert!(layout.clock_rect.bottom < layout.question_card.top);
        assert_eq!(layout.clock_rect.left, layout.question_card.left);
        assert_eq!(layout.day_month_rect.right, layout.nickname_rect.right);

        // Enter Wi-Fi sub-view and verify auto-reset on collapse back to Root Home.
        state.set_home_subview(super::HomeSubView::Wifi);
        state.wifi_expanded_ssid = Some("TestNet".to_owned());
        state.wifi_password_input = "secret".to_owned();
        state.wifi_password_focused = true;
        assert!(state.is_home_text_input_focused());
        assert_eq!(state.width.target, super::HOME_SLIDE_WIDTH_DIP);
        assert_eq!(state.height.target, super::HOME_SLIDE_HEIGHT_DIP);

        state.set_mode(NotchMode::Compact, &cfg);
        assert!(!state.is_home_visible());
        assert_eq!(state.home_subview, super::HomeSubView::Wifi);
        assert!(!state.is_home_text_input_focused());
        for _ in 0..180 {
            state.tick(0.016);
        }
        assert_eq!(state.home_subview, super::HomeSubView::Root);
        assert!(!state.wifi_password_focused);
        assert!(state.wifi_expanded_ssid.is_none());
        assert!(state.wifi_password_input.is_empty());
    }

    #[test]
    fn expanded_settings_and_search_do_not_overlap_tab_navigation() {
        for (slide, width) in [
            (super::NotchSlide::Home, super::HOME_SLIDE_WIDTH_DIP),
            (
                super::NotchSlide::Media,
                super::MIN_EXPANDED_HEADER_WIDTH_DIP,
            ),
        ] {
            let scale = 1.5;
            let pill = super::PillRect {
                left: 0.0,
                top: 0.0,
                right: width * scale,
                bottom: 200.0 * scale,
            };
            let nav = super::SlideNavLayout::compute(pill, scale);
            let home = super::home_corner_btn_rect_for_slide(pill, slide, scale);
            let settings = super::settings_corner_btn_rect_for_slide(pill, slide, scale);
            let search = super::spotlight_corner_btn_rect_for_slide(pill, slide, scale);
            let gemini = super::gemini_corner_btn_rect_for_slide(pill, slide, scale);
            assert!(pill.left < home.left);
            assert!(home.right < settings.left);
            assert!(settings.right < nav.prev_rect.left);
            assert!(nav.next_rect.right < search.left);
            assert!(search.right < gemini.left);
            assert!(gemini.right < pill.right);
            assert!(((home.left - pill.left) - (pill.right - gemini.right)).abs() < 0.01);
            assert!(((settings.right - pill.left) - (pill.right - search.left)).abs() < 0.01);
        }
    }

    #[test]
    fn home_audio_mixer_extends_right_with_independent_scroll_and_resets() {
        use super::{HomeAudioRowKind, HomeCardHit, HomeSubView, HomeSubViewLayout, NotchSlide};
        use crate::win32::system_status::{AudioAppSession, AudioOutputDevice, AudioSessionKey};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.set_slide(NotchSlide::Home, &cfg);
        state.set_home_subview(HomeSubView::AudioOutput);
        for idx in 0..6 {
            state.qc.audio_devices.push(AudioOutputDevice {
                id: idx.to_string(),
                name: format!("Output {idx}"),
                is_default: idx == 0,
            });
            state.qc.audio_sessions.push(AudioAppSession {
                key: AudioSessionKey {
                    device_id: idx.to_string(),
                    instance_id: "app".into(),
                },
                name: "App".into(),
                pid: 123,
                exe_path: None,
                percent: 50,
                muted: false,
            });
        }
        let canvas = 1800.0;
        let scale = 1.5;
        let base = state.home_target_pill_rect(canvas, scale, true);
        let closed = HomeSubViewLayout::compute(base, scale);
        let (x, y) = closed.mixer_toggle_rect.center();
        assert_eq!(
            closed.hit_test(&state, x as i32, y as i32),
            Some(HomeCardHit::AudioMixerToggle)
        );
        assert!(closed.audio_rows(&state, true).0.is_empty());
        let left_width = closed.audio_columns(&state).0.width();

        state.toggle_home_mixer();
        state.tick(0.016);
        let expanding = state.home_target_pill_rect(canvas, scale, true);
        assert!(expanding.left < base.left);
        assert!(expanding.right > base.right);
        assert!(((expanding.left + expanding.right) * 0.5 - canvas * 0.5).abs() <= 1.0);
        for _ in 0..120 {
            state.tick(0.016);
        }
        let open = state.home_target_pill_rect(canvas, scale, true);
        assert!(open.left < expanding.left);
        assert!(open.right > expanding.right);
        assert!(((open.left + open.right) * 0.5 - canvas * 0.5).abs() <= 1.0);
        let live_pill = state.current_pill_rect(canvas, scale);
        assert!(((live_pill.left + live_pill.right) * 0.5 - canvas * 0.5).abs() <= 1.0);
        assert!(
            (open.width() / scale - super::HOME_SLIDE_WIDTH_DIP - super::HOME_MIXER_EXTENSION_DIP)
                .abs()
                < 0.1
        );
        let layout = HomeSubViewLayout::compute(open, scale);
        let nav = super::SlideNavLayout::compute(open, scale);
        assert!((nav.capsule_rect.center().0 - canvas * 0.5).abs() < 0.01);
        let home = super::home_corner_btn_rect_for_slide(open, NotchSlide::Home, scale);
        let gemini = super::gemini_corner_btn_rect_for_slide(open, NotchSlide::Home, scale);
        assert!(((home.left - open.left) - (open.right - gemini.right)).abs() < 0.01);
        let (left, right) = layout.audio_columns(&state);
        assert!(left.width() < left_width);
        let right = right.unwrap();
        assert!(right.left > left.right);
        assert!(right.width() <= super::HOME_MIXER_PANEL_WIDTH_DIP * scale + 0.01);

        let (rows, _) = layout.audio_rows(&state, false);
        let first_output = rows[1].rect;
        let (_, max_scroll) = layout.audio_rows(&state, true);
        assert!(max_scroll > 0.0);
        state.home_mixer_scroll_px = max_scroll;
        let (rows, _) = layout.audio_rows(&state, true);
        let session = rows
            .into_iter()
            .find(|row| matches!(row.kind, HomeAudioRowKind::Session(5)))
            .unwrap();
        let (mute, slider, track) = session.mixer_controls(layout.scale);
        assert!((130.0..=170.0).contains(&(track.width() / scale)));
        assert!((layout.toggle_rect.right - session.rect.right).abs() < 0.01);
        let (x, y) = mute.center();
        assert_eq!(
            layout.hit_test(&state, x as i32, y as i32),
            Some(HomeCardHit::AudioAppMute(5))
        );
        let (x, y) = slider.center();
        assert_eq!(
            layout.hit_test(&state, x as i32, y as i32),
            Some(HomeCardHit::AudioAppVolume(5))
        );
        let (rows, _) = layout.audio_rows(&state, false);
        assert_eq!(rows[1].rect, first_output);
        let (x, y) = first_output.center();
        assert_eq!(
            layout.hit_test(&state, x as i32, y as i32),
            Some(HomeCardHit::AudioOutputRow(0))
        );

        for destination in [HomeSubView::Root, HomeSubView::Wifi] {
            state.set_home_subview(destination);
            assert!(!state.home_mixer_open);
            assert_eq!(state.home_mixer_scroll_px, 0.0);
            assert_eq!(state.home_mixer_extension.target, 0.0);
            state.set_home_subview(HomeSubView::AudioOutput);
            state.toggle_home_mixer();
        }
        state.set_slide(NotchSlide::Media, &cfg);
        assert!(state.home_mixer_open);
        for _ in 0..60 {
            state.tick(0.016);
        }
        assert!(!state.home_mixer_open);
        state.set_slide(NotchSlide::Home, &cfg);
        state.set_home_subview(HomeSubView::AudioOutput);
        state.toggle_home_mixer();
        state.set_mode(NotchMode::Compact, &cfg);
        assert!(state.home_mixer_open);
        for _ in 0..180 {
            state.tick(0.016);
        }
        assert!(!state.home_mixer_open);
    }

    #[test]
    fn home_subviews_survive_the_outgoing_tab_animation() {
        use super::{HomeSubView, NotchSlide};

        let cfg = NotchConfig::default();
        for view in [
            HomeSubView::Wifi,
            HomeSubView::Bluetooth,
            HomeSubView::AudioOutput,
        ] {
            let mut state = NotchState::new(&cfg);
            state.set_mode(NotchMode::MediaExpanded, &cfg);
            state.set_slide(NotchSlide::Home, &cfg);
            state.set_home_subview(view);
            if view == HomeSubView::AudioOutput {
                state.toggle_home_mixer();
            }
            for _ in 0..180 {
                state.tick(0.016);
            }
            let width = state.current_pill_rect(1200.0, 1.0).width();
            let mixer = state.home_mixer_progress();
            state.set_slide(NotchSlide::Notepad, &cfg);
            assert_eq!(state.current_pill_rect(1200.0, 1.0).width(), width);
            assert_eq!(state.home_subview, view);
            assert_eq!(state.prev_slide, Some(NotchSlide::Home));
            assert!(!state.is_home_subview_open());

            state.tick(0.016);
            assert!(state.is_home_subview_leaving_tab());
            assert_eq!(state.home_subview, view);
            assert_eq!(state.home_mixer_progress(), mixer);

            for _ in 0..60 {
                state.tick(0.016);
            }
            assert_eq!(state.prev_slide, None);
            assert_eq!(state.home_subview, HomeSubView::Root);
            assert_eq!(state.home_mixer_progress(), 0.0);
        }
    }

    #[test]
    fn home_subview_stays_visible_during_the_ask_gemini_crossfade() {
        use super::{HomeSubView, NotchSlide};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.set_slide(NotchSlide::Home, &cfg);
        state.set_home_subview(HomeSubView::Bluetooth);
        state.set_mode(NotchMode::AskGemini, &cfg);
        state.tick(0.016);
        assert!(state.is_home_subview_leaving_tab());
        assert_eq!(state.home_subview, HomeSubView::Bluetooth);
        for _ in 0..60 {
            state.tick(0.016);
        }
        assert_eq!(state.home_subview, HomeSubView::Root);
    }

    #[test]
    fn home_mixer_width_stays_continuous_when_reversing_a_tab_change() {
        use super::{HomeSubView, NotchSlide};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.set_slide(NotchSlide::Home, &cfg);
        state.set_home_subview(HomeSubView::AudioOutput);
        state.toggle_home_mixer();
        for _ in 0..180 {
            state.tick(0.016);
        }
        state.set_slide(NotchSlide::Timer, &cfg);
        state.tick(0.016);
        let width = state.current_pill_rect(1200.0, 1.0).width();
        state.set_slide(NotchSlide::Home, &cfg);
        assert!((state.current_pill_rect(1200.0, 1.0).width() - width).abs() < 0.01);
        assert_eq!(state.home_subview, HomeSubView::AudioOutput);
        assert!(state.home_mixer_open);
    }

    #[test]
    fn home_subviews_keep_the_outgoing_view_until_collapse_settles() {
        use super::{HiddenBehavior, HomeSubView, NotchSlide};

        let cfg = NotchConfig::default();
        for view in [
            HomeSubView::Wifi,
            HomeSubView::Bluetooth,
            HomeSubView::AudioOutput,
        ] {
            for target in [NotchMode::Compact, NotchMode::Hidden] {
                let mut state = NotchState::new(&cfg);
                state.set_mode(NotchMode::MediaExpanded, &cfg);
                state.set_slide(NotchSlide::Home, &cfg);
                state.set_home_subview(view);
                if view == HomeSubView::AudioOutput {
                    state.toggle_home_mixer();
                }
                for _ in 0..180 {
                    state.tick(0.016);
                }
                let open = state.current_pill_rect(1200.0, 1.0);
                if target == NotchMode::Hidden {
                    state.set_hidden_with_behavior(HiddenBehavior::CompletelyHidden, &cfg);
                } else {
                    state.set_mode(target, &cfg);
                }
                assert_eq!(state.mode, target);
                assert_eq!(state.current_pill_rect(1200.0, 1.0), open);
                assert!(!state.is_home_subview_open());
                assert_eq!(state.home_subview, view);
                state.tick(0.016);
                assert!(state.is_home_subview_collapsing());
                assert_eq!(state.home_subview, view);
                assert!(state.current_pill_rect(1200.0, 1.0).width() < open.width());

                for _ in 0..180 {
                    state.tick(0.016);
                    if state.is_home_subview_collapsing() {
                        assert_eq!(state.home_subview, view);
                    } else {
                        assert_eq!(state.home_subview, HomeSubView::Root);
                        assert_eq!(state.width.value, state.width.target);
                        assert_eq!(state.height.value, state.height.target);
                        break;
                    }
                }
                assert!(!state.is_home_subview_collapsing());
                assert_eq!(state.home_mixer_progress(), 0.0);
                state.set_mode(NotchMode::MediaExpanded, &cfg);
                assert_eq!(state.home_subview, HomeSubView::Root);
            }
        }
    }

    #[test]
    fn home_subviews_hold_expansion_until_returning_to_root() {
        use super::{HomeSubView, NotchSlide, WindowOcclusion};

        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.set_slide(NotchSlide::Home, &cfg);
        for view in [
            HomeSubView::Wifi,
            HomeSubView::Bluetooth,
            HomeSubView::AudioOutput,
        ] {
            state.set_home_subview(view);
            assert!(state.is_home_subview_open());
            state.on_mouse_leave(&cfg, WindowOcclusion::None);
            assert_eq!(state.mode, NotchMode::MediaExpanded);
            assert_eq!(state.home_subview, view);
        }
        state.set_home_subview(HomeSubView::Root);
        assert!(!state.is_home_subview_open());
        state.on_mouse_leave(&cfg, WindowOcclusion::None);
        assert_ne!(state.mode, NotchMode::MediaExpanded);
    }

    #[test]
    fn home_device_rows_keep_old_positions_before_sliding_to_new_order() {
        use super::{HomeSubView, HomeSubViewLayout, NotchSlide};
        use crate::win32::system_status::{
            AudioOutputDevice, BluetoothDeviceInfo, WifiNetworkInfo,
        };

        let cfg = NotchConfig::default();
        for view in [
            HomeSubView::AudioOutput,
            HomeSubView::Wifi,
            HomeSubView::Bluetooth,
        ] {
            let mut state = NotchState::new(&cfg);
            state.set_mode(NotchMode::MediaExpanded, &cfg);
            state.set_slide(NotchSlide::Home, &cfg);
            state.set_home_subview(view);
            state.qc.wifi_radio_on = true;
            state.qc.bt_radio_on = true;
            for idx in 0..2 {
                state.qc.audio_devices.push(AudioOutputDevice {
                    id: idx.to_string(),
                    name: idx.to_string(),
                    is_default: idx == 0,
                });
                state.qc.wifi_networks.push(WifiNetworkInfo {
                    ssid: idx.to_string(),
                    signal_quality: 80,
                    secured: false,
                    connected: idx == 0,
                    has_profile: false,
                    profile_name: String::new(),
                    is_wpa3: false,
                });
                state.qc.bt_devices.push(BluetoothDeviceInfo {
                    address: idx,
                    name: idx.to_string(),
                    connected: idx == 0,
                    paired: true,
                    class_of_device: 0,
                });
            }
            let layout =
                HomeSubViewLayout::compute(state.home_target_pill_rect(1500.0, 1.25, false), 1.25);
            let (before, _) = layout.home_row_positions(&state);
            let mut snap = state.qc.clone();
            snap.audio_devices.swap(0, 1);
            snap.audio_devices[0].is_default = true;
            snap.audio_devices[1].is_default = false;
            snap.wifi_networks.swap(0, 1);
            snap.wifi_networks[0].connected = true;
            snap.wifi_networks[1].connected = false;
            let mut devices = snap.bt_devices.clone();
            devices[1].connected = true;
            snap.set_bluetooth_devices(devices, Some(1));

            state.apply_quick_control_snapshot(snap, layout);
            let (start, _) = layout.home_row_positions(&state);
            assert_eq!(start, [before[1], before[0]]);
            for _ in 0..5 {
                state.tick(0.016);
            }
            let (mid, _) = layout.home_row_positions(&state);
            assert!(before[0] < mid[0] && mid[0] < before[1]);
            assert!(before[0] < mid[1] && mid[1] < before[1]);
            for _ in 0..15 {
                state.tick(0.016);
            }
            let (end, _) = layout.home_row_positions(&state);
            assert_eq!(end, before);
            assert!(state.home_row_offsets.is_empty());
        }
    }

    #[test]
    fn calendar_progress_transitions_smoothly_without_nan_or_overshoot() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.next_slide(&cfg);
        assert_eq!(state.width.target, super::TASKS_DEFAULT_WIDTH_DIP.max(super::MIN_EXPANDED_HEADER_WIDTH_DIP));
        assert_eq!(state.height.target, super::TASKS_DEFAULT_HEIGHT_DIP + 10.0);
        assert_eq!(state.calendar_progress, 0.0);

        // Extend Calendar (2-col -> 3-col)
        state.toggle_calendar(&cfg);
        assert!(state.show_calendar);
        assert_eq!(state.width.target, super::TASKS_CALENDAR_WIDTH_DIP);
        assert_eq!(state.height.target, super::TASKS_CALENDAR_HEIGHT_DIP);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.calendar_progress.is_finite());
            assert!(state.calendar_progress >= 0.0 && state.calendar_progress <= 1.0);
        }
        assert_eq!(state.calendar_progress, 1.0);

        // Collapse Calendar (3-col -> 2-col)
        state.toggle_calendar(&cfg);
        assert!(!state.show_calendar);
        assert_eq!(state.width.target, super::TASKS_DEFAULT_WIDTH_DIP.max(super::MIN_EXPANDED_HEADER_WIDTH_DIP));
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.calendar_progress.is_finite());
            assert!(state.calendar_progress >= 0.0 && state.calendar_progress <= 1.0);
        }
        assert_eq!(state.calendar_progress, 0.0);
    }

    #[test]
    fn lyrics_progress_transitions_smoothly_without_nan_or_overshoot() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        assert_eq!(state.lyrics_progress, 0.0);

        // Open lyrics -> LyricsSplit (`lyrics_progress`: 0.0 -> 1.0)
        state.toggle_lyrics(&cfg);
        assert_eq!(state.mode, NotchMode::LyricsSplit);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.lyrics_progress.is_finite());
            assert!(state.lyrics_progress >= 0.0 && state.lyrics_progress <= 1.0);
        }
        assert_eq!(state.lyrics_progress, 1.0);

        // Close lyrics -> MediaExpanded (`lyrics_progress`: 1.0 -> 0.0)
        state.toggle_lyrics(&cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.lyrics_progress.is_finite());
            assert!(state.lyrics_progress >= 0.0 && state.lyrics_progress <= 1.0);
        }
        assert_eq!(state.lyrics_progress, 0.0);
    }

    #[test]
    fn clipboard_layout_keeps_empty_shelf_card_above_history_rows() {
        let cfg = NotchConfig::default();
        let state = NotchState::new(&cfg);
        let pill = super::PillRect {
            left: 0.0,
            top: 0.0,
            right: 480.0,
            bottom: super::CLIPBOARD_SLIDE_HEIGHT_DIP,
        };
        let layout = super::ClipboardPaneLayout::compute(pill, &state, 1.0);

        assert!(state.file_shelf.is_empty());
        assert!(layout.file_row_rects.is_empty());

        let card = layout.file_shelf_empty_rect;
        assert!(card.top >= layout.file_shelf_label_rect.bottom);
        assert!(card.bottom > card.top);
        // The dashed card stays a compact band instead of swallowing the slide body.
        assert!(card.bottom - card.top <= 48.0);

        // At least one clipboard-history row (28 DIP) must still fit below the card.
        let history_bottom = pill.bottom - 32.0;
        assert!(history_bottom - card.bottom >= 28.0);
    }

    #[test]
    fn timer_slide_hover_reexpand_never_inherits_lyrics_split_size() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.enable_lyrics_and_open_split(&cfg);
        assert_eq!(state.mode, NotchMode::LyricsSplit);

        // Switch to Timer slide, leave to Compact, then hover back.
        state.set_slide(super::NotchSlide::Timer, &cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);
        assert_eq!(state.width.target, super::TIMER_SLIDE_WIDTH_DIP.max(super::MIN_EXPANDED_HEADER_WIDTH_DIP));
        assert_eq!(state.height.target, super::TIMER_SLIDE_HEIGHT_DIP + 10.0);

        state.on_mouse_leave(&cfg, super::WindowOcclusion::None);
        assert_eq!(state.mode, NotchMode::Compact);

        state.on_hover_enter(&cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);
        assert_eq!(state.width.target, super::TIMER_SLIDE_WIDTH_DIP.max(super::MIN_EXPANDED_HEADER_WIDTH_DIP));
        assert_eq!(state.height.target, super::TIMER_SLIDE_HEIGHT_DIP + 10.0);

        // Direct `set_mode(LyricsSplit)` while on Timer must also clamp back to Timer dimensions.
        state.set_mode(NotchMode::LyricsSplit, &cfg);
        assert_eq!(state.mode, NotchMode::MediaExpanded);
        assert_eq!(state.width.target, super::TIMER_SLIDE_WIDTH_DIP.max(super::MIN_EXPANDED_HEADER_WIDTH_DIP));
        assert_eq!(state.height.target, super::TIMER_SLIDE_HEIGHT_DIP + 10.0);
    }

    #[test]
    fn idle_timer_state_and_formatting_track_running_paused_reset_and_finished() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);

        // Fresh default preset is not active in idle mode.
        assert!(!state.has_active_idle_timer());

        // Start a 1h 05m timer -> active and formatted as HH:MM:SS.
        state.timer_set_preset(3900);
        assert!(!state.has_active_idle_timer());
        state.timer_toggle();
        assert!(state.has_active_idle_timer());
        assert_eq!(state.idle_timer_display_text(), "01:05:00");

        // Pause mid-countdown -> still shown in idle mode.
        state.timer_running = false;
        state.timer_deadline = None;
        state.timer_remaining_secs = 272;
        assert!(state.has_active_idle_timer());
        assert_eq!(state.idle_timer_display_text(), "04:32");

        // Reset -> hidden again in idle mode.
        state.timer_reset();
        assert!(!state.has_active_idle_timer());

        // Finished -> hidden again in idle mode.
        state.timer_finished = true;
        state.timer_remaining_secs = 0;
        assert!(!state.has_active_idle_timer());
    }
}
