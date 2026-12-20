#![forbid(unsafe_code)]

/// Top margin (in DIPs) above the centered GNOME Workspace Card (reserves room for the search pill).
pub const OVERVIEW_WORKSPACE_MARGIN_TOP_DIP: f32 = 96.0;

/// Bottom margin (in DIPs) below the centered GNOME Workspace Card.
pub const OVERVIEW_WORKSPACE_MARGIN_BOTTOM_DIP: f32 = 64.0;

/// Horizontal margin fraction (`10%` on each side) around the GNOME Workspace Card.
pub const OVERVIEW_WORKSPACE_MARGIN_X_RATIO: f32 = 0.10;

/// Corner radius (in DIPs) of the GNOME Workspace Card.
pub const OVERVIEW_WORKSPACE_CORNER_RADIUS_DIP: f32 = 18.0;

/// Default dimensions (in DIPs) of the top-center GNOME search pill bar.
pub const OVERVIEW_SEARCH_BAR_WIDTH_DIP: f32 = 320.0;
pub const OVERVIEW_SEARCH_BAR_HEIGHT_DIP: f32 = 36.0;

/// Default inner padding (in DIPs) around window cards inside the Workspace Card.
pub const OVERVIEW_INNER_PADDING_DIP: f32 = 28.0;

/// Default gap (in DIPs) between adjacent grid cells horizontally and vertically.
pub const OVERVIEW_CELL_GAP_DIP: f32 = 24.0;

/// Gap (in DIPs) between the bottom of a fitted thumbnail and its title label pill.
pub const OVERVIEW_TITLE_GAP_DIP: f32 = 6.0;

/// Height (in DIPs) of the title label pill (`6 + 22 = 28 DIP` total reserved beneath thumbnail).
pub const OVERVIEW_TITLE_HEIGHT_DIP: f32 = 22.0;

/// Fallback 16:9 aspect ratio when a window's source dimensions are unavailable.
pub const OVERVIEW_FALLBACK_ASPECT: f32 = 16.0 / 9.0;

/// Minimum readable width (in DIPs) for a title pill beneath narrow portrait previews.
const MIN_TITLE_PILL_WIDTH_DIP: f32 = 120.0;

/// Maximum fraction of usable inner Workspace Card area occupied by a single-axis cell
/// so 1-window or 2-window spreads remain clearly framed inside the workspace card.
const MAX_SINGLE_AXIS_CELL_FRACTION: f32 = 0.78;

/// Pure 2D rectangle in Device-Independent Pixels (DIPs), independent of Win32 types.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    #[inline]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    #[inline]
    pub fn center_x(self) -> f32 {
        (self.left + self.right) * 0.5
    }

    #[inline]
    pub fn center_y(self) -> f32 {
        (self.top + self.bottom) * 0.5
    }

    #[inline]
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

/// Layout configuration for the GNOME-style 2D Overview window spread inside the Workspace Card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverviewGridConfig {
    pub inner_padding_dip: f32,
    pub cell_gap_dip: f32,
    pub title_gap_dip: f32,
    pub title_height_dip: f32,
}

impl Default for OverviewGridConfig {
    fn default() -> Self {
        Self {
            inner_padding_dip: OVERVIEW_INNER_PADDING_DIP,
            cell_gap_dip: OVERVIEW_CELL_GAP_DIP,
            title_gap_dip: OVERVIEW_TITLE_GAP_DIP,
            title_height_dip: OVERVIEW_TITLE_HEIGHT_DIP,
        }
    }
}

/// Computed DIP geometry for one window card inside the Overview Workspace Card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverviewGridSlot {
    pub row: usize,
    pub col: usize,
    pub cell_rect: RectF,
    pub thumb_rect: RectF,
    pub pill_rect: RectF,
}

impl OverviewGridSlot {
    /// Hit-tests `(x_dip, y_dip)` against the combined bounds of `thumb_rect`, the thin
    /// gap beneath it, and `pill_rect`.
    #[inline]
    pub fn contains_point(&self, x_dip: f32, y_dip: f32) -> bool {
        let min_x = self.thumb_rect.left.min(self.pill_rect.left);
        let max_x = self.thumb_rect.right.max(self.pill_rect.right);
        x_dip >= min_x
            && x_dip <= max_x
            && y_dip >= self.thumb_rect.top
            && y_dip <= self.pill_rect.bottom
    }
}

