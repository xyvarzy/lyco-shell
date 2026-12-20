use std::cell::Cell;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize,
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};

/// RAII handle for a live DWM window thumbnail bound to the overlay host `HWND`.
/// Automatically calls `DwmUnregisterThumbnail` on `Drop` to prevent DWM handle leaks.
pub struct DwmThumbnail {
    handle: isize,
    source_hwnd: HWND,
    source_size: Option<(i32, i32)>,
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

        let source_size = query_thumbnail_source_size(handle, source_hwnd);

        Some(Self {
            handle,
            source_hwnd,
            source_size,
            warned_update_error: Cell::new(false),
        })
    }

    /// Updates the live thumbnail's destination rectangle (fitting aspect ratio inside
    /// `slot_destination_px` in physical pixels), `opacity`, and `fSourceClientAreaOnly = false`.
    pub fn update_in_slot(&self, slot_destination_px: RECT, opacity: u8) {
        let rc_dest = fit_aspect_ratio_rect(slot_destination_px, self.source_size);
        let has_area = rc_dest.right > rc_dest.left && rc_dest.bottom > rc_dest.top;
        // Hide once completely slid off the left edge (`right <= 0`) or fully transparent.
        let visible = opacity > 0 && has_area && rc_dest.right > 0;

        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: rc_dest,
            rcSource: RECT::default(),
            opacity,
            fVisible: visible.into(),
            fSourceClientAreaOnly: false.into(),
        };

        // SAFETY: `self.handle` is a registered DWM thumbnail handle and `props` is valid on stack.
        if let Err(err) = unsafe { DwmUpdateThumbnailProperties(self.handle, &props) } {
            if !self.warned_update_error.replace(true) {
                tracing::warn!(
                    ?self.source_hwnd,
                    error = %err,
                    "DwmUpdateThumbnailProperties failed; source window may have closed"
                );
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_wider_source_letterboxed_inside_slot() {
        let slot = RECT {
            left: 20,
            top: 40,
            right: 340, // width 320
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
            right: 310, // width 300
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
            right: 344, // width 320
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

        assert_eq!(fit_rest.right - fit_rest.left, fit_slide.right - fit_slide.left);
        assert_eq!(fit_rest.bottom - fit_rest.top, fit_slide.bottom - fit_slide.top);
    }
}
