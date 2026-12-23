use std::ffi::c_void;
use std::rc::Rc;

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::{FALSE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGISurface, IDXGISwapChain1,
};
use windows::core::w;

use crate::notch::config::{BatteryDisplayMode, NotchConfig};
use crate::notch::lyrics::LyricsStatus;
use crate::notch::providers::power::{
    COLOR_CHARGING_RGB, COLOR_CRITICAL_RED_RGB, COLOR_SAVER_AMBER_RGB,
};
use crate::notch::providers::{BatterySnapshot, DecodedBitmap};
use crate::notch::state::{
    ExpandedMediaLayout, HiddenBehavior, LyricsSplitLayout, MediaButton, NotchMode, NotchState,
    PillRect, TOP_STATUS_STRIP_HEIGHT_DIP, TOP_STATUS_STRIP_TOP_PAD_DIP, ease_out_cubic,
};
use crate::win32::gpu_context::SharedGpuContext;

/// Quarter-circle cubic Bezier kappa approximation (`4 * (sqrt(2) - 1) / 3`).
const BEZIER_KAPPA: f32 = 0.552_284_8;

/// OLED deep dark body color (`#0B0B0D`).
const BODY_R: f32 = 11.0 / 255.0;
const BODY_G: f32 = 11.0 / 255.0;
const BODY_B: f32 = 13.0 / 255.0;

/// Subtle rim border alpha (`rgba(255, 255, 255, 0.08)`).
const BORDER_ALPHA: f32 = 0.08;

/// Pure crisp white color for centered compact clock (`#FFFFFF`).
const CLOCK_R: f32 = 1.0;
const CLOCK_G: f32 = 1.0;
const CLOCK_B: f32 = 1.0;

struct CachedAlbumArt {
    bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
}

struct CachedTextFormats {
    dpi_scale_bits: u32,
    title: IDWriteTextFormat,
    artist: IDWriteTextFormat,
    clock: IDWriteTextFormat,
    compact_date: IDWriteTextFormat,
    compact_date_centered: IDWriteTextFormat,
    compact_date_small: IDWriteTextFormat,
    battery_compact: IDWriteTextFormat,
    battery_compact_centered: IDWriteTextFormat,
    status_clock: IDWriteTextFormat,
    status_date: IDWriteTextFormat,
    status_battery: IDWriteTextFormat,
    lyric_active: IDWriteTextFormat,
    lyric_dim: IDWriteTextFormat,
    lyric_single: IDWriteTextFormat,
    lyric_status: IDWriteTextFormat,
}

/// Isolated Direct2D / DirectWrite / DXGI / DirectComposition render stack dedicated to `lyco-notch`.
///
/// Field declaration order enforces safe RAII teardown before `gpu` is released.
pub struct NotchRenderer {
    cached_art: Option<CachedAlbumArt>,
    cached_art_revision: u64,
    text_formats: Option<CachedTextFormats>,
    dwrite_factory: IDWriteFactory,
    accent_brush: ID2D1SolidColorBrush,
    fill_brush: ID2D1SolidColorBrush,
    border_brush: ID2D1SolidColorBrush,
    _target_bitmap: ID2D1Bitmap1,
    d2d_ctx: ID2D1DeviceContext,
    _dcomp_visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    swap_chain: IDXGISwapChain1,
    gpu: Rc<SharedGpuContext>,
    width_px: u32,
    height_px: u32,
}

impl NotchRenderer {
    pub fn new(
        gpu: Rc<SharedGpuContext>,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
    ) -> Result<Self, String> {
        let safe_w = width_px.max(16);
        let safe_h = height_px.max(16);

        // SAFETY: Creates a shared DirectWrite factory for typography layout and ellipsis trimming.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("DWriteCreateFactory failed: {err}"))?;

        // SAFETY: Creates an isolated Direct2D device context from the shared ID2D1Device.
        let d2d_ctx: ID2D1DeviceContext = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .map_err(|err| format!("ID2D1Device::CreateDeviceContext failed: {err}"))?;

        // Render directly in physical pixels (96 DPI = 1:1 DIP-to-pixel) so rendering
        // matches Win32 `WM_NCHITTEST` and `WM_LBUTTONUP` physical coordinates without drift.
        unsafe { d2d_ctx.SetDpi(96.0, 96.0) };
        unsafe { d2d_ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

        let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: safe_w,
            Height: safe_h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: FALSE,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };

        // SAFETY: Creates a dedicated premultiplied-alpha composition swap chain for the notch.
        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("CreateSwapChainForComposition failed: {err}"))?;

        let surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
            .map_err(|err| format!("IDXGISwapChain1::GetBuffer(0) failed: {err}"))?;

