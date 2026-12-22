use std::cell::Cell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_EXTENDED_FRAME_BOUNDS,
    DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, GetWindowRect, IsIconic, IsZoomed, SM_CXPADDEDBORDER,
    SM_CXSIZEFRAME, SM_CYSIZEFRAME, WS_THICKFRAME,
};

// Lock-free aggregate counters (no per-frame logging / I/O on the render loop). Drained once
// per animation by `take_thumbnail_update_stats()` and reported alongside `frame_count`/`fps`.
static STAT_UPDATES: AtomicU64 = AtomicU64::new(0);
static STAT_FAILURES: AtomicU64 = AtomicU64::new(0);
static STAT_SIZE_QUERIES: AtomicU64 = AtomicU64::new(0);
static STAT_DWM_MICROS: AtomicU64 = AtomicU64::new(0);

/// Aggregated `DwmUpdateThumbnailProperties` statistics since the previous call.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThumbnailUpdateStats {
    pub updates: u64,
    pub failures: u64,
    pub size_queries: u64,
    pub dwm_micros: u64,
}

/// Returns and resets the aggregated thumbnail IPC statistics.
pub fn take_thumbnail_update_stats() -> ThumbnailUpdateStats {
    ThumbnailUpdateStats {
        updates: STAT_UPDATES.swap(0, Ordering::Relaxed),
        failures: STAT_FAILURES.swap(0, Ordering::Relaxed),
        size_queries: STAT_SIZE_QUERIES.swap(0, Ordering::Relaxed),
        dwm_micros: STAT_DWM_MICROS.swap(0, Ordering::Relaxed),
    }
}

/// RAII handle for a live DWM window thumbnail bound to the overlay host `HWND`.
/// Automatically calls `DwmUnregisterThumbnail` on `Drop` to prevent DWM handle leaks.
pub struct DwmThumbnail {
    handle: isize,
    source_hwnd: HWND,
    raw_source_size: Option<(i32, i32)>,
    is_maximized: bool,
    active_crop: Cell<Option<RECT>>,
    has_applied_source_crop: Cell<bool>,
    last_applied: Cell<Option<(RECT, u8, bool, Option<RECT>)>>,
    warned_update_error: Cell<bool>,
}

impl DwmThumbnail {
    /// Registers a live DWM thumbnail from `source_hwnd` onto `destination_hwnd`.
    /// Returns `None` (logging a warning without panicking) if registration fails due to
    /// UIPI (elevated window) or a window closing mid-query.
    pub fn register(destination_hwnd: HWND, source_hwnd: HWND) -> Option<Self> {
        if destination_hwnd.is_invalid() || source_hwnd.is_invalid() {
            return None;
        }

        // SAFETY: Both HWNDs are non-null top-level window handles.
        let handle = match unsafe { DwmRegisterThumbnail(destination_hwnd, source_hwnd) } {
            Ok(h) if h != 0 => h,
            Ok(_) => {
                tracing::warn!(
                    ?source_hwnd,
                    "DwmRegisterThumbnail returned a null thumbnail handle"
                );
                return None;
            }
            Err(err) => {
                tracing::warn!(
                    ?source_hwnd,
                    error = %err,
                    "DwmRegisterThumbnail failed (possibly UIPI/elevated or closed window)"
                );
                return None;
            }
        };

        let raw_source_size = query_thumbnail_source_size(handle, source_hwnd);
        let is_maximized = !unsafe { IsIconic(source_hwnd) }.as_bool()
            && unsafe { IsZoomed(source_hwnd) }.as_bool();
        let active_crop = if is_maximized {
            query_maximized_content_crop(source_hwnd)
        } else {
            None
        };

        tracing::debug!(
            ?source_hwnd,
            ?raw_source_size,
            is_maximized,
            ?active_crop,
            "Registered DWM thumbnail"
        );

        Some(Self {
            handle,
            source_hwnd,
            raw_source_size,
            is_maximized,
            active_crop: Cell::new(active_crop),
            has_applied_source_crop: Cell::new(false),
            last_applied: Cell::new(None),
            warned_update_error: Cell::new(false),
        })
    }

