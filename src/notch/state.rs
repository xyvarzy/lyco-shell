use std::time::{Duration, Instant};

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::config::{
    BatteryDisplayMode, CompactDateFormat, LYRICS_OFFSET_MAX_MS, LYRICS_OFFSET_MIN_MS, NotchConfig,
};
use super::fullscreen::WindowOcclusion;
use super::lyrics::{LyricsStatus, LyricsUpdate, active_line_index};
use super::providers::{BatterySnapshot, DEFAULT_SPECTRUM_ACCENT_RGB, MediaSnapshot};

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

/// Logical dimensions for the split media + synced lyrics panel (`NotchMode::LyricsSplit`).
pub const LYRICS_SPLIT_WIDTH_DIP: f32 = 640.0;
pub const LYRICS_SPLIT_HEIGHT_DIP: f32 = 200.0;

/// Maximum logical width for single-line pinned lyrics (`NotchMode::LyricsSingle`), further
/// clamped to `45%` of the target monitor's logical width.
pub const LYRICS_SINGLE_MAX_WIDTH_DIP: f32 = 440.0;
pub const LYRICS_SINGLE_MONITOR_FRACTION: f32 = 0.45;
const DEFAULT_MONITOR_LOGICAL_WIDTH_DIP: f32 = 1920.0;

/// Vertical detachment offset (in DIPs) below the top bezel when `floating_pill == true`.
pub const FLOATING_PILL_OFFSET_Y_DIP: f32 = 8.0;

/// Horizontal padding (in DIPs, per side) reserved around the maximum notch width
/// so top ear curves and spring overshoot are never clipped by the fixed-size HWND.
pub const CANVAS_PADDING_X_DIP: f32 = 32.0;

/// Bottom padding (in DIPs) reserved below the maximum notch height for spring overshoot.
pub const CANVAS_PADDING_BOTTOM_DIP: f32 = 24.0;