        let bitmap_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };

        // SAFETY: Wraps backbuffer 0 as the isolated Direct2D render target bitmap.
        let target_bitmap: ID2D1Bitmap1 = unsafe {
            d2d_ctx.CreateBitmapFromDxgiSurface(&surface, Some(&bitmap_props))
        }
        .map_err(|err| format!("CreateBitmapFromDxgiSurface failed: {err}"))?;

        unsafe { d2d_ctx.SetTarget(&target_bitmap) };

        let fill_color = D2D1_COLOR_F {
            r: BODY_R,
            g: BODY_G,
            b: BODY_B,
            a: 1.0,
        };
        let border_color = D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: BORDER_ALPHA,
        };
        let white_color = D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };

        let fill_brush: ID2D1SolidColorBrush =
            unsafe { d2d_ctx.CreateSolidColorBrush(&fill_color, None) }
                .map_err(|err| format!("CreateSolidColorBrush (fill) failed: {err}"))?;
        let border_brush: ID2D1SolidColorBrush =
            unsafe { d2d_ctx.CreateSolidColorBrush(&border_color, None) }
                .map_err(|err| format!("CreateSolidColorBrush (border) failed: {err}"))?;
        let accent_brush: ID2D1SolidColorBrush =
            unsafe { d2d_ctx.CreateSolidColorBrush(&white_color, None) }
                .map_err(|err| format!("CreateSolidColorBrush (accent) failed: {err}"))?;

        // SAFETY: Binds an isolated DirectComposition target and root visual to `hwnd`.
        let dcomp_target: IDCompositionTarget =
            unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|err| format!("CreateTargetForHwnd failed: {err}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { gpu.dcomp_device.CreateVisual() }
            .map_err(|err| format!("IDCompositionDevice::CreateVisual failed: {err}"))?;

        unsafe { dcomp_visual.SetContent(&swap_chain) }
            .map_err(|err| format!("IDCompositionVisual::SetContent failed: {err}"))?;
        unsafe { dcomp_target.SetRoot(&dcomp_visual) }
            .map_err(|err| format!("IDCompositionTarget::SetRoot failed: {err}"))?;
        unsafe { gpu.dcomp_device.Commit() }
            .map_err(|err| format!("Initial IDCompositionDevice::Commit failed: {err}"))?;

        Ok(Self {
            cached_art: None,
            cached_art_revision: 0,
            text_formats: None,
            dwrite_factory,
            accent_brush,
            fill_brush,
            border_brush,
            _target_bitmap: target_bitmap,
            d2d_ctx,
            _dcomp_visual: dcomp_visual,
            _dcomp_target: dcomp_target,
            swap_chain,
            gpu,
            width_px: safe_w,
            height_px: safe_h,
        })
    }

    pub fn canvas_size_px(&self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    pub fn render(
        &mut self,
        state: &NotchState,
        cfg: &NotchConfig,
        dpi_scale: f32,
    ) -> Result<(), String> {
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };

        self.sync_album_art_cache(state);
        self.ensure_text_formats(scale);

        let opacity = state.opacity.value.clamp(0.0, 1.0);
        let pill = state.current_pill_rect(self.width_px as f32, scale);

        // SAFETY: Single-threaded D2D1 draw pass on the isolated device context.
        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }

        if !state.faulted && opacity > 0.001 && pill.width() > 2.0 && pill.height() > 1.0 {
            // Smooth cross-fade factor (`0.0` = full notch body, `1.0` = slim peek handle).
            // When retracting completely/invisibly, fade the body cleanly toward center without
            // flashing into a bright peek bar unless already shrunk below body height.
            let raw_peek_t = ((14.0 * scale - pill.height()) / (10.0 * scale)).clamp(0.0, 1.0);
            let peek_t = if state.hidden_behavior == HiddenBehavior::PeekBar {
                raw_peek_t
            } else if pill.height() <= 5.0 * scale {
                1.0
            } else {
                0.0
            };
            let body_opacity = opacity * (1.0 - peek_t);

            if body_opacity > 0.002 && pill.height() > 4.0 * scale {
                unsafe {
                    self.fill_brush.SetColor(&D2D1_COLOR_F {
                        r: BODY_R,
                        g: BODY_G,
                        b: BODY_B,
                        a: body_opacity,
                    });
                    self.border_brush.SetColor(&D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: BORDER_ALPHA * body_opacity,
                    });
                }

                let stroke_px = (1.0 * scale).max(1.0);
                let bottom_r_px = state.corner_radius.value.max(2.0) * scale;
                if cfg.floating_pill && !state.is_maximized_topbar {
                    // Detached Dynamic Island-style 4-corner rounded pill (`height * 0.5` in Compact,
                    // smoothly animating to `~23 * dpi_scale` when expanded).
                    let pill_r = bottom_r_px
                        .min(pill.height() * 0.5)
                        .min(pill.width() * 0.5);
                    let rounded = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(pill),
                        radiusX: pill_r,
                        radiusY: pill_r,
                    };
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&rounded, &self.fill_brush);
                    }

                    if let Ok(clip_geo) =
                        unsafe { self.gpu.d2d_factory.CreateRoundedRectangleGeometry(&rounded) }
                    {
                        let layer_params = D2D1_LAYER_PARAMETERS1 {
                            contentBounds: to_d2d_rect(pill),
                            geometricMask: std::mem::ManuallyDrop::new(Some(clip_geo.into())),
                            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.0,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                        };
                        unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
                        self.draw_media_contents(state, cfg, pill, scale, body_opacity);
                        unsafe { self.d2d_ctx.PopLayer() };
                        let mut mask_drop = layer_params.geometricMask;
                        unsafe { std::mem::ManuallyDrop::drop(&mut mask_drop) };
                    } else {
                        self.draw_media_contents(state, cfg, pill, scale, body_opacity);
                    }

                    let half_stroke = stroke_px * 0.5;
                    let border_r = (pill_r - half_stroke).max(1.0);
                    let border_rounded = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill.left + half_stroke,
                            top: pill.top + half_stroke,
                            right: (pill.right - half_stroke).max(pill.left + half_stroke),
                            bottom: (pill.bottom - half_stroke).max(pill.top + half_stroke),
                        },
                        radiusX: border_r,
                        radiusY: border_r,
                    };
                    unsafe {
                        self.d2d_ctx.DrawRoundedRectangle(
                            &border_rounded,
                            &self.border_brush,
                            stroke_px,
                            None,
                        );
                    }
                } else if let Ok((fill_geo, border_geo)) =
                    self.build_notch_geometries(pill, scale, bottom_r_px, stroke_px)
                {
                    unsafe {
                        self.d2d_ctx.FillGeometry(&fill_geo, &self.fill_brush, None);
                    }

                    // Clip inner media contents cleanly to the animated notch silhouette.
                    let layer_params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: D2D_RECT_F {
                            left: pill.left,
                            top: pill.top,
                            right: pill.right,
                            bottom: pill.bottom,
                        },
                        geometricMask: std::mem::ManuallyDrop::new(Some(fill_geo.clone().into())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
                    self.draw_media_contents(state, cfg, pill, scale, body_opacity);
                    unsafe { self.d2d_ctx.PopLayer() };
                    // Drop ManuallyDrop COM reference inside layer_params cleanly.
                    let mut mask_drop = layer_params.geometricMask;
                    unsafe { std::mem::ManuallyDrop::drop(&mut mask_drop) };

                    unsafe {
                        self.d2d_ctx.DrawGeometry(
                            &border_geo,
                            &self.border_brush,
                            stroke_px,
                            None,
                        );
                    }
                } else {
                    let bottom_r = (16.0 * scale)
                        .min(pill.height() * 0.5)
                        .min(pill.width() * 0.45);
                    let rounded = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill.left,
                            top: pill.top - bottom_r,
                            right: pill.right,
                            bottom: pill.bottom,
                        },
                        radiusX: bottom_r,
                        radiusY: bottom_r,
                    };
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&rounded, &self.fill_brush);
                    }
                    self.draw_media_contents(state, cfg, pill, scale, body_opacity);
                    unsafe {
                        self.d2d_ctx.DrawRoundedRectangle(
                            &rounded,
                            &self.border_brush,
                            stroke_px,
                            None,
                        );
                    }
                }
            }

            if peek_t > 0.01 {
                self.draw_peek_handle(pill, scale, opacity * peek_t);
            }
        }

        unsafe { self.d2d_ctx.EndDraw(None, None) }
            .map_err(|err| format!("ID2D1DeviceContext::EndDraw failed: {err}"))?;

        let hr = unsafe { self.swap_chain.Present(1, DXGI_PRESENT(0)) };
        if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
            return Err(format!("DXGI device lost during Present: {hr:?}"));
        }
        if hr.is_err() {
            return Err(format!("IDXGISwapChain1::Present failed: {hr:?}"));
        }

        unsafe { self.gpu.dcomp_device.Commit() }
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))?;

        Ok(())
    }

    fn sync_album_art_cache(&mut self, state: &NotchState) {
        if self.cached_art_revision == state.media_art_revision {
            return;
        }
        self.cached_art_revision = state.media_art_revision;

        if !state.media.has_session {
            self.cached_art = None;
            return;
        }

        match state.media.thumbnail {
            Some(ref bmp) => {
                self.cached_art = self.upload_decoded_bitmap(bmp);
            }
            None => {
                self.cached_art = None;
            }
        }
    }

    fn upload_decoded_bitmap(&self, bmp: &DecodedBitmap) -> Option<CachedAlbumArt> {
        if bmp.width == 0 || bmp.height == 0 {
            return None;
        }
        let pitch = bmp.width.checked_mul(4)?;
        let expected_len = (pitch as usize).checked_mul(bmp.height as usize)?;
        if bmp.data.len() < expected_len {
            return None;
        }

        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };

        let bitmap = unsafe {
            self.d2d_ctx.CreateBitmap(
                D2D_SIZE_U {
                    width: bmp.width,
                    height: bmp.height,
                },
                Some(bmp.data.as_ptr() as *const c_void),
                pitch,
                &props,
            )
        }
        .ok()?;

        Some(CachedAlbumArt {
            bitmap,
            width: bmp.width,
            height: bmp.height,
        })
    }

    fn ensure_text_formats(&mut self, dpi_scale: f32) {
        let bits = dpi_scale.to_bits();
        if let Some(ref cached) = self.text_formats {
            if cached.dpi_scale_bits == bits {
                return;
            }
        }

        let title_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            15.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        let artist_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let clock_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            15.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            true,
        );
        let compact_date_opt = create_aligned_text_format(
            &self.dwrite_factory,
            11.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let compact_date_centered_opt = create_aligned_text_format(
            &self.dwrite_factory,
            11.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let compact_date_small_opt = create_aligned_text_format(
            &self.dwrite_factory,
            10.8 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let battery_compact_opt = create_aligned_text_format(
            &self.dwrite_factory,
            11.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let battery_compact_centered_opt = create_aligned_text_format(
            &self.dwrite_factory,
            11.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let status_clock_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.8 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        let status_date_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            true,
        );
        let status_battery_opt = create_aligned_text_format(
            &self.dwrite_factory,
            12.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let lyric_active_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            16.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            false,
        );
        let lyric_dim_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let lyric_single_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            13.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            true,
        );
        let lyric_status_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            true,
        );

        if let (
            Some(title),
            Some(artist),
            Some(clock),
            Some(compact_date),
            Some(compact_date_centered),
            Some(compact_date_small),
            Some(battery_compact),
            Some(battery_compact_centered),
            Some(status_clock),
            Some(status_date),
            Some(status_battery),
            Some(lyric_active),
            Some(lyric_dim),
            Some(lyric_single),
            Some(lyric_status),
        ) = (
            title_opt,
            artist_opt,
            clock_opt,
            compact_date_opt,
            compact_date_centered_opt,
            compact_date_small_opt,
            battery_compact_opt,
            battery_compact_centered_opt,
            status_clock_opt,
            status_date_opt,
            status_battery_opt,
            lyric_active_opt,
            lyric_dim_opt,
            lyric_single_opt,
            lyric_status_opt,
        ) {
            self.text_formats = Some(CachedTextFormats {
                dpi_scale_bits: bits,
                title,
                artist,
                clock,
                compact_date,
                compact_date_centered,
                compact_date_small,
                battery_compact,
                battery_compact_centered,
                status_clock,
                status_date,
                status_battery,
                lyric_active,
                lyric_dim,
                lyric_single,
                lyric_status,
            });
        }
    }

    fn draw_peek_handle(&self, pill: PillRect, scale: f32, alpha: f32) {
        let bar_h = safe_clamp_f32(pill.height(), 2.5 * scale, 4.5 * scale);
        let top_y = (1.0 * scale).min((pill.height() - bar_h).max(0.0));
        let radius = bar_h * 0.5;

        // Subtle dark halo behind the slim line so it stays legible over bright fullscreen scenes.
        let backing = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: pill.left - 1.0 * scale,
                top: (top_y - 0.5 * scale).max(0.0),
                right: pill.right + 1.0 * scale,
                bottom: top_y + bar_h + 0.5 * scale,
            },
            radiusX: radius + 0.5 * scale,
            radiusY: radius + 0.5 * scale,
        };
        self.set_accent(0.0, 0.0, 0.0, (0.45 * alpha).clamp(0.0, 1.0));
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&backing, &self.accent_brush);
        }

        let handle = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: pill.left,
                top: top_y,
                right: pill.right,
                bottom: top_y + bar_h,
            },
            radiusX: radius,
            radiusY: radius,
        };
        self.set_accent(0.94, 0.96, 1.0, alpha.clamp(0.0, 1.0));
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&handle, &self.accent_brush);
        }
    }

    fn draw_media_contents(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        opacity: f32,
    ) {
        let compact_h = cfg.compact_height * scale;
        let expanded_h = cfg.expanded_height * scale;
        let denom = (expanded_h - compact_h).max(1.0);
        let expand_t = ((pill.height() - compact_h) / denom).clamp(0.0, 1.0);
        let compact_vis = ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
            .clamp(0.0, 1.0);
        let is_expanding = matches!(
            state.mode,
            NotchMode::MediaExpanded | NotchMode::LyricsSplit | NotchMode::Spotlight
        );

        // Staged content opacity:
        // - Expanding: compact fades out over `0.0..0.35`, expanded holds off until `0.38` then smoothsteps in.
        // - Collapsing: expanded fades out quickly (`1.0..0.55`) so text never looks squished during shrink.
        let compact_fade = if is_expanding {
            (1.0 - (expand_t / 0.35)).clamp(0.0, 1.0)
        } else {
            (1.0 - (expand_t / 0.42)).clamp(0.0, 1.0)
        };
        if compact_fade > 0.01 {
            let compact_alpha = opacity * compact_vis * smoothstep(compact_fade);
            if compact_alpha > 0.01 {
                let show_single = state.mode == NotchMode::LyricsSingle
                    || (state.lyrics_enabled
                        && state.lyrics_pinned_single
                        && state.media.has_session
                        && pill.width() > (cfg.compact_width + 24.0) * scale);
                if show_single {
                    self.draw_lyrics_single(state, pill, scale, compact_alpha);
                } else {
                    self.draw_compact_contents(state, cfg, pill, scale, compact_alpha);
                }
            }
        }

        let expanded_fade = if is_expanding {
            ((expand_t - 0.38) / 0.62).clamp(0.0, 1.0)
        } else {
            ((expand_t - 0.55) / 0.45).clamp(0.0, 1.0)
        };
        if expanded_fade > 0.01 {
            let expanded_alpha = opacity * smoothstep(expanded_fade);
            if expanded_alpha > 0.01 {
                let show_split = state.mode == NotchMode::LyricsSplit
                    || (state.lyrics_enabled
                        && pill.width() > (cfg.expanded_width + 40.0) * scale);
                if show_split {
                    self.draw_lyrics_split(state, cfg, pill, scale, expanded_alpha);
                } else {
                    self.draw_expanded_media(state, cfg, pill, scale, expanded_alpha);
                }
            }
        }
    }

    fn draw_compact_spectrum_bars(
        &self,
        state: &NotchState,
        pill: PillRect,
        pad_x: f32,
        scale: f32,
        alpha: f32,
    ) {
        let bar_w = (2.2 * scale).max(1.5);
        let bar_gap = 2.0 * scale;
        let total_w = bar_w * 4.0 + bar_gap * 3.0;
        let start_x = pill.right - pad_x - total_w;
        const BAR_OFFSETS: [f32; 4] = [0.0, 1.35, 2.70, 4.15];
        const BAR_FREQ_MUL: [f32; 4] = [1.0, 1.25, 0.90, 1.15];

        let heights_dip: [f32; 4] = if state.media.is_playing {
            let mut out = [4.0; 4];
            for idx in 0..4 {
                let wave = 0.5
                    + 0.5 * (state.spectrum_phase * BAR_FREQ_MUL[idx] + BAR_OFFSETS[idx]).sin();
                out[idx] = 4.5 + wave * 11.5;
            }
            out
        } else {
            [4.0, 4.0, 4.0, 4.0]
        };
        let bar_alpha = if state.media.is_playing {
            0.88 * alpha
        } else {
            0.35 * alpha
        };

        let [ar, ag, ab] = state.spectrum_accent_rgb;
        self.set_accent(ar, ag, ab, bar_alpha);
        let mid_y = pill.top + pill.height() * 0.5;

        for (idx, &h_dip) in heights_dip.iter().enumerate() {
            let bh = (h_dip * scale).min(pill.height() - 8.0 * scale).max(2.0);
            let bx = start_x + (idx as f32) * (bar_w + bar_gap);
            let bar_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx,
                    top: mid_y - bh * 0.5,
                    right: bx + bar_w,
                    bottom: mid_y + bh * 0.5,
                },
                radiusX: bar_w * 0.5,
                radiusY: bar_w * 0.5,
            };
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&bar_rounded, &self.accent_brush);
            }
        }
    }

    fn draw_compact_spectrum_6_bars_at(
        &self,
        state: &NotchState,
        pill: PillRect,
        start_x: f32,
        bar_w: f32,
        bar_gap: f32,
        scale: f32,
        alpha: f32,
    ) {
        const BAR_OFFSETS: [f32; 6] = [0.0, 1.05, 2.15, 3.25, 4.35, 5.40];
        const BAR_FREQ_MUL: [f32; 6] = [0.95, 1.25, 1.05, 1.35, 0.90, 1.15];

        let heights_dip: [f32; 6] = if state.media.is_playing {
            let mut out = [2.6; 6];
            for idx in 0..6 {
                let wave = 0.5
                    + 0.5 * (state.spectrum_phase * BAR_FREQ_MUL[idx] + BAR_OFFSETS[idx]).sin();
                out[idx] = 3.2 + wave * 12.8;
            }
            out
        } else {
            // 6 clean horizontal dots vertically centered at `center_y` when paused/idle.
            [2.4; 6]
        };
        let bar_alpha = if state.media.is_playing {
            0.90 * alpha
        } else {
            0.40 * alpha
        };

        let [ar, ag, ab] = state.spectrum_accent_rgb;
        self.set_accent(ar, ag, ab, bar_alpha);

        let mid_y = pill.top + pill.height() * 0.5;

        for (idx, &h_dip) in heights_dip.iter().enumerate() {
            let bh = (h_dip * scale)
                .min(pill.height() - 8.0 * scale)
                .max(bar_w);
            let bx = start_x + (idx as f32) * (bar_w + bar_gap);
            let bar_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx,
                    top: mid_y - bh * 0.5,
                    right: bx + bar_w,
                    bottom: mid_y + bh * 0.5,
                },
                radiusX: bar_w * 0.5,
                radiusY: bar_w * 0.5,
            };
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&bar_rounded, &self.accent_brush);
            }
        }
    }

    fn draw_compact_contents(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let center_x = pill.left + pill.width() * 0.5;
        let cy = pill.top + pill.height() * 0.5;

        // Clock optical bounds (`15.0 * dpi_scale` Bold `"HH:MM"` is ~40 DIP wide).
        let clock_half_w = 20.0 * scale;
        let clock_left = center_x - clock_half_w;
        let clock_right = center_x + clock_half_w;

        let bat_mode = cfg.battery_display;
        let inner_gap = 12.0 * scale;
        let is_single_right_element =
            matches!(bat_mode, BatteryDisplayMode::Icon | BatteryDisplayMode::Percent);
        // Shared midpoint anchors for `Icon` and `Percent` so outer margin == inner gap
        // and both modes sit at the exact same right-zone center in idle and media states.
        let left_zone_cx = (pill.left + clock_left) * 0.5;
        let right_zone_cx = (clock_right + pill.right) * 0.5;

        // 1. Left zone: 6-bar spectrum (active media) OR short date (idle).
        if state.media.has_session {
            let (bar_w, bar_gap) = compact_spectrum_6_metrics(bat_mode, scale);
            let spec_w = bar_w * 6.0 + bar_gap * 5.0;
            let spec_start_x = if is_single_right_element {
                (left_zone_cx - spec_w * 0.5).max(pill.left + 10.0 * scale)
            } else {
                (clock_left - inner_gap - spec_w).max(pill.left + 10.0 * scale)
            };
            self.draw_compact_spectrum_6_bars_at(
                state,
                pill,
                spec_start_x,
                bar_w,
                bar_gap,
                scale,
                alpha,
            );
        } else if state.battery.present {
            let short_date = state.compact_date_text(cfg.compact_date_format);
            let (date_left, date_right) = if is_single_right_element {
                (pill.left + 6.0 * scale, (clock_left - 4.0 * scale).max(pill.left + 6.0 * scale))
            } else {
                let r = clock_left - inner_gap;
                ((pill.left + 8.0 * scale).min(r), r)
            };
            if !short_date.is_empty() && date_right - date_left >= 16.0 * scale {
                if let Some(ref tf) = self.text_formats {
                    let date_rect = D2D_RECT_F {
                        left: date_left,
                        top: pill.top,
                        right: date_right,
                        bottom: pill.bottom,
                    };
                    let date_utf16: Vec<u16> = short_date.encode_utf16().collect();
                    let date_fmt = match bat_mode {
                        BatteryDisplayMode::Icon => &tf.compact_date_small,
                        BatteryDisplayMode::Percent => &tf.compact_date_centered,
                        BatteryDisplayMode::IconAndPercent => &tf.compact_date,
                    };
                    let date_alpha = if bat_mode == BatteryDisplayMode::Icon {
                        0.72 * alpha
                    } else {
                        0.80 * alpha
                    };
                    self.set_accent(1.0, 1.0, 1.0, date_alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &date_utf16,
                            date_fmt,
                            &date_rect,
                            &self.accent_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }

        // 2. Right zone: vertical battery anchored identically in BOTH idle and active media modes.
        //    - `Icon` & `Percent`: centered at `right_zone_cx = (clock_right + pill.right) * 0.5`.
        //    - `IconAndPercent`: anchored at `clock_right + inner_gap`.
        if state.battery.present {
            let bat_group_w = battery_indicator_width_px(state.battery, bat_mode, scale, true);
            let min_bat_x = clock_right + 6.0 * scale;
            let max_bat_x = (pill.right - 10.0 * scale - bat_group_w).max(min_bat_x);
            let bat_x = if is_single_right_element {
                safe_clamp_f32(right_zone_cx - bat_group_w * 0.5, min_bat_x, max_bat_x)
            } else {
                (clock_right + inner_gap).min(max_bat_x)
            };
            if pill.right - bat_x >= 8.0 * scale {
                self.draw_battery_indicator(
                    state.battery,
                    bat_mode,
                    bat_x,
                    cy,
                    scale,
                    alpha,
                    0.82 * alpha,
                    true,
                );
            }
        }

        // 3. Center zone: bold 24-hour clock strictly centered at `center_x`.
        if !state.clock_text.is_empty() {
            if let Some(ref tf) = self.text_formats {
                let sym_half = (clock_half_w + 4.0 * scale)
                    .min(pill.width() * 0.5 - 8.0 * scale)
                    .max(18.0 * scale);
                let sym_clock_rect = D2D_RECT_F {
                    left: center_x - sym_half,
                    top: pill.top,
                    right: center_x + sym_half,
                    bottom: pill.bottom,
                };
                let clock_utf16: Vec<u16> = state.clock_text.encode_utf16().collect();
                self.set_accent(CLOCK_R, CLOCK_G, CLOCK_B, alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &clock_utf16,
                        &tf.clock,
                        &sym_clock_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }

    fn draw_lyrics_single(&self, state: &NotchState, pill: PillRect, scale: f32, alpha: f32) {
        let pad_x = 10.0 * scale;

        if state.media.has_session {
            let art_size = safe_clamp_f32(pill.height() - 14.0 * scale, 14.0 * scale, 20.0 * scale);
            let art_left = pill.left + pad_x;
            let art_top = pill.top + (pill.height() - art_size) * 0.5;
            let art_rect = PillRect {
                left: art_left,
                top: art_top,
                right: art_left + art_size,
                bottom: art_top + art_size,
            };

            self.draw_album_art_box(art_rect, 5.0 * scale, scale, alpha);
            self.draw_compact_spectrum_bars(state, pill, pad_x, scale, alpha);
        }

        if let Some(ref tf) = self.text_formats {
            let side_inset = 38.0 * scale;
            if pill.width() > side_inset * 2.0 + 24.0 * scale {
                let text_rect = D2D_RECT_F {
                    left: pill.left + side_inset,
                    top: pill.top,
                    right: pill.right - side_inset,
                    bottom: pill.bottom,
                };

                let (text, text_alpha, is_ready_line) = match state.lyrics_status {
                    LyricsStatus::Loading => ("Searching...", 0.50 * alpha, false),
                    LyricsStatus::OfflineUnavailable
                    | LyricsStatus::NotFound
                    | LyricsStatus::Idle => ("Not Available", 0.45 * alpha, false),
                    LyricsStatus::Ready(ref lines) => {
                        if let Some(line) =
                            state.lyrics_active_line.and_then(|idx| lines.get(idx))
                        {
                            (line.text.as_str(), 0.98 * alpha, true)
                        } else if let Some(first) = lines.first() {
                            (first.text.as_str(), 0.48 * alpha, false)
                        } else {
                            ("Not Available", 0.45 * alpha, false)
                        }
                    }
                };

                let text_opts =
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

                unsafe {
                    self.d2d_ctx
                        .PushAxisAlignedClip(&text_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }

                if is_ready_line && state.lyric_anim_progress < 0.999 {
                    let eased = ease_out_cubic(state.lyric_anim_progress);
                    if !state.prev_lyric_text.is_empty() {
                        let prev_alpha = text_alpha * (1.0 - eased);
                        if prev_alpha > 0.005 {
                            let prev_utf16: Vec<u16> = state.prev_lyric_text.encode_utf16().collect();
                            self.set_accent(1.0, 1.0, 1.0, prev_alpha);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &prev_utf16,
                                    &tf.lyric_single,
                                    &text_rect,
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }
                    }

                    let curr_alpha = text_alpha * eased;
                    if curr_alpha > 0.005 {
                        let utf16: Vec<u16> = text.encode_utf16().collect();
                        self.set_accent(1.0, 1.0, 1.0, curr_alpha);
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &utf16,
                                &tf.lyric_single,
                                &text_rect,
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                } else {
                    let utf16: Vec<u16> = text.encode_utf16().collect();
                    self.set_accent(1.0, 1.0, 1.0, text_alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &utf16,
                            &tf.lyric_single,
                            &text_rect,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                unsafe {
                    self.d2d_ctx.PopAxisAlignedClip();
                }
            }
        }
    }

    fn draw_top_status_strip(
        &self,
        state: &NotchState,
        _cfg: &NotchConfig,
        pill: PillRect,
        pad_x_dip: f32,
        scale: f32,
        alpha: f32,
    ) {
        let strip_top = pill.top + TOP_STATUS_STRIP_TOP_PAD_DIP * scale;
        let strip_bottom = strip_top + TOP_STATUS_STRIP_HEIGHT_DIP * scale;
        let strip_cy = (strip_top + strip_bottom) * 0.5;
        let pad_x = pad_x_dip * scale;
        let center_x = pill.left + pill.width() * 0.5;

        // Expanded modes (`MediaExpanded` & `LyricsSplit`) ALWAYS show `Icon + Percent`
        // regardless of `config.battery_display` (which only governs `Compact`).
        let bat_x = if state.battery.present {
            let bat_mode = BatteryDisplayMode::IconAndPercent;
            let group_w = battery_indicator_width_px(state.battery, bat_mode, scale, false);
            let x = (pill.right - pad_x - group_w).max(pill.left + pad_x + 56.0 * scale);
            self.draw_battery_indicator(
                state.battery,
                bat_mode,
                x,
                strip_cy,
                scale,
                alpha,
                0.85 * alpha,
                false,
            );
            Some(x)
        } else {
            None
        };

        if let Some(ref tf) = self.text_formats {
            // Left: clock (`HH:MM`)
            if !state.clock_text.is_empty() {
                let clock_rect = D2D_RECT_F {
                    left: pill.left + pad_x,
                    top: strip_top,
                    right: (pill.left + pad_x + 54.0 * scale).min(pill.right - pad_x),
                    bottom: strip_bottom,
                };
                let clock_utf16: Vec<u16> = state.clock_text.encode_utf16().collect();
                self.set_accent(1.0, 1.0, 1.0, 0.90 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &clock_utf16,
                        &tf.status_clock,
                        &clock_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Center: formatted date (`WEDNESDAY, 23 Dec 2026`) strictly centered at `center_x`
            if !state.date_text.is_empty() {
                let left_bound = pill.left + pad_x + 48.0 * scale;
                let right_bound = match bat_x {
                    Some(bx) => bx - 8.0 * scale,
                    None => pill.right - pad_x - 48.0 * scale,
                };
                let half_avail = (center_x - left_bound).min(right_bound - center_x);
                if half_avail > 28.0 * scale {
                    let date_rect = D2D_RECT_F {
                        left: center_x - half_avail,
                        top: strip_top,
                        right: center_x + half_avail,
                        bottom: strip_bottom,
                    };
                    let date_utf16: Vec<u16> = state.date_text.encode_utf16().collect();
                    self.set_accent(1.0, 1.0, 1.0, 0.80 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &date_utf16,
                            &tf.status_date,
                            &date_rect,
                            &self.accent_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }
    }

    fn draw_battery_indicator(
        &self,
        bat: BatterySnapshot,
        mode: BatteryDisplayMode,
        x: f32,
        cy: f32,
        scale: f32,
        alpha: f32,
        text_alpha: f32,
        compact_size: bool,
    ) {
        if !bat.present {
            return;
        }

        let show_icon = matches!(
            mode,
            BatteryDisplayMode::Icon | BatteryDisplayMode::IconAndPercent
        );
        let show_percent = matches!(
            mode,
            BatteryDisplayMode::IconAndPercent | BatteryDisplayMode::Percent
        );

        let mut cursor_x = x;

        if show_icon {
            let show_saver_badge = !bat.is_charging && bat.is_saver;
            let body_w = if compact_size {
                9.5 * scale
            } else {
                9.0 * scale
            };
            let body_h = if compact_size {
                15.0 * scale
            } else {
                14.0 * scale
            };
            let nub_w = if compact_size {
                4.5 * scale
            } else {
                4.2 * scale
            };
            let nub_h = if compact_size {
                1.8 * scale
            } else {
                1.6 * scale
            };
            let nub_gap = 0.7 * scale;
            let total_h = nub_h + nub_gap + body_h;
            let top_y = cy - total_h * 0.5;
            let body_top = top_y + nub_h + nub_gap;

            let stroke = (1.1 * scale).max(1.0);
            let corner_r = (2.4 * scale).min(body_w * 0.32);

            let body_rect = D2D_RECT_F {
                left: cursor_x,
                top: body_top,
                right: cursor_x + body_w,
                bottom: body_top + body_h,
            };
            let capsule = D2D1_ROUNDED_RECT {
                rect: body_rect,
                radiusX: corner_r,
                radiusY: corner_r,
            };

            // Inner fill bar grows from bottom to top proportional to `percent / 100.0` (min `2px`).
            let inset = (1.6 * scale).max(1.3);
            let max_fill_h = (body_h - inset * 2.0).max(2.0);
            let fill_h =
                safe_clamp_f32(max_fill_h * (bat.percent as f32 / 100.0), 2.0, max_fill_h);
            let fill_r = (corner_r - inset * 0.5).max(0.8);
            let fill_rect = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: body_rect.left + inset,
                    top: body_rect.bottom - inset - fill_h,
                    right: body_rect.right - inset,
                    bottom: body_rect.bottom - inset,
                },
                radiusX: fill_r,
                radiusY: fill_r,
            };

            let [fr, fg, fb] = bat.fill_rgb();
            self.set_accent(fr, fg, fb, 0.95 * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&fill_rect, &self.accent_brush);
            }

            // Capsule border & top positive terminal nub: amber when Battery Saver is active.
            if show_saver_badge {
                let [sr, sg, sb] = COLOR_SAVER_AMBER_RGB;
                self.set_accent(sr, sg, sb, 0.95 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.62 * alpha);
            }
            unsafe {
                self.d2d_ctx
                    .DrawRoundedRectangle(&capsule, &self.accent_brush, stroke, None);
            }

            let body_cx = body_rect.left + body_w * 0.5;
            let nub = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: body_cx - nub_w * 0.5,
                    top: top_y,
                    right: body_cx + nub_w * 0.5,
                    bottom: top_y + nub_h,
                },
                radiusX: nub_h * 0.5,
                radiusY: nub_h * 0.5,
            };
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&nub, &self.accent_brush);
            }

            // Small vertical white lightning bolt centered inside the capsule when charging.
            if bat.is_charging {
                let body_cy = body_rect.top + body_h * 0.5;
                let bolt_h = body_h * 0.56;
                let bolt_w = body_w * 0.28;
                let bolt_stroke = (1.25 * scale).max(1.0);
                self.set_accent(1.0, 1.0, 1.0, 0.98 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: body_cx + bolt_w * 0.35,
                            y: body_cy - bolt_h * 0.5,
                        },
                        Vector2 {
                            x: body_cx - bolt_w * 0.65,
                            y: body_cy + 0.35 * scale,
                        },
                        &self.accent_brush,
                        bolt_stroke,
                        None,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: body_cx - bolt_w * 0.65,
                            y: body_cy + 0.35 * scale,
                        },
                        Vector2 {
                            x: body_cx + bolt_w * 0.65,
                            y: body_cy - 0.35 * scale,
                        },
                        &self.accent_brush,
                        bolt_stroke,
                        None,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: body_cx + bolt_w * 0.65,
                            y: body_cy - 0.35 * scale,
                        },
                        Vector2 {
                            x: body_cx - bolt_w * 0.35,
                            y: body_cy + bolt_h * 0.5,
                        },
                        &self.accent_brush,
                        bolt_stroke,
                        None,
                    );
                }
            }

            cursor_x = body_rect.right + 4.5 * scale;
        }

        // Percentage text (`"XX%"`), right-aligned so the `%` stays flush-right from `100%` to `9%`.
        if show_percent {
            if let Some(ref tf) = self.text_formats {
                let text_w = battery_text_width_px(bat.percent, scale, compact_size);
                let text_rect = D2D_RECT_F {
                    left: cursor_x,
                    top: cy - 8.0 * scale,
                    right: cursor_x + text_w,
                    bottom: cy + 8.0 * scale,
                };
                let pct_text = format!("{}%", bat.percent);
                let utf16: Vec<u16> = pct_text.encode_utf16().collect();
                if bat.is_critical_text() {
                    let [rr, rg, rb] = COLOR_CRITICAL_RED_RGB;
                    self.set_accent(rr, rg, rb, alpha);
                } else if mode == BatteryDisplayMode::Percent && bat.is_charging {
                    let [cr, cg, cb] = COLOR_CHARGING_RGB;
                    self.set_accent(cr, cg, cb, 0.92 * alpha);
                } else if mode == BatteryDisplayMode::Percent && bat.is_saver {
                    let [sr, sg, sb] = COLOR_SAVER_AMBER_RGB;
                    self.set_accent(sr, sg, sb, 0.92 * alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, text_alpha);
                }
                let fmt = if compact_size {
                    if mode == BatteryDisplayMode::Percent {
                        &tf.battery_compact_centered
                    } else {
                        &tf.battery_compact
                    }
                } else {
                    &tf.status_battery
                };
                unsafe {
                    self.d2d_ctx.DrawText(
                        &utf16,
                        fmt,
                        &text_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }

    fn draw_expanded_media(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        self.draw_top_status_strip(state, cfg, pill, 28.0, scale, alpha);
        let layout = ExpandedMediaLayout::compute(pill, scale);
        self.draw_media_pane(state, layout, true, scale, alpha);
    }

    fn draw_lyrics_split(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        self.draw_top_status_strip(state, cfg, pill, 20.0, scale, alpha);
        let layout = LyricsSplitLayout::compute(pill, scale);

        // Left 50% pane: media controls with `LyricsToggle` kept visible in active state.
        self.draw_media_pane(state, layout.media, true, scale, alpha);

        // Exact 50% center subtle vertical divider (`alpha ~0.12`).
        self.set_accent(1.0, 1.0, 1.0, 0.12 * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: layout.divider_x,
                    y: layout.divider_top,
                },
                Vector2 {
                    x: layout.divider_x,
                    y: layout.divider_bottom,
                },
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        // Top-right single action icon inside lyrics panel: Minimize to Single Line (`—`).
        let min_hovered = state.hovered_button == Some(MediaButton::LyricsMinimizeSingle);
        self.draw_control_backdrop(layout.minimize_rect, min_hovered, false, alpha);
        self.draw_minimize_single_icon(
            layout.minimize_rect,
            scale,
            if min_hovered {
                0.95 * alpha
            } else {
                0.65 * alpha
            },
        );

        // Right pane: 3 synced lyric lines or dimmed status text.
        if let Some(ref tf) = self.text_formats {
            let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            match state.lyrics_status {
                LyricsStatus::Loading => {
                    let utf16: Vec<u16> = "Searching...".encode_utf16().collect();
                    let rect = to_d2d_rect(layout.status_rect);
                    self.set_accent(1.0, 1.0, 1.0, 0.45 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &utf16,
                            &tf.lyric_status,
                            &rect,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                LyricsStatus::OfflineUnavailable
                | LyricsStatus::NotFound
                | LyricsStatus::Idle => {
                    let utf16: Vec<u16> = "Not Available".encode_utf16().collect();
                    let rect = to_d2d_rect(layout.status_rect);
                    self.set_accent(1.0, 1.0, 1.0, 0.45 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &utf16,
                            &tf.lyric_status,
                            &rect,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                LyricsStatus::Ready(ref lines) => {
                    if lines.is_empty() {
                        let utf16: Vec<u16> = "Not Available".encode_utf16().collect();
                        let rect = to_d2d_rect(layout.status_rect);
                        self.set_accent(1.0, 1.0, 1.0, 0.45 * alpha);
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &utf16,
                                &tf.lyric_status,
                                &rect,
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        return;
                    }

                    let (exiting_top_text, prev_text, active_text, next_text) =
                        match state.lyrics_active_line {
                            Some(idx) => (
                                idx.checked_sub(2)
                                    .and_then(|p| lines.get(p))
                                    .map(|l| l.text.as_str()),
                                idx.checked_sub(1)
                                    .and_then(|p| lines.get(p))
                                    .map(|l| l.text.as_str()),
                                lines.get(idx).map(|l| l.text.as_str()),
                                lines.get(idx + 1).map(|l| l.text.as_str()),
                            ),
                            None => (None, None, None, lines.first().map(|l| l.text.as_str())),
                        };

                    let eased = ease_out_cubic(state.lyric_anim_progress);
                    let line_step_px =
                        (layout.active_line_rect.top - layout.prev_line_rect.top).max(18.0 * scale);
                    let dir = if state.lyric_anim_direction < 0 {
                        -1.0
                    } else {
                        1.0
                    };
                    let offset_y = (1.0 - eased) * line_step_px * dir;

                    let shift_rect = |r: PillRect, dy: f32| D2D_RECT_F {
                        left: r.left,
                        top: r.top + dy,
                        right: r.right,
                        bottom: r.bottom + dy,
                    };

                    let clip_rect = to_d2d_rect(layout.status_rect);
                    unsafe {
                        self.d2d_ctx
                            .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    }

                    // Line sliding out the top while advancing forward.
                    if dir > 0.0 && eased < 0.999 {
                        if let Some(exiting) = exiting_top_text {
                            let exit_alpha = 0.35 * (1.0 - eased) * alpha;
                            if exit_alpha > 0.005 {
                                let utf16: Vec<u16> = exiting.encode_utf16().collect();
                                let rect =
                                    shift_rect(layout.prev_line_rect, offset_y - line_step_px);
                                self.set_accent(1.0, 1.0, 1.0, exit_alpha);
                                unsafe {
                                    self.d2d_ctx.DrawText(
                                        &utf16,
                                        &tf.lyric_dim,
                                        &rect,
                                        &self.accent_brush,
                                        text_opts,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }
                        }
                    }

                    if let Some(prev) = prev_text {
                        let utf16: Vec<u16> = prev.encode_utf16().collect();
                        let rect = shift_rect(layout.prev_line_rect, offset_y);
                        let prev_alpha = if dir > 0.0 {
                            (0.35 + 0.55 * (1.0 - eased)) * alpha
                        } else {
                            0.35 * alpha
                        };
                        self.set_accent(1.0, 1.0, 1.0, prev_alpha);
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &utf16,
                                &tf.lyric_dim,
                                &rect,
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }

                    if let Some(active) = active_text {
                        let utf16: Vec<u16> = active.encode_utf16().collect();
                        let rect = shift_rect(layout.active_line_rect, offset_y);
                        let active_alpha = (0.42 + 0.58 * eased) * alpha;
                        self.set_accent(1.0, 1.0, 1.0, active_alpha);
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &utf16,
                                &tf.lyric_active,
                                &rect,
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }

                    if let Some(next) = next_text {
                        let utf16: Vec<u16> = next.encode_utf16().collect();
                        let rect = shift_rect(layout.next_line_rect, offset_y);
                        let next_alpha = if dir > 0.0 {
                            0.35 * eased * alpha
                        } else {
                            0.35 * alpha
                        };
                        if next_alpha > 0.005 {
                            self.set_accent(1.0, 1.0, 1.0, next_alpha);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &utf16,
                                    &tf.lyric_dim,
                                    &rect,
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }
                    }

                    unsafe {
                        self.d2d_ctx.PopAxisAlignedClip();
                    }
                }
            }
        }
    }

    fn draw_media_pane(
        &self,
        state: &NotchState,
        layout: ExpandedMediaLayout,
        show_lyrics_toggle: bool,
        scale: f32,
        alpha: f32,
    ) {
        self.draw_album_art_box(layout.art_rect, 12.0 * scale, scale, alpha);

        let (title_text, artist_text) = if state.media.has_session {
            let t = if state.media.title.is_empty() {
                "Unknown Title"
            } else {
                state.media.title.as_str()
            };
            let a = if state.media.artist.is_empty() {
                if state.media.is_playing {
                    "Playing"
                } else {
                    "Paused"
                }
            } else {
                state.media.artist.as_str()
            };
            (t, a)
        } else {
            ("Not Playing", "No active media session")
        };

        if let Some(ref tf) = self.text_formats {
            let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

            self.set_accent(1.0, 1.0, 1.0, 0.95 * alpha);
            let title_utf16: Vec<u16> = title_text.encode_utf16().collect();
            let title_d2d = to_d2d_rect(layout.title_rect);
            unsafe {
                self.d2d_ctx.DrawText(
                    &title_utf16,
                    &tf.title,
                    &title_d2d,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            self.set_accent(1.0, 1.0, 1.0, 0.55 * alpha);
            let artist_utf16: Vec<u16> = artist_text.encode_utf16().collect();
            let artist_d2d = to_d2d_rect(layout.artist_rect);
            unsafe {
                self.d2d_ctx.DrawText(
                    &artist_utf16,
                    &tf.artist,
                    &artist_d2d,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        if show_lyrics_toggle && layout.lyrics_rect.width() > 0.0 {
            let hovered = state.hovered_button == Some(MediaButton::LyricsToggle);
            let active = state.lyrics_enabled;
            if active {
                // Active pill highlight using album-art accent tint + crisp bright icon.
                let r = layout.lyrics_rect.width().min(layout.lyrics_rect.height()) * 0.5;
                let pill_bg = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(layout.lyrics_rect),
                    radiusX: r,
                    radiusY: r,
                };
                let [ar, ag, ab] = state.spectrum_accent_rgb;
                let bg_alpha = if hovered { 0.34 * alpha } else { 0.24 * alpha };
                self.set_accent(ar, ag, ab, bg_alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&pill_bg, &self.accent_brush);
                }
                self.set_accent(1.0, 1.0, 1.0, 0.22 * alpha);
                unsafe {
                    self.d2d_ctx.DrawRoundedRectangle(
                        &pill_bg,
                        &self.accent_brush,
                        (1.0 * scale).max(1.0),
                        None,
                    );
                }
                self.draw_lyrics_toggle_icon(layout.lyrics_rect, scale, alpha);
            } else {
                self.draw_control_backdrop(layout.lyrics_rect, hovered, false, alpha);
                self.draw_lyrics_toggle_icon(
                    layout.lyrics_rect,
                    scale,
                    if hovered { 0.95 * alpha } else { 0.65 * alpha },
                );
            }
        }

        let controls_enabled = state.media.has_session;
        let prev_hovered = state.hovered_button == Some(MediaButton::Previous) && controls_enabled;
        let next_hovered = state.hovered_button == Some(MediaButton::Next) && controls_enabled;
        let prev_bright = controls_enabled && (state.media.can_previous || prev_hovered);
        let next_bright = controls_enabled && (state.media.can_next || next_hovered);

        // Previous button
        self.draw_control_backdrop(layout.prev_rect, prev_hovered, false, alpha);
        self.draw_skip_icon(
            layout.prev_rect,
            false,
            scale,
            if prev_bright {
                0.90 * alpha
            } else {
                0.35 * alpha
            },
        );

        // Play / Pause button
        self.draw_control_backdrop(
            layout.play_pause_rect,
            state.hovered_button == Some(MediaButton::PlayPause) && controls_enabled,
            controls_enabled,
            alpha,
        );
        self.draw_play_pause_icon(
            layout.play_pause_rect,
            state.media.is_playing && controls_enabled,
            scale,
            if controls_enabled {
                0.98 * alpha
            } else {
                0.35 * alpha
            },
        );

        // Next button
        self.draw_control_backdrop(layout.next_rect, next_hovered, false, alpha);
        self.draw_skip_icon(
            layout.next_rect,
            true,
            scale,
            if next_bright {
                0.90 * alpha
            } else {
                0.35 * alpha
            },
        );
    }

    fn draw_album_art_box(&self, rect: PillRect, radius: f32, scale: f32, alpha: f32) {
        let rounded = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: radius,
            radiusY: radius,
        };

        let mut drew_bitmap = false;
        if let Some(ref art) = self.cached_art {
            if art.width > 0 && art.height > 0 {
                let bmp_brush_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                };
                let sx = rect.width() / (art.width as f32);
                let sy = rect.height() / (art.height as f32);
                let brush_props = D2D1_BRUSH_PROPERTIES {
                    opacity: alpha,
                    transform: Matrix3x2 {
                        m11: sx,
                        m12: 0.0,
                        m21: 0.0,
                        m22: sy,
                        m31: rect.left,
                        m32: rect.top,
                    },
                };
                if let Ok(bmp_brush) = unsafe {
                    self.d2d_ctx.CreateBitmapBrush(
                        &art.bitmap,
                        Some(&bmp_brush_props),
                        Some(&brush_props),
                    )
                } {
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&rounded, &bmp_brush);
                    }
                    drew_bitmap = true;
                }
            }
        }

        if !drew_bitmap {
            self.set_accent(1.0, 1.0, 1.0, 0.07 * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&rounded, &self.accent_brush);
            }
            self.draw_placeholder_note_icon(rect, scale, 0.38 * alpha);
        }

        // Subtle inner rim around album art
        self.set_accent(1.0, 1.0, 1.0, 0.10 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &rounded,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }
    }

    fn draw_placeholder_note_icon(&self, rect: PillRect, scale: f32, alpha: f32) {
        let (cx, cy) = rect.center();
        let s = (rect.width().min(rect.height()) * 0.22).max(3.0 * scale);
        let stroke = (1.6 * scale).max(1.0);
        self.set_accent(1.0, 1.0, 1.0, alpha);

        let stem_x = cx + s * 0.35;
        let top_y = cy - s * 0.75;
        let bot_y = cy + s * 0.45;
        let head_r = s * 0.38;

        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: stem_x,
                    y: top_y,
                },
                Vector2 {
                    x: stem_x,
                    y: bot_y,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: stem_x,
                    y: top_y,
                },
                Vector2 {
                    x: stem_x + s * 0.55,
                    y: top_y + s * 0.25,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            let head = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: stem_x - head_r * 1.6,
                    top: bot_y - head_r * 0.7,
                    right: stem_x + head_r * 0.3,
                    bottom: bot_y + head_r * 0.9,
                },
                radiusX: head_r,
                radiusY: head_r,
            };
            self.d2d_ctx
                .FillRoundedRectangle(&head, &self.accent_brush);
        }
    }

    fn draw_control_backdrop(
        &self,
        rect: PillRect,
        hovered: bool,
        emphasized: bool,
        alpha: f32,
    ) {
        let bg_alpha = if hovered {
            0.18 * alpha
        } else if emphasized {
            0.09 * alpha
        } else {
            0.0
        };
        if bg_alpha <= 0.001 {
            return;
        }

        let r = rect.width().min(rect.height()) * 0.5;
        let circle = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: r,
            radiusY: r,
        };
        self.set_accent(1.0, 1.0, 1.0, bg_alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&circle, &self.accent_brush);
        }
    }

    fn draw_play_pause_icon(
        &self,
        rect: PillRect,
        is_playing: bool,
        scale: f32,
        alpha: f32,
    ) {
        let (cx, cy) = rect.center();
        self.set_accent(1.0, 1.0, 1.0, alpha);

        if is_playing {
            // Two crisp rounded vertical pause bars
            let bar_w = 3.2 * scale;
            let bar_h = 12.0 * scale;
            let half_gap = 2.4 * scale;

            for dir in [-1.0_f32, 1.0_f32] {
                let bx = if dir < 0.0 {
                    cx - half_gap - bar_w
                } else {
                    cx + half_gap
                };
                let bar = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: cy - bar_h * 0.5,
                        right: bx + bar_w,
                        bottom: cy + bar_h * 0.5,
                    },
                    radiusX: 1.2 * scale,
                    radiusY: 1.2 * scale,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&bar, &self.accent_brush);
                }
            }
        } else {
            // Optically centered Play triangle
            let half_h = 6.5 * scale;
            let w = 11.0 * scale;
            let left_x = cx - w * 0.42;
            let right_x = left_x + w;
            if let Ok(tri) = create_triangle_path(
                &self.gpu,
                Vector2 {
                    x: left_x,
                    y: cy - half_h,
                },
                Vector2 { x: right_x, y: cy },
                Vector2 {
                    x: left_x,
                    y: cy + half_h,
                },
            ) {
                unsafe {
                    self.d2d_ctx.FillGeometry(&tri, &self.accent_brush, None);
                }
            }
        }
    }

    fn draw_skip_icon(&self, rect: PillRect, forward: bool, scale: f32, alpha: f32) {
        let (cx, cy) = rect.center();
        self.set_accent(1.0, 1.0, 1.0, alpha);

        let half_h = 5.2 * scale;
        let tri_w = 8.0 * scale;
        let bar_w = 2.0 * scale;
        let total_w = tri_w + bar_w + 1.0 * scale;
        let left = cx - total_w * 0.5;
        let right = cx + total_w * 0.5;

        let (p1, p2, p3, bar_left) = if forward {
            (
                Vector2 {
                    x: left,
                    y: cy - half_h,
                },
                Vector2 {
                    x: left + tri_w,
                    y: cy,
                },
                Vector2 {
                    x: left,
                    y: cy + half_h,
                },
                right - bar_w,
            )
        } else {
            (
                Vector2 {
                    x: right,
                    y: cy - half_h,
                },
                Vector2 {
                    x: right - tri_w,
                    y: cy,
                },
                Vector2 {
                    x: right,
                    y: cy + half_h,
                },
                left,
            )
        };

        if let Ok(tri) = create_triangle_path(&self.gpu, p1, p2, p3) {
            unsafe {
                self.d2d_ctx.FillGeometry(&tri, &self.accent_brush, None);
            }
        }

        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: bar_left,
                top: cy - half_h,
                right: bar_left + bar_w,
                bottom: cy + half_h,
            },
            radiusX: 0.8 * scale,
            radiusY: 0.8 * scale,
        };
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&bar, &self.accent_brush);
        }
    }

    fn draw_lyrics_toggle_icon(&self, rect: PillRect, scale: f32, alpha: f32) {
        let (cx, cy) = rect.center();
        let line_h = (1.6 * scale).max(1.2);
        let gap = 3.4 * scale;
        let widths = [11.0 * scale, 13.0 * scale, 8.5 * scale];
        let left = cx - 6.5 * scale;

        self.set_accent(1.0, 1.0, 1.0, alpha);
        for (i, w) in widths.into_iter().enumerate() {
            let y = cy + ((i as f32) - 1.0) * gap;
            let bar = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left,
                    top: y - line_h * 0.5,
                    right: left + w,
                    bottom: y + line_h * 0.5,
                },
                radiusX: line_h * 0.5,
                radiusY: line_h * 0.5,
            };
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&bar, &self.accent_brush);
            }
        }
    }

    fn draw_minimize_single_icon(&self, rect: PillRect, scale: f32, alpha: f32) {
        let (cx, cy) = rect.center();
        let bar_w = 11.0 * scale;
        let bar_h = (2.2 * scale).max(1.5);
        let pill_bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - bar_w * 0.5,
                top: cy - bar_h * 0.5,
                right: cx + bar_w * 0.5,
                bottom: cy + bar_h * 0.5,
            },
            radiusX: bar_h * 0.5,
            radiusY: bar_h * 0.5,
        };
        self.set_accent(1.0, 1.0, 1.0, alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&pill_bar, &self.accent_brush);
        }
    }

    fn set_accent(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe {
            self.accent_brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
        }
    }

    /// Builds the filled hardware-notch silhouette (concave top ears fused flush with `y = 0`
    /// and smooth spring-driven bottom corners) alongside an open inner rim border path.
    fn build_notch_geometries(
        &self,
        pill: PillRect,
        dpi_scale: f32,
        animated_bottom_r_px: f32,
        stroke_px: f32,
    ) -> Result<(ID2D1PathGeometry, ID2D1PathGeometry), String> {
        let w = pill.width();
        let h = pill.height();

        let expand_factor = ((h - 34.0 * dpi_scale) / (116.0 * dpi_scale)).clamp(0.0, 1.0);
        let target_ear_r = (11.0 + 5.0 * expand_factor) * dpi_scale;

        let ear_r = target_ear_r.min(h * 0.36).min(w * 0.12);
        let bottom_r = animated_bottom_r_px
            .min((h - ear_r).max(2.0))
            .min(w * 0.45);

        let fill_geo = create_notch_path(
            &self.gpu,
            pill.left,
            pill.right,
            pill.bottom,
            ear_r,
            bottom_r,
            true,
        )?;

        let half_stroke = stroke_px * 0.5;
        let inset_left = pill.left + half_stroke;
        let inset_right = (pill.right - half_stroke).max(inset_left + 1.0);
        let inset_bottom = (pill.bottom - half_stroke).max(1.0);
        let inset_bottom_r = (bottom_r - half_stroke).max(1.0);

        let border_geo = create_notch_path(
            &self.gpu,
            inset_left,
            inset_right,
            inset_bottom,
            ear_r,
            inset_bottom_r,
            false,
        )?;

        Ok((fill_geo, border_geo))
    }
}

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

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Returns `(bar_w_px, bar_gap_px)` for the 6-bar compact equalizer spectrum,
/// balanced against the active `BatteryDisplayMode` on the right side of the clock.
fn compact_spectrum_6_metrics(mode: BatteryDisplayMode, scale: f32) -> (f32, f32) {
    match mode {
        BatteryDisplayMode::IconAndPercent => ((2.4 * scale).max(1.6), 3.0 * scale),
        BatteryDisplayMode::Percent => ((2.2 * scale).max(1.5), 2.4 * scale),
        BatteryDisplayMode::Icon => ((2.0 * scale).max(1.4), 2.2 * scale),
    }
}