    /// Returns the effective visible source dimensions of the thumbnail (using the cropped
    /// maximized content size when a maximized crop is active, or `DwmQueryThumbnailSourceSize`
    /// untouched for all non-maximized windows).
    pub fn source_size(&self) -> Option<(i32, i32)> {
        if let Some(crop) = self.active_crop.get() {
            let w = crop.right - crop.left;
            let h = crop.bottom - crop.top;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
        self.raw_source_size
    }

    /// Returns `true` when this maximized thumbnail's off-screen content crop starts at `(0, 0)`
    /// (e.g. Chromium/Chrome collapsing its non-client insets off-monitor), indicating that
    /// handoff should use a static freeze-frame while Viz commits its on-monitor D3D offset.
    pub fn needs_freeze_frame_handoff(&self) -> bool {
        self.is_maximized
            && self
                .active_crop
                .get()
                .is_some_and(|r| r.left == 0 && r.top == 0)
    }

    /// Re-evaluates the maximized window's `GetWindowRect`-relative content crop and re-applies
    /// `DwmUpdateThumbnailProperties` only if the crop rectangle actually changed (e.g. Chromium
    /// moving between `(0, 0, w, h)` off-monitor and `(bx, by, bx + w, by + h)` on-monitor).
    /// No-op for all non-maximized windows.
    pub fn revalidate_source(&self) {
        if !self.is_maximized {
            return;
        }
        let Some((rc_dest, opacity, visible, applied_crop)) = self.last_applied.get() else {
            return;
        };
        if !visible {
            return;
        }
        STAT_SIZE_QUERIES.fetch_add(1, Ordering::Relaxed);
        let next_crop = query_maximized_content_crop(self.source_hwnd);
        self.active_crop.set(next_crop);
        if next_crop != applied_crop {
            // `viewport_height_px = i32::MAX` keeps the previously visible rect visible.
            self.update_dest_rect(rc_dest, i32::MAX, opacity);
        }
    }

    /// Updates the live thumbnail's destination rectangle (fitting aspect ratio inside
    /// `slot_destination_px` in physical pixels), `opacity`, `fVisible` (auto-hiding when
    /// slid off-screen horizontally or scrolled outside `0..viewport_height_px`), and
    /// `fSourceClientAreaOnly = false`.
    pub fn update_in_slot(&self, slot_destination_px: RECT, viewport_height_px: i32, opacity: u8) {
        let rc_dest = fit_aspect_ratio_rect(slot_destination_px, self.source_size());
        self.update_dest_rect(rc_dest, viewport_height_px, opacity);
    }

    /// Updates the live thumbnail directly to `rc_dest` (in physical overlay client pixels),
    /// used during Stage-Manager Dual-Swap where `rc_dest` is interpolated directly toward
    /// the target window's actual screen rectangle.
    pub fn update_dest_rect(&self, rc_dest: RECT, viewport_height_px: i32, opacity: u8) {
        let visible = is_thumbnail_visible_in_viewport(rc_dest, viewport_height_px, opacity);
        // When hidden (`!visible`), normalize `rc_dest` and `opacity` in the cache key so
        // off-screen scrolled cards don't emit redundant DWM IPC calls every 144Hz frame.
        // The resolved `rcSource` is part of the key so a live source-size change is applied
        // even when the destination rect is unchanged.
        let active_crop = self.active_crop.get();
        let cache_state = if visible {
            (rc_dest, opacity, true, active_crop)
        } else {
            (RECT::default(), 0, false, None)
        };
        if self.last_applied.get() == Some(cache_state) {
            return;
        }

        let (send_rc_source, rc_source, next_has_crop) = resolve_dwm_source_rect(
            cache_state.3,
            self.has_applied_source_crop.get(),
            self.raw_source_size,
        );
        let mut dw_flags = DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_VISIBLE
            | DWM_TNP_SOURCECLIENTAREAONLY;
        if send_rc_source {
            dw_flags |= DWM_TNP_RECTSOURCE;
        }

        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: dw_flags,
            rcDestination: rc_dest,
            rcSource: rc_source,
            opacity,
            fVisible: visible.into(),
            fSourceClientAreaOnly: false.into(),
        };

        let started = Instant::now();
        // SAFETY: `self.handle` is a registered DWM thumbnail handle and `props` is valid on stack.
        let result = unsafe { DwmUpdateThumbnailProperties(self.handle, &props) };
        STAT_DWM_MICROS.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        STAT_UPDATES.fetch_add(1, Ordering::Relaxed);
        if let Err(err) = result {
            STAT_FAILURES.fetch_add(1, Ordering::Relaxed);
            if !self.warned_update_error.replace(true) {
                tracing::warn!(
                    ?self.source_hwnd,
                    error = %err,
                    "DwmUpdateThumbnailProperties failed; source window may have closed"
                );
            }
        } else {
            self.has_applied_source_crop.set(next_has_crop);
            self.last_applied.set(Some(cache_state));
        }
    }
}

