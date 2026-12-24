use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;
use std::time::Instant;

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
    D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap1,
    ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
use windows::core::{PCWSTR, w};

use crate::notch::config::{BatteryDisplayMode, NotchConfig};
use crate::notch::lyrics::LyricsStatus;
use crate::notch::providers::power::{
    COLOR_CHARGING_RGB, COLOR_CRITICAL_RED_RGB, COLOR_SAVER_AMBER_RGB,
};
use crate::notch::providers::{BatterySnapshot, DecodedBitmap};
use crate::notch::state::{
    ExpandedMediaLayout, HiddenBehavior, LyricsSplitLayout, MediaButton, NotchMode, NotchSlide,
    NotchState,
    PillRect, SPOTLIGHT_INPUT_HEIGHT_DIP, SPOTLIGHT_MAX_VISIBLE_ROWS, SPOTLIGHT_RESULTS_PAD_DIP,
    SPOTLIGHT_ROW_HEIGHT_DIP, SlideNavHit, SlideNavLayout, TIMER_ADJUST_DELTAS_SECS, TIMER_PRESETS_SECS,
    TOP_STATUS_STRIP_HEIGHT_DIP, TOP_STATUS_STRIP_TOP_PAD_DIP, TasksPaneLayout, TimerHit,
    TimerPaneLayout, NotepadPaneLayout, ClipboardPaneLayout, compute_seek_ratio, ease_out_cubic,
    format_duration_ms,
};
use crate::notch::tasks::{
    CalendarViewMode, TASK_COLOR_PALETTE, format_ymd, month_label, parse_hex_rgb, today_ymd,
};
use crate::spotlight::indexer::EntryKind;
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
    spotlight_query: IDWriteTextFormat,
    spotlight_title: IDWriteTextFormat,
    spotlight_subtitle: IDWriteTextFormat,
    spotlight_badge: IDWriteTextFormat,
    seek_time_left: IDWriteTextFormat,
    seek_time_right: IDWriteTextFormat,
    tasks_kpi: IDWriteTextFormat,
    timer_display: IDWriteTextFormat,
}

/// Isolated Direct2D / DirectWrite / DXGI / DirectComposition render stack dedicated to `lyco-notch`.
///
/// Field declaration order enforces safe RAII teardown before `gpu` is released.
pub struct NotchRenderer {
    cached_art: Option<CachedAlbumArt>,
    cached_art_revision: u64,
    spotlight_icons: HashMap<String, Option<ID2D1Bitmap1>>,
    wic_factory: Option<IWICImagingFactory>,
    text_formats: Option<CachedTextFormats>,
    dwrite_factory: IDWriteFactory,
    round_stroke_style: Option<ID2D1StrokeStyle>,
    dash_stroke_style: Option<ID2D1StrokeStyle>,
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