/// Keyboard navigation direction inside the 2D Overview spread grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Computes the centered GNOME Workspace Card rectangle inside `rcWork` (in DIPs):
/// - Top margin: `96 DIP` (reserves room for the top-center search pill).
/// - Bottom margin: `64 DIP`.
/// - Left/right margin: `10%` of work-area width.
pub fn compute_overview_workspace_rect(work_width_dip: f32, work_height_dip: f32) -> RectF {
    let w = if work_width_dip.is_finite() {
        work_width_dip.max(128.0)
    } else {
        1920.0
    };
    let h = if work_height_dip.is_finite() {
        work_height_dip.max(128.0)
    } else {
        1040.0
    };

    let margin_x = (w * OVERVIEW_WORKSPACE_MARGIN_X_RATIO).clamp(24.0, w * 0.25);
    let margin_top = OVERVIEW_WORKSPACE_MARGIN_TOP_DIP.min(h * 0.22);
    let margin_bottom = OVERVIEW_WORKSPACE_MARGIN_BOTTOM_DIP.min(h * 0.16);

    RectF::new(
        margin_x,
        margin_top,
        (w - margin_x).max(margin_x + 64.0),
        (h - margin_bottom).max(margin_top + 64.0),
    )
}

/// Computes the top-center GNOME search pill bar rectangle (`~320 x 36 DIP`) centered
/// vertically inside the top margin above `workspace_rect`.
pub fn compute_overview_search_bar_rect(work_width_dip: f32, workspace_rect: RectF) -> RectF {
    let w = if work_width_dip.is_finite() {
        work_width_dip.max(128.0)
    } else {
        1920.0
    };
    let pill_w = OVERVIEW_SEARCH_BAR_WIDTH_DIP.min((w - 48.0).max(160.0));
    let pill_h = OVERVIEW_SEARCH_BAR_HEIGHT_DIP.min((workspace_rect.top - 12.0).max(24.0));
    let left = (w - pill_w) * 0.5;
    let top = ((workspace_rect.top - pill_h) * 0.5).max(8.0);
    RectF::new(left, top, left + pill_w, top + pill_h)
}

/// Computes proportional `(cols, rows)` for `count` windows:
/// `cols = ceil(sqrt(N))`, `rows = ceil(N / cols)`.
pub fn compute_overview_grid_dimensions(count: usize) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    let cols = ((count as f32).sqrt().ceil() as usize).max(1);
    let rows = count.div_ceil(cols).max(1);
    (cols, rows)
}

/// Computes the aspect ratio (`width / height`) from an optional `(w, h)` source size,
/// falling back to `16:9` when unavailable or degenerate.
#[inline]
fn resolve_aspect_ratio(source_size: Option<(i32, i32)>) -> f32 {
    match source_size {
        Some((w, h)) if w > 0 && h > 0 => ((w as f32) / (h as f32)).clamp(0.25, 4.0),
        _ => OVERVIEW_FALLBACK_ASPECT,
    }
}