impl Drop for DwmThumbnail {
    fn drop(&mut self) {
        if self.handle != 0 {
            // SAFETY: `self.handle` is owned exclusively by this `DwmThumbnail` instance.
            if let Err(err) = unsafe { DwmUnregisterThumbnail(self.handle) } {
                tracing::debug!(
                    ?self.source_hwnd,
                    error = %err,
                    "DwmUnregisterThumbnail returned an error on drop (source window may already be closed)"
                );
            }
        }
    }
}

/// Determines whether `DWM_TNP_RECTSOURCE` must be included in `DwmUpdateThumbnailProperties`,
/// the `rcSource` rect to pass, and the resulting `has_applied_source_crop` state.
///
/// In Win32 DWM, omitting `DWM_TNP_RECTSOURCE` preserves whatever `rcSource` was previously set
/// on the handle instead of resetting it to the full source. Therefore, when transitioning from a
/// cropped state (`has_applied_source_crop == true`) back to full source (`desired_crop == None`),
/// we must explicitly send `DWM_TNP_RECTSOURCE` with `(0, 0, src_w, src_h)`.
fn resolve_dwm_source_rect(
    desired_crop: Option<RECT>,
    has_applied_source_crop: bool,
    source_size: Option<(i32, i32)>,
) -> (bool, RECT, bool) {
    if let Some(rc_src) = desired_crop {
        (true, rc_src, true)
    } else if has_applied_source_crop {
        if let Some((src_w, src_h)) = source_size.filter(|&(w, h)| w > 0 && h > 0) {
            (
                true,
                RECT {
                    left: 0,
                    top: 0,
                    right: src_w,
                    bottom: src_h,
                },
                false,
            )
        } else {
            (false, RECT::default(), true)
        }
    } else {
        (false, RECT::default(), false)
    }
}

/// Computes the visible content crop `RECT` (in `GetWindowRect`-relative coordinates, which is
/// the coordinate space `DwmUpdateThumbnailProperties` uses whenever `DWM_TNP_RECTSOURCE` is set)
/// for a maximized, non-minimized window across both on-monitor and staged off-monitor states.
fn query_maximized_content_crop(source_hwnd: HWND) -> Option<RECT> {
    if unsafe { IsIconic(source_hwnd) }.as_bool() || !unsafe { IsZoomed(source_hwnd) }.as_bool() {
        return None;
    }
    let mut win = RECT::default();
    let mut ext = RECT::default();
    if unsafe { GetWindowRect(source_hwnd, &mut win) }.is_err()
        || unsafe {
            DwmGetWindowAttribute(
                source_hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut ext as *mut RECT).cast::<c_void>(),
                size_of::<RECT>() as u32,
            )
        }
        .is_err()
    {
        return None;
    }

    let style = unsafe { GetWindowLongPtrW(source_hwnd, GWL_STYLE) } as u32;
    let frame_border = if (style & WS_THICKFRAME.0) != 0 {
        let dpi = unsafe { GetDpiForWindow(source_hwnd) };
        let (bx, by) = query_maximized_frame_border_for_dpi(dpi);
        (bx > 0 || by > 0).then_some((bx, by))
    } else {
        None
    };

    let mut client_origin = POINT::default();
    let client_offset = unsafe { ClientToScreen(source_hwnd, &mut client_origin) }
        .as_bool()
        .then_some((client_origin.x - win.left, client_origin.y - win.top));

    compute_maximized_crop_from_geometry(win, ext, frame_border, client_offset)
}

fn query_maximized_frame_border_for_dpi(dpi: u32) -> (i32, i32) {
    if dpi == 0 {
        return (0, 0);
    }
    // SAFETY: Pure Win32 DPI-scaled metric queries matching `win32kfull`'s maximized frame overhang.
    let padded = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
    let bx = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) } + padded;
    let by = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) } + padded;
    (bx.max(0), by.max(0))
}