        let wic_factory: Option<IWICImagingFactory> =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
        let round_stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let round_stroke_style =
            unsafe { ID2D1Factory::CreateStrokeStyle(&gpu.d2d_factory, &round_stroke_props, None) }
                .ok();
        // Thin low-contrast dashes used by the File Shelf empty-state outline.
        // `miterLimit` must stay >= 1.0 so `CreateStrokeStyle` accepts the descriptor.
        let dash_stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_DASH,
            ..Default::default()
        };
        let dash_stroke_style =
            unsafe { ID2D1Factory::CreateStrokeStyle(&gpu.d2d_factory, &dash_stroke_props, None) }
                .ok();

        Ok(Self {
            cached_art: None,
            cached_art_revision: 0,
            spotlight_icons: HashMap::new(),
            wic_factory,
            text_formats: None,
            dwrite_factory,
            round_stroke_style,
            dash_stroke_style,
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

    /// Renders one frame of the notch.
    ///
    /// `dpi_scale` must be the **effective** layout scale from
    /// [`crate::notch::state::ui_scale`] (`raw monitor DPI * UI_SCALE`) — the exact value
    /// `NotchWindow` feeds into its hit-tests — so typography, icons, padding and the pill
    /// itself scale proportionally while staying pixel-synchronised with input handling.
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
        self.sync_spotlight_icons(state);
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
                let use_detached_pill = (cfg.floating_pill && !state.is_maximized_topbar)
                    || state.mode == NotchMode::Spotlight
                    || state.offset_y.value > 0.5;
                if use_detached_pill {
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
        let spotlight_query_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            17.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let spotlight_title_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            13.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        let spotlight_subtitle_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            10.8 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let spotlight_badge_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            10.8 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            true,
        );
        let seek_time_left_opt = create_aligned_text_format(
            &self.dwrite_factory,
            10.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let seek_time_right_opt = create_aligned_text_format(
            &self.dwrite_factory,
            10.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let tasks_kpi_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            28.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            false,
        );
        let timer_display_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            40.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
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
            Some(spotlight_query),
            Some(spotlight_title),
            Some(spotlight_subtitle),
            Some(spotlight_badge),
            Some(seek_time_left),
            Some(seek_time_right),
            Some(tasks_kpi),
            Some(timer_display),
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
            spotlight_query_opt,
            spotlight_title_opt,
            spotlight_subtitle_opt,
            spotlight_badge_opt,
            seek_time_left_opt,
            seek_time_right_opt,
            tasks_kpi_opt,
            timer_display_opt,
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
                spotlight_query,
                spotlight_title,
                spotlight_subtitle,
                spotlight_badge,
                seek_time_left,
                seek_time_right,
                tasks_kpi,
                timer_display,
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
        if state.mode == NotchMode::Spotlight {
            let morph_t = safe_clamp_f32(
                (pill.width() - cfg.compact_width * scale) / (160.0 * scale).max(1.0),
                0.0,
                1.0,
            );
            let spotlight_alpha = opacity * smoothstep(morph_t);
            if spotlight_alpha > 0.01 {
                self.draw_spotlight_contents(state, pill, scale, spotlight_alpha);
            }
            return;
        }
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
                // Unified expanded renderer handles smooth `lyrics_progress` (`0.0 <-> 1.0`)
                // sliding between `MediaExpanded` and `LyricsSplit`, as well as `Media <-> Tasks`.
                self.draw_expanded_media(state, cfg, pill, scale, expanded_alpha);
            }
        }
    }

    fn sync_spotlight_icons(&mut self, state: &NotchState) {
        if state.mode != NotchMode::Spotlight || state.spotlight_results.is_empty() {
            return;
        }
        if self.spotlight_icons.len() > 256 {
            self.spotlight_icons.clear();
        }
        let paths: Vec<String> = state
            .spotlight_results
            .iter()
            .take(SPOTLIGHT_MAX_VISIBLE_ROWS)
            .filter(|r| !matches!(r.entry.kind, EntryKind::Calc | EntryKind::Command))
            .map(|r| r.entry.path.clone())
            .filter(|p| !self.spotlight_icons.contains_key(p))
            .collect();
        for path in paths {
            let bmp = self.extract_shell_icon_bitmap(&path);
            self.spotlight_icons.insert(path, bmp);
        }
    }

    fn extract_shell_icon_bitmap(&self, path: &str) -> Option<ID2D1Bitmap1> {
        let wic = self.wic_factory.as_ref()?;
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);

        let mut shfi = SHFILEINFOW::default();
        let ret = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if ret == 0 || shfi.hIcon.is_invalid() {
            return None;
        }

        unsafe {
            let wic_bmp = wic.CreateBitmapFromHICON(shfi.hIcon).ok();
            let _ = DestroyIcon(shfi.hIcon);
            let wic_bmp = wic_bmp?;
            let converter = wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &wic_bmp,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            self.d2d_ctx
                .CreateBitmapFromWicBitmap(&converter, None)
                .ok()
        }
    }

    fn draw_spotlight_contents(
        &self,
        state: &NotchState,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(formats) = self.text_formats.as_ref() else {
            return;
        };

        let input_h = SPOTLIGHT_INPUT_HEIGHT_DIP * scale;
        let lens_cx = pill.left + 24.0 * scale;
        let lens_cy = pill.top + input_h * 0.5 - 1.0 * scale;
        let lens_r = 6.5 * scale;
        let stroke = (1.7 * scale).max(1.0);

        self.set_accent(0.75, 0.77, 0.84, 0.80 * alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: lens_cx,
                        y: lens_cy,
                    },
                    radiusX: lens_r,
                    radiusY: lens_r,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: lens_cx + 4.8 * scale,
                    y: lens_cy + 4.8 * scale,
                },
                Vector2 {
                    x: lens_cx + 9.6 * scale,
                    y: lens_cy + 9.6 * scale,
                },
                &self.accent_brush,
                stroke,
                None,
            );
        }

        let input_rect = D2D_RECT_F {
            left: pill.left + 44.0 * scale,
            top: pill.top + 4.0 * scale,
            right: (pill.right - 16.0 * scale).max(pill.left + 48.0 * scale),
            bottom: pill.top + input_h - 4.0 * scale,
        };

        if state.spotlight_query.is_empty() {
            self.set_accent(0.78, 0.80, 0.86, 0.48 * alpha);
            let placeholder: Vec<u16> = "Search apps, files, math, or ? web..."
                .encode_utf16()
                .collect();
            unsafe {
                self.d2d_ctx.DrawText(
                    &placeholder,
                    &formats.spotlight_query,
                    &input_rect,
                    &self.accent_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if state.spotlight_caret_visible {
                self.set_accent(0.38, 0.68, 1.0, 0.95 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: input_rect.left,
                            y: pill.top + 14.0 * scale,
                        },
                        Vector2 {
                            x: input_rect.left,
                            y: pill.top + input_h - 14.0 * scale,
                        },
                        &self.accent_brush,
                        (1.6 * scale).max(1.0),
                        None,
                    );
                }
            }
        } else {
            let display = if state.spotlight_caret_visible {
                format!("{}|", state.spotlight_query)
            } else {
                state.spotlight_query.clone()
            };
            let wide: Vec<u16> = display.encode_utf16().collect();
            self.set_accent(0.97, 0.97, 0.99, alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &wide,
                    &formats.spotlight_query,
                    &input_rect,
                    &self.accent_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        let visible_rows = state.spotlight_results.len().min(SPOTLIGHT_MAX_VISIBLE_ROWS);
        if visible_rows == 0 {
            return;
        }

        let divider_y = pill.top + input_h;
        self.set_accent(1.0, 1.0, 1.0, 0.08 * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: pill.left + 14.0 * scale,
                    y: divider_y,
                },
                Vector2 {
                    x: (pill.right - 14.0 * scale).max(pill.left + 14.0 * scale),
                    y: divider_y,
                },
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        let rows_start_y = divider_y + SPOTLIGHT_RESULTS_PAD_DIP * scale;
        let row_h = SPOTLIGHT_ROW_HEIGHT_DIP * scale;
        let icon_size = 26.0 * scale;

        for (idx, item) in state.spotlight_results.iter().take(visible_rows).enumerate() {
            let row_top = rows_start_y + (idx as f32) * row_h;
            let row_rect = D2D_RECT_F {
                left: pill.left + 10.0 * scale,
                top: row_top,
                right: (pill.right - 10.0 * scale).max(pill.left + 20.0 * scale),
                bottom: row_top + row_h - 4.0 * scale,
            };

            if idx == state.spotlight_selected_index {
                self.set_accent(1.0, 1.0, 1.0, 0.14 * alpha);
                let rr = D2D1_ROUNDED_RECT {
                    rect: row_rect,
                    radiusX: 8.0 * scale,
                    radiusY: 8.0 * scale,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            } else if state.spotlight_hovered_index == Some(idx) {
                self.set_accent(1.0, 1.0, 1.0, 0.06 * alpha);
                let rr = D2D1_ROUNDED_RECT {
                    rect: row_rect,
                    radiusX: 8.0 * scale,
                    radiusY: 8.0 * scale,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }

            let icon_left = row_rect.left + 8.0 * scale;
            let icon_top = row_rect.top + ((row_rect.bottom - row_rect.top) - icon_size) * 0.5;
            let icon_rect = D2D_RECT_F {
                left: icon_left,
                top: icon_top,
                right: icon_left + icon_size,
                bottom: icon_top + icon_size,
            };

            if let Some(Some(bmp)) = self.spotlight_icons.get(&item.entry.path) {
                unsafe {
                    self.d2d_ctx.DrawBitmap(
                        bmp,
                        Some(&icon_rect),
                        alpha,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            } else {
                let rr = D2D1_ROUNDED_RECT {
                    rect: icon_rect,
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.11 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
                let glyph = match item.entry.kind {
                    EntryKind::Calc => "=",
                    EntryKind::Command => ">_",
                    EntryKind::Folder => "[]",
                    EntryKind::App => "A",
                    EntryKind::File => "F",
                };
                let glyph_w: Vec<u16> = glyph.encode_utf16().collect();
                self.set_accent(0.42, 0.72, 1.0, 0.95 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &glyph_w,
                        &formats.spotlight_badge,
                        &icon_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let text_left = icon_rect.right + 10.0 * scale;
            let text_right = (row_rect.right - 12.0 * scale).max(text_left + 10.0 * scale);
            let title_rect = D2D_RECT_F {
                left: text_left,
                top: row_rect.top + 3.0 * scale,
                right: text_right,
                bottom: row_rect.top + 21.0 * scale,
            };
            let sub_rect = D2D_RECT_F {
                left: text_left,
                top: row_rect.top + 20.0 * scale,
                right: text_right,
                bottom: row_rect.bottom - 2.0 * scale,
            };

            let title_w: Vec<u16> = item.entry.title.encode_utf16().collect();
            self.set_accent(0.96, 0.96, 0.98, alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &title_w,
                    &formats.spotlight_title,
                    &title_rect,
                    &self.accent_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if !item.subtitle.is_empty() {
                let sub_w: Vec<u16> = item.subtitle.encode_utf16().collect();
                self.set_accent(0.72, 0.74, 0.80, 0.80 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &sub_w,
                        &formats.spotlight_subtitle,
                        &sub_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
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
        let panel_w = pill.width().max(1.0);
        let max_slide = (NotchSlide::COUNT - 1) as f32;
        let slide_pos = safe_clamp_f32(state.slide_offset, 0.0, max_slide);
        let lyrics_t = safe_clamp_f32(state.lyrics_progress, 0.0, 1.0);
        let media_vis = safe_clamp_f32(1.0 - slide_pos, 0.0, 1.0);

        // Unified top status strip shared identically by every carousel slide:
        // Left = current time, Center = current date, Right = battery icon + percentage.
        let strip_pad = 28.0 - 8.0 * lyrics_t * media_vis;
        self.draw_top_status_strip(state, cfg, pill, strip_pad, scale, alpha);

        // Each page slides horizontally by `(slide_pos - page_index) * panel_w`; only pages
        // within one panel width of the current position are drawn (smooth carousel transition).
        for (idx, slide) in NotchSlide::ALL.iter().enumerate() {
            let d = slide_pos - idx as f32;
            if d.abs() >= 0.995 {
                continue;
            }
            let shift_x = d * panel_w;
            let slide_pill = PillRect {
                left: pill.left - shift_x,
                top: pill.top,
                right: pill.right - shift_x,
                bottom: pill.bottom,
            };
            let slide_alpha = alpha * safe_clamp_f32(1.0 - d.abs() * 0.85, 0.0, 1.0);
            match slide {
                NotchSlide::Media => {
                    let split_layout =
                        LyricsSplitLayout::compute_with_progress(slide_pill, scale, lyrics_t);
                    self.draw_media_pane(state, split_layout.media, true, scale, slide_alpha);
                    if lyrics_t > 0.02 {
                        let lyrics_alpha = slide_alpha * smoothstep(lyrics_t);
                        self.draw_lyrics_right_pane(state, split_layout, scale, lyrics_alpha);
                    }
                }
                NotchSlide::Tasks => self.draw_tasks_slide(state, slide_pill, scale, slide_alpha),
                NotchSlide::Timer => self.draw_timer_slide(state, slide_pill, scale, slide_alpha),
                NotchSlide::Notepad => {
                    self.draw_notepad_slide(state, slide_pill, scale, slide_alpha);
                }
                NotchSlide::Clipboard => {
                    self.draw_clipboard_slide(state, slide_pill, scale, slide_alpha);
                }
            }
        }

        self.draw_slide_nav_controls(state, pill, scale, alpha);
    }

    fn draw_slide_nav_controls(
        &self,
        state: &NotchState,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let nav = SlideNavLayout::compute(pill, scale);
        let stroke = (1.6 * scale).max(1.0);

        // Left arrow `‹` (Prev)
        let prev_hover = state.hovered_slide_nav == Some(SlideNavHit::Prev);
        if prev_hover {
            let bg = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(nav.prev_rect),
                radiusX: 7.0 * scale,
                radiusY: 7.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.14 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&bg, &self.accent_brush);
            }
        }
        let pcx = (nav.prev_rect.left + nav.prev_rect.right) * 0.5;
        let pcy = (nav.prev_rect.top + nav.prev_rect.bottom) * 0.5;
        let ch_dx = 3.2 * scale;
        let ch_dy = 5.0 * scale;
        self.set_accent(1.0, 1.0, 1.0, (if prev_hover { 0.95 } else { 0.45 }) * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 { x: pcx + ch_dx * 0.5, y: pcy - ch_dy },
                Vector2 { x: pcx - ch_dx * 0.5, y: pcy },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: pcx - ch_dx * 0.5, y: pcy },
                Vector2 { x: pcx + ch_dx * 0.5, y: pcy + ch_dy },
                &self.accent_brush,
                stroke,
                None,
            );
        }

        // Right arrow `›` (Next)
        let next_hover = state.hovered_slide_nav == Some(SlideNavHit::Next);
        if next_hover {
            let bg = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(nav.next_rect),
                radiusX: 7.0 * scale,
                radiusY: 7.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.14 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&bg, &self.accent_brush);
            }
        }
        let ncx = (nav.next_rect.left + nav.next_rect.right) * 0.5;
        let ncy = (nav.next_rect.top + nav.next_rect.bottom) * 0.5;
        self.set_accent(1.0, 1.0, 1.0, (if next_hover { 0.95 } else { 0.45 }) * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 { x: ncx - ch_dx * 0.5, y: ncy - ch_dy },
                Vector2 { x: ncx + ch_dx * 0.5, y: ncy },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: ncx + ch_dx * 0.5, y: ncy },
                Vector2 { x: ncx - ch_dx * 0.5, y: ncy + ch_dy },
                &self.accent_brush,
                stroke,
                None,
            );
        }

        // Bottom-center icon navigation row: active page renders full white with a small
        // accent dot below; inactive pages stay dim and brighten on hover.
        let max_slide = (NotchSlide::COUNT - 1) as f32;
        let slide_pos = safe_clamp_f32(state.slide_offset, 0.0, max_slide);
        let icon_stroke = (1.3 * scale).max(1.0);
        for (i, slide) in NotchSlide::ALL.iter().enumerate() {
            let rect = nav.icon_rects[i];
            let cx = (rect.left + rect.right) * 0.5;
            let icon_cy = nav.accent_dot_cy - 8.5 * scale;
            let activeness = safe_clamp_f32(1.0 - (slide_pos - i as f32).abs(), 0.0, 1.0);
            let hovered = state.hovered_slide_nav == Some(SlideNavHit::Dot(*slide));
            let icon_alpha = if hovered {
                (0.80 + 0.20 * activeness) * alpha
            } else {
                (0.38 + 0.62 * activeness) * alpha
            };
            self.draw_slide_icon(*slide, cx, icon_cy, scale, icon_stroke, icon_alpha);

            if activeness > 0.02 {
                let dot_r = 1.6 * scale;
                self.set_accent(1.0, 1.0, 1.0, activeness * alpha);
                let dot = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: cx,
                        y: nav.accent_dot_cy,
                    },
                    radiusX: dot_r,
                    radiusY: dot_r,
                };
                unsafe {
                    self.d2d_ctx.FillEllipse(&dot, &self.accent_brush);
                }
            }
        }
    }

    /// Thin-line monochrome vector glyphs for the bottom page navigation row.
    fn draw_slide_icon(
        &self,
        slide: NotchSlide,
        cx: f32,
        cy: f32,
        scale: f32,
        stroke: f32,
        alpha: f32,
    ) {
        let s = scale;
        self.set_accent(1.0, 1.0, 1.0, alpha);
        let line = |x0: f32, y0: f32, x1: f32, y1: f32| unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 { x: x0, y: y0 },
                Vector2 { x: x1, y: y1 },
                &self.accent_brush,
                stroke,
                None,
            );
        };
        match slide {
            NotchSlide::Media => {
                // Music note: hollow head + stem + flag.
                let head = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: cx - 2.2 * s,
                        y: cy + 3.0 * s,
                    },
                    radiusX: 2.2 * s,
                    radiusY: 2.2 * s,
                };
                unsafe {
                    self.d2d_ctx.DrawEllipse(&head, &self.accent_brush, stroke, None);
                }
                line(cx, cy + 3.0 * s, cx, cy - 4.2 * s);
                line(cx, cy - 4.2 * s, cx + 3.2 * s, cy - 2.6 * s);
            }
            NotchSlide::Tasks => {
                // Checklist: 3 small boxes with trailing lines.
                for row in 0..3 {
                    let y = cy + (row as f32 - 1.0) * 3.6 * s;
                    let box_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - 5.2 * s,
                            top: y - 1.5 * s,
                            right: cx - 2.2 * s,
                            bottom: y + 1.5 * s,
                        },
                        radiusX: 0.8 * s,
                        radiusY: 0.8 * s,
                    };
                    unsafe {
                        self.d2d_ctx
                            .DrawRoundedRectangle(&box_rr, &self.accent_brush, stroke, None);
                    }
                    line(cx - 0.6 * s, y, cx + 5.2 * s, y);
                }
            }
            NotchSlide::Timer => {
                // Stopwatch: dial + crown stem + hand.
                let dial = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: cx,
                        y: cy + 0.8 * s,
                    },
                    radiusX: 4.4 * s,
                    radiusY: 4.4 * s,
                };
                unsafe {
                    self.d2d_ctx.DrawEllipse(&dial, &self.accent_brush, stroke, None);
                }
                line(cx, cy - 5.4 * s, cx, cy - 3.6 * s);
                line(cx, cy + 0.8 * s, cx + 2.2 * s, cy - 1.2 * s);
            }
            NotchSlide::Notepad => {
                // Note page: rounded outline + two text lines.
                let page = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 4.2 * s,
                        top: cy - 5.2 * s,
                        right: cx + 4.2 * s,
                        bottom: cy + 5.2 * s,
                    },
                    radiusX: 1.2 * s,
                    radiusY: 1.2 * s,
                };
                unsafe {
                    self.d2d_ctx
                        .DrawRoundedRectangle(&page, &self.accent_brush, stroke, None);
                }
                line(cx - 2.2 * s, cy - 1.6 * s, cx + 2.2 * s, cy - 1.6 * s);
                line(cx - 2.2 * s, cy + 1.4 * s, cx + 1.2 * s, cy + 1.4 * s);
            }
            NotchSlide::Clipboard => {
                // Clipboard: board outline + solid top clip.
                let board = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 4.4 * s,
                        top: cy - 4.6 * s,
                        right: cx + 4.4 * s,
                        bottom: cy + 5.4 * s,
                    },
                    radiusX: 1.2 * s,
                    radiusY: 1.2 * s,
                };
                let clip = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 2.0 * s,
                        top: cy - 5.8 * s,
                        right: cx + 2.0 * s,
                        bottom: cy - 3.4 * s,
                    },
                    radiusX: 0.8 * s,
                    radiusY: 0.8 * s,
                };
                unsafe {
                    self.d2d_ctx
                        .DrawRoundedRectangle(&board, &self.accent_brush, stroke, None);
                    self.d2d_ctx.FillRoundedRectangle(&clip, &self.accent_brush);
                }
            }
        }
    }

    fn draw_timer_slide(&self, state: &NotchState, pill: PillRect, scale: f32, alpha: f32) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = TimerPaneLayout::compute(pill, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        let pulse = if state.timer_finished {
            let elapsed = state
                .timer_finished_at
                .map(|at| at.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            0.5 + 0.5 * (elapsed * std::f32::consts::PI * 2.5).cos()
        } else {
            0.0
        };

        // Subtle pulsing accent border when the countdown finishes.
        if state.timer_finished {
            let alert_rect = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(PillRect {
                    left: pill.left + 10.0 * scale,
                    top: pill.top + 8.0 * scale,
                    right: pill.right - 10.0 * scale,
                    bottom: pill.bottom - 8.0 * scale,
                }),
                radiusX: 16.0 * scale,
                radiusY: 16.0 * scale,
            };
            self.set_accent(1.0, 0.36, 0.30, (0.28 + 0.52 * pulse) * alpha);
            unsafe {
                self.d2d_ctx.DrawRoundedRectangle(
                    &alert_rect,
                    &self.accent_brush,
                    (1.6 * scale).max(1.0),
                    None,
                );
            }
        }

        // Big clean `MM:SS` (or `H:MM:SS`) countdown.
        let time_w: Vec<u16> = state.timer_display_text().encode_utf16().collect();
        if state.timer_finished {
            self.set_accent(1.0, 0.44 + 0.36 * pulse, 0.38 + 0.32 * pulse, (0.55 + 0.45 * pulse) * alpha);
        } else {
            self.set_accent(1.0, 1.0, 1.0, 0.96 * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawText(
                &time_w,
                &tf.timer_display,
                &to_d2d_rect(layout.display_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Thin elapsed-progress line under the display.
        let track = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.progress_rect),
            radiusX: 1.0 * scale,
            radiusY: 1.0 * scale,
        };
        self.set_accent(1.0, 1.0, 1.0, 0.12 * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&track, &self.accent_brush);
        }
        if state.timer_finished {
            self.set_accent(1.0, 0.36, 0.30, (0.45 + 0.50 * pulse) * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&track, &self.accent_brush);
            }
        } else if state.timer_total_secs > 0 {
            let remaining = state.timer_remaining_now();
            let frac = safe_clamp_f32(
                1.0 - remaining as f32 / state.timer_total_secs as f32,
                0.0,
                1.0,
            );
            if frac > 0.001 {
                let mut filled = to_d2d_rect(layout.progress_rect);
                filled.right = filled.left + (filled.right - filled.left) * frac;
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: filled,
                    radiusX: 1.0 * scale,
                    radiusY: 1.0 * scale,
                };
                if state.timer_running {
                    // Soft warm amber while counting down.
                    self.set_accent(0.96, 0.72, 0.34, 0.88 * alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, 0.82 * alpha);
                }
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&fill_rr, &self.accent_brush);
                }
            }
        }

        // Symmetrical adjuster row: `-5m  -1m  -30s  ·  +30s  +1m  +5m` (typographic-first, no borders).
        let can_adjust = !state.timer_running;
        for (i, rect) in layout.adjust_rects.iter().enumerate() {
            let delta = TIMER_ADJUST_DELTAS_SECS.get(i).copied().unwrap_or(30);
            let hovered = can_adjust && state.hovered_timer_btn == Some(TimerHit::Adjust(delta));
            if hovered {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(*rect),
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.06 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }
            let sign = if delta < 0 { "-" } else { "+" };
            let mag = delta.unsigned_abs();
            let label_str = if mag >= 60 {
                format!("{sign}{}m", mag / 60)
            } else {
                format!("{sign}{mag}s")
            };
            let label: Vec<u16> = label_str.encode_utf16().collect();
            let text_a = if !can_adjust {
                0.22
            } else if hovered {
                0.96
            } else {
                0.56
            };
            self.set_accent(1.0, 1.0, 1.0, text_a * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &label,
                    &tf.compact_date_centered,
                    &to_d2d_rect(*rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        // Subtle center dot `·` between decrement and increment groups.
        let div_cy = (layout.adjust_divider_top + layout.adjust_divider_bottom) * 0.5;
        let dot_r = 1.5 * scale;
        self.set_accent(1.0, 1.0, 1.0, (if can_adjust { 0.24 } else { 0.10 }) * alpha);
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: layout.adjust_divider_x,
                        y: div_cy,
                    },
                    radiusX: dot_r,
                    radiusY: dot_r,
                },
                &self.accent_brush,
            );
        }

        // Light preset row: `5m  15m  25m` (no pill background; active uses crisp text + short underline).
        for (i, rect) in layout.preset_rects.iter().enumerate() {
            let secs = TIMER_PRESETS_SECS.get(i).copied().unwrap_or(300);
            let selected = state.timer_total_secs == secs;
            let hovered = state.hovered_timer_btn == Some(TimerHit::Preset(secs));
            let label: Vec<u16> = format!("{}m", secs / 60).encode_utf16().collect();
            let text_a = if selected {
                0.95
            } else if hovered {
                0.78
            } else {
                0.42
            };
            self.set_accent(1.0, 1.0, 1.0, text_a * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &label,
                    &tf.compact_date_centered,
                    &to_d2d_rect(*rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if selected {
                let pcx = (rect.left + rect.right) * 0.5;
                let line_half_w = 8.0 * scale;
                let line_y = rect.bottom - 1.5 * scale;
                let ul = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pcx - line_half_w,
                        top: line_y - 0.7 * scale,
                        right: pcx + line_half_w,
                        bottom: line_y + 0.7 * scale,
                    },
                    radiusX: 0.7 * scale,
                    radiusY: 0.7 * scale,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.85 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&ul, &self.accent_brush);
                }
            }
        }

        // Primary action button (left): the only solid white pill (`Start`/`Pause`/`Resume`).
        let remaining_now = state.timer_remaining_now();
        let is_paused = !state.timer_running
            && !state.timer_finished
            && remaining_now > 0
            && remaining_now < state.timer_total_secs;
        let can_start = state.timer_running || state.timer_finished || remaining_now > 0;
        let start_hover = can_start && state.hovered_timer_btn == Some(TimerHit::StartPause);
        let start_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.start_pause_rect),
            radiusX: 14.0 * scale,
            radiusY: 14.0 * scale,
        };
        let (start_label, start_text_rgb, start_bg_a) = if state.timer_running {
            ("Pause", 0.04, if start_hover { 1.0 } else { 0.92 })
        } else if is_paused {
            ("Resume", 0.04, if start_hover { 1.0 } else { 0.92 })
        } else if state.timer_finished {
            ("Restart", 0.95, if start_hover { 0.08 } else { 0.0 })
        } else if remaining_now == 0 {
            ("Start", 0.55, 0.08)
        } else {
            ("Start", 0.04, if start_hover { 1.0 } else { 0.92 })
        };
        if start_bg_a > 0.001 {
            self.set_accent(1.0, 1.0, 1.0, start_bg_a * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&start_rr, &self.accent_brush);
            }
        }
        let start_w: Vec<u16> = start_label.encode_utf16().collect();
        self.set_accent(start_text_rgb, start_text_rgb, start_text_rgb, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &start_w,
                &tf.compact_date_centered,
                &to_d2d_rect(layout.start_pause_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Right button (red accent): plain soft-red text `Reset` normally, solid red `Stop` when ringing.
        let reset_hover = state.hovered_timer_btn == Some(TimerHit::Reset);
        let reset_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.reset_rect),
            radiusX: 14.0 * scale,
            radiusY: 14.0 * scale,
        };
        if state.timer_finished {
            self.set_accent(
                0.92,
                0.24,
                0.22,
                (if reset_hover { 1.0 } else { 0.88 }) * alpha,
            );
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&reset_rr, &self.accent_brush);
            }
            let stop_w: Vec<u16> = "Stop".encode_utf16().collect();
            self.set_accent(1.0, 1.0, 1.0, 0.98 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &stop_w,
                    &tf.compact_date_centered,
                    &to_d2d_rect(layout.reset_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else {
            if reset_hover {
                self.set_accent(0.92, 0.30, 0.28, 0.10 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&reset_rr, &self.accent_brush);
                }
            }
            let reset_w: Vec<u16> = "Reset".encode_utf16().collect();
            self.set_accent(
                0.96,
                0.50,
                0.46,
                (if reset_hover { 0.96 } else { 0.72 }) * alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &reset_w,
                    &tf.compact_date_centered,
                    &to_d2d_rect(layout.reset_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    fn draw_notepad_slide(&self, state: &NotchState, pill: PillRect, scale: f32, alpha: f32) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = NotepadPaneLayout::compute(pill, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        let title_w: Vec<u16> = "Notes".encode_utf16().collect();
        self.set_accent(0.97, 0.98, 0.99, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &title_w,
                &tf.title,
                &to_d2d_rect(layout.title_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        if state.notepad_editing {
            let hint_w: Vec<u16> = "Esc to finish".encode_utf16().collect();
            let hint_rect = D2D_RECT_F {
                left: layout.title_rect.right - 110.0 * scale,
                top: layout.title_rect.top,
                right: layout.title_rect.right,
                bottom: layout.title_rect.bottom,
            };
            self.set_accent(0.52, 0.66, 0.86, 0.78 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &hint_w,
                    &tf.spotlight_subtitle,
                    &hint_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Dark body card (matches the TodoList card treatment) with subtle slate-blue focus ring.
        let body_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.body_rect),
            radiusX: 12.0 * scale,
            radiusY: 12.0 * scale,
        };
        let body_fill = if state.notepad_body_hovered || state.notepad_editing {
            0.075
        } else {
            0.055
        };
        self.set_accent(1.0, 1.0, 1.0, body_fill * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&body_rr, &self.accent_brush);
        }
        if state.notepad_editing {
            self.set_accent(0.52, 0.66, 0.86, 0.42 * alpha);
        } else {
            self.set_accent(1.0, 1.0, 1.0, body_fill * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &body_rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        let pad = 12.0 * scale;
        let line_h = 17.0 * scale;
        let text_left = layout.body_rect.left + pad;
        let text_w = (layout.body_rect.width() - pad * 2.0).max(8.0 * scale);
        let max_lines =
            (((layout.body_rect.height() - pad * 2.0) / line_h).floor() as usize).max(1);
        let lines: Vec<&str> = state.notepad_text.split('\n').collect();
        let start = lines.len().saturating_sub(max_lines);
        let visible = &lines[start..];

        if state.notepad_text.is_empty() && !state.notepad_editing {
            let hint: Vec<u16> = "Click to type…".encode_utf16().collect();
            self.set_accent(1.0, 1.0, 1.0, 0.35 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &hint,
                    &tf.artist,
                    &to_d2d_rect(layout.body_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        for (i, line) in visible.iter().enumerate() {
            let y0 = layout.body_rect.top + pad + i as f32 * line_h;
            let line_rect = D2D_RECT_F {
                left: text_left,
                top: y0,
                right: text_left + text_w,
                bottom: y0 + line_h,
            };
            let wide: Vec<u16> = line.encode_utf16().collect();
            self.set_accent(1.0, 1.0, 1.0, 0.88 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &wide,
                    &tf.artist,
                    &line_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Steady caret at the end of the last visible line while editing.
        if state.notepad_editing {
            let last_i = visible.len().saturating_sub(1);
            let last_line = visible.last().copied().unwrap_or("");
            let y0 = layout.body_rect.top + pad + last_i as f32 * line_h;
            let mut caret_x = text_left;
            let wide: Vec<u16> = last_line.encode_utf16().collect();
            if let Ok(text_layout) = unsafe {
                self.dwrite_factory.CreateTextLayout(
                    &wide,
                    &tf.artist,
                    text_w,
                    line_h,
                )
            } {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                if unsafe { text_layout.GetMetrics(&mut metrics) }.is_ok() {
                    caret_x += metrics.widthIncludingTrailingWhitespace.min(text_w);
                }
            }
            self.set_accent(1.0, 1.0, 1.0, 0.90 * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: caret_x + 1.0 * scale,
                        y: y0 + 2.0 * scale,
                    },
                    Vector2 {
                        x: caret_x + 1.0 * scale,
                        y: y0 + line_h - 2.0 * scale,
                    },
                    &self.accent_brush,
                    (1.2 * scale).max(1.0),
                    None,
                );
            }
        }
    }

    fn draw_clipboard_slide(&self, state: &NotchState, pill: PillRect, scale: f32, alpha: f32) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = ClipboardPaneLayout::compute(pill, state, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        let title_w: Vec<u16> = "Clipboard".encode_utf16().collect();
        self.set_accent(0.97, 0.98, 0.99, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &title_w,
                &tf.title,
                &to_d2d_rect(layout.title_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Clear-history outline button.
        let clear_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.clear_rect),
            radiusX: 7.0 * scale,
            radiusY: 7.0 * scale,
        };
        self.set_accent(1.0, 1.0, 1.0, 0.30 * alpha);
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&clear_rr, &self.accent_brush, (1.0 * scale).max(1.0), None);
        }
        let clear_w: Vec<u16> = "Clear".encode_utf16().collect();
        self.set_accent(1.0, 1.0, 1.0, 0.65 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &clear_w,
                &tf.compact_date_centered,
                &to_d2d_rect(layout.clear_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let shelf_label: Vec<u16> = "File Shelf".encode_utf16().collect();
        self.set_accent(1.0, 1.0, 1.0, 0.62 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &shelf_label,
                &tf.artist,
                &to_d2d_rect(layout.file_shelf_label_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        if let Some((message, at)) = &state.file_shelf_feedback {
            if at.elapsed().as_millis() < 2200 {
                let feedback: Vec<u16> = message.encode_utf16().collect();
                let feedback_rect = D2D_RECT_F {
                    left: layout.file_shelf_label_rect.left + 90.0 * scale,
                    top: layout.file_shelf_label_rect.top,
                    right: layout.file_shelf_label_rect.right,
                    bottom: layout.file_shelf_label_rect.bottom,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.5 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &feedback,
                        &tf.artist,
                        &feedback_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
        let drag_active = state.drag_hover_active;

        // Header drag hint pinned to the right edge of the shelf label: a small tray glyph
        // plus a dim caption so the shelf body stays free for the file rows. It only shows
        // once the shelf holds files; an empty shelf advertises the drop zone in its own card.
        if !state.file_shelf.is_empty() {
            let header_hint_text: Vec<u16> = if drag_active {
                "Drop to add to shelf"
            } else {
                "Drag & drop"
            }
            .encode_utf16()
            .collect();
            let header_hint_icon = 10.0 * scale;
            let header_hint_gap = 5.0 * scale;
            let header_rect = layout.file_shelf_label_rect;
            let header_hint_max_w =
                (header_rect.width() - header_hint_icon - header_hint_gap).max(0.0);
            let header_hint_text_w = self
                .measure_text_width_px(
                    &header_hint_text,
                    &tf.compact_date,
                    header_hint_max_w.max(1.0),
                    header_rect.height().max(1.0),
                )
                // Coarse per-character estimate keeps the hint visible if creation fails.
                .unwrap_or_else(|| header_hint_text.len() as f32 * 5.6 * scale)
                .clamp(0.0, header_hint_max_w);
            let header_hint_left = (header_rect.right
                - (header_hint_icon + header_hint_gap + header_hint_text_w))
                .max(header_rect.left);
            if drag_active {
                self.set_accent(0.46, 0.72, 1.0, 0.92 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.42 * alpha);
            }
            self.draw_drop_tray_icon(
                Vector2 {
                    x: header_hint_left + header_hint_icon * 0.5,
                    y: (header_rect.top + header_rect.bottom) * 0.5,
                },
                header_hint_icon,
                (1.15 * scale).max(1.0),
            );
            if header_hint_text_w > 0.0 {
                let header_hint_rect = D2D_RECT_F {
                    left: header_hint_left + header_hint_icon + header_hint_gap,
                    top: header_rect.top,
                    right: header_rect.right,
                    bottom: header_rect.bottom,
                };
                unsafe {
                    self.d2d_ctx.DrawText(
                        &header_hint_text,
                        &tf.compact_date,
                        &header_hint_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        if drag_active && !state.file_shelf.is_empty() {
            // Soft blue outline around the populated shelf while a drop is imminent.
            let shelf_bottom = layout
                .file_row_rects
                .last()
                .map(|(_, rect)| rect.bottom)
                .unwrap_or(layout.file_shelf_label_rect.bottom);
            let highlight = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: layout.file_shelf_label_rect.left - 3.0 * scale,
                    top: layout.file_shelf_label_rect.top - 2.0 * scale,
                    right: layout.file_shelf_label_rect.right + 3.0 * scale,
                    bottom: shelf_bottom + 2.0 * scale,
                },
                radiusX: 7.0 * scale,
                radiusY: 7.0 * scale,
            };
            self.set_accent(0.46, 0.72, 1.0, 0.70 * alpha);
            unsafe {
                self.d2d_ctx.DrawRoundedRectangle(
                    &highlight,
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    None,
                );
            }
        }

        // File Shelf empty state: dashed low-contrast card holding the vector drop glyph and
        // a centred caption; both switch to soft blue while files hover the notch.
        if state.file_shelf.is_empty() {
            let empty = layout.file_shelf_empty_rect;
            let empty_rounded = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(empty),
                radiusX: 10.0 * scale,
                radiusY: 10.0 * scale,
            };
            if drag_active {
                self.set_accent(0.46, 0.72, 1.0, 0.10 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&empty_rounded, &self.accent_brush);
                }
                self.set_accent(0.46, 0.72, 1.0, 0.80 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.16 * alpha);
            }
            unsafe {
                self.d2d_ctx.DrawRoundedRectangle(
                    &empty_rounded,
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    self.dash_stroke_style.as_ref(),
                );
            }

            let empty_icon = 16.0 * scale;
            let empty_icon_y = empty.top + 15.0 * scale;
            if drag_active {
                self.set_accent(0.58, 0.80, 1.0, 0.95 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.44 * alpha);
            }
            self.draw_drop_tray_icon(
                Vector2 {
                    x: (empty.left + empty.right) * 0.5,
                    y: empty_icon_y,
                },
                empty_icon,
                (1.4 * scale).max(1.0),
            );

            let empty_caption: Vec<u16> = if drag_active {
                "Drop to add to shelf"
            } else {
                "Drag & drop files"
            }
            .encode_utf16()
            .collect();
            let empty_caption_rect = D2D_RECT_F {
                left: empty.left + 6.0 * scale,
                top: empty_icon_y + empty_icon * 0.5 + 2.0 * scale,
                right: empty.right - 6.0 * scale,
                bottom: empty.bottom - 3.0 * scale,
            };
            if drag_active {
                self.set_accent(0.58, 0.80, 1.0, 0.92 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.38 * alpha);
            }
            unsafe {
                self.d2d_ctx.DrawText(
                    &empty_caption,
                    &tf.compact_date_centered,
                    &empty_caption_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        for ((idx, rect), (_, remove_rect)) in layout
            .file_row_rects
            .iter()
            .zip(layout.file_remove_rects.iter())
        {
            let Some(item) = state.file_shelf.get(*idx) else {
                continue;
            };
            let hovered = state.file_shelf_hovered == Some(*idx);
            let row_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(*rect),
                radiusX: 6.0 * scale,
                radiusY: 6.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, (if hovered { 0.12 } else { 0.055 }) * alpha);
            unsafe { self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush) };

            let exists = item.path.exists();
            let mut label = if item.is_folder {
                format!("[Folder] {}", item.name)
            } else {
                item.name.clone()
            };
            if !exists {
                label.push_str("  (missing)");
            } else if let Some(size) = item.size_bytes {
                label.push_str(&format!("  {} B", size));
            }
            let label_w: Vec<u16> = label.encode_utf16().collect();
            let label_rect = D2D_RECT_F {
                left: rect.left + 9.0 * scale,
                top: rect.top,
                right: remove_rect.left - 4.0 * scale,
                bottom: rect.bottom,
            };
            self.set_accent(1.0, 1.0, 1.0, (if exists { 0.84 } else { 0.42 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &label_w,
                    &tf.artist,
                    &label_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let remove_w: Vec<u16> = "x".encode_utf16().collect();
            let remove_text_rect = D2D_RECT_F {
                left: remove_rect.left,
                top: remove_rect.top,
                right: remove_rect.right,
                bottom: remove_rect.bottom,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.62 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &remove_w,
                    &tf.compact_date_centered,
                    &remove_text_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        if state.clipboard_history.is_empty() {
            // The shelf empty state already advertises dropped files, so only the
            // clipboard list itself needs a placeholder here.
            let hint_text = "No clipboard text yet";
            let hint: Vec<u16> = hint_text.encode_utf16().collect();
            let hint_top = if state.file_shelf.is_empty() {
                layout.file_shelf_empty_rect.bottom + 8.0 * scale
            } else {
                layout.file_shelf_label_rect.bottom + 55.0 * scale
            };
            let hint_rect = D2D_RECT_F {
                left: pill.left + 36.0 * scale,
                top: hint_top,
                right: pill.right - 36.0 * scale,
                bottom: pill.bottom - 32.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.35 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &hint,
                    &tf.artist,
                    &hint_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            return;
        }

        let copied_fresh = state
            .clipboard_copied
            .is_some_and(|(_, at)| Instant::now().duration_since(at).as_millis() < 1200);

        for (idx, rect) in &layout.row_rects {
            let Some(text) = state.clipboard_history.get(*idx) else {
                continue;
            };
            let hovered = state.clipboard_hovered == Some(*idx);
            let rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(*rect),
                radiusX: 8.0 * scale,
                radiusY: 8.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, (if hovered { 0.10 } else { 0.045 }) * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
            }

            let is_copied = copied_fresh
                && state.clipboard_copied.is_some_and(|(ci, _)| ci == *idx);
            let text_right = if is_copied {
                rect.right - 64.0 * scale
            } else {
                rect.right - 12.0 * scale
            };
            let text_rect = D2D_RECT_F {
                left: rect.left + 12.0 * scale,
                top: rect.top,
                right: text_right,
                bottom: rect.bottom,
            };
            let wide: Vec<u16> = text.encode_utf16().collect();
            self.set_accent(1.0, 1.0, 1.0, (if hovered { 0.95 } else { 0.80 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &wide,
                    &tf.artist,
                    &text_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if is_copied {
                // Small check mark + "Copied" badge on the right edge (soft-blue muted feedback).
                let cy = (rect.top + rect.bottom) * 0.5;
                let ck_x = rect.right - 56.0 * scale;
                self.set_accent(0.46, 0.72, 1.0, 0.92 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: ck_x, y: cy },
                        Vector2 {
                            x: ck_x + 2.5 * scale,
                            y: cy + 2.5 * scale,
                        },
                        &self.accent_brush,
                        (1.4 * scale).max(1.0),
                        None,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: ck_x + 2.5 * scale,
                            y: cy + 2.5 * scale,
                        },
                        Vector2 {
                            x: ck_x + 7.0 * scale,
                            y: cy - 3.0 * scale,
                        },
                        &self.accent_brush,
                        (1.4 * scale).max(1.0),
                        None,
                    );
                }
                let badge: Vec<u16> = "Copied".encode_utf16().collect();
                let badge_rect = D2D_RECT_F {
                    left: ck_x + 10.0 * scale,
                    top: rect.top,
                    right: rect.right - 8.0 * scale,
                    bottom: rect.bottom,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.85 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &badge,
                        &tf.spotlight_subtitle,
                        &badge_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }

    fn draw_tasks_slide(
        &self,
        state: &NotchState,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = TasksPaneLayout::compute(pill, state, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        let cal_t = safe_clamp_f32(state.calendar_progress, 0.0, 1.0);

        // Green accent `#22C55E`
        const GREEN_R: f32 = 34.0 / 255.0;
        const GREEN_G: f32 = 197.0 / 255.0;
        const GREEN_B: f32 = 94.0 / 255.0;

        // 1. Left Column Title: "Todo" (white) + "List" (#22C55E), positioned cleanly inside
        //    the left content area below the shared top status strip and above `X/Y`.
        let todo_rect = D2D_RECT_F {
            left: layout.header_brand_rect.left,
            top: layout.header_brand_rect.top,
            right: layout.header_brand_rect.left + 38.0 * scale,
            bottom: layout.header_brand_rect.bottom,
        };
        let list_rect = D2D_RECT_F {
            left: todo_rect.right - 2.0 * scale,
            top: layout.header_brand_rect.top,
            right: layout.header_brand_rect.right,
            bottom: layout.header_brand_rect.bottom,
        };
        let todo_w: Vec<u16> = "Todo".encode_utf16().collect();
        let list_w: Vec<u16> = "List".encode_utf16().collect();
        self.set_accent(0.97, 0.98, 0.99, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &todo_w,
                &tf.title,
                &todo_rect,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        self.set_accent(GREEN_R, GREEN_G, GREEN_B, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &list_w,
                &tf.title,
                &list_rect,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let done = state.tasks.done_count();
        let total = state.tasks.total_count();

        // Calendar header right: segmented pill "Week | Month" (fades in when `calendar_progress > 0.05`)
        if cal_t > 0.05 {
            let cal_alpha = alpha * smoothstep(cal_t);
            let seg_outer = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: layout.week_btn_rect.left,
                    top: layout.week_btn_rect.top,
                    right: layout.month_btn_rect.right,
                    bottom: layout.month_btn_rect.bottom,
                },
                radiusX: 9.0 * scale,
                radiusY: 9.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.08 * cal_alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&seg_outer, &self.accent_brush);
            }

            let active_seg = match state.calendar_view_mode {
                CalendarViewMode::Week => layout.week_btn_rect,
                CalendarViewMode::Month => layout.month_btn_rect,
            };
            let active_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(active_seg),
                radiusX: 8.0 * scale,
                radiusY: 8.0 * scale,
            };
            self.set_accent(GREEN_R, GREEN_G, GREEN_B, 0.85 * cal_alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&active_rr, &self.accent_brush);
            }

            let week_w: Vec<u16> = "Week".encode_utf16().collect();
            let month_w: Vec<u16> = "Month".encode_utf16().collect();
            self.set_accent(
                1.0,
                1.0,
                1.0,
                (if state.calendar_view_mode == CalendarViewMode::Week {
                    0.98
                } else {
                    0.65
                }) * cal_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &week_w,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.week_btn_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.set_accent(
                1.0,
                1.0,
                1.0,
                (if state.calendar_view_mode == CalendarViewMode::Month {
                    0.98
                } else {
                    0.65
                }) * cal_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &month_w,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.month_btn_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 2. Left Column: Large "X/Y" + Lyrics-style Calendar toggle button + "Task Done Today"
        let kpi_text = format!("{done}/{total}");
        let kpi_w: Vec<u16> = kpi_text.encode_utf16().collect();
        self.set_accent(0.98, 0.98, 1.0, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &kpi_w,
                &tf.tasks_kpi,
                &to_d2d_rect(layout.kpi_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Calendar toggle button matching the Lyrics toggle visual pattern:
        // - Closed (`cal_t == 0`): plain light icon without solid circle (subtle hover gray only).
        // - Open (`cal_t -> 1`): smooth dark-gray circular badge + hairline rim around white icon.
        let cal_cx = (layout.calendar_icon_rect.left + layout.calendar_icon_rect.right) * 0.5;
        let cal_cy = (layout.calendar_icon_rect.top + layout.calendar_icon_rect.bottom) * 0.5;
        let cal_rad = (layout.calendar_icon_rect.width() * 0.5).max(8.0 * scale);
        let cal_hovered = state.calendar_toggle_hovered;
        let cal_smooth = smoothstep(cal_t);

        if cal_hovered && cal_smooth < 0.99 {
            let hover_alpha = 0.14 * (1.0 - cal_smooth) * alpha;
            if hover_alpha > 0.005 {
                self.set_accent(1.0, 1.0, 1.0, hover_alpha);
                unsafe {
                    self.d2d_ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: cal_cx,
                                y: cal_cy,
                            },
                            radiusX: cal_rad,
                            radiusY: cal_rad,
                        },
                        &self.accent_brush,
                    );
                }
            }
        }

        if cal_smooth > 0.01 {
            let active_fill_alpha = (if cal_hovered { 0.96 } else { 0.86 }) * cal_smooth * alpha;
            self.set_accent(0.24, 0.25, 0.28, active_fill_alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: cal_cx,
                            y: cal_cy,
                        },
                        radiusX: cal_rad,
                        radiusY: cal_rad,
                    },
                    &self.accent_brush,
                );
            }
            self.set_accent(1.0, 1.0, 1.0, 0.18 * cal_smooth * alpha);
            unsafe {
                self.d2d_ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: cal_cx,
                            y: cal_cy,
                        },
                        radiusX: (cal_rad - 0.5).max(1.0),
                        radiusY: (cal_rad - 0.5).max(1.0),
                    },
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    None,
                );
            }
        }

        // Calendar vector glyph (white/light-gray when closed, crisp white when active/hovered)
        let gw = 13.0 * scale;
        let gh = 11.5 * scale;
        let gx0 = cal_cx - gw * 0.5;
        let gy0 = cal_cy - gh * 0.5 + 1.0 * scale;
        let cal_box = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: gx0,
                top: gy0,
                right: gx0 + gw,
                bottom: gy0 + gh,
            },
            radiusX: 2.0 * scale,
            radiusY: 2.0 * scale,
        };
        let glyph_stroke = (1.4 * scale).max(1.0);
        let glyph_alpha = if cal_hovered {
            0.96
        } else {
            0.70 + 0.26 * cal_smooth
        };
        self.set_accent(0.95, 0.96, 0.98, glyph_alpha * alpha);
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&cal_box, &self.accent_brush, glyph_stroke, None);
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: gx0,
                    y: gy0 + 3.6 * scale,
                },
                Vector2 {
                    x: gx0 + gw,
                    y: gy0 + 3.6 * scale,
                },
                &self.accent_brush,
                glyph_stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: gx0 + 3.5 * scale,
                    y: gy0 - 2.0 * scale,
                },
                Vector2 {
                    x: gx0 + 3.5 * scale,
                    y: gy0 + 1.2 * scale,
                },
                &self.accent_brush,
                glyph_stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: gx0 + gw - 3.5 * scale,
                    y: gy0 - 2.0 * scale,
                },
                Vector2 {
                    x: gx0 + gw - 3.5 * scale,
                    y: gy0 + 1.2 * scale,
                },
                &self.accent_brush,
                glyph_stroke,
                None,
            );
        }

        // Subtitle "Task Done Today"
        let sub_w: Vec<u16> = "Task Done Today".encode_utf16().collect();
        self.set_accent(0.74, 0.76, 0.82, 0.78 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &sub_w,
                &tf.spotlight_subtitle,
                &to_d2d_rect(layout.kpi_subtitle_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Bottom Left Pill Buttons: "+ Add Task" & "Edit Task"
        let add_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.add_btn_rect),
            radiusX: 14.0 * scale,
            radiusY: 14.0 * scale,
        };
        self.set_accent(
            1.0,
            1.0,
            1.0,
            (if state.is_adding_task { 0.22 } else { 0.10 }) * alpha,
        );
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&add_rr, &self.accent_brush);
        }
        let add_lbl: Vec<u16> = (if state.is_adding_task {
            "Cancel"
        } else {
            "+ Add Task"
        })
        .encode_utf16()
        .collect();
        self.set_accent(0.95, 0.96, 0.98, 0.92 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &add_lbl,
                &tf.spotlight_badge,
                &to_d2d_rect(layout.add_btn_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let edit_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.edit_btn_rect),
            radiusX: 14.0 * scale,
            radiusY: 14.0 * scale,
        };
        self.set_accent(
            1.0,
            1.0,
            1.0,
            (if state.is_editing_tasks { 0.22 } else { 0.10 }) * alpha,
        );
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&edit_rr, &self.accent_brush);
        }
        let edit_lbl: Vec<u16> = (if state.is_editing_tasks {
            "Done Edit"
        } else {
            "Edit Task"
        })
        .encode_utf16()
        .collect();
        self.set_accent(0.95, 0.96, 0.98, 0.92 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &edit_lbl,
                &tf.spotlight_badge,
                &to_d2d_rect(layout.edit_btn_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // 3. Middle/Right Rounded Dark Task Card (`#111317`)
        let card_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.task_card_rect),
            radiusX: 12.0 * scale,
            radiusY: 12.0 * scale,
        };
        self.set_accent(17.0 / 255.0, 19.0 / 255.0, 23.0 / 255.0, 0.96 * alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&card_rr, &self.accent_brush);
        }
        self.set_accent(1.0, 1.0, 1.0, 0.06 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &card_rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        // Inline Add Task composer inside card
        if state.is_adding_task {
            if let Some(inp) = layout.input_rect {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(inp),
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                self.set_accent(1.0, 1.0, 1.0, 0.08 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
                self.set_accent(GREEN_R, GREEN_G, GREEN_B, 0.65 * alpha);
                unsafe {
                    self.d2d_ctx.DrawRoundedRectangle(
                        &rr,
                        &self.accent_brush,
                        (1.0 * scale).max(1.0),
                        None,
                    );
                }
                let text_rect = D2D_RECT_F {
                    left: inp.left + 7.0 * scale,
                    top: inp.top,
                    right: (inp.right - 7.0 * scale).max(inp.left + 7.0 * scale),
                    bottom: inp.bottom,
                };
                let (txt, col_a) = if state.new_task_title.is_empty() {
                    ("Type task title + Enter...".to_owned(), 0.45 * alpha)
                } else {
                    (format!("{}|", state.new_task_title), 0.96 * alpha)
                };
                let wide: Vec<u16> = txt.encode_utf16().collect();
                self.set_accent(0.96, 0.97, 0.99, col_a);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.spotlight_subtitle,
                        &text_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            for (idx, sw) in layout.swatch_rects.iter().enumerate() {
                let hex = TASK_COLOR_PALETTE.get(idx).copied().unwrap_or("#30D158");
                let [r, g, b] = parse_hex_rgb(hex);
                let cx = (sw.left + sw.right) * 0.5;
                let cy = (sw.top + sw.bottom) * 0.5;
                let rad = (sw.width() * 0.5).max(3.0 * scale);
                self.set_accent(r, g, b, alpha);
                unsafe {
                    self.d2d_ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: cx, y: cy },
                            radiusX: rad,
                            radiusY: rad,
                        },
                        &self.accent_brush,
                    );
                }
                if idx == state.new_task_color_index {
                    self.set_accent(1.0, 1.0, 1.0, 0.95 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cx, y: cy },
                                radiusX: rad + 1.5 * scale,
                                radiusY: rad + 1.5 * scale,
                            },
                            &self.accent_brush,
                            (1.2 * scale).max(1.0),
                            None,
                        );
                    }
                }
            }

            if let (Some(dp), Some(dl), Some(dn), Some(sv)) = (
                layout.date_prev_rect,
                layout.date_label_rect,
                layout.date_next_rect,
                layout.save_btn_rect,
            ) {
                self.set_accent(0.85, 0.87, 0.92, 0.82 * alpha);
                let lt: Vec<u16> = "<".encode_utf16().collect();
                let gt: Vec<u16> = ">".encode_utf16().collect();
                let dt: Vec<u16> = state.new_task_due_date.encode_utf16().collect();
                unsafe {
                    self.d2d_ctx.DrawText(
                        &lt,
                        &tf.spotlight_badge,
                        &to_d2d_rect(dp),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    self.d2d_ctx.DrawText(
                        &dt,
                        &tf.spotlight_badge,
                        &to_d2d_rect(dl),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    self.d2d_ctx.DrawText(
                        &gt,
                        &tf.spotlight_badge,
                        &to_d2d_rect(dn),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let save_bg = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(sv),
                    radiusX: 5.0 * scale,
                    radiusY: 5.0 * scale,
                };
                self.set_accent(GREEN_R, GREEN_G, GREEN_B, 0.90 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&save_bg, &self.accent_brush);
                }
                let sv_lbl: Vec<u16> = "Save".encode_utf16().collect();
                self.set_accent(1.0, 1.0, 1.0, alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &sv_lbl,
                        &tf.spotlight_badge,
                        &to_d2d_rect(sv),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        // Scrollable Task Rows inside `#111317` card
        let all_visible = state.visible_tasks();
        let scroll = state
            .task_scroll_offset
            .min(all_visible.len().saturating_sub(1));
        if all_visible.is_empty() {
            let empty_rect = D2D_RECT_F {
                left: layout.task_card_rect.left + 12.0 * scale,
                top: layout.task_card_rect.top
                    + (if state.is_adding_task { 56.0 } else { 22.0 }) * scale,
                right: (layout.task_card_rect.right - 12.0 * scale)
                    .max(layout.task_card_rect.left + 20.0 * scale),
                bottom: layout.task_card_rect.bottom - 8.0 * scale,
            };
            let msg: Vec<u16> = "No tasks — click + Add Task".encode_utf16().collect();
            self.set_accent(0.75, 0.77, 0.82, 0.45 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &msg,
                    &tf.spotlight_subtitle,
                    &empty_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else {
            for (item, &(_id, row_rect, del_rect)) in
                all_visible.iter().skip(scroll).zip(layout.row_rects.iter())
            {
                let row_bg = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(row_rect),
                    radiusX: 7.0 * scale,
                    radiusY: 7.0 * scale,
                };
                if item.done {
                    // Subtle dark green completed row highlight (`#0E2A1A`)
                    self.set_accent(14.0 / 255.0, 42.0 / 255.0, 26.0 / 255.0, 0.92 * alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, 0.04 * alpha);
                }
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&row_bg, &self.accent_brush);
                }

                // Checkbox circle: solid blue with white checkmark when done; colored hollow ring when open
                let cb_cx = row_rect.left + 12.0 * scale;
                let cb_cy = (row_rect.top + row_rect.bottom) * 0.5;
                let cb_r = 6.0 * scale;
                if item.done {
                    self.set_accent(10.0 / 255.0, 132.0 / 255.0, 1.0, alpha);
                    unsafe {
                        self.d2d_ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cb_cx, y: cb_cy },
                                radiusX: cb_r,
                                radiusY: cb_r,
                            },
                            &self.accent_brush,
                        );
                    }
                    // White checkmark
                    self.set_accent(1.0, 1.0, 1.0, alpha);
                    let ck = (1.5 * scale).max(1.0);
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: cb_cx - 2.8 * scale,
                                y: cb_cy + 0.2 * scale,
                            },
                            Vector2 {
                                x: cb_cx - 0.6 * scale,
                                y: cb_cy + 2.4 * scale,
                            },
                            &self.accent_brush,
                            ck,
                            None,
                        );
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: cb_cx - 0.6 * scale,
                                y: cb_cy + 2.4 * scale,
                            },
                            Vector2 {
                                x: cb_cx + 3.0 * scale,
                                y: cb_cy - 2.2 * scale,
                            },
                            &self.accent_brush,
                            ck,
                            None,
                        );
                    }
                } else {
                    let [r, g, b] = parse_hex_rgb(&item.color_hex);
                    self.set_accent(r, g, b, alpha);
                    unsafe {
                        self.d2d_ctx.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cb_cx, y: cb_cy },
                                radiusX: cb_r,
                                radiusY: cb_r,
                            },
                            &self.accent_brush,
                            (1.6 * scale).max(1.0),
                            None,
                        );
                    }
                }

                let text_left = row_rect.left + 25.0 * scale;
                let text_right = if state.is_editing_tasks {
                    (del_rect.left - 4.0 * scale).max(text_left + 12.0 * scale)
                } else {
                    (row_rect.right - 8.0 * scale).max(text_left + 12.0 * scale)
                };

                let (title_rect, time_rect_opt) = if item.time_range.is_some() {
                    (
                        D2D_RECT_F {
                            left: text_left,
                            top: row_rect.top + 2.0 * scale,
                            right: text_right,
                            bottom: row_rect.top + 18.0 * scale,
                        },
                        Some(D2D_RECT_F {
                            left: text_left,
                            top: row_rect.top + 17.0 * scale,
                            right: text_right,
                            bottom: row_rect.bottom - 2.0 * scale,
                        }),
                    )
                } else {
                    (
                        D2D_RECT_F {
                            left: text_left,
                            top: row_rect.top,
                            right: text_right,
                            bottom: row_rect.bottom,
                        },
                        None,
                    )
                };

                let title_w: Vec<u16> = item.title.encode_utf16().collect();
                self.set_accent(
                    0.95,
                    0.96,
                    0.98,
                    (if item.done { 0.48 } else { 0.94 }) * alpha,
                );
                unsafe {
                    self.d2d_ctx.DrawText(
                        &title_w,
                        &tf.spotlight_subtitle,
                        &title_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Strikethrough line for completed tasks
                if item.done {
                    let strike_y = (title_rect.top + title_rect.bottom) * 0.5;
                    let approx_w = ((item.title.chars().count() as f32) * 5.8 * scale)
                        .min((title_rect.right - title_rect.left).max(0.0));
                    if approx_w > 2.0 {
                        self.set_accent(0.75, 0.85, 0.78, 0.55 * alpha);
                        unsafe {
                            self.d2d_ctx.DrawLine(
                                Vector2 {
                                    x: title_rect.left,
                                    y: strike_y,
                                },
                                Vector2 {
                                    x: title_rect.left + approx_w,
                                    y: strike_y,
                                },
                                &self.accent_brush,
                                (1.0 * scale).max(1.0),
                                None,
                            );
                        }
                    }
                }

                // Optional time_range second line
                if let (Some(tr), Some(tr_rect)) = (item.time_range.as_deref(), time_rect_opt) {
                    let tr_w: Vec<u16> = tr.encode_utf16().collect();
                    self.set_accent(0.68, 0.72, 0.78, 0.62 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &tr_w,
                            &tf.seek_time_left,
                            &tr_rect,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                if state.is_editing_tasks {
                    let x_w: Vec<u16> = "×".encode_utf16().collect();
                    self.set_accent(0.95, 0.40, 0.38, 0.85 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &x_w,
                            &tf.spotlight_badge,
                            &to_d2d_rect(del_rect),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }

        // 4. Right Column: Thin Vertical Divider + Calendar Panel (fades in smoothly with `calendar_progress`)
        if cal_t > 0.05 {
            let cal_alpha = alpha * smoothstep(cal_t);
            self.set_accent(1.0, 1.0, 1.0, 0.10 * cal_alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: layout.divider_x,
                        y: layout.task_card_rect.top,
                    },
                    Vector2 {
                        x: layout.divider_x,
                        y: layout.task_card_rect.bottom,
                    },
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    None,
                );
            }

            let m_title: Vec<u16> = month_label(state.calendar_year, state.calendar_month)
                .encode_utf16()
                .collect();
            let lt: Vec<u16> = "‹".encode_utf16().collect();
            let gt: Vec<u16> = "›".encode_utf16().collect();
            self.set_accent(0.95, 0.96, 0.98, 0.92 * cal_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &lt,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.cal_prev_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                self.d2d_ctx.DrawText(
                    &m_title,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.cal_title_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                self.d2d_ctx.DrawText(
                    &gt,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.cal_next_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            const DOW: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];
            let cal_left = layout.cal_prev_rect.left;
            let cal_w = (layout.month_btn_rect.right - cal_left).max(70.0 * scale);
            let col_w = cal_w / 7.0;
            let dow_top = layout.cal_prev_rect.bottom + 2.0 * scale;
            self.set_accent(0.68, 0.72, 0.78, 0.65 * cal_alpha);
            for (i, label) in DOW.iter().enumerate() {
                let r = D2D_RECT_F {
                    left: cal_left + (i as f32) * col_w,
                    top: dow_top,
                    right: cal_left + ((i + 1) as f32) * col_w,
                    bottom: dow_top + 13.0 * scale,
                };
                let w: Vec<u16> = label.encode_utf16().collect();
                unsafe {
                    self.d2d_ctx.DrawText(
                        &w,
                        &tf.spotlight_badge,
                        &r,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let (ty, tm, td) = today_ymd();
            for &(cell, rect) in &layout.cal_cells {
                let iso = format_ymd(cell.year, cell.month, cell.day);
                let is_today = cell.year == ty && cell.month == tm && cell.day == td;
                let is_selected = state.selected_date.as_deref() == Some(iso.as_str());

                if is_selected || is_today {
                    let cx = (rect.left + rect.right) * 0.5;
                    let cy = rect.top + rect.height() * 0.42;
                    let rad = (rect.height() * 0.36).min(rect.width() * 0.38);
                    self.set_accent(
                        GREEN_R,
                        GREEN_G,
                        GREEN_B,
                        (if is_selected { 0.96 } else { 0.80 }) * cal_alpha,
                    );
                    unsafe {
                        self.d2d_ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cx, y: cy },
                                radiusX: rad,
                                radiusY: rad,
                            },
                            &self.accent_brush,
                        );
                    }
                }

                let day_rect = D2D_RECT_F {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.top + rect.height() * 0.80,
                };
                let day_w: Vec<u16> = cell.day.to_string().encode_utf16().collect();
                if is_selected || is_today {
                    self.set_accent(0.05, 0.08, 0.06, cal_alpha);
                } else if cell.in_current_month {
                    self.set_accent(0.95, 0.96, 0.98, 0.84 * cal_alpha);
                } else {
                    self.set_accent(0.70, 0.72, 0.78, 0.32 * cal_alpha);
                }
                unsafe {
                    self.d2d_ctx.DrawText(
                        &day_w,
                        &tf.spotlight_badge,
                        &day_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // 1-3 colored task dots below date number
                let colors = state.tasks.colors_for_date(&iso);
                if !colors.is_empty() {
                    let dot_r = 1.8 * scale;
                    let dot_gap = 2.2 * scale;
                    let n = colors.len() as f32;
                    let span = n * (dot_r * 2.0) + (n - 1.0).max(0.0) * dot_gap;
                    let mut dx = (rect.left + rect.right - span) * 0.5 + dot_r;
                    let dy = rect.bottom - dot_r - 1.0 * scale;
                    for hex in colors {
                        let [r, g, b] = parse_hex_rgb(hex);
                        self.set_accent(r, g, b, cal_alpha);
                        unsafe {
                            self.d2d_ctx.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { x: dx, y: dy },
                                    radiusX: dot_r,
                                    radiusY: dot_r,
                                },
                                &self.accent_brush,
                            );
                        }
                        dx += dot_r * 2.0 + dot_gap;
                    }
                }
            }
        }
    }

    fn draw_lyrics_right_pane(
        &self,
        state: &NotchState,
        layout: LyricsSplitLayout,
        scale: f32,
        alpha: f32,
    ) {
        // Subtle vertical divider sliding smoothly from right edge to 50% center (`alpha ~0.12`).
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

        // Top-right collapse icon inside lyrics panel: facing chevrons (`><`).
        let min_hovered = state.hovered_button == Some(MediaButton::LyricsMinimizeSingle);
        self.draw_control_backdrop(layout.minimize_rect, min_hovered, false, alpha);
        self.draw_minimize_single_icon(
            layout.minimize_rect,
            scale,
            if min_hovered {
                0.96 * alpha
            } else {
                0.68 * alpha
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

        // Bottom interactive duration & seek bar
        self.draw_seek_bar(state, layout, scale, alpha);
    }

    fn draw_seek_bar(
        &self,
        state: &NotchState,
        layout: ExpandedMediaLayout,
        scale: f32,
        alpha: f32,
    ) {
        if !state.media.has_session || state.media.duration_ms == 0 {
            return;
        }

        let pos_ms = state.displayed_position_ms(Instant::now());
        let ratio = compute_seek_ratio(pos_ms, state.media.duration_ms);
        let track = layout.seek_bar_rect;
        if track.width() <= 2.0 || track.height() <= 0.5 {
            return;
        }

        let interactive = state.can_interactive_seek();
        let active_visual = interactive && (state.is_seeking || state.seek_hover);
        let track_h = if active_visual {
            (track.height() * 1.35).max(track.height() + 1.0 * scale)
        } else {
            track.height()
        };
        let cy = (track.top + track.bottom) * 0.5;
        let track_top = cy - track_h * 0.5;
        let track_bottom = cy + track_h * 0.5;
        let track_r = track_h * 0.5;

        // 1. Dim base track
        let base_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: track.left,
                top: track_top,
                right: track.right,
                bottom: track_bottom,
            },
            radiusX: track_r,
            radiusY: track_r,
        };
        self.set_accent(1.0, 1.0, 1.0, 0.18 * alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&base_rr, &self.accent_brush);
        }

        // 2. Active filled progress bar
        let fill_w = safe_clamp_f32(track.width() * ratio, 0.0, track.width());
        if fill_w > 0.5 {
            let fill_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track.left,
                    top: track_top,
                    right: track.left + fill_w,
                    bottom: track_bottom,
                },
                radiusX: track_r,
                radiusY: track_r,
            };
            if state.media.is_playing {
                // Muted sage/emerald semantic accent while playing.
                let a = if active_visual { 0.98 } else { 0.86 };
                self.set_accent(0.38, 0.78, 0.56, a * alpha);
            } else {
                // Neutral muted gray while paused.
                let a = if active_visual { 0.78 } else { 0.56 };
                self.set_accent(0.76, 0.78, 0.82, a * alpha);
            }
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&fill_rr, &self.accent_brush);
            }
        }

        // 3. Small circular thumb (grows on hover/drag; hidden if track cannot seek)
        if interactive {
            let thumb_r = if state.is_seeking {
                5.6 * scale
            } else if state.seek_hover {
                4.8 * scale
            } else {
                3.2 * scale
            };
            let thumb_x = safe_clamp_f32(track.left + fill_w, track.left, track.right);
            self.set_accent(1.0, 1.0, 1.0, 0.98 * alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: thumb_x, y: cy },
                        radiusX: thumb_r,
                        radiusY: thumb_r,
                    },
                    &self.accent_brush,
                );
            }
        }

        // 4. Elapsed (left) and Total Duration (right) labels
        if let Some(ref tf) = self.text_formats {
            let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;
            let elapsed_w: Vec<u16> = format_duration_ms(pos_ms).encode_utf16().collect();
            let duration_w: Vec<u16> = format_duration_ms(state.media.duration_ms)
                .encode_utf16()
                .collect();
            let elapsed_rect = to_d2d_rect(layout.elapsed_rect);
            let duration_rect = to_d2d_rect(layout.duration_rect);

            self.set_accent(0.92, 0.93, 0.96, 0.72 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &elapsed_w,
                    &tf.seek_time_left,
                    &elapsed_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                self.d2d_ctx.DrawText(
                    &duration_w,
                    &tf.seek_time_right,
                    &duration_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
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

    /// Draws a slim upward chevron (`^`) minimize icon with round stroke caps,
    /// signifying collapsing `LyricsSplit` upward into a single-line pill.
    fn draw_minimize_single_icon(&self, rect: PillRect, scale: f32, alpha: f32) {
        let (cx, cy) = rect.center();
        let stroke = (1.7 * scale).max(1.2);
        let half_w = 5.0 * scale;
        let half_h = 2.8 * scale;
        let style = self.round_stroke_style.as_ref();

        self.set_accent(1.0, 1.0, 1.0, alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx - half_w,
                    y: cy + half_h,
                },
                Vector2 {
                    x: cx,
                    y: cy - half_h,
                },
                &self.accent_brush,
                stroke,
                style,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx,
                    y: cy - half_h,
                },
                Vector2 {
                    x: cx + half_w,
                    y: cy + half_h,
                },
                &self.accent_brush,
                stroke,
                style,
            );
        }
    }

    fn set_accent(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe {
            self.accent_brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
        }
    }

    /// Draws the minimal line-art "arrow dropping into a tray" glyph centred on `center`.
    ///
    /// Every stroke uses the current accent brush colour so callers tint the glyph per state.
    /// `size_px` is the full glyph box (the drawn path spans roughly 1.7 units of half-size),
    /// `stroke_px` the hairline weight.
    fn draw_drop_tray_icon(&self, center: Vector2, size_px: f32, stroke_px: f32) {
        let u = (size_px * 0.5).max(1.0);
        let stroke = stroke_px.max(1.0);
        let stroke_style = self.round_stroke_style.as_ref();
        unsafe {
            // Arrow shaft descending into the tray mouth.
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x,
                    y: center.y - 0.92 * u,
                },
                Vector2 {
                    x: center.x,
                    y: center.y + 0.10 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
            // Arrow head chevron.
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x - 0.40 * u,
                    y: center.y - 0.30 * u,
                },
                Vector2 {
                    x: center.x,
                    y: center.y + 0.14 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x + 0.40 * u,
                    y: center.y - 0.30 * u,
                },
                Vector2 {
                    x: center.x,
                    y: center.y + 0.14 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
            // Open tray: two short walls plus the flat base.
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x - 0.74 * u,
                    y: center.y + 0.30 * u,
                },
                Vector2 {
                    x: center.x - 0.74 * u,
                    y: center.y + 0.82 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x + 0.74 * u,
                    y: center.y + 0.30 * u,
                },
                Vector2 {
                    x: center.x + 0.74 * u,
                    y: center.y + 0.82 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: center.x - 0.74 * u,
                    y: center.y + 0.82 * u,
                },
                Vector2 {
                    x: center.x + 0.74 * u,
                    y: center.y + 0.82 * u,
                },
                &self.accent_brush,
                stroke,
                stroke_style,
            );
        }
    }

    /// Measures the advance width (in pixels) of a single-line string for `format`.
    ///
    /// Returns `None` when DirectWrite cannot build the layout so callers can fall back to an
    /// approximate width instead of skipping the label.
    fn measure_text_width_px(
        &self,
        text: &[u16],
        format: &IDWriteTextFormat,
        max_width: f32,
        max_height: f32,
    ) -> Option<f32> {
        let layout = unsafe {
            self.dwrite_factory.CreateTextLayout(
                text,
                format,
                max_width.max(1.0),
                max_height.max(1.0),
            )
        }
        .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics) }.ok()?;
        Some(metrics.widthIncludingTrailingWhitespace.max(0.0))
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