fn battery_text_width_px(percent: u8, scale: f32, compact_size: bool) -> f32 {
    if percent >= 100 {
        (if compact_size { 32.0 } else { 33.0 }) * scale
    } else if percent >= 10 {
        (if compact_size { 25.0 } else { 25.5 }) * scale
    } else {
        (if compact_size { 18.5 } else { 19.0 }) * scale
    }
}

fn battery_indicator_width_px(
    bat: BatterySnapshot,
    mode: BatteryDisplayMode,
    scale: f32,
    compact_size: bool,
) -> f32 {
    if !bat.present {
        return 0.0;
    }
    let capsule_w = (if compact_size { 9.5 } else { 9.0 }) * scale;
    let text_w = battery_text_width_px(bat.percent, scale, compact_size);
    match mode {
        BatteryDisplayMode::Icon => capsule_w,
        BatteryDisplayMode::IconAndPercent => capsule_w + 4.5 * scale + text_w,
        BatteryDisplayMode::Percent => text_w,
    }
}

fn to_d2d_rect(r: PillRect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn create_trimmed_text_format(
    factory: &IDWriteFactory,
    font_size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
    centered: bool,
) -> Option<IDWriteTextFormat> {
    let alignment = if centered {
        DWRITE_TEXT_ALIGNMENT_CENTER
    } else {
        DWRITE_TEXT_ALIGNMENT_LEADING
    };
    create_aligned_text_format(factory, font_size_px, weight, alignment)
}

fn create_aligned_text_format(
    factory: &IDWriteFactory,
    font_size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
    alignment: DWRITE_TEXT_ALIGNMENT,
) -> Option<IDWriteTextFormat> {
    let format = unsafe {
        factory.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_size_px.max(8.0),
            w!("en-us"),
        )
    }
    .ok()?;

    let _ = unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) };
    let _ = unsafe { format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
    let _ = unsafe { format.SetTextAlignment(alignment) };

    if let Ok(ellipsis) = unsafe { factory.CreateEllipsisTrimmingSign(&format) } {
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = unsafe { format.SetTrimming(&trimming, &ellipsis) };
    }

    Some(format)
}

