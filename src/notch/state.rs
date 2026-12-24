use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::config::{
    BatteryDisplayMode, CompactDateFormat, LYRICS_OFFSET_MAX_MS, LYRICS_OFFSET_MIN_MS, NotchConfig,
};
use super::fullscreen::WindowOcclusion;
use super::lyrics::{LyricsStatus, LyricsUpdate, active_line_index};
use super::providers::{BatterySnapshot, DEFAULT_SPECTRUM_ACCENT_RGB, MediaSnapshot};
use super::tasks::{
    CalendarCell, CalendarViewMode, TASK_COLOR_PALETTE, TaskStore, build_calendar_cells,
    days_in_month, format_ymd, shift_month, today_ymd,
};
use crate::spotlight::indexer::IndexEntry;
use crate::spotlight::search::{SearchResult, query_entries};

/// Soft critically damped spring (`zeta = 1.0`, `c = 2 * sqrt(k)`) tuned for silky 144Hz
/// hover transitions: light takeoff, smooth deceleration, zero harsh snap or overshoot.
const DEFAULT_STIFFNESS: f32 = 260.0;
const DEFAULT_DAMPING: f32 = 32.25;
/// Tight per-tick `dt` clamp (20 ms) preventing first-frame or stall-induced size jumps.
pub const MAX_STEP_DT: f32 = 0.020;
const SETTLE_EPSILON: f32 = 0.01;
const SPECTRUM_SPEED_RAD_PER_SEC: f32 = 5.5;

/// Duration (seconds) of the cubic ease-out lyric transition (crossfade in `LyricsSingle`,
/// slide-up in `LyricsSplit`).
pub const LYRIC_ANIM_DURATION_SECS: f32 = 0.25;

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

/// Cubic ease-out curve (`0.0..=1.0 -> 0.0..=1.0`) for lyric fade & slide-up transitions.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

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

/// Top padding (in DIPs) above the status strip inside `MediaExpanded` and `LyricsSplit`
/// so the top margin matches the bottom card margin symmetrically (floating & non-floating).
pub const TOP_STATUS_STRIP_TOP_PAD_DIP: f32 = 10.0;

/// Top status strip row height (in DIPs) rendered inside `MediaExpanded` and `LyricsSplit`.
pub const TOP_STATUS_STRIP_HEIGHT_DIP: f32 = 22.0;

/// Total header height (in DIPs) reserved at the top of `MediaExpanded` and `LyricsSplit`.
pub const TOP_STATUS_STRIP_TOTAL_DIP: f32 =
    TOP_STATUS_STRIP_TOP_PAD_DIP + TOP_STATUS_STRIP_HEIGHT_DIP;

/// Extra height (in DIPs) added to `MediaExpanded` to keep top & bottom margins symmetrical.
pub const EXPANDED_STATUS_STRIP_EXTRA_H_DIP: f32 = 22.0;

/// Extra height (in DIPs) added to `MediaExpanded` for the bottom interactive duration/seek bar.
pub const EXPANDED_SEEK_BAR_EXTRA_H_DIP: f32 = 22.0;

/// Target logical dimensions for standalone `NotchMode::MediaExpanded` (`480 × 202`).
pub const EXPANDED_MEDIA_WIDTH_DIP: f32 = 480.0;
pub const EXPANDED_MEDIA_HEIGHT_DIP: f32 = 202.0;

/// Logical dimensions for the split media + synced lyrics panel (`NotchMode::LyricsSplit`),
/// including top status strip and compact bottom seek bar.
pub const LYRICS_SPLIT_WIDTH_DIP: f32 = 660.0;
pub const LYRICS_SPLIT_HEIGHT_DIP: f32 = 234.0;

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

/// Logical dimensions for Slide 2 (`NotchSlide::Tasks`):
/// - Default 2-column TodoList: `540 × 232`
/// - Extended 3-column TodoList + Calendar: `790 × 232` (consistent height, smooth horizontal slide-left)
pub const TASKS_DEFAULT_WIDTH_DIP: f32 = 540.0;
pub const TASKS_DEFAULT_HEIGHT_DIP: f32 = 232.0;
pub const TASKS_CALENDAR_WIDTH_DIP: f32 = 790.0;
pub const TASKS_CALENDAR_HEIGHT_DIP: f32 = 232.0;

/// Logical dimensions for the utility carousel slides (`Timer`, `Notepad`, `Clipboard`).
pub const TIMER_SLIDE_WIDTH_DIP: f32 = 440.0;
pub const TIMER_SLIDE_HEIGHT_DIP: f32 = 248.0;
pub const NOTEPAD_SLIDE_WIDTH_DIP: f32 = 480.0;
pub const NOTEPAD_SLIDE_HEIGHT_DIP: f32 = 252.0;
pub const CLIPBOARD_SLIDE_WIDTH_DIP: f32 = 480.0;
pub const CLIPBOARD_SLIDE_HEIGHT_DIP: f32 = 272.0;