/// Computes non-overlapping, aspect-ratio-preserving 2D spread slots for `N` windows
/// inside `container_rect` (typically the GNOME Workspace Card).
///
/// - Applies `inner_padding_dip` (~28 DIP) and `cell_gap_dip` (~24 DIP).
/// - Uses `cols = ceil(sqrt(N))`, `rows = ceil(N / cols)` and centers the last row when partial.
/// - Preserves each window's original aspect ratio (fit/letterbox, never stretched) while
///   reserving `~28 DIP` below each thumbnail for its title label so DWM never covers the label.
pub fn compute_overview_spread_layout(
    container_rect: RectF,
    source_sizes: &[Option<(i32, i32)>],
    config: OverviewGridConfig,
) -> Vec<OverviewGridSlot> {
    let count = source_sizes.len();
    let container_w = container_rect.width();
    let container_h = container_rect.height();
    if count == 0
        || !container_w.is_finite()
        || !container_h.is_finite()
        || container_w <= 1.0
        || container_h <= 1.0
    {
        return Vec::new();
    }

    let (cols, rows) = compute_overview_grid_dimensions(count);

    let pad_x = config.inner_padding_dip.max(0.0).min(container_w * 0.25);
    let pad_y = config.inner_padding_dip.max(0.0).min(container_h * 0.25);
    let gap = config.cell_gap_dip.max(0.0);

    let usable_w = (container_w - 2.0 * pad_x).max(32.0);
    let usable_h = (container_h - 2.0 * pad_y).max(32.0);

    let total_gap_x = ((cols.saturating_sub(1)) as f32) * gap;
    let total_gap_y = ((rows.saturating_sub(1)) as f32) * gap;

    let mut cell_w = ((usable_w - total_gap_x) / (cols as f32)).max(32.0);
    let mut cell_h = ((usable_h - total_gap_y) / (rows as f32)).max(32.0);

    if cols == 1 {
        cell_w = cell_w.min(usable_w * MAX_SINGLE_AXIS_CELL_FRACTION);
    }
    if rows == 1 {
        cell_h = cell_h.min(usable_h * MAX_SINGLE_AXIS_CELL_FRACTION);
    }

    let grid_total_h = (rows as f32) * cell_h + total_gap_y;
    let grid_start_y = container_rect.top + pad_y + ((usable_h - grid_total_h) * 0.5).max(0.0);

    let title_gap = config.title_gap_dip.max(0.0);
    let title_h = config.title_height_dip.max(0.0);
    let title_reserve = title_gap + title_h;
    let thumb_avail_h = (cell_h - title_reserve).max(16.0);

    let mut slots = Vec::with_capacity(count);
    for (idx, &src_size) in source_sizes.iter().enumerate() {
        let row = idx / cols;
        let col = idx % cols;

        let items_in_row = if row == rows - 1 {
            count - row * cols
        } else {
            cols
        };
        let row_w =
            (items_in_row as f32) * cell_w + ((items_in_row.saturating_sub(1)) as f32) * gap;
        let row_start_x = container_rect.left + pad_x + ((usable_w - row_w) * 0.5).max(0.0);

        let cell_left = row_start_x + (col as f32) * (cell_w + gap);
        let cell_top = grid_start_y + (row as f32) * (cell_h + gap);
        let cell_rect = RectF::new(cell_left, cell_top, cell_left + cell_w, cell_top + cell_h);

        let src_aspect = resolve_aspect_ratio(src_size);
        let avail_aspect = cell_w / thumb_avail_h;
        let (fit_w, fit_h) = if src_aspect >= avail_aspect {
            (cell_w, cell_w / src_aspect)
        } else {
            (thumb_avail_h * src_aspect, thumb_avail_h)
        };

        let content_h = fit_h + title_reserve;
        let thumb_left = cell_left + (cell_w - fit_w) * 0.5;
        let thumb_top = cell_top + ((cell_h - content_h) * 0.5).max(0.0);
        let thumb_rect = RectF::new(thumb_left, thumb_top, thumb_left + fit_w, thumb_top + fit_h);

        let pill_w = fit_w.max(MIN_TITLE_PILL_WIDTH_DIP.min(cell_w)).min(cell_w);
        let pill_left = (thumb_rect.center_x() - pill_w * 0.5)
            .clamp(cell_left, (cell_rect.right - pill_w).max(cell_left));
        let pill_top = thumb_rect.bottom + title_gap;
        let pill_rect = RectF::new(pill_left, pill_top, pill_left + pill_w, pill_top + title_h);

        slots.push(OverviewGridSlot {
            row,
            col,
            cell_rect,
            thumb_rect,
            pill_rect,
        });
    }

    slots
}

/// Convenience wrapper computing the GNOME Workspace Card for `(work_width_dip, work_height_dip)`
/// and laying out all `N` windows inside it.
pub fn compute_overview_grid(
    work_width_dip: f32,
    work_height_dip: f32,
    source_sizes: &[Option<(i32, i32)>],
    config: OverviewGridConfig,
) -> Vec<OverviewGridSlot> {
    let workspace_rect = compute_overview_workspace_rect(work_width_dip, work_height_dip);
    compute_overview_spread_layout(workspace_rect, source_sizes, config)
}