fn create_triangle_path(
    gpu: &SharedGpuContext,
    p1: Vector2,
    p2: Vector2,
    p3: Vector2,
) -> Result<ID2D1PathGeometry, String> {
    let path: ID2D1PathGeometry = unsafe { gpu.d2d_factory.CreatePathGeometry() }
        .map_err(|err| format!("CreatePathGeometry (triangle) failed: {err}"))?
        .into();
    let sink = unsafe { path.Open() }
        .map_err(|err| format!("ID2D1PathGeometry::Open (triangle) failed: {err}"))?;

    unsafe {
        sink.BeginFigure(p1, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(p2);
        sink.AddLine(p3);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()
            .map_err(|err| format!("ID2D1GeometrySink::Close (triangle) failed: {err}"))?;
    }
    Ok(path)
}

fn create_notch_path(
    gpu: &SharedGpuContext,
    left: f32,
    right: f32,
    bottom: f32,
    ear_r: f32,
    bottom_r: f32,
    filled: bool,
) -> Result<ID2D1PathGeometry, String> {
    // SAFETY: Creates a path geometry from the single-threaded Direct2D factory.
    let path: ID2D1PathGeometry = unsafe { gpu.d2d_factory.CreatePathGeometry() }
        .map_err(|err| format!("ID2D1Factory1::CreatePathGeometry failed: {err}"))?
        .into();
    let sink = unsafe { path.Open() }
        .map_err(|err| format!("ID2D1PathGeometry::Open failed: {err}"))?;

    let begin_mode = if filled {
        D2D1_FIGURE_BEGIN_FILLED
    } else {
        D2D1_FIGURE_BEGIN_HOLLOW
    };
    let end_mode = if filled {
        D2D1_FIGURE_END_CLOSED
    } else {
        D2D1_FIGURE_END_OPEN
    };

    let c = 1.0 - BEZIER_KAPPA;

    unsafe {
        sink.BeginFigure(Vector2 { x: left - ear_r, y: 0.0 }, begin_mode);

        // Top-left concave bezel ear flare: (left - ear_r, 0) -> (left, ear_r)
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 {
                x: left - ear_r * c,
                y: 0.0,
            },
            point2: Vector2 {
                x: left,
                y: ear_r * c,
            },
            point3: Vector2 { x: left, y: ear_r },
        });

        // Left vertical edge
        sink.AddLine(Vector2 {
            x: left,
            y: (bottom - bottom_r).max(ear_r),
        });

        // Bottom-left rounded corner
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 {
                x: left,
                y: bottom - bottom_r * c,
            },
            point2: Vector2 {
                x: left + bottom_r * c,
                y: bottom,
            },
            point3: Vector2 {
                x: left + bottom_r,
                y: bottom,
            },
        });

        // Bottom horizontal edge
        sink.AddLine(Vector2 {
            x: (right - bottom_r).max(left + bottom_r),
            y: bottom,
        });

        // Bottom-right rounded corner
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 {
                x: right - bottom_r * c,
                y: bottom,
            },
            point2: Vector2 {
                x: right,
                y: bottom - bottom_r * c,
            },
            point3: Vector2 {
                x: right,
                y: (bottom - bottom_r).max(ear_r),
            },
        });

        // Right vertical edge
        sink.AddLine(Vector2 { x: right, y: ear_r });

        // Top-right concave bezel ear flare: (right, ear_r) -> (right + ear_r, 0)
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 {
                x: right,
                y: ear_r * c,
            },
            point2: Vector2 {
                x: right + ear_r * c,
                y: 0.0,
            },
            point3: Vector2 {
                x: right + ear_r,
                y: 0.0,
            },
        });

        sink.EndFigure(end_mode);
        sink.Close()
            .map_err(|err| format!("ID2D1GeometrySink::Close failed: {err}"))?;
    }

    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::battery_indicator_width_px;
    use crate::notch::config::{BatteryDisplayMode, CompactDateFormat};
    use crate::notch::providers::BatterySnapshot;
    use crate::notch::state::format_compact_date_from_parts;

    #[test]
    fn compact_date_formatter_supports_short_and_numeric_variants() {
        assert_eq!(
            format_compact_date_from_parts(23, 12, CompactDateFormat::DayMonthShort),
            "23 Dec"
        );
        assert_eq!(
            format_compact_date_from_parts(23, 12, CompactDateFormat::DayMonthNumeric),
            "23/12"
        );
        assert_eq!(
            format_compact_date_from_parts(5, 1, CompactDateFormat::DayMonthNumeric),
            "05/01"
        );
    }

    #[test]
    fn battery_indicator_width_tracks_display_mode() {
        let bat = BatterySnapshot::from_raw(0, 1, 82, 0);
        let w_icon = battery_indicator_width_px(bat, BatteryDisplayMode::Icon, 1.0, true);
        let w_pct = battery_indicator_width_px(bat, BatteryDisplayMode::Percent, 1.0, true);
        let w_both =
            battery_indicator_width_px(bat, BatteryDisplayMode::IconAndPercent, 1.0, true);

        assert!(w_icon > 0.0);
        assert!(w_pct > 0.0);
        assert!(w_both > w_icon && w_both > w_pct);
    }
}