fn compute_maximized_crop_from_geometry(
    win: RECT,
    ext: RECT,
    frame_border: Option<(i32, i32)>,
    client_offset: Option<(i32, i32)>,
) -> Option<RECT> {
    let win_w = win.right - win.left;
    let win_h = win.bottom - win.top;
    let ext_w = ext.right - ext.left;
    let ext_h = ext.bottom - ext.top;
    if win_w <= 0 || win_h <= 0 || ext_w <= 0 || ext_h <= 0 {
        return None;
    }

    // Case 1: DWM reports an invisible resize-border overhang (`ext` smaller than `win`), e.g.
    // all on-monitor maximized windows, off-monitor Electron (Antigravity), and off-monitor
    // Windows 11 Mica apps (File Explorer `CabinetWClass`).
    // When off-monitor, `CabinetWClass` reports `ext.top == win.top` (`top_inset == 0`) because
    // DWM stops clipping its extended Mica titlebar to a monitor's top edge even though the
    // maximized top resize border (`== bottom_inset`) is still present in `win`.
    if win_w > ext_w || win_h > ext_h {
        let left = (ext.left - win.left).max(0);
        let right_inset = (win.right - ext.right).max(0);
        let bottom_inset = (win.bottom - ext.bottom).max(0);
        let top = (ext.top - win.top).max(0).max(bottom_inset);
        let right = (win_w - right_inset).min(win_w);
        let bottom = (win_h - bottom_inset).min(win_h);
        return (right > left && bottom > top).then_some(RECT {
            left,
            top,
            right,
            bottom,
        });
    }

    // Case 2: `ext == win` on a maximized `WS_THICKFRAME` window (e.g. Chrome / Chromium when
    // parked off-monitor where `MonitorFromWindow(MONITOR_DEFAULTTONULL)` is null). Chromium
    // collapses its non-client insets to `(0, 0, 0, 0)` so its `Intermediate D3D Window`
    // (`(win_w - 2*bx) x (win_h - 2*by)`) sits at `client_offset` (`(0, 0)`) inside `win`,
    // leaving `2*bx` / `2*by` unpainted background padding on the right and bottom edges.
    let (bx, by) = frame_border?;
    if bx <= 0 && by <= 0 {
        return None;
    }
    let visible_w = win_w - 2 * bx;
    let visible_h = win_h - 2 * by;
    if visible_w <= 0 || visible_h <= 0 {
        return None;
    }
    let (ox, oy) = client_offset.unwrap_or((0, 0));
    let left = ox.clamp(0, 2 * bx.max(0));
    let top = oy.clamp(0, 2 * by.max(0));
    let right = (left + visible_w).min(win_w);
    let bottom = (top + visible_h).min(win_h);
    (right > left && bottom > top).then_some(RECT {
        left,
        top,
        right,
        bottom,
    })
}

fn query_thumbnail_source_size(handle: isize, source_hwnd: HWND) -> Option<(i32, i32)> {
    // SAFETY: `handle` was just returned by `DwmRegisterThumbnail`.
    match unsafe { DwmQueryThumbnailSourceSize(handle) } {
        Ok(size) if size.cx > 0 && size.cy > 0 => Some((size.cx, size.cy)),
        Ok(size) => {
            tracing::warn!(
                ?source_hwnd,
                width = size.cx,
                height = size.cy,
                "DwmQueryThumbnailSourceSize returned non-positive dimensions; using slot bounds"
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                ?source_hwnd,
                error = %err,
                "DwmQueryThumbnailSourceSize failed; using slot bounds"
            );
            None
        }
    }
}

/// Computes an aspect-ratio-preserving `(width_dip, height_dip)` fitting inside
/// `(max_w_dip, max_h_dip)` from `DwmQueryThumbnailSourceSize`, falling back to
/// `(fallback_w_dip, fallback_h_dip)` when `source_size` is unavailable.
pub fn fit_aspect_ratio_size_dip(
    max_w_dip: f32,
    max_h_dip: f32,
    fallback_w_dip: f32,
    fallback_h_dip: f32,
    source_size: Option<(i32, i32)>,
) -> (f32, f32) {
    let max_w = max_w_dip.max(1.0);
    let max_h = max_h_dip.max(1.0);

    let Some((src_w, src_h)) = source_size else {
        return (
            fallback_w_dip.clamp(1.0, max_w),
            fallback_h_dip.clamp(1.0, max_h),
        );
    };
    if src_w <= 0 || src_h <= 0 {
        return (
            fallback_w_dip.clamp(1.0, max_w),
            fallback_h_dip.clamp(1.0, max_h),
        );
    }

    let scale = (max_w / (src_w as f32)).min(max_h / (src_h as f32));
    let w = ((src_w as f32) * scale).clamp(48.0_f32.min(max_w), max_w);
    let h = ((src_h as f32) * scale).clamp(36.0_f32.min(max_h), max_h);
    (w, h)
}