/// Quick countdown presets (seconds) shown on the Timer slide: 5m / 15m / 25m.
pub const TIMER_PRESETS_SECS: [u32; 3] = [300, 900, 1500];
/// Symmetrical custom duration adjuster deltas (seconds): `-5m -1m -30s | +30s +1m +5m`.
pub const TIMER_ADJUST_DELTAS_SECS: [i32; 6] = [-300, -60, -30, 30, 60, 300];
/// Maximum allowed custom timer duration (180 minutes).
pub const TIMER_MAX_SECS: u32 = 180 * 60;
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
        .max(TIMER_SLIDE_WIDTH_DIP)
        .max(NOTEPAD_SLIDE_WIDTH_DIP)
        .max(CLIPBOARD_SLIDE_WIDTH_DIP)
        .max(64.0);
    let max_h = cfg
        .compact_height
        .max(cfg.expanded_height + EXPANDED_STATUS_STRIP_EXTRA_H_DIP + EXPANDED_SEEK_BAR_EXTRA_H_DIP)
        .max(EXPANDED_MEDIA_HEIGHT_DIP)
        .max(cfg.spotlight_height)
        .max(max_spotlight_h)
        .max(LYRICS_SPLIT_HEIGHT_DIP)
        .max(TASKS_CALENDAR_HEIGHT_DIP)
        .max(TIMER_SLIDE_HEIGHT_DIP)
        .max(NOTEPAD_SLIDE_HEIGHT_DIP)
        .max(CLIPBOARD_SLIDE_HEIGHT_DIP)
        .max(32.0);
    let max_offset_y = FLOATING_PILL_OFFSET_Y_DIP.max(SPOTLIGHT_OFFSET_Y_DIP);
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

        // Bottom interactive seek bar strip (`[elapsed]  [===o---]  [duration]`), smoothly
        // shortening/lengthening with the media pane width and clearing nav icons below.
        let seek_band_h = 20.0 * s;
        let bottom_margin = 30.0 * s;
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
        // with airy inter-line spacing for the larger bold active line.
        let lyrics_top = minimize_rect.bottom + 4.0 * s;
        let lyrics_bottom = (pill.bottom - 16.0 * s).max(lyrics_top + 60.0 * s);
        let line_gap = 4.0 * s;
        let usable_h = (lyrics_bottom - lyrics_top - line_gap * 2.0).max(48.0 * s);
        let dim_h = usable_h * 0.27;
        let active_h = usable_h * 0.46;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotchSlide {
    #[default]
    Media,
    Tasks,
    Timer,
    Notepad,
    Clipboard,
}

impl NotchSlide {
    /// Total number of carousel pages.
    pub const COUNT: usize = 5;
    /// Canonical left-to-right page order (matches the bottom icon navigation row).
    pub const ALL: [NotchSlide; Self::COUNT] = [
        Self::Media,
        Self::Tasks,
        Self::Timer,
        Self::Notepad,
        Self::Clipboard,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Media => 0,
            Self::Tasks => 1,
            Self::Timer => 2,
            Self::Notepad => 3,
            Self::Clipboard => 4,
        }
    }

    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Tasks,
            2 => Self::Timer,
            3 => Self::Notepad,
            4 => Self::Clipboard,
            _ => Self::Media,
        }
    }

    pub const fn target_offset(self) -> f32 {
        self.index() as f32
    }
}

/// Interactive carousel navigation targets (`‹`, `›`, and the bottom page icons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideNavHit {
    Prev,
    Next,
    Dot(NotchSlide),
}

/// Physical-pixel layout for the expanded notch's carousel arrows and bottom icon navigation row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideNavLayout {
    pub prev_rect: PillRect,
    pub next_rect: PillRect,
    /// Hit rects for the page icon row, ordered by `NotchSlide::ALL`.
    pub icon_rects: [PillRect; NotchSlide::COUNT],
    /// Baseline y (physical px) for the small active-page accent dot below each icon.
    pub accent_dot_cy: f32,
}

impl SlideNavLayout {
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let bottom_nav_band = 24.0 * s;
        let mid_y = (content_top + (pill.bottom - bottom_nav_band)) * 0.5;
        let arrow_w = 22.0 * s;
        let arrow_h = 28.0 * s;
        let arrow_edge_pad = 6.0 * s;

        let prev_rect = PillRect {
            left: pill.left + arrow_edge_pad,
            top: mid_y - arrow_h * 0.5,
            right: pill.left + arrow_edge_pad + arrow_w,
            bottom: mid_y + arrow_h * 0.5,
        };
        let next_rect = PillRect {
            left: (pill.right - arrow_edge_pad - arrow_w).max(prev_rect.right),
            top: mid_y - arrow_h * 0.5,
            right: pill.right - arrow_edge_pad,
            bottom: mid_y + arrow_h * 0.5,
        };

        // Bottom-center icon row with comfortable bottom margin (`9 DIP` dot baseline,
        // `6 DIP` below hit area) and strict clearance beneath all page contents (`<= pill.bottom - 30`).
        let cx = pill.left + pill.width() * 0.5;
        let icon_hit_w = 24.0 * s;
        let icon_gap = 6.0 * s;
        let icon_hit_h = 18.0 * s;
        let icon_hit_bottom = pill.bottom - 6.0 * s;
        let icon_hit_top = icon_hit_bottom - icon_hit_h;
        let total_w =
            icon_hit_w * NotchSlide::COUNT as f32 + icon_gap * (NotchSlide::COUNT as f32 - 1.0);
        let start_x = cx - total_w * 0.5;