/// Returns the fixed logical canvas dimensions `(width_dip, height_dip)` sized for the
/// largest configured notch state plus overshoot/ear/floating-offset margins.
pub fn canvas_logical_size(cfg: &NotchConfig) -> (f32, f32) {
    let max_w = cfg
        .compact_width
        .max(COMPACT_WIDTH_ICON_AND_PERCENT_DIP)
        .max(cfg.expanded_width)
        .max(cfg.spotlight_width)
        .max(LYRICS_SPLIT_WIDTH_DIP)
        .max(64.0);
    let max_h = cfg
        .compact_height
        .max(cfg.expanded_height + EXPANDED_STATUS_STRIP_EXTRA_H_DIP)
        .max(cfg.spotlight_height)
        .max(LYRICS_SPLIT_HEIGHT_DIP)
        .max(32.0);
    (
        max_w + CANVAS_PADDING_X_DIP * 2.0,
        max_h + FLOATING_PILL_OFFSET_Y_DIP + CANVAS_PADDING_BOTTOM_DIP,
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedMediaLayout {
    pub art_rect: PillRect,
    pub title_rect: PillRect,
    pub artist_rect: PillRect,
    pub prev_rect: PillRect,
    pub play_pause_rect: PillRect,
    pub next_rect: PillRect,
    pub lyrics_rect: PillRect,
}

impl ExpandedMediaLayout {
    /// Computes physical-pixel regions for standalone `MediaExpanded` given the current `pill` and `dpi_scale`.
    pub fn compute(pill: PillRect, dpi_scale: f32) -> Self {
        Self::compute_for_pane(pill, dpi_scale, false)
    }

    /// Computes physical-pixel regions for either standalone `MediaExpanded` (`in_split_pane = false`)
    /// or the left 50% media pane inside `LyricsSplit` (`in_split_pane = true`).
    /// Both modes keep `LyricsToggle` in a consistent top-right position next to the track title.
    fn compute_for_pane(pill: PillRect, dpi_scale: f32, in_split_pane: bool) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };

        // Reserve ~28 logical px on far left/right in standalone `MediaExpanded` for future
        // prev/next feature paging arrows (`‹` / `›`), and balanced 20/16 px padding in `LyricsSplit`.
        let pad_left = if in_split_pane { 20.0 * s } else { 28.0 * s };
        let pad_right = if in_split_pane { 16.0 * s } else { 28.0 * s };
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let content_h = (pill.bottom - content_top).max(48.0 * s);
        let art_size = if in_split_pane {
            safe_clamp_f32(content_h - 36.0 * s, 56.0 * s, 88.0 * s)
        } else {
            safe_clamp_f32(content_h - 30.0 * s, 56.0 * s, 96.0 * s)
        };
        let art_left = pill.left + pad_left;
        let art_top = content_top + (content_h - art_size) * 0.5;
        let art_rect = PillRect {
            left: art_left,
            top: art_top,
            right: art_left + art_size,
            bottom: art_top + art_size,
        };

        let col_left = art_rect.right + (if in_split_pane { 14.0 } else { 16.0 }) * s;
        let col_right = (pill.right - pad_right).max(col_left + 40.0 * s);

        let lyrics_btn = 26.0 * s;
        let lyrics_rect = PillRect {
            left: (col_right - lyrics_btn).max(col_left),
            top: art_rect.top,
            right: col_right,
            bottom: art_rect.top + lyrics_btn,
        };

        let text_right = (lyrics_rect.left - 8.0 * s).max(col_left + 24.0 * s);

        // Vertically center the text + transport stack inside the album-art band for balanced alignment.
        let title_h = 22.0 * s;
        let artist_h = 18.0 * s;
        let main_btn = if in_split_pane { 36.0 * s } else { 38.0 * s };
        let side_btn = if in_split_pane { 30.0 * s } else { 32.0 * s };
        let btn_gap = if in_split_pane { 12.0 * s } else { 14.0 * s };

        let title_top = art_rect.top + 2.0 * s;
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

        let center_x = (col_left + col_right) * 0.5;
        let center_y = (art_rect.bottom - main_btn * 0.5)
            .max(artist_rect.bottom + main_btn * 0.5 + 4.0 * s);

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
        }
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
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };

        // Exact 50% horizontal split (320px left media / 320px right lyrics on 640px default width).
        let divider_x = pill.left + pill.width() * 0.5;
        let content_top = pill.top + TOP_STATUS_STRIP_TOTAL_DIP * s;
        let divider_top = content_top + 6.0 * s;
        let divider_bottom = (pill.bottom - 18.0 * s).max(divider_top);

        let left_pill = PillRect {
            left: pill.left,
            top: pill.top,
            right: divider_x,
            bottom: pill.bottom,
        };
        let media = ExpandedMediaLayout::compute_for_pane(left_pill, s, true);

        let right_left = divider_x + 20.0 * s;
        let right_right = (pill.right - 20.0 * s).max(right_left + 40.0 * s);

        let icon_btn = 26.0 * s;
        let top_y = content_top + 6.0 * s;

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
    pub corner_radius: Spring1D,
    pub opacity: Spring1D,
    pub faulted: bool,
    pub media: MediaSnapshot,
    pub media_art_revision: u64,
    pub hovered_button: Option<MediaButton>,
    pub spectrum_phase: f32,
    pub spectrum_accent_rgb: [f32; 3],
    pub clock_text: String,
    pub date_text: String,
    pub compact_date_short: String,
    pub compact_date_numeric: String,
    pub battery: BatterySnapshot,
    pub lyrics_enabled: bool,
    pub lyrics_pinned_single: bool,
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

        Self {
            mode,
            hidden_behavior,
            overview_active: false,
            floating_pill: cfg.floating_pill,
            is_maximized_topbar: false,
            width: Spring1D::new(initial_w, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            height: Spring1D::new(initial_h, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            corner_radius: Spring1D::new(initial_r, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            opacity: Spring1D::new(initial_opacity, DEFAULT_STIFFNESS, DEFAULT_DAMPING),
            faulted: false,
            media: MediaSnapshot::default(),
            media_art_revision: 0,
            hovered_button: None,
            spectrum_phase: 0.0,
            spectrum_accent_rgb: DEFAULT_SPECTRUM_ACCENT_RGB,
            clock_text: format_local_clock_hhmm(),
            date_text: format_local_date_str(),
            compact_date_short,
            compact_date_numeric,
            battery: BatterySnapshot::default(),
            lyrics_enabled: false,
            lyrics_pinned_single: false,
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

    /// Computes the logical width for `NotchMode::LyricsSingle`, clamped to `45%` of the
    /// active monitor's logical width and at least `cfg.compact_width`.
    pub fn lyrics_single_width_dip(&self, cfg: &NotchConfig) -> f32 {
        let mon_w = if self.monitor_logical_width.is_finite() && self.monitor_logical_width > 0.0 {
            self.monitor_logical_width
        } else {
            DEFAULT_MONITOR_LOGICAL_WIDTH_DIP
        };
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
        self.mode = mode;
        self.floating_pill = cfg.floating_pill;
        if !matches!(mode, NotchMode::MediaExpanded | NotchMode::LyricsSplit) {
            self.hovered_button = None;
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
            NotchMode::MediaExpanded | NotchMode::Utility(_) => (
                cfg.expanded_width,
                cfg.expanded_height + EXPANDED_STATUS_STRIP_EXTRA_H_DIP,
                EXPANDED_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::LyricsSplit => (
                LYRICS_SPLIT_WIDTH_DIP,
                LYRICS_SPLIT_HEIGHT_DIP,
                EXPANDED_CORNER_RADIUS_DIP,
                1.0,
            ),
            NotchMode::Spotlight => (
                cfg.spotlight_width,
                cfg.spotlight_height,
                EXPANDED_CORNER_RADIUS_DIP,
                1.0,
            ),
        };

        self.width.set_target(target_width);
        self.height.set_target(target_height);
        self.corner_radius.set_target(target_radius);
        self.opacity.set_target(target_opacity);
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
    pub fn current_pill_rect(&self, canvas_width_px: f32, dpi_scale: f32) -> PillRect {
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let cw = canvas_width_px.max(0.0);
        let pill_w = self.width.value.max(0.0) * scale;
        let pill_h = self.height.value.max(0.0) * scale;
        let left = (cw - pill_w) * 0.5;
        let top = self.effective_floating_offset_y_dip() * scale;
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
            NotchMode::MediaExpanded => {
                let btn = ExpandedMediaLayout::compute(pill, dpi_scale).hit_test(client_x, client_y)?;
                if btn == MediaButton::LyricsToggle || self.media.has_session {
                    Some(btn)
                } else {
                    None
                }
            }
            NotchMode::LyricsSplit => {
                let btn = LyricsSplitLayout::compute(pill, dpi_scale).hit_test(client_x, client_y)?;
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
        self.corner_radius.step(clamped_dt);
        self.opacity.step(clamped_dt);

        if self.lyric_anim_progress < 1.0 && clamped_dt > 0.0 {
            self.lyric_anim_progress =
                (self.lyric_anim_progress + clamped_dt / LYRIC_ANIM_DURATION_SECS).min(1.0);
        }

        self.width.snap_if_settled(SETTLE_EPSILON);
        self.height.snap_if_settled(SETTLE_EPSILON);
        self.corner_radius.snap_if_settled(SETTLE_EPSILON);
        self.opacity.snap_if_settled(SETTLE_EPSILON);

        self.is_animating()
    }

    pub fn is_animating(&self) -> bool {
        !self.width.is_settled(SETTLE_EPSILON)
            || !self.height.is_settled(SETTLE_EPSILON)
            || !self.corner_radius.is_settled(SETTLE_EPSILON)
            || !self.opacity.is_settled(SETTLE_EPSILON)
            || self.lyric_anim_progress < 1.0
    }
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
        assert_eq!(state.width.value, cfg.expanded_width);
        assert_eq!(
            state.height.value,
            cfg.expanded_height + super::EXPANDED_STATUS_STRIP_EXTRA_H_DIP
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
}