/// Computes an aspect-ratio-preserving `RECT` centered inside `slot` (in physical pixels).
/// Works smoothly even when `slot.left < 0` while sliding across the left screen edge.
pub fn fit_aspect_ratio_rect(slot: RECT, source_size: Option<(i32, i32)>) -> RECT {
    let slot_w = slot.right - slot.left;
    let slot_h = slot.bottom - slot.top;
    if slot_w <= 0 || slot_h <= 0 {
        return slot;
    }

    let Some((src_w, src_h)) = source_size else {
        return slot;
    };
    if src_w <= 0 || src_h <= 0 {
        return slot;
    }

    let scale_x = (slot_w as f32) / (src_w as f32);
    let scale_y = (slot_h as f32) / (src_h as f32);
    let scale = scale_x.min(scale_y);

    let fit_w = ((src_w as f32) * scale).round() as i32;
    let fit_h = ((src_h as f32) * scale).round() as i32;
    let fit_w = fit_w.clamp(1, slot_w);
    let fit_h = fit_h.clamp(1, slot_h);

    let left = slot.left + (slot_w - fit_w) / 2;
    let top = slot.top + (slot_h - fit_h) / 2;

    RECT {
        left,
        top,
        right: left + fit_w,
        bottom: top + fit_h,
    }
}