        let empty = PillRect {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let mut icon_rects = [empty; NotchSlide::COUNT];
        for (i, rect) in icon_rects.iter_mut().enumerate() {
            let x0 = start_x + i as f32 * (icon_hit_w + icon_gap);
            *rect = PillRect {
                left: x0,
                top: icon_hit_top,
                right: x0 + icon_hit_w,
                bottom: icon_hit_bottom,
            };
        }

        Self {
            prev_rect,
            next_rect,
            icon_rects,
            accent_dot_cy: pill.bottom - 9.0 * s,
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
                return Some(SlideNavHit::Dot(NotchSlide::from_index(i)));
            }
        }
        None
    }
}

/// Interactive click targets inside the Timer slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerHit {
    Preset(u32),
    Adjust(i32),
    StartPause,
    Reset,
}

/// Physical-pixel layout for the Timer slide: big `MM:SS` display, symmetrical adjuster row
/// (`-5m -1m -30s | +30s +1m +5m`), light preset row (`5m 15m 25m`), and Start/Pause/Resume +
/// Reset/Stop controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimerPaneLayout {
    pub display_rect: PillRect,
    pub progress_rect: PillRect,
    pub adjust_rects: [PillRect; 6],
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
            top: content_top + 10.0 * s,
            right: pill.right - 36.0 * s,
            bottom: content_top + 60.0 * s,
        };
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

        // Symmetrical adjuster row: `-5m  -1m  -30s  |  +30s  +1m  +5m`
        let adj_w = 48.0 * s;
        let adj_h = 22.0 * s;
        let adj_gap = 6.0 * s;
        let div_gap = 14.0 * s;
        let half_group_w = adj_w * 3.0 + adj_gap * 2.0;
        let adjust_top = progress_rect.bottom + 12.0 * s;
        let mut adjust_rects = [empty; 6];
        let left_start = cx - div_gap * 0.5 - half_group_w;
        for i in 0..3 {
            let x0 = left_start + i as f32 * (adj_w + adj_gap);
            adjust_rects[i] = PillRect {
                left: x0,
                top: adjust_top,
                right: x0 + adj_w,
                bottom: adjust_top + adj_h,
            };
        }
        let right_start = cx + div_gap * 0.5;
        for i in 0..3 {
            let x0 = right_start + i as f32 * (adj_w + adj_gap);
            adjust_rects[i + 3] = PillRect {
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
        let ctrl_top = preset_top + preset_h + 12.0 * s;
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
                top: content_top + 4.0 * s,
                right: pill.right - pad_x,
                bottom: content_top + 26.0 * s,
            },
            body_rect: PillRect {
                left: pill.left + pad_x,
                top: content_top + 32.0 * s,
                right: pill.right - pad_x,
                bottom: pill.bottom - 32.0 * s,
            },
        }
    }
}

/// Physical-pixel layout for the Clipboard slide (title + Clear button + history rows).
#[derive(Debug, Clone, PartialEq)]
pub struct ClipboardPaneLayout {
    pub title_rect: PillRect,
    pub clear_rect: PillRect,
    pub file_shelf_label_rect: PillRect,
    /// Shelf body reserved for the dashed "drag & drop files" empty state.
    ///
    /// Only meaningful while `file_shelf` is empty; populated shelves reuse the same
    /// vertical band for the two visible file rows instead.
    pub file_shelf_empty_rect: PillRect,
    pub file_row_rects: Vec<(usize, PillRect)>,
    pub file_remove_rects: Vec<(usize, PillRect)>,
    /// `(history_index, row_rect)` pairs for the currently visible window of entries.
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
            top: content_top + 31.0 * s,
            right: pill.right - pad_x,
            bottom: content_top + 47.0 * s,
        };
        // Dashed empty-state card sitting under the shelf label so the drop hint is centred
        // on the shelf body instead of floating inside the clipboard list below it.
        let file_shelf_empty_rect = PillRect {
            left: pill.left + pad_x,
            top: content_top + 51.0 * s,
            right: pill.right - pad_x,
            bottom: content_top + 91.0 * s,
        };
        let file_rows_top = content_top + 49.0 * s;
        let file_row_h = 23.0 * s;
        let file_row_gap = 2.0 * s;
        let file_visible = 2usize.min(state.file_shelf.len().saturating_sub(state.file_shelf_scroll));
        let mut file_row_rects = Vec::with_capacity(file_visible);
        let mut file_remove_rects = Vec::with_capacity(file_visible);
        for i in 0..file_visible {
            let idx = state.file_shelf_scroll.saturating_add(i);
            let y0 = file_rows_top + i as f32 * (file_row_h + file_row_gap);
            let row = PillRect {
                left: pill.left + pad_x,
                top: y0,
                right: pill.right - pad_x,
                bottom: y0 + file_row_h,
            };
            let remove = PillRect {
                left: row.right - 28.0 * s,
                top: row.top,
                right: row.right,
                bottom: row.bottom,
            };
            file_row_rects.push((idx, row));
            file_remove_rects.push((idx, remove));
        }

        // Nudge the clipboard list down to make room for the shelf empty state while no
        // files are shelved; a populated shelf keeps the original offset.
        let rows_top =
            content_top + (if state.file_shelf.is_empty() { 96.0 } else { 101.0 }) * s;
        let rows_bottom = pill.bottom - 32.0 * s;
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