/// Uniformly scales `rect` around its geometric center by `scale`.
#[inline]
pub fn scale_rect_around_center(rect: RectF, scale: f32) -> RectF {
    let s = if scale.is_finite() { scale.max(0.01) } else { 1.0 };
    let cx = rect.center_x();
    let cy = rect.center_y();
    let half_w = rect.width() * 0.5 * s;
    let half_h = rect.height() * 0.5 * s;
    RectF::new(cx - half_w, cy - half_h, cx + half_w, cy + half_h)
}

/// Hit-tests pointer coordinates `(x_dip, y_dip)` against all Overview spread slots.
pub fn hit_test_overview_grid(
    slots: &[OverviewGridSlot],
    x_dip: f32,
    y_dip: f32,
) -> Option<usize> {
    slots
        .iter()
        .position(|slot| slot.contains_point(x_dip, y_dip))
}

/// Navigates a 2D Overview spread grid with `ArrowLeft`/`Right`/`Up`/`Down`, cleanly handling
/// centered partial last rows by picking the slot with the closest horizontal center.
pub fn navigate_overview_grid(
    slots: &[OverviewGridSlot],
    current: Option<usize>,
    direction: GridDirection,
) -> Option<usize> {
    let count = slots.len();
    if count == 0 {
        return None;
    }

    let Some(cur_idx) = current.filter(|&i| i < count) else {
        return Some(match direction {
            GridDirection::Right | GridDirection::Down => 0,
            GridDirection::Left | GridDirection::Up => count - 1,
        });
    };

    if count == 1 {
        return Some(0);
    }

    match direction {
        GridDirection::Left => Some(if cur_idx == 0 { count - 1 } else { cur_idx - 1 }),
        GridDirection::Right => Some((cur_idx + 1) % count),
        GridDirection::Up | GridDirection::Down => {
            let max_row = slots.iter().map(|s| s.row).max().unwrap_or(0);
            if max_row == 0 {
                return Some(if direction == GridDirection::Up {
                    if cur_idx == 0 { count - 1 } else { cur_idx - 1 }
                } else {
                    (cur_idx + 1) % count
                });
            }

            let cur_slot = slots[cur_idx];
            let target_row = match direction {
                GridDirection::Up => {
                    if cur_slot.row == 0 {
                        max_row
                    } else {
                        cur_slot.row - 1
                    }
                }
                GridDirection::Down => {
                    if cur_slot.row >= max_row {
                        0
                    } else {
                        cur_slot.row + 1
                    }
                }
                _ => cur_slot.row,
            };

            let target_cx = cur_slot.thumb_rect.center_x();
            slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.row == target_row)
                .min_by(|(_, a), (_, b)| {
                    let da = (a.thumb_rect.center_x() - target_cx).abs();
                    let db = (b.thumb_rect.center_x() - target_cx).abs();
                    da.total_cmp(&db)
                })
                .map(|(idx, _)| idx)
                .or(Some(cur_idx))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_gnome_workspace_card_and_search_bar_geometry() {
        let ws = compute_overview_workspace_rect(1920.0, 1040.0);
        assert!((ws.left - 192.0).abs() < 1e-3);
        assert!((ws.right - 1728.0).abs() < 1e-3);
        assert!((ws.top - OVERVIEW_WORKSPACE_MARGIN_TOP_DIP).abs() < 1e-3);
        assert!((ws.bottom - (1040.0 - OVERVIEW_WORKSPACE_MARGIN_BOTTOM_DIP)).abs() < 1e-3);

        let search = compute_overview_search_bar_rect(1920.0, ws);
        assert!((search.width() - OVERVIEW_SEARCH_BAR_WIDTH_DIP).abs() < 1e-3);
        assert!((search.height() - OVERVIEW_SEARCH_BAR_HEIGHT_DIP).abs() < 1e-3);
        assert!((search.center_x() - 960.0).abs() < 1e-3);
        assert!(search.bottom < ws.top);
    }

    #[test]
    fn computes_proportional_cols_and_rows() {
        assert_eq!(compute_overview_grid_dimensions(0), (0, 0));
        assert_eq!(compute_overview_grid_dimensions(1), (1, 1));
        assert_eq!(compute_overview_grid_dimensions(2), (2, 1));
        assert_eq!(compute_overview_grid_dimensions(3), (2, 2));
        assert_eq!(compute_overview_grid_dimensions(4), (2, 2));
        assert_eq!(compute_overview_grid_dimensions(5), (3, 2));
        assert_eq!(compute_overview_grid_dimensions(6), (3, 2));
        assert_eq!(compute_overview_grid_dimensions(7), (3, 3));
        assert_eq!(compute_overview_grid_dimensions(8), (3, 3));
        assert_eq!(compute_overview_grid_dimensions(9), (3, 3));
    }

    #[test]
    fn centers_incomplete_last_row_inside_workspace_card_with_inner_padding_and_title_space() {
        let ws = compute_overview_workspace_rect(1920.0, 1040.0);
        let sizes = vec![Some((1920, 1080)); 5];
        let cfg = OverviewGridConfig::default();
        let slots = compute_overview_spread_layout(ws, &sizes, cfg);
        assert_eq!(slots.len(), 5);

        let row0_center = (slots[0].cell_rect.left + slots[2].cell_rect.right) * 0.5;
        let row1_center = (slots[3].cell_rect.left + slots[4].cell_rect.right) * 0.5;
        assert!((row0_center - ws.center_x()).abs() < 1e-3);
        assert!((row1_center - ws.center_x()).abs() < 1e-3);
        assert!(slots[3].cell_rect.left > slots[0].cell_rect.left);
        assert!(slots[4].cell_rect.right < slots[2].cell_rect.right);

        for slot in &slots {
            assert!(slot.cell_rect.left >= ws.left + cfg.inner_padding_dip - 1e-3);
            assert!(slot.cell_rect.right <= ws.right - cfg.inner_padding_dip + 1e-3);
            assert!(slot.cell_rect.top >= ws.top + cfg.inner_padding_dip - 1e-3);
            assert!(slot.cell_rect.bottom <= ws.bottom - cfg.inner_padding_dip + 1e-3);
            // ~28 DIP reserved beneath thumbnail for title label
            assert!((slot.pill_rect.bottom - slot.thumb_rect.bottom - 28.0).abs() < 1e-3);
            assert!(slot.pill_rect.top >= slot.thumb_rect.bottom + cfg.title_gap_dip - 1e-3);
            assert!(slot.pill_rect.bottom <= slot.cell_rect.bottom + 1e-3);
        }
    }

    #[test]
    fn preserves_aspect_ratio_without_stretching_across_orientations() {
        let sizes = vec![
            Some((2560, 1080)),
            Some((720, 1280)),
            Some((1920, 1080)),
            None,
        ];
        let slots = compute_overview_grid(1920.0, 1040.0, &sizes, OverviewGridConfig::default());
        assert_eq!(slots.len(), 4);

        let expected = [2560.0 / 1080.0, 720.0 / 1280.0, 16.0 / 9.0, 16.0 / 9.0];
        for (slot, exp_ar) in slots.iter().zip(expected) {
            let actual_ar = slot.thumb_rect.width() / slot.thumb_rect.height();
            assert!(
                (actual_ar - exp_ar).abs() < 1e-3,
                "aspect ratio mismatch: expected {exp_ar}, got {actual_ar}"
            );
        }
    }

    #[test]
    fn navigates_2d_grid_with_centered_partial_last_row() {
        let sizes = vec![Some((1920, 1080)); 5];
        let slots = compute_overview_grid(1920.0, 1040.0, &sizes, OverviewGridConfig::default());

        assert_eq!(navigate_overview_grid(&slots, None, GridDirection::Right), Some(0));
        assert_eq!(navigate_overview_grid(&slots, Some(0), GridDirection::Right), Some(1));
        assert_eq!(navigate_overview_grid(&slots, Some(0), GridDirection::Left), Some(4));
        assert_eq!(navigate_overview_grid(&slots, Some(0), GridDirection::Down), Some(3));
        assert_eq!(navigate_overview_grid(&slots, Some(2), GridDirection::Down), Some(4));
        assert_eq!(navigate_overview_grid(&slots, Some(4), GridDirection::Up), Some(2));
        assert_eq!(navigate_overview_grid(&slots, Some(0), GridDirection::Up), Some(3));
    }
}