/// Returns `true` only if `rc_dest` has positive dimensions, `opacity > 0`, has not slid
/// completely past the left edge (`right > 0`), and intersects vertical viewport `0..viewport_h`.
pub const fn is_thumbnail_visible_in_viewport(
    rc_dest: RECT,
    viewport_height_px: i32,
    opacity: u8,
) -> bool {
    if opacity == 0 || viewport_height_px <= 0 {
        return false;
    }
    let has_area = rc_dest.right > rc_dest.left && rc_dest.bottom > rc_dest.top;
    let in_x = rc_dest.right > 0;
    let in_y = rc_dest.bottom > 0 && rc_dest.top < viewport_height_px;
    has_area && in_x && in_y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_wider_source_letterboxed_inside_slot() {
        let slot = RECT {
            left: 20,
            top: 40,
            right: 340,  // width 320
            bottom: 200, // height 160 (2:1)
        };
        // 4:1 ultrawide source -> should span full width 320, height 80, vertically centered
        let fitted = fit_aspect_ratio_rect(slot, Some((2400, 600)));
        assert_eq!(fitted.left, 20);
        assert_eq!(fitted.right, 340);
        assert_eq!(fitted.bottom - fitted.top, 80);
        assert_eq!(fitted.top, 80);
    }

    #[test]
    fn fits_taller_source_pillarboxed_inside_slot() {
        let slot = RECT {
            left: 10,
            top: 10,
            right: 310,  // width 300
            bottom: 110, // height 100
        };
        // 1:1 square source -> height constrained to 100, width 100, horizontally centered
        let fitted = fit_aspect_ratio_rect(slot, Some((900, 900)));
        assert_eq!(fitted.top, 10);
        assert_eq!(fitted.bottom, 110);
        assert_eq!(fitted.right - fitted.left, 100);
        assert_eq!(fitted.left, 110);
    }

    #[test]
    fn preserves_constant_dimensions_across_negative_x_slide_in() {
        let resting_slot = RECT {
            left: 24,
            top: 30,
            right: 344,  // width 320
            bottom: 110, // height 80
        };
        let sliding_slot = RECT {
            left: -180,
            top: 30,
            right: 140, // same width 320, crossing x = 0
            bottom: 110,
        };

        let fit_rest = fit_aspect_ratio_rect(resting_slot, Some((1920, 1080)));
        let fit_slide = fit_aspect_ratio_rect(sliding_slot, Some((1920, 1080)));

        assert_eq!(
            fit_rest.right - fit_rest.left,
            fit_slide.right - fit_slide.left
        );
        assert_eq!(
            fit_rest.bottom - fit_rest.top,
            fit_slide.bottom - fit_slide.top
        );
    }

    #[test]
    fn hides_thumbnails_outside_vertical_or_horizontal_viewport() {
        let visible_rect = RECT {
            left: 20,
            top: 50,
            right: 220,
            bottom: 160,
        };
        assert!(is_thumbnail_visible_in_viewport(visible_rect, 1080, 255));
        assert!(!is_thumbnail_visible_in_viewport(visible_rect, 1080, 0));

        // Scrolled completely above top edge (`bottom <= 0`)
        let above = RECT {
            left: 20,
            top: -120,
            right: 220,
            bottom: 0,
        };
        assert!(!is_thumbnail_visible_in_viewport(above, 1080, 255));

        // Scrolled completely below bottom edge (`top >= viewport_height`)
        let below = RECT {
            left: 20,
            top: 1080,
            right: 220,
            bottom: 1200,
        };
        assert!(!is_thumbnail_visible_in_viewport(below, 1080, 255));
    }

    #[test]
    fn resolves_and_explicitly_resets_dwm_rc_source() {
        let crop = RECT {
            left: 8,
            top: 8,
            right: 1928,
            bottom: 1088,
        };

        // Never cropped: omit DWM_TNP_RECTSOURCE.
        let (send, rc, has_crop) = resolve_dwm_source_rect(None, false, Some((1936, 1096)));
        assert!(!send);
        assert_eq!(rc, RECT::default());
        assert!(!has_crop);

        // Apply border crop: send DWM_TNP_RECTSOURCE with crop rect.
        let (send, rc, has_crop) = resolve_dwm_source_rect(Some(crop), false, Some((1936, 1096)));
        assert!(send);
        assert_eq!(rc, crop);
        assert!(has_crop);

        // Transition from cropped -> full source after unstage: MUST explicitly send
        // DWM_TNP_RECTSOURCE with full live source bounds so DWM clears the old crop.
        let (send, rc, has_crop) = resolve_dwm_source_rect(None, true, Some((1920, 1080)));
        assert!(send);
        assert_eq!(
            rc,
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        );
        assert!(!has_crop);

        // Subsequent full-source updates after reset: omit DWM_TNP_RECTSOURCE again.
        let (send, rc, has_crop) = resolve_dwm_source_rect(None, has_crop, Some((1920, 1080)));
        assert!(!send);
        assert_eq!(rc, RECT::default());
        assert!(!has_crop);
    }

    #[test]
    fn computes_exact_maximized_crop_for_explorer_chrome_and_antigravity() {
        let expected_onscreen = RECT {
            left: 8,
            top: 8,
            right: 1928,
            bottom: 1088,
        };

        // 1. On-screen maximized (all apps: Chrome, Explorer, Antigravity).
        let win_on = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        let ext_on = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(
            compute_maximized_crop_from_geometry(win_on, ext_on, Some((8, 8)), Some((8, 8))),
            Some(expected_onscreen)
        );

        // 2. Staged off-screen Antigravity (keeps all 4 extended-frame insets -> unchanged on handoff).
        let win_off = RECT {
            left: 2120,
            top: -8,
            right: 4056,
            bottom: 1088,
        };
        let ext_antigravity_off = RECT {
            left: 2128,
            top: 0,
            right: 4048,
            bottom: 1080,
        };
        assert_eq!(
            compute_maximized_crop_from_geometry(
                win_off,
                ext_antigravity_off,
                Some((8, 8)),
                Some((8, 8)),
            ),
            Some(expected_onscreen)
        );

        // 3. Staged off-screen File Explorer (`CabinetWClass` unclips `ext.top` to -8 while keeping
        //    8px left/right/bottom insets -> top must still be 8, not 0).
        let ext_explorer_off = RECT {
            left: 2128,
            top: -8,
            right: 4048,
            bottom: 1080,
        };
        assert_eq!(
            compute_maximized_crop_from_geometry(
                win_off,
                ext_explorer_off,
                Some((8, 8)),
                Some((8, 0)),
            ),
            Some(expected_onscreen)
        );

        // 4. Staged off-screen Chrome (`ext == win`, collapses client insets to `(0, 0)` with 16px
        //    dead padding on right & bottom -> `(0, 0, 1920, 1080)`).
        assert_eq!(
            compute_maximized_crop_from_geometry(win_off, win_off, Some((8, 8)), Some((0, 0))),
            Some(RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            })
        );

        // 5. Borderless popup without WS_THICKFRAME (`frame_border = None`, `ext == win`) -> None.
        assert_eq!(
            compute_maximized_crop_from_geometry(ext_on, ext_on, None, Some((0, 0))),
            None
        );
    }
}