/// Interactive click targets inside Slide 2 (`NotchSlide::Tasks`) and its Calendar pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TasksHit {
    ToggleAdd,
    ToggleEdit,
    ToggleCalendar,
    SetCalendarView(CalendarViewMode),
    ToggleTask(u64),
    DeleteTask(u64),
    SelectColor(usize),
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
    pub row_rects: Vec<(u64, PillRect, PillRect)>,
    pub divider_x: f32,
    pub cal_prev_rect: PillRect,
    pub cal_title_rect: PillRect,
    pub cal_next_rect: PillRect,
    pub cal_cells: Vec<(CalendarCell, PillRect)>,
}

impl TasksPaneLayout {
    pub fn compute(pill: PillRect, state: &NotchState, dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let cal_t = safe_clamp_f32(state.calendar_progress, 0.0, 1.0);
        let pad_x = 36.0 * s;
        let strip_bottom =
            pill.top + (TOP_STATUS_STRIP_TOP_PAD_DIP + TOP_STATUS_STRIP_HEIGHT_DIP) * s;
        let header_center_rect = PillRect {
            left: pill.left + pad_x,
            top: pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * s,
            right: (pill.right - pad_x).max(pill.left + pad_x + 40.0 * s),
            bottom: strip_bottom,
        };

        // Content area begins cleanly below the unified top status strip (Time | Date | Battery)
        // and clears the bottom icon navigation row with comfortable padding.
        let body_top = strip_bottom + 10.0 * s;
        let body_bottom = (pill.bottom - 30.0 * s).max(body_top + 60.0 * s);

        // Left column: `Todo List` title, `X/Y` + Calendar toggle button, `Task Done Today`,
        // and `+ Add Task` / `Edit Task`.
        let left_x = pill.left + pad_x;
        let left_w = 190.0 * s;
        let left_right = (left_x + left_w).min(pill.right - pad_x);

        let header_brand_rect = PillRect {
            left: left_x,
            top: body_top + 1.0 * s,
            right: left_right,
            bottom: body_top + 22.0 * s,
        };

        let kpi_top = header_brand_rect.bottom + 4.0 * s;
        let kpi_rect = PillRect {
            left: left_x,
            top: kpi_top,
            right: left_x + 96.0 * s,
            bottom: kpi_top + 40.0 * s,
        };
        let cal_btn_d = 32.0 * s;
        let cal_btn_left = (kpi_rect.right + 8.0 * s).min(left_right - cal_btn_d).max(left_x);
        let cal_btn_top = kpi_top + 4.0 * s;
        let calendar_icon_rect = PillRect {
            left: cal_btn_left,
            top: cal_btn_top,
            right: cal_btn_left + cal_btn_d,
            bottom: cal_btn_top + cal_btn_d,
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

        // Scrollable task rows inside the dark card
        let row_gap = 4.0 * s;
        let del_w = 18.0 * s;
        let mut row_rects = Vec::new();
        let all_visible = state.visible_tasks();
        let scroll = state.task_scroll_offset.min(all_visible.len().saturating_sub(1));
        for item in all_visible.iter().skip(scroll) {
            let row_h = if item.time_range.is_some() {
                34.0 * s
            } else {
                28.0 * s
            };
            if cursor_y + row_h > task_card_rect.bottom - 6.0 * s {
                break;
            }
            let row_rect = PillRect {
                left: inner_left,
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + row_h,
            };
            let del_rect = PillRect {
                left: (inner_right - del_w).max(inner_left),
                top: cursor_y,
                right: inner_right,
                bottom: cursor_y + row_h,
            };
            row_rects.push((item.id, row_rect, del_rect));
            cursor_y += row_h + row_gap;
        }

        // Right-column Calendar panel (slides into view as `calendar_progress` -> 1.0)
        // Header row houses `‹ Month ›` on the left and `Week | Month` segmented toggle on the right,
        // cleanly below the top status strip so it never collides with the battery indicator.
        let divider_x = task_card_rect.right + 12.0 * s;
        let cal_left = divider_x + 12.0 * s;
        let cal_right = (cal_left + 208.0 * s).max(pill.right - pad_x);
        let nav_h = 20.0 * s;
        let week_w = 36.0 * s;
        let month_w = 42.0 * s;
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
        let cells = build_calendar_cells(
            state.calendar_year,
            state.calendar_month,
            anchor_day,
            state.calendar_view_mode,
        );

        let grid_top = body_top + nav_h + 16.0 * s;
        let grid_w = (cal_right - cal_left).max(70.0 * s);
        let cell_w = grid_w / 7.0;
        let row_count = ((cells.len() + 6) / 7).max(1) as f32;
        let cell_h = ((body_bottom - grid_top) / row_count).max(16.0 * s);

        let mut cal_cells = Vec::with_capacity(cells.len());
        for (i, cell) in cells.into_iter().enumerate() {
            let row = (i / 7) as f32;
            let col = (i % 7) as f32;
            let x0 = cal_left + col * cell_w;
            let y0 = grid_top + row * cell_h;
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
            divider_x,
            cal_prev_rect,
            cal_title_rect,
            cal_next_rect,
            cal_cells,
        }
    }

    pub fn hit_test(&self, state: &NotchState, x: i32, y: i32) -> Option<TasksHit> {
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
            for &(cell, rect) in &self.cal_cells {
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
        for &(id, row_rect, del_rect) in &self.row_rects {
            if state.is_editing_tasks && del_rect.contains_px(x, y) {
                return Some(TasksHit::DeleteTask(id));
            }
            if row_rect.contains_px(x, y) {
                return Some(TasksHit::ToggleTask(id));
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
    MediaExpanded,
    LyricsSplit,
    LyricsSingle,
    Spotlight,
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
/// - `DayMonthShort` -> `"23 Dec"` (`{day} {Mon}`)
/// - `DayMonthNumeric` -> `"23/12"` (`{day:02}/{month:02}`)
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

/// Animated runtime state of `lyco-notch`.
#[derive(Debug, Clone, PartialEq)]
pub struct NotchState {
    pub mode: NotchMode,
    pub hidden_behavior: HiddenBehavior,
    pub overview_active: bool,
    pub floating_pill: bool,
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
    pub clock_text: String,
    pub date_text: String,
    pub compact_date_short: String,
    pub compact_date_numeric: String,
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
    pub monitor_logical_width: f32,
    pub monitor_logical_height: f32,
    pub spotlight_query: String,
    pub spotlight_results: Vec<SearchResult>,
    pub spotlight_selected_index: usize,
    pub spotlight_hovered_index: Option<usize>,
    pub spotlight_caret_visible: bool,
    pub spotlight_context_menu_open: bool,
    pub spotlight_max_results: usize,
    pub active_slide: NotchSlide,
    pub slide_offset: f32,
    pub hovered_slide_nav: Option<SlideNavHit>,
    pub calendar_toggle_hovered: bool,
    pub tasks: TaskStore,
    pub show_calendar: bool,
    pub calendar_view_mode: CalendarViewMode,
    pub calendar_progress: f32,
    pub is_adding_task: bool,
    pub is_editing_tasks: bool,
    pub task_scroll_offset: usize,
    pub new_task_title: String,
    pub new_task_color_index: usize,
    pub new_task_due_date: String,
    pub calendar_year: i32,
    pub calendar_month: u32,
    pub selected_date: Option<String>,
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
    pub hovered_timer_btn: Option<TimerHit>,
    /// Notepad slide: multiline text buffer, autosaved to `%APPDATA%\lyco-shell\notepad.txt`.
    pub notepad_text: String,
    pub notepad_editing: bool,
    pub notepad_body_hovered: bool,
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
    pub file_shelf_feedback: Option<(String, Instant)>,
    pub drag_hover_active: bool,
    pub drag_drop_hold_until: Option<Instant>,
    pub drag_restore_mode: Option<NotchMode>,
    pub drag_restore_slide: Option<NotchSlide>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileShelfItem {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: Option<u64>,
    pub is_folder: bool,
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
        let (today_y, today_m, today_d) = today_ymd();
        let today_iso = format_ymd(today_y, today_m, today_d);
        let tasks = TaskStore::load();

        let initial_offset_y = if cfg.enabled && cfg.floating_pill {
            FLOATING_PILL_OFFSET_Y_DIP
        } else {
            0.0
        };

        Self {
            mode,
            hidden_behavior,
            overview_active: false,
            floating_pill: cfg.floating_pill,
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
            clock_text: format_local_clock_hhmm(),
            date_text: format_local_date_str(),
            compact_date_short,
            compact_date_numeric,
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
            monitor_logical_width: DEFAULT_MONITOR_LOGICAL_WIDTH_DIP,
            monitor_logical_height: DEFAULT_MONITOR_LOGICAL_HEIGHT_DIP,
            spotlight_query: String::new(),
            spotlight_results: Vec::new(),
            spotlight_selected_index: 0,
            spotlight_hovered_index: None,
            spotlight_caret_visible: true,
            spotlight_context_menu_open: false,
            spotlight_max_results: SPOTLIGHT_MAX_VISIBLE_ROWS,
            active_slide: NotchSlide::Media,
            slide_offset: 0.0,
            hovered_slide_nav: None,
            calendar_toggle_hovered: false,
            tasks,
            show_calendar: false,
            calendar_view_mode: CalendarViewMode::Month,
            calendar_progress: 0.0,
            is_adding_task: false,
            is_editing_tasks: false,
            task_scroll_offset: 0,
            new_task_title: String::new(),
            new_task_color_index: 0,
            new_task_due_date: today_iso,
            calendar_year: today_y,
            calendar_month: today_m,
            selected_date: None,
            timer_total_secs: TIMER_PRESETS_SECS[0],
            timer_remaining_secs: TIMER_PRESETS_SECS[0],
            timer_running: false,
            timer_deadline: None,
            timer_finished: false,
            timer_finished_at: None,
            timer_alarm_pending: false,
            hovered_timer_btn: None,
            notepad_text: load_notepad_text(),
            notepad_editing: false,
            notepad_body_hovered: false,
            clipboard_history: Vec::new(),
            clipboard_scroll: 0,
            clipboard_hovered: None,
            clipboard_copied: None,
            file_shelf: Vec::new(),
            file_shelf_scroll: 0,
            file_shelf_hovered: None,
            file_shelf_feedback: None,
            drag_hover_active: false,
            drag_drop_hold_until: None,
            drag_restore_mode: None,
            drag_restore_slide: None,
        }
    }

    /// Returns the locked logical width for `NotchMode::Compact` (identical for idle and active media).
    ///
    /// - Desktop without battery: `cfg.compact_width` (`164.0`)
    /// - `IconAndPercent`: `196.0`
    /// - `Icon`: `172.0`
    /// - `Percent`: `176.0`
    pub fn compact_target_width_dip(&self, cfg: &NotchConfig) -> f32 {
        if !self.battery.present {
            return cfg.compact_width;
        }
        let desired = match cfg.battery_display {
            BatteryDisplayMode::IconAndPercent => COMPACT_WIDTH_ICON_AND_PERCENT_DIP,
            BatteryDisplayMode::Icon => COMPACT_WIDTH_ICON_ONLY_DIP,
            BatteryDisplayMode::Percent => COMPACT_WIDTH_PERCENT_ONLY_DIP,
        };
        cfg.compact_width.max(desired)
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

    /// Returns the un-hovered resting mode under the 2-flag lyrics state machine.
    ///
    /// If `lyrics_pinned_single` is active but no media session is currently playing/open,
    /// temporarily displays `Compact` (clock) without clearing the pinned flag.
    pub fn resting_mode(&self) -> NotchMode {
        if self.lyrics_enabled && self.lyrics_pinned_single && self.media.has_session {
            NotchMode::LyricsSingle
        } else {
            NotchMode::Compact
        }
    }

    /// Returns the expanded hover mode under the 2-flag lyrics state machine.
    pub fn hover_expand_mode(&self) -> NotchMode {
        if self.lyrics_enabled {
            NotchMode::LyricsSplit
        } else {
            NotchMode::MediaExpanded
        }
    }

    /// Enables synced lyrics and opens `NotchMode::LyricsSplit` immediately.
    pub fn enable_lyrics_and_open_split(&mut self, cfg: &NotchConfig) {
        self.lyrics_enabled = true;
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
        if !cfg.expand_on_hover || self.suppress_hover_expand_until_leave {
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

    /// Handles cursor exit from the notch, resetting `suppress_hover_expand_until_leave` and
    /// collapsing expanded modes (`MediaExpanded` or `LyricsSplit`) back to the resting/occluded state.
    pub fn on_mouse_leave(&mut self, cfg: &NotchConfig, occlusion: WindowOcclusion) {
        self.suppress_hover_expand_until_leave = false;
        self.shrink_leave_grace_until = None;
        if matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            if let Some(behavior) = resolve_occlusion_hidden_behavior(occlusion, cfg) {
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
        } else if let Some(behavior) = resolve_occlusion_hidden_behavior(occlusion, cfg) {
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
        let was_spotlight = self.mode == NotchMode::Spotlight;
        self.mode = mode;
        self.floating_pill = cfg.floating_pill;
        if !matches!(mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            self.hovered_button = None;
            self.hovered_slide_nav = None;
            self.calendar_toggle_hovered = false;
            self.is_seeking = false;
            self.seek_hover = false;
            self.seek_preview_ms = None;
            self.is_adding_task = false;
            self.is_editing_tasks = false;
            self.new_task_title.clear();
            self.notepad_editing = false;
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
            NotchMode::LyricsSingle => (
                self.lyrics_single_width_dip(cfg),
                cfg.compact_height,
                COMPACT_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::MediaExpanded | NotchMode::Utility(_) => match self.active_slide {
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
                            TASKS_DEFAULT_WIDTH_DIP,
                            TASKS_DEFAULT_HEIGHT_DIP,
                            EXPANDED_CORNER_RADIUS_DIP,
                            1.0,
                        )
                    }
                }
                NotchSlide::Timer => (
                    TIMER_SLIDE_WIDTH_DIP,
                    TIMER_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Notepad => (
                    NOTEPAD_SLIDE_WIDTH_DIP,
                    NOTEPAD_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Clipboard => (
                    CLIPBOARD_SLIDE_WIDTH_DIP,
                    CLIPBOARD_SLIDE_HEIGHT_DIP,
                    EXPANDED_CORNER_RADIUS_DIP,
                    1.0,
                ),
                NotchSlide::Media => (
                    cfg.expanded_width.max(EXPANDED_MEDIA_WIDTH_DIP),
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
        };

        let target_offset_y = if mode == NotchMode::Spotlight {
            SPOTLIGHT_OFFSET_Y_DIP
        } else {
            self.effective_floating_offset_y_dip()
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
        self.active_slide = slide;
        self.hovered_button = None;
        self.is_seeking = false;
        self.seek_hover = false;
        self.seek_preview_ms = None;
        if slide != NotchSlide::Tasks {
            self.is_adding_task = false;
            self.is_editing_tasks = false;
            self.new_task_title.clear();
        }
        if slide != NotchSlide::Notepad {
            self.notepad_editing = false;
        }
        if matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            if slide != NotchSlide::Media && self.mode == NotchMode::LyricsSplit {
                self.mode = NotchMode::MediaExpanded;
            }
            self.set_mode(self.mode, cfg);
        }
    }

    pub fn next_slide(&mut self, cfg: &NotchConfig) {
        let next = NotchSlide::from_index((self.active_slide.index() + 1) % NotchSlide::COUNT);
        self.set_slide(next, cfg);
    }

    pub fn prev_slide(&mut self, cfg: &NotchConfig) {
        let prev = NotchSlide::from_index(
            (self.active_slide.index() + NotchSlide::COUNT - 1) % NotchSlide::COUNT,
        );
        self.set_slide(prev, cfg);
    }

    /// Selects a quick preset and stops any running countdown or finished alert.
    pub fn timer_set_preset(&mut self, secs: u32) {
        let clamped = secs.min(TIMER_MAX_SECS);
        self.timer_running = false;
        self.timer_deadline = None;
        self.timer_finished = false;
        self.timer_finished_at = None;
        self.timer_alarm_pending = false;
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
            self.timer_remaining_secs = self.timer_total_secs;
        }
        if self.timer_remaining_secs > 0 {
            self.timer_finished = false;
            self.timer_finished_at = None;
            self.timer_alarm_pending = false;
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

    /// Appends a printable character to the notepad buffer (autosaved).
    pub fn notepad_push_char(&mut self, ch: char) {
        if self.notepad_text.chars().count() < NOTEPAD_MAX_CHARS {
            self.notepad_text.push(ch);
            self.save_notepad();
        }
    }

    pub fn notepad_newline(&mut self) {
        self.notepad_push_char('\n');
    }

    /// Backspace; with `ctrl` deletes the trailing word instead of a single character.
    pub fn notepad_backspace(&mut self, ctrl: bool) {
        if ctrl {
            let trimmed = self.notepad_text.trim_end();
            let cut = trimmed
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map(|(i, _)| i + 1)
                .unwrap_or(0);
            self.notepad_text.truncate(cut);
        } else {
            self.notepad_text.pop();
        }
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
        let path_key = path.to_string_lossy().replace('/', "\\").to_lowercase();
        if self
            .file_shelf
            .iter()
            .any(|item| {
                item.path
                    .to_string_lossy()
                    .replace('/', "\\")
                    .to_lowercase()
                    == path_key
            })
        {
            return false;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let metadata = std::fs::metadata(&path).ok();
        let is_folder = metadata.as_ref().is_some_and(|meta| meta.is_dir());
        let size_bytes = metadata
            .as_ref()
            .filter(|meta| meta.is_file())
            .map(std::fs::Metadata::len);
        self.file_shelf.insert(
            0,
            FileShelfItem {
                path,
                name,
                size_bytes,
                is_folder,
            },
        );
        self.file_shelf.truncate(FILE_SHELF_MAX);
        self.file_shelf_scroll = 0;
        self.file_shelf_hovered = None;
        self.file_shelf_feedback = None;
        true
    }

    pub fn remove_file_shelf_item(&mut self, index: usize) -> bool {
        if index >= self.file_shelf.len() {
            return false;
        }
        self.file_shelf.remove(index);
        self.file_shelf_scroll = self
            .file_shelf_scroll
            .min(self.file_shelf.len().saturating_sub(1));
        self.file_shelf_hovered = None;
        true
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

    pub fn set_adding_task(&mut self, adding: bool, cfg: &NotchConfig) {
        self.is_adding_task = adding;
        if adding {
            self.new_task_title.clear();
            if let Some(ref sel) = self.selected_date {
                self.new_task_due_date = sel.clone();
            } else {
                let (y, m, d) = today_ymd();
                self.new_task_due_date = format_ymd(y, m, d);
            }
        } else {
            self.new_task_title.clear();
        }
        if self.mode == NotchMode::MediaExpanded && self.active_slide == NotchSlide::Tasks {
            self.set_mode(NotchMode::MediaExpanded, cfg);
        }
    }

    pub fn shift_new_task_date(&mut self, delta_days: i32) {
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
        let due = self.new_task_due_date.clone();
        let _ = self.tasks.add_task(title, due, color);
        self.is_adding_task = false;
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
        self.spotlight_results = query_entries(&self.spotlight_query, entries, limit);
        self.spotlight_selected_index = 0;
        self.spotlight_hovered_index = None;
        self.spotlight_caret_visible = true;
        if self.mode == NotchMode::Spotlight {
            self.height.set_target(self.spotlight_target_height_dip());
        }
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

        self.media = incoming;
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
        let top_dip = if self.is_maximized_topbar && self.mode != NotchMode::Spotlight {
            0.0
        } else {
            self.offset_y.value.max(0.0)
        };
        let requested_w = self.width.value.max(0.0);
        let requested_h = self.height.value.max(0.0);
        let (width_dip, height_dip) = self.clamp_pill_size_dip(requested_w, requested_h, top_dip);
        let pill_w = width_dip * scale;
        let pill_h = height_dip * scale;
        let left = (cw - pill_w) * 0.5;
        let top = top_dip * scale;
        PillRect {
            left,
            top,
            right: left + pill_w,
            bottom: top + pill_h,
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
            && matches!(self.mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit)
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
            && self.media.has_session
            && self.media.is_playing
            && self.media.duration_ms > 0
    }

    /// Returns `true` when the compact / single-line equalizer spectrum bars should animate.
    pub fn should_animate_spectrum(&self) -> bool {
        !self.faulted
            && !self.overview_active
            && matches!(self.mode, NotchMode::Compact | NotchMode::LyricsSingle)
            && self.media.has_session
            && self.media.is_playing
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
        self.height.step(clamped_dt);
        self.offset_y.step(clamped_dt);
        self.corner_radius.step(clamped_dt);
        self.opacity.step(clamped_dt);

        if self.lyric_anim_progress < 1.0 && clamped_dt > 0.0 {
            self.lyric_anim_progress =
                (self.lyric_anim_progress + clamped_dt / LYRIC_ANIM_DURATION_SECS).min(1.0);
        }

        let target_slide = self.active_slide.target_offset();
        let max_slide = (NotchSlide::COUNT - 1) as f32;
        if (self.slide_offset - target_slide).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-16.0 * clamped_dt).exp(), 0.0, 1.0);
            self.slide_offset = safe_clamp_f32(
                self.slide_offset + (target_slide - self.slide_offset) * alpha,
                0.0,
                max_slide,
            );
            if (self.slide_offset - target_slide).abs() <= 0.002 {
                self.slide_offset = target_slide;
            }
        } else if (self.slide_offset - target_slide).abs() <= 0.002 {
            self.slide_offset = target_slide;
        }

        let target_cal = if self.show_calendar { 1.0 } else { 0.0 };
        if (self.calendar_progress - target_cal).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-16.0 * clamped_dt).exp(), 0.0, 1.0);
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

        let target_lyrics = if self.mode == NotchMode::LyricsSplit {
            1.0
        } else {
            0.0
        };
        if (self.lyrics_progress - target_lyrics).abs() > 0.002 && clamped_dt > 0.0 {
            let alpha = safe_clamp_f32(1.0 - (-16.0 * clamped_dt).exp(), 0.0, 1.0);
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

        self.width.snap_if_settled(SETTLE_EPSILON);
        self.height.snap_if_settled(SETTLE_EPSILON);
        self.offset_y.snap_if_settled(SETTLE_EPSILON);
        self.corner_radius.snap_if_settled(SETTLE_EPSILON);
        self.opacity.snap_if_settled(SETTLE_EPSILON);

        self.is_animating()
    }

    pub fn is_animating(&self) -> bool {
        let target_cal = if self.show_calendar { 1.0 } else { 0.0 };
        let target_lyrics = if self.mode == NotchMode::LyricsSplit {
            1.0
        } else {
            0.0
        };
        !self.width.is_settled(SETTLE_EPSILON)
            || !self.height.is_settled(SETTLE_EPSILON)
            || !self.offset_y.is_settled(SETTLE_EPSILON)
            || !self.corner_radius.is_settled(SETTLE_EPSILON)
            || !self.opacity.is_settled(SETTLE_EPSILON)
            || (self.slide_offset - self.active_slide.target_offset()).abs() > 0.002
            || (self.calendar_progress - target_cal).abs() > 0.002
            || (self.lyrics_progress - target_lyrics).abs() > 0.002
            || self.lyric_anim_progress < 1.0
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
            cfg.expanded_width.max(super::EXPANDED_MEDIA_WIDTH_DIP)
        );
        assert_eq!(
            state.height.value,
            (cfg.expanded_height
                + super::EXPANDED_STATUS_STRIP_EXTRA_H_DIP
                + super::EXPANDED_SEEK_BAR_EXTRA_H_DIP)
                .max(super::EXPANDED_MEDIA_HEIGHT_DIP)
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
        // bounce, and shrinks to LyricsSingle; hover only re-opens LyricsSplit after leave.
        state.pin_lyrics_single(&cfg);
        assert!(state.lyrics_enabled);
        assert!(state.lyrics_pinned_single);
        assert!(state.suppress_hover_expand_until_leave);
        assert_eq!(state.mode, NotchMode::LyricsSingle);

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

        // When maximized (TopBar mode), effective floating Y offset drops to `0.0` (no gap).
        state.is_maximized_topbar = true;
        assert_eq!(state.effective_floating_offset_y_dip(), 0.0);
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
        assert_eq!(state.slide_offset, 0.0);

        // Next slide -> Tasks
        state.next_slide(&cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Tasks);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.slide_offset.is_finite());
            assert!(state.slide_offset >= 0.0 && state.slide_offset <= 1.0);
        }
        assert_eq!(state.slide_offset, 1.0);

        // Prev slide -> back to Media
        state.prev_slide(&cfg);
        assert_eq!(state.active_slide, super::NotchSlide::Media);
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
            assert!(state.slide_offset.is_finite());
            assert!(state.slide_offset >= 0.0 && state.slide_offset <= 1.0);
        }
        assert_eq!(state.slide_offset, 0.0);
    }

    #[test]
    fn calendar_progress_transitions_smoothly_without_nan_or_overshoot() {
        let cfg = NotchConfig::default();
        let mut state = NotchState::new(&cfg);
        state.set_mode(NotchMode::MediaExpanded, &cfg);
        state.next_slide(&cfg);
        assert_eq!(state.width.target, super::TASKS_DEFAULT_WIDTH_DIP);
        assert_eq!(state.height.target, super::TASKS_DEFAULT_HEIGHT_DIP);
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
        assert_eq!(state.width.target, super::TASKS_DEFAULT_WIDTH_DIP);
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
}
