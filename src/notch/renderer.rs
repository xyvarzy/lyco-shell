use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;
use std::time::Instant;

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::{FALSE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT,
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINE_JOIN_ROUND,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory,
    ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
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

use crate::notch::activity::{ActivityRange, format_activity_duration};
use crate::notch::chat::{ChatHit, ChatRole, ChatStatus};
use crate::notch::config::{
    BatteryDisplayMode, LycoPalette, NotchConfig, NotchSurfaceStyle, NotchTheme,
    WhatsAppNotifPrivacy,
};
use crate::notch::lyrics::LyricsStatus;
use crate::notch::providers::power::{
    BatteryToastEvent, BatteryToastKind, COLOR_CHARGING_RGB, COLOR_CRITICAL_RED_RGB,
    COLOR_SAVER_AMBER_RGB,
};
use crate::notch::providers::{BatterySnapshot, DecodedBitmap};
use crate::notch::state::{
    AskGeminiLayout, ClipboardPaneLayout, ExpandedMediaLayout, HiddenBehavior, LyricsSplitLayout,
    MediaButton, NotchMode, NotchSlide, NotchState, NotepadPaneLayout, PillRect,
    SCREEN_TIME_ICON_SIZES_DIP, SPOTLIGHT_INPUT_HEIGHT_DIP, SPOTLIGHT_MAX_VISIBLE_ROWS,
    SPOTLIGHT_RESULTS_PAD_DIP, SPOTLIGHT_ROW_HEIGHT_DIP, ScreenTimePaneLayout,
    SlideNavHit, SlideNavLayout, TIMER_ADJUST_DELTAS_SECS, TIMER_PRESETS_SECS,
    TOP_STATUS_STRIP_HEIGHT_DIP, TOP_STATUS_STRIP_TOP_PAD_DIP, TasksPaneLayout, TimerHit, TimerPaneLayout, TranslatePaneLayout, URGENCY_PEEK_MAX_ROWS,
    URGENCY_PEEK_WIDTH_DIP, UrgencyPeekHit, UrgencyPeekLayout, WHATSAPP_TOAST_BREATH_CYCLE_SECS,
    compute_seek_ratio, ease_out_cubic, format_duration_ms,
};
use crate::notch::tasks::{
    CalendarViewMode, TASK_COLOR_PALETTE, UrgencyPhase, format_ymd, month_label, parse_hex_rgb,
    today_wib_ymd, today_ymd,
};
use crate::notch::translate::{TRANSLATE_MAX_CHARS, TranslateHit, TranslateStatus};
use crate::spotlight::indexer::EntryKind;
use crate::win32::gpu_context::SharedGpuContext;

/// Quarter-circle cubic Bezier kappa approximation (`4 * (sqrt(2) - 1) / 3`).
const BEZIER_KAPPA: f32 = 0.552_284_8;

#[derive(Clone, Copy)]
struct NotchPalette {
    background: D2D1_COLOR_F,
    foreground: [f32; 3],
    secondary: [f32; 3],
    divider: [f32; 3],
    rim: [f32; 3],
}

impl NotchPalette {
    fn from(theme: NotchTheme, frosted: bool) -> Self {
        match theme {
            NotchTheme::Dark => Self {
                // Dark gray base (#1E2024), ~12.5% luminance — clearly distinct from Pitch Black (#000000).
                background: D2D1_COLOR_F {
                    r: 30.0 / 255.0,
                    g: 32.0 / 255.0,
                    b: 36.0 / 255.0,
                    a: if frosted { 0.88 } else { 1.0 },
                },
                foreground: [1.0, 1.0, 1.0],
                secondary: [0.74, 0.76, 0.80],
                divider: [1.0, 1.0, 1.0],
                rim: [1.0, 1.0, 1.0],
            },
            NotchTheme::Light => Self {
                // Clean soft off-white (#F5F6F8) with dark charcoal ink (#18181B).
                background: D2D1_COLOR_F {
                    r: 245.0 / 255.0,
                    g: 246.0 / 255.0,
                    b: 248.0 / 255.0,
                    a: if frosted { 0.92 } else { 1.0 },
                },
                foreground: [24.0 / 255.0, 24.0 / 255.0, 27.0 / 255.0],
                secondary: [82.0 / 255.0, 82.0 / 255.0, 91.0 / 255.0],
                divider: [0.0, 0.0, 0.0],
                rim: [0.0, 0.0, 0.0],
            },
        }
    }
}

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
    status_weekday: IDWriteTextFormat,
    status_date_sub: IDWriteTextFormat,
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
    translate_body: IDWriteTextFormat,
    translate_badge: IDWriteTextFormat,
    chat_input: IDWriteTextFormat,
    screen_time_total: IDWriteTextFormat,
    screen_time_dur: IDWriteTextFormat,
}

/// Isolated Direct2D / DirectWrite / DXGI / DirectComposition render stack dedicated to `lyco-notch`.
///
/// Field declaration order enforces safe RAII teardown before `gpu` is released.
pub struct NotchRenderer {
    palette: NotchPalette,
    cached_art: Option<CachedAlbumArt>,
    cached_art_revision: u64,
    spotlight_icons: HashMap<String, Option<ID2D1Bitmap1>>,
    activity_icons: HashMap<String, Option<ID2D1Bitmap1>>,
    chat_action_hits: std::cell::RefCell<Vec<(ChatHit, PillRect)>>,
    chat_max_scroll_px: std::cell::Cell<f32>,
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

        let initial_palette = NotchPalette::from(NotchTheme::Dark, false);
        let fill_color = initial_palette.background;
        let border_color = D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.08,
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
            palette: NotchPalette::from(NotchTheme::Dark, false),
            cached_art: None,
            cached_art_revision: 0,
            spotlight_icons: HashMap::new(),
            activity_icons: HashMap::new(),
            chat_action_hits: std::cell::RefCell::new(Vec::new()),
            chat_max_scroll_px: std::cell::Cell::new(0.0),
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

    /// Hit-tests a point `(rel_x, rel_y)` relative to `input_text_rect` inside the word-wrapped
    /// Translate input layout, returning `(utf16_offset, is_trailing_hit)` for caret positioning.
    pub fn hit_test_translate_caret(
        &self,
        text: &str,
        max_width: f32,
        rel_x: f32,
        rel_y: f32,
    ) -> Option<(u32, bool)> {
        let tf = self.text_formats.as_ref()?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory.CreateTextLayout(
                &wide,
                &tf.translate_body,
                max_width.max(8.0),
                4096.0,
            )
        }
        .ok()?;
        let mut is_trailing = FALSE;
        let mut is_inside = FALSE;
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            layout.HitTestPoint(rel_x, rel_y, &mut is_trailing, &mut is_inside, &mut metrics)
        }
        .ok()?;
        Some((metrics.textPosition, is_trailing.as_bool()))
    }

    /// Hit-tests a point `(rel_x, rel_y)` relative to `input_text_rect` inside the Ask Gemini prompt box.
    pub fn hit_test_chat_caret(
        &self,
        text: &str,
        max_width: f32,
        rel_x: f32,
        rel_y: f32,
    ) -> Option<(u32, bool)> {
        let tf = self.text_formats.as_ref()?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory.CreateTextLayout(
                &wide,
                &tf.chat_input,
                max_width.max(8.0),
                4096.0,
            )
        }
        .ok()?;
        let mut is_trailing = FALSE;
        let mut is_inside = FALSE;
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            layout.HitTestPoint(rel_x, rel_y, &mut is_trailing, &mut is_inside, &mut metrics)
        }
        .ok()?;
        Some((metrics.textPosition, is_trailing.as_bool()))
    }

    /// Hit-tests the 3 icon-only action buttons (`Copy`, `Regenerate`, `Clear`) rendered below Gemini replies.
    pub fn hit_test_chat_action(&self, x: i32, y: i32) -> Option<ChatHit> {
        let hits = self.chat_action_hits.borrow();
        for &(hit, rect) in hits.iter() {
            if rect.contains_px(x, y) {
                return Some(hit);
            }
        }
        None
    }

    pub fn last_chat_max_scroll_px(&self) -> f32 {
        self.chat_max_scroll_px.get()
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
        let effective_theme = cfg.effective_theme();
        self.palette = NotchPalette::from(effective_theme, cfg.effective_frosted());
        if cfg.surface_style == NotchSurfaceStyle::Pitch {
            self.palette.background = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        }
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };

        self.sync_album_art_cache(state);
        self.sync_spotlight_icons(state);
        self.sync_activity_icons(state);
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
                    self.fill_brush.SetColor(&D2D1_COLOR_F { a: self.palette.background.a * body_opacity, ..self.palette.background });
                    self.border_brush.SetColor(&D2D1_COLOR_F {
                        r: self.palette.rim[0],
                        g: self.palette.rim[1],
                        b: self.palette.rim[2],
                        a: if cfg.border_rim {
                            (if cfg.effective_frosted() { 0.20 } else { 0.08 }) * body_opacity
                        } else {
                            0.0
                        },
                    });
                }

                let stroke_px = (1.0 * scale).max(1.0);
                let bottom_r_px = state.corner_radius.value.max(2.0) * scale;
                let force_flush_wa = state.whatsapp_toast_from_hidden
                    && matches!(state.mode, NotchMode::WhatsAppToast | NotchMode::Hidden);
                let use_detached_pill = !force_flush_wa
                    && ((cfg.floating_pill && !state.is_maximized_topbar)
                        || matches!(state.mode, NotchMode::Spotlight | NotchMode::AskGemini)
                        || state.offset_y.value > 0.5);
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
                    // Docked notch: fill the whole silhouette (pill + concave ears) in ONE call with a
                    // single uniform alpha so ears match the body. Solid styles use full alpha; Acrylic
                    // keeps the palette's translucent alpha so the desktop shows through.
                    let docked_alpha = if cfg.effective_frosted() {
                        self.palette.background.a * body_opacity
                    } else {
                        body_opacity
                    };
                    unsafe {
                        self.fill_brush.SetColor(&D2D1_COLOR_F {
                            a: docked_alpha,
                            ..self.palette.background
                        });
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
        let status_weekday_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            13.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        let status_date_sub_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            9.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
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
        let translate_body_opt = create_wrapped_text_format(
            &self.dwrite_factory,
            12.4 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
        );
        let translate_badge_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            9.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            true,
        );
        let chat_input_opt = create_wrapped_text_format(
            &self.dwrite_factory,
            13.6 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
        );
        let screen_time_total_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            19.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            true,
        );
        let screen_time_dur_opt = create_aligned_text_format(
            &self.dwrite_factory,
            11.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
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
            Some(status_weekday),
            Some(status_date_sub),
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
            Some(translate_body),
            Some(translate_badge),
            Some(chat_input),
            Some(screen_time_total),
            Some(screen_time_dur),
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
            status_weekday_opt,
            status_date_sub_opt,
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
            translate_body_opt,
            translate_badge_opt,
            chat_input_opt,
            screen_time_total_opt,
            screen_time_dur_opt,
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
                status_weekday,
                status_date_sub,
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
                translate_body,
                translate_badge,
                chat_input,
                screen_time_total,
                screen_time_dur,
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
        // Smooth Ask Gemini enter/exit cross-fade + vertical glide (`dy`):
        // - Single unified `ease_out_cubic` curve driven by linear `ask_gemini_progress`.
        // - Content & blue aura wait until pill dimensions have begun transitioning so
        //   the input bar never snaps or renders squeezed at compact/starting size.
        if state.mode == NotchMode::AskGemini || state.ask_gemini_progress > 0.004 {
            let raw_t = safe_clamp_f32(state.ask_gemini_progress, 0.0, 1.0);
            let ask_t = ease_out_cubic(raw_t);
            let compact_h = cfg.compact_height * scale;

            if ask_t < 0.995 {
                let cross_with_expanded = matches!(
                    state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) || (state.mode == NotchMode::AskGemini && state.ask_gemini_from_expanded);
                if cross_with_expanded {
                    let other_fade = ease_out_cubic((1.0 - raw_t / 0.42).clamp(0.0, 1.0));
                    let other_alpha = opacity * other_fade;
                    if other_alpha > 0.01 {
                        self.draw_expanded_media(state, cfg, pill, scale, other_alpha);
                    }
                } else if matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    let compact_vis =
                        ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
                            .clamp(0.0, 1.0);
                    let c_fade = ease_out_cubic((1.0 - raw_t / 0.42).clamp(0.0, 1.0));
                    let c_alpha = opacity * compact_vis * c_fade;
                    if c_alpha > 0.01 {
                        if state.mode == NotchMode::LyricsSingle {
                            self.draw_lyrics_single(state, pill, scale, c_alpha);
                        } else {
                            self.draw_compact_contents(state, cfg, pill, scale, c_alpha);
                        }
                    }
                }
            }

            // Gate content appearance on both timeline handoff and pill geometry readiness
            // so the input bar and blue aura never flash in an undersized starting capsule.
            let target_w_px = super::state::ASK_GEMINI_WIDTH_DIP * scale;
            let min_ready_h_px = super::state::ASK_GEMINI_INPUT_BASE_H_DIP * scale;
            let w_ready = ((pill.width() - target_w_px * 0.55) / (target_w_px * 0.30).max(1.0))
                .clamp(0.0, 1.0);
            let h_ready = ((pill.height() - min_ready_h_px * 0.65)
                / (min_ready_h_px * 0.35).max(1.0))
            .clamp(0.0, 1.0);
            let geom_ready = ease_out_cubic(w_ready.min(h_ready));

            let time_fade = ease_out_cubic(((raw_t - 0.16) / 0.84).clamp(0.0, 1.0));
            let chat_alpha = opacity * time_fade * geom_ready;
            if chat_alpha > 0.01 {
                // Blue ambient aura fades in smoothly anchored to the pill bottom (no vertical jump).
                self.draw_ask_gemini_ambient_glow(cfg, pill, scale, chat_alpha);

                let dy = -(1.0 - ask_t) * 8.0 * scale;
                let prev_xf = {
                    let mut m = Matrix3x2::identity();
                    unsafe { self.d2d_ctx.GetTransform(&mut m) };
                    m
                };
                unsafe {
                    self.d2d_ctx
                        .SetTransform(&Matrix3x2::translation(0.0, dy));
                }
                let layer_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: to_d2d_rect(pill),
                    geometricMask: std::mem::ManuallyDrop::new(None),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: chat_alpha,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
                self.draw_ask_gemini_contents(state, cfg, pill, scale, 1.0);
                unsafe {
                    self.d2d_ctx.PopLayer();
                    self.d2d_ctx.SetTransform(&prev_xf);
                }
            } else {
                self.chat_action_hits.borrow_mut().clear();
            }
            return;
        }

        if state.mode == NotchMode::Spotlight {
            let morph_t = safe_clamp_f32(
                (pill.width() - cfg.compact_width * scale) / (160.0 * scale).max(1.0),
                0.0,
                1.0,
            );
            let spotlight_alpha = opacity * smoothstep(morph_t);
            if spotlight_alpha > 0.01 {
                let spot_rgb = cfg
                    .lyco_palet
                    .solid_rgb()
                    .unwrap_or([0x94 as f32 / 255.0, 0xA3 as f32 / 255.0, 0xB8 as f32 / 255.0]);
                self.draw_panel_ambient_glow(
                    cfg,
                    pill,
                    spot_rgb,
                    0.18,
                    0.11,
                    scale,
                    spotlight_alpha,
                );
                self.draw_spotlight_contents(state, pill, scale, spotlight_alpha);
            }
            return;
        }

        // WhatsApp Dynamic Island toast morph (`Compact <-> WhatsAppToast`): smooth ease-out cross-fade.
        if state.mode == NotchMode::WhatsAppToast || state.whatsapp_toast_progress > 0.004 {
            let wa_t = ease_out_cubic(safe_clamp_f32(state.whatsapp_toast_progress, 0.0, 1.0));
            let compact_h = cfg.compact_height * scale;

            if wa_t < 0.995 && matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                let compact_vis =
                    ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
                        .clamp(0.0, 1.0);
                let c_fade = smoothstep((1.0 - wa_t / 0.45).clamp(0.0, 1.0));
                let c_alpha = opacity * compact_vis * c_fade;
                if c_alpha > 0.01 {
                    if state.mode == NotchMode::LyricsSingle {
                        self.draw_lyrics_single(state, pill, scale, c_alpha);
                    } else {
                        self.draw_compact_contents(state, cfg, pill, scale, c_alpha);
                    }
                }
            }

            let wa_fade = smoothstep(((wa_t - 0.14) / 0.86).clamp(0.0, 1.0));
            let wa_alpha = opacity * wa_fade;
            if wa_alpha > 0.01 {
                self.draw_whatsapp_toast_contents(state, cfg, pill, scale, wa_alpha);
            }
            return;
        }

        // Urgency Peek Banner morph (`Compact <-> UrgencyPeek`): crossfades smoothly as height grows/shrinks.
        let compact_h = cfg.compact_height * scale;
        let is_urgency_peek_transition = state.mode == NotchMode::UrgencyPeek
            || (matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle)
                && pill.height() > compact_h + 2.0 * scale
                && pill.width() <= (URGENCY_PEEK_WIDTH_DIP + 20.0) * scale
                && (!state.urgent_items_cache.is_empty()
                    || state.google_tasks_notice_remaining_ms > 0));
        if is_urgency_peek_transition {
            let peek_target_h =
                (state.urgency_peek_target_height_dip().max(cfg.compact_height + 12.0)) * scale;
            let peek_t =
                safe_clamp_f32((pill.height() - compact_h) / (peek_target_h - compact_h).max(1.0), 0.0, 1.0);
            let compact_fade = (1.0 - peek_t / 0.32).clamp(0.0, 1.0);
            if compact_fade > 0.01 {
                let c_alpha = opacity * smoothstep(compact_fade);
                if state.mode == NotchMode::LyricsSingle {
                    self.draw_lyrics_single(state, pill, scale, c_alpha);
                } else {
                    self.draw_compact_contents(state, cfg, pill, scale, c_alpha);
                }
            }
            let peek_fade = ((peek_t - 0.22) / 0.78).clamp(0.0, 1.0);
            if peek_fade > 0.01 {
                self.draw_urgency_peek_contents(
                    state,
                    cfg,
                    pill,
                    scale,
                    opacity * smoothstep(peek_fade),
                );
            }
            return;
        }

        let expanded_h = cfg.expanded_height * scale;
        let denom = (expanded_h - compact_h).max(1.0);
        let expand_t = ((pill.height() - compact_h) / denom).clamp(0.0, 1.0);
        let compact_vis = ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
            .clamp(0.0, 1.0);
        let is_expanding = matches!(
            state.mode,
            NotchMode::MediaExpanded
                | NotchMode::LyricsSplit
                | NotchMode::Spotlight
                | NotchMode::AskGemini
        );

        // Staged content opacity:
        // - Expanding: compact fades out smoothly over `0.0..0.32`, expanded holds briefly then smoothsteps in.
        // - Collapsing: expanded fades out quickly (`1.0..0.58`) so content never looks pinched while shrinking.
        let compact_fade = if is_expanding {
            (1.0 - (expand_t / 0.32)).clamp(0.0, 1.0)
        } else {
            (1.0 - (expand_t / 0.40)).clamp(0.0, 1.0)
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
            ((expand_t - 0.34) / 0.66).clamp(0.0, 1.0)
        } else {
            ((expand_t - 0.58) / 0.42).clamp(0.0, 1.0)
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

    /// Lazily extracts & caches native `.exe` icons for the Top 5 Screen Time apps.
    fn sync_activity_icons(&mut self, state: &NotchState) {
        if state.mode != NotchMode::MediaExpanded {
            return;
        }
        let near_screen_time = state.active_slide == NotchSlide::ScreenTime
            || (state.slide_offset - NotchSlide::ScreenTime.index() as f32).abs() < 1.05;
        if !near_screen_time {
            return;
        }
        if self.activity_icons.len() > 128 {
            self.activity_icons.clear();
        }
        let (_, apps) = state.activity.summary_for(state.activity_range);
        let paths: Vec<String> = apps
            .iter()
            .take(5)
            .filter(|a| !a.exe_path.is_empty())
            .map(|a| a.exe_path.clone())
            .filter(|p| !self.activity_icons.contains_key(p))
            .collect();
        for path in paths {
            let bmp = self.extract_shell_icon_bitmap(&path);
            self.activity_icons.insert(path, bmp);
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

        let timer_active = state.has_active_idle_timer();
        let timer_long = timer_active && state.timer_remaining_now() >= 3600;

        // Clock optical bounds (`15.0 * dpi_scale` Bold `"HH:MM"` is ~40 DIP wide).
        // Widen slightly when showing an active timer countdown + indicator dot.
        let clock_half_w = if timer_long {
            34.0 * scale
        } else if timer_active {
            25.0 * scale
        } else {
            20.0 * scale
        };
        let clock_left = center_x - clock_half_w;
        let clock_right = center_x + clock_half_w;

        let bat_mode = cfg.battery_display;
        // Shared outer margin for `IconAndPercent` battery `%` right edge.
        let side_padding = 20.0 * scale;
        let is_single_right_element =
            matches!(bat_mode, BatteryDisplayMode::Icon | BatteryDisplayMode::Percent);

        // Optional collapsed urgency badge (`● N`) placed cleanly just left of `clock_left`.
        let urgent_count = state.urgent_items_cache.len();
        let left_bound_for_zone = if urgent_count > 0 && state.highest_urgency != UrgencyPhase::None
        {
            let badge_w = (if urgent_count >= 10 { 29.0 } else { 24.0 }) * scale;
            let badge_h = 16.5 * scale;
            let badge_right = (clock_left - 4.0 * scale).max(pill.left + badge_w + 6.0 * scale);
            let badge_left = (badge_right - badge_w).max(pill.left + 6.0 * scale);
            self.draw_compact_urgency_badge(
                PillRect {
                    left: badge_left,
                    top: cy - badge_h * 0.5,
                    right: badge_right,
                    bottom: cy + badge_h * 0.5,
                },
                state.highest_urgency,
                urgent_count,
                scale,
                alpha,
            );
            badge_left
        } else {
            clock_left
        };

        // Shared midpoint anchors so left-zone elements (`spectrum` and `date`) sit centered
        // between `pill.left` and `left_bound_for_zone`, and single right-zone elements (`Icon`/`Percent`)
        // stay centered between `clock_right` and `pill.right`.
        let left_zone_cx = (pill.left + left_bound_for_zone) * 0.5;
        let right_zone_cx = (clock_right + pill.right) * 0.5;

        // 1. Left zone: 6-bar spectrum (active media) OR short date (idle).
        if state.media.has_session {
            let (bar_w, bar_gap) = compact_spectrum_6_metrics(bat_mode, scale);
            let spec_w = bar_w * 6.0 + bar_gap * 5.0;
            let spec_start_x = if is_single_right_element && urgent_count == 0 {
                (left_zone_cx - spec_w * 0.5).max(pill.left + 10.0 * scale)
            } else {
                let min_spec_x = pill.left + 10.0 * scale;
                let max_spec_x = (left_bound_for_zone - 4.0 * scale - spec_w).max(min_spec_x);
                safe_clamp_f32(left_zone_cx - spec_w * 0.5, min_spec_x, max_spec_x)
            };
            if spec_start_x + spec_w <= left_bound_for_zone - 2.0 * scale {
                self.draw_compact_spectrum_6_bars_at(
                    state,
                    pill,
                    spec_start_x,
                    bar_w,
                    bar_gap,
                    scale,
                    alpha,
                );
            }
        } else if state.battery.present {
            let short_date = state.compact_date_text(cfg.compact_date_format);
            let (date_left, date_right) = if is_single_right_element && urgent_count == 0 {
                (
                    pill.left + 6.0 * scale,
                    (left_bound_for_zone - 4.0 * scale).max(pill.left + 6.0 * scale),
                )
            } else {
                let pad = (if urgent_count > 0 { 6.0 } else { 8.0 }) * scale;
                let l = pill.left + pad;
                let r = (left_bound_for_zone - 4.0 * scale).max(l);
                (l, r)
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
                        BatteryDisplayMode::Percent | BatteryDisplayMode::IconAndPercent => {
                            &tf.compact_date_centered
                        }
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
        //    - `IconAndPercent`: flush to `pill.right - side_padding` matching the spectrum margin.
        if state.battery.present {
            let bat_group_w = battery_indicator_width_px(state.battery, bat_mode, scale, true);
            let min_bat_x = clock_right + 6.0 * scale;
            let max_bat_x = (pill.right - 10.0 * scale - bat_group_w).max(min_bat_x);
            let bat_x = if is_single_right_element {
                safe_clamp_f32(right_zone_cx - bat_group_w * 0.5, min_bat_x, max_bat_x)
            } else {
                safe_clamp_f32(pill.right - side_padding - bat_group_w, min_bat_x, max_bat_x)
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

        // 3. Center zone: active countdown timer (running/paused) OR bold 24-hour clock.
        let center_text = if timer_active {
            state.idle_timer_display_text()
        } else {
            state.clock_text.clone()
        };
        if !center_text.is_empty() {
            if let Some(ref tf) = self.text_formats {
                let sym_half = (clock_half_w + 4.0 * scale)
                    .min(pill.width() * 0.5 - 8.0 * scale)
                    .max(18.0 * scale);
                let dot_space = if timer_active { 7.0 * scale } else { 0.0 };
                let sym_clock_rect = D2D_RECT_F {
                    left: center_x - sym_half + dot_space * 0.5,
                    top: pill.top,
                    right: center_x + sym_half + dot_space * 0.5,
                    bottom: pill.bottom,
                };
                let clock_utf16: Vec<u16> = center_text.encode_utf16().collect();
                if timer_active {
                    let is_running = state.timer_running;
                    let text_alpha = if is_running {
                        alpha
                    } else if state.idle_timer_blink_phase {
                        0.48 * alpha
                    } else {
                        0.86 * alpha
                    };
                    let dot_alpha = if is_running {
                        0.96 * alpha
                    } else if state.idle_timer_blink_phase {
                        0.36 * alpha
                    } else {
                        0.80 * alpha
                    };
                    let dot_r = 2.1 * scale;
                    let text_half_est = if timer_long {
                        29.0 * scale
                    } else {
                        20.0 * scale
                    };
                    let dot_cx = (center_x + dot_space * 0.5 - text_half_est - 4.0 * scale)
                        .max(pill.left + 8.0 * scale);
                    self.set_raw_color(0.96, 0.62, 0.14, dot_alpha);
                    unsafe {
                        self.d2d_ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: dot_cx, y: cy },
                                radiusX: dot_r,
                                radiusY: dot_r,
                            },
                            &self.accent_brush,
                        );
                    }
                    self.set_accent(1.0, 1.0, 1.0, text_alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, alpha);
                }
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
        let urgent_count = state.urgent_items_cache.len();
        let mut left_extra = 0.0f32;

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

            if urgent_count > 0 && state.highest_urgency != UrgencyPhase::None {
                let bw = (if urgent_count >= 10 { 28.0 } else { 23.0 }) * scale;
                let bh = 16.0 * scale;
                let cy = pill.top + pill.height() * 0.5;
                let bl = art_rect.right + 5.0 * scale;
                self.draw_compact_urgency_badge(
                    PillRect {
                        left: bl,
                        top: cy - bh * 0.5,
                        right: bl + bw,
                        bottom: cy + bh * 0.5,
                    },
                    state.highest_urgency,
                    urgent_count,
                    scale,
                    alpha,
                );
                left_extra = bw + 4.0 * scale;
            }
        }

        if let Some(ref tf) = self.text_formats {
            let side_inset = 38.0 * scale;
            if pill.width() > side_inset * 2.0 + left_extra + 24.0 * scale {
                let text_rect = D2D_RECT_F {
                    left: pill.left + side_inset + left_extra,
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
        let nav = SlideNavLayout::compute(pill, scale);
        // Compact outer padding (16 DIP) so left date and right battery+clock sit snugly
        // next to the centered `< [8 icons] >` group without wasted horizontal space.
        let effective_pad_dip = pad_x_dip.min(16.0);
        let pad_x = effective_pad_dip * scale;

        let line1_top = strip_cy - 13.5 * scale;
        let line1_bottom = strip_cy - 0.5 * scale;
        let line1_cy = (line1_top + line1_bottom) * 0.5;
        let line2_top = strip_cy - 2.0 * scale;
        let line2_bottom = strip_cy + 14.0 * scale;

        // Left: two-line stacked date (symmetric with right side):
        //   Line 1 (top):    `DD/MM/YYYY` (smaller, muted gray)
        //   Line 2 (bottom): full weekday e.g. `Friday` (larger, full white, matches clock size)
        let left_bound_right = (nav.prev_rect.left - 8.0 * scale).max(pill.left + pad_x);
        if let Some(ref tf) = self.text_formats {
            if !state.header_weekday.is_empty() && left_bound_right > pill.left + pad_x + 12.0 * scale
            {
                let line1_rect = D2D_RECT_F {
                    left: pill.left + pad_x,
                    top: line1_top,
                    right: left_bound_right,
                    bottom: line1_bottom,
                };
                let line2_rect = D2D_RECT_F {
                    left: pill.left + pad_x,
                    top: line2_top,
                    right: left_bound_right,
                    bottom: line2_bottom,
                };
                let dmy_utf16: Vec<u16> = state.header_date_dmy.encode_utf16().collect();
                let weekday_utf16: Vec<u16> = state.header_weekday.encode_utf16().collect();
                self.set_accent(1.0, 1.0, 1.0, 0.58 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &dmy_utf16,
                        &tf.status_date_sub,
                        &line1_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                self.set_accent(1.0, 1.0, 1.0, 0.96 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &weekday_utf16,
                        &tf.status_weekday,
                        &line2_rect,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        // Right: two-line right-aligned stack symmetric with left side:
        //   Line 1 (top):    `100% [battery icon]` (matches date size & muted tone)
        //   Line 2 (bottom): `21.28` (`HH.mm` clock, exact same font/size/white as weekday)
        let search_btn = super::state::spotlight_corner_btn_rect(pill, scale);
        let right_bound_left = (search_btn.right + 4.0 * scale)
            .max(nav.next_rect.right + 8.0 * scale)
            .min(pill.right - pad_x);
        let right_edge = (pill.right - pad_x).max(right_bound_left);
        if right_edge > right_bound_left + 16.0 * scale {

            // Line 1: percentage text to the left of a compact battery icon, flush right.
            if state.battery.present {
                let icon_w = 7.6 * scale;
                let icon_h = 11.2 * scale;
                let nub_w = 3.4 * scale;
                let nub_h = 1.4 * scale;
                let nub_gap = 0.6 * scale;
                let icon_total_h = nub_h + nub_gap + icon_h;
                let icon_x = (right_edge - icon_w).max(right_bound_left);
                let icon_top = line1_cy - icon_total_h * 0.5;
                let body_top = icon_top + nub_h + nub_gap;

                let stroke = (1.0 * scale).max(1.0);
                let corner_r = (2.0 * scale).min(icon_w * 0.32);
                let body_rect = D2D_RECT_F {
                    left: icon_x,
                    top: body_top,
                    right: icon_x + icon_w,
                    bottom: body_top + icon_h,
                };
                let capsule = D2D1_ROUNDED_RECT {
                    rect: body_rect,
                    radiusX: corner_r,
                    radiusY: corner_r,
                };

                let inset = (1.4 * scale).max(1.1);
                let max_fill_h = (icon_h - inset * 2.0).max(1.8);
                let fill_h = safe_clamp_f32(
                    max_fill_h * (state.battery.percent as f32 / 100.0),
                    1.8,
                    max_fill_h,
                );
                let fill_r = (corner_r - inset * 0.5).max(0.6);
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
                let [fr, fg, fb] = state.battery.fill_rgb();
                self.set_accent(fr, fg, fb, 0.95 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&fill_rect, &self.accent_brush);
                }

                let show_saver_badge = !state.battery.is_charging && state.battery.is_saver;
                if show_saver_badge {
                    let [sr, sg, sb] = COLOR_SAVER_AMBER_RGB;
                    self.set_accent(sr, sg, sb, 0.95 * alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, 0.64 * alpha);
                }
                unsafe {
                    self.d2d_ctx
                        .DrawRoundedRectangle(&capsule, &self.accent_brush, stroke, None);
                }

                let body_cx = body_rect.left + icon_w * 0.5;
                let nub = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: body_cx - nub_w * 0.5,
                        top: icon_top,
                        right: body_cx + nub_w * 0.5,
                        bottom: icon_top + nub_h,
                    },
                    radiusX: nub_h * 0.5,
                    radiusY: nub_h * 0.5,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&nub, &self.accent_brush);
                }

                if state.battery.is_charging {
                    let body_cy = body_rect.top + icon_h * 0.5;
                    let bolt_h = icon_h * 0.56;
                    let bolt_w = icon_w * 0.28;
                    let bolt_stroke = (1.1 * scale).max(1.0);
                    self.set_accent(1.0, 1.0, 1.0, 0.98 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: body_cx + bolt_w * 0.35,
                                y: body_cy - bolt_h * 0.5,
                            },
                            Vector2 {
                                x: body_cx - bolt_w * 0.65,
                                y: body_cy + 0.3 * scale,
                            },
                            &self.accent_brush,
                            bolt_stroke,
                            None,
                        );
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: body_cx - bolt_w * 0.65,
                                y: body_cy + 0.3 * scale,
                            },
                            Vector2 {
                                x: body_cx + bolt_w * 0.65,
                                y: body_cy - 0.3 * scale,
                            },
                            &self.accent_brush,
                            bolt_stroke,
                            None,
                        );
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: body_cx + bolt_w * 0.65,
                                y: body_cy - 0.3 * scale,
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

                if let Some(ref tf) = self.text_formats {
                    let pct_right = (icon_x - 4.0 * scale).max(right_bound_left);
                    if pct_right > right_bound_left + 8.0 * scale {
                        let pct_rect = D2D_RECT_F {
                            left: right_bound_left,
                            top: line1_top,
                            right: pct_right,
                            bottom: line1_bottom,
                        };
                        let pct_utf16: Vec<u16> =
                            format!("{}%", state.battery.percent).encode_utf16().collect();
                        if state.battery.is_critical_text() {
                            let [rr, rg, rb] = COLOR_CRITICAL_RED_RGB;
                            self.set_accent(rr, rg, rb, alpha);
                        } else {
                            self.set_accent(1.0, 1.0, 1.0, 0.58 * alpha);
                        }
                        let prev_align = unsafe { tf.status_date_sub.GetTextAlignment() };
                        unsafe {
                            let _ = tf
                                .status_date_sub
                                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                            self.d2d_ctx.DrawText(
                                &pct_utf16,
                                &tf.status_date_sub,
                                &pct_rect,
                                &self.accent_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                            let _ = tf.status_date_sub.SetTextAlignment(prev_align);
                        }
                    }
                }
            }

            // Line 2: clock formatted as `HH.mm` (e.g. `20.58`), right-aligned.
            if let Some(ref tf) = self.text_formats {
                if !state.clock_text.is_empty() {
                    let clock_rect = D2D_RECT_F {
                        left: right_bound_left,
                        top: line2_top,
                        right: right_edge,
                        bottom: line2_bottom,
                    };
                    let dot_clock = state.clock_text.replace(':', ".");
                    let clock_utf16: Vec<u16> = dot_clock.encode_utf16().collect();
                    self.set_accent(1.0, 1.0, 1.0, 0.96 * alpha);
                    let prev_align = unsafe { tf.status_weekday.GetTextAlignment() };
                    unsafe {
                        let _ = tf
                            .status_weekday
                            .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                        self.d2d_ctx.DrawText(
                            &clock_utf16,
                            &tf.status_weekday,
                            &clock_rect,
                            &self.accent_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                        let _ = tf.status_weekday.SetTextAlignment(prev_align);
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
        let slide_t = safe_clamp_f32(state.slide_anim_progress, 0.0, 1.0);
        let slide_vis = |slide: NotchSlide| -> f32 {
            if let Some(prev) = state.prev_slide {
                if slide_t < 0.999 && prev != state.active_slide {
                    return if slide == state.active_slide {
                        slide_t
                    } else if slide == prev {
                        1.0 - slide_t
                    } else {
                        0.0
                    };
                }
            }
            if slide == state.active_slide {
                1.0
            } else {
                0.0
            }
        };
        let lyrics_t = safe_clamp_f32(state.lyrics_progress, 0.0, 1.0);
        let media_vis = slide_vis(NotchSlide::Media);

        // ── Z-Layer 1: Ambient Aura (strictly BELOW header, text, icons, buttons & content) ──
        let translate_vis = slide_vis(NotchSlide::Translate);
        if translate_vis > 0.01 {
            self.draw_translate_ambient_glow(cfg, pill, scale, alpha * smoothstep(translate_vis));
        }

        let solid_override = cfg.lyco_palet.solid_rgb();
        let draw_slide_aura = |slide: NotchSlide, default_rgb: [f32; 3], dark_a: f32, light_a: f32| {
            let vis = slide_vis(slide);
            if vis > 0.01 {
                let rgb = solid_override.unwrap_or(default_rgb);
                self.draw_panel_ambient_glow(
                    cfg,
                    pill,
                    rgb,
                    dark_a,
                    light_a,
                    scale,
                    alpha * smoothstep(vis),
                );
            }
        };

        // Media Player: dynamic album art dominant color (fallback Emerald #1DB954) or solid override.
        let media_default_rgb = if state.media.has_session && state.media.thumbnail.is_some() {
            state.spectrum_accent_rgb
        } else {
            [0x1D as f32 / 255.0, 0xB9 as f32 / 255.0, 0x54 as f32 / 255.0]
        };
        draw_slide_aura(NotchSlide::Media, media_default_rgb, 0.24, 0.15);

        // Todo (Tasks): urgency phase color in `default` mode when urgent, else Emerald (#10B981).
        let tasks_default_rgb = if cfg.lyco_palet == LycoPalette::Default
            && state.highest_urgency != UrgencyPhase::None
        {
            state.highest_urgency.rgb()
        } else {
            [0x10 as f32 / 255.0, 0xB9 as f32 / 255.0, 0x81 as f32 / 255.0]
        };
        draw_slide_aura(NotchSlide::Tasks, tasks_default_rgb, 0.24, 0.15);

        // Timer (expanded tab): Amber (#F59E0B) while normal/running, Coral Red (#EF4444) when done.
        let timer_default_rgb = if state.timer_finished {
            [0xEF as f32 / 255.0, 0x44 as f32 / 255.0, 0x44 as f32 / 255.0]
        } else {
            [0xF5 as f32 / 255.0, 0x9E as f32 / 255.0, 0x0B as f32 / 255.0]
        };
        draw_slide_aura(NotchSlide::Timer, timer_default_rgb, 0.24, 0.15);

        // Notes (Notepad): Softened Warm Amber / Gold (#EAB308).
        draw_slide_aura(
            NotchSlide::Notepad,
            [0xEA as f32 / 255.0, 0xB3 as f32 / 255.0, 0x08 as f32 / 255.0],
            0.16,
            0.10,
        );

        // Clipboard: Softened Slate Blue / Cool Silver (#94A3B8).
        draw_slide_aura(
            NotchSlide::Clipboard,
            [0x94 as f32 / 255.0, 0xA3 as f32 / 255.0, 0xB8 as f32 / 255.0],
            0.20,
            0.12,
        );

        // Screen Time: Softened Violet / Indigo (#8B5CF6).
        draw_slide_aura(
            NotchSlide::ScreenTime,
            [0x8B as f32 / 255.0, 0x5C as f32 / 255.0, 0xF6 as f32 / 255.0],
            0.24,
            0.15,
        );

        // ── Z-Layer 1b: Focal radial glows (strictly ABOVE base notch background,
        //    BELOW header, cards, text, icons, and buttons) ──
        // 1) Media: album-art dominant color radial glow (unchanged).
        let media_tab_vis = slide_vis(NotchSlide::Media);
        if media_tab_vis > 0.01 {
            let has_art = state.media.has_session && state.media.thumbnail.is_some();
            let (glow_rgb, peak_base) = if has_art {
                let is_light = cfg.effective_theme() == NotchTheme::Light;
                let base = if is_light { 0.24 } else { 0.30 };
                (
                    state.media_ambient_rgb,
                    base * state.media_ambient_alpha.max(0.0),
                )
            } else if let Some(palet_rgb) = cfg.lyco_palet.solid_rgb() {
                (palet_rgb, 0.10)
            } else {
                (state.media_ambient_rgb, 0.0)
            };
            let peak_a = peak_base * alpha * smoothstep(media_tab_vis);
            if peak_a > 0.003 {
                let media_layout =
                    LyricsSplitLayout::compute_with_progress(pill, scale, lyrics_t).media;
                let (acx, acy) = media_layout.art_rect.center();
                let rx = (media_layout.art_rect.width() * 2.15).max(pill.width() * 0.42);
                let ry = (media_layout.art_rect.height() * 1.95).max(pill.height() * 0.85);
                self.draw_focal_radial_glow(pill, acx, acy, rx, ry, glow_rgb, peak_a);
            }
        }

        // 2) Todo / Calendar: gentle radial glow emanating from behind the task card & calendar panel,
        //    plus a subtle top-left side aura so the `Todo List` area feels balanced and connected.
        let tasks_tab_vis = slide_vis(NotchSlide::Tasks);
        if tasks_tab_vis > 0.01 {
            let t_layout = TasksPaneLayout::compute(pill, state, scale);
            let panel_left = t_layout.task_card_rect.left;
            let panel_right = if state.calendar_progress > 0.05 {
                (pill.right - 24.0 * scale).max(t_layout.task_card_rect.right)
            } else {
                t_layout.task_card_rect.right
            };
            let fcx = (panel_left + panel_right) * 0.5;
            let fcy = (t_layout.task_card_rect.top + t_layout.task_card_rect.bottom) * 0.5;
            let rx = ((panel_right - panel_left) * 0.72).max(110.0 * scale);
            let ry = (t_layout.task_card_rect.height() * 0.88).max(70.0 * scale);
            let tasks_rgb = solid_override.unwrap_or(tasks_default_rgb);
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let vis = smoothstep(tasks_tab_vis);
            let peak = (if is_light { 0.14 } else { 0.20 }) * alpha * vis;
            self.draw_focal_radial_glow(pill, fcx, fcy, rx, ry, tasks_rgb, peak);

            // Soft top-left side aura spreading smoothly right-and-down across the Todo header/controls.
            let left_cx = pill.left + 32.0 * scale;
            let left_cy = pill.top + 66.0 * scale;
            let left_rx = (pill.width() * 0.56).max(180.0 * scale);
            let left_ry = (pill.height() * 0.95).max(120.0 * scale);
            let left_peak = (if is_light { 0.10 } else { 0.15 }) * alpha * vis;
            self.draw_soft_focal_radial_glow(
                pill,
                left_cx,
                left_cy,
                left_rx,
                left_ry,
                tasks_rgb,
                left_peak,
            );
        }

        // 3) Timer: wide, ultra-soft radial glow centered behind the large `MM:SS` countdown display.
        let timer_tab_vis = slide_vis(NotchSlide::Timer);
        if timer_tab_vis > 0.01 {
            let tm_layout = TimerPaneLayout::compute(pill, scale);
            let (fcx, fcy) = tm_layout.display_rect.center();
            let rx = (pill.width() * 0.62).max(200.0 * scale);
            let ry = (pill.height() * 0.92).max(115.0 * scale);
            let timer_rgb = solid_override.unwrap_or(timer_default_rgb);
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let peak = (if is_light { 0.09 } else { 0.14 }) * alpha * smoothstep(timer_tab_vis);
            self.draw_soft_focal_radial_glow(pill, fcx, fcy, rx, ry, timer_rgb, peak);
        }

        // 4) Screen Time: wider & slightly stronger soft radial glow centered behind TOTAL hours.
        let st_tab_vis = slide_vis(NotchSlide::ScreenTime);
        if st_tab_vis > 0.01 {
            let st_layout = ScreenTimePaneLayout::compute(pill, scale);
            let (_, all_apps) = state.activity.summary_for(ActivityRange::Today);
            let others_secs: u64 = if all_apps.len() > 5 {
                all_apps[5..].iter().map(|a| a.seconds).sum()
            } else {
                0
            };
            let legend_h = if others_secs > 0 { 36.0 * scale } else { 12.0 * scale };
            let ring_area_h = (st_layout.right_col_rect.height() - legend_h).max(70.0 * scale);
            let fcx = (st_layout.right_col_rect.left + st_layout.right_col_rect.right) * 0.5;
            let fcy = st_layout.right_col_rect.top + ring_area_h * 0.5;
            let ring_r =
                (ring_area_h.min(st_layout.right_col_rect.width()) * 0.42).clamp(32.0 * scale, 56.0 * scale);
            let rx = ring_r * 2.55;
            let ry = ring_r * 2.25;
            let st_rgb = solid_override
                .unwrap_or([0x8B as f32 / 255.0, 0x5C as f32 / 255.0, 0xF6 as f32 / 255.0]);
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let peak = (if is_light { 0.20 } else { 0.30 }) * alpha * smoothstep(st_tab_vis);
            self.draw_soft_focal_radial_glow(pill, fcx, fcy, rx, ry, st_rgb, peak);
        }

        // ── Z-Layer 2: Unified top status strip ──
        let strip_pad = 16.0 - 2.0 * lyrics_t * media_vis;
        self.draw_top_status_strip(state, cfg, pill, strip_pad, scale, alpha);

        // Clip all slide contents cleanly from right below the fixed top bar down to the bottom edge.
        let content_clip = D2D_RECT_F {
            left: pill.left,
            top: pill.top + (TOP_STATUS_STRIP_TOP_PAD_DIP + TOP_STATUS_STRIP_HEIGHT_DIP) * scale,
            right: pill.right,
            bottom: pill.bottom.max(pill.top),
        };
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&content_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // Unified page transition: rigid horizontal `SetTransform` + per-page `PushLayer` opacity
        // so cards, borders, rounded rects, placeholders, and text move and fade together cleanly.
        let draw_single_slide = |slide: NotchSlide, dx: f32, page_opacity: f32| {
            let final_opacity = safe_clamp_f32(page_opacity, 0.0, 1.0);
            if final_opacity <= 0.005 {
                return;
            }
            let use_transform = dx.abs() > 0.01;
            let use_layer = final_opacity < 0.995;
            let mut prev_xf = Matrix3x2::identity();
            if use_transform {
                unsafe {
                    self.d2d_ctx.GetTransform(&mut prev_xf);
                    self.d2d_ctx
                        .SetTransform(&Matrix3x2::translation(dx, 0.0));
                }
            }
            if use_layer {
                let layer_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: to_d2d_rect(pill),
                    geometricMask: std::mem::ManuallyDrop::new(None),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: final_opacity,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
            }
            let inner_alpha = if use_layer { 1.0 } else { final_opacity };
            match slide {
                NotchSlide::Media => {
                    let split_layout =
                        LyricsSplitLayout::compute_with_progress(pill, scale, lyrics_t);
                    self.draw_media_pane(state, cfg, pill, split_layout.media, true, scale, inner_alpha);
                    if lyrics_t > 0.02 {
                        let lyrics_alpha = inner_alpha * smoothstep(lyrics_t);
                        self.draw_lyrics_right_pane(state, split_layout, scale, lyrics_alpha);
                    }
                }
                NotchSlide::Tasks => self.draw_tasks_slide(state, cfg, pill, scale, inner_alpha),
                NotchSlide::Timer => self.draw_timer_slide(state, pill, scale, inner_alpha),
                NotchSlide::Notepad => {
                    self.draw_notepad_slide(state, pill, scale, inner_alpha);
                }
                NotchSlide::Clipboard => {
                    self.draw_clipboard_slide(state, pill, scale, inner_alpha);
                }
                NotchSlide::Translate => {
                    self.draw_translate_slide(state, cfg, pill, scale, inner_alpha);
                }
                NotchSlide::ScreenTime => {
                    self.draw_screen_time_slide(state, cfg, pill, scale, inner_alpha);
                }
            }
            if use_layer {
                unsafe { self.d2d_ctx.PopLayer() };
            }
            if use_transform {
                unsafe { self.d2d_ctx.SetTransform(&prev_xf) };
            }
        };

        let slide_dist = super::state::SLIDE_OFFSET_DISTANCE_DIP * scale;
        let t = safe_clamp_f32(state.slide_anim_progress, 0.0, 1.0);
        if let Some(prev) = state.prev_slide {
            if t < 0.999 && prev != state.active_slide {
                let eased = ease_out_cubic(t);
                let dir = if state.slide_direction < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                // Outgoing page glides away and finishes fading out by 50% progress.
                let out_dx = -dir * eased * slide_dist;
                let out_fade = smoothstep(safe_clamp_f32(1.0 - t / 0.50, 0.0, 1.0));
                draw_single_slide(prev, out_dx, alpha * out_fade);

                // Incoming page enters from the opposite side and fades in from 12%..100%.
                let in_dx = dir * (1.0 - eased) * slide_dist;
                let in_fade = smoothstep(safe_clamp_f32((t - 0.12) / 0.88, 0.0, 1.0));
                draw_single_slide(state.active_slide, in_dx, alpha * in_fade);
            } else {
                draw_single_slide(state.active_slide, 0.0, alpha);
            }
        } else {
            draw_single_slide(state.active_slide, 0.0, alpha);
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }

        self.draw_slide_nav_controls(state, cfg, pill, scale, alpha);
        self.draw_spotlight_corner_button(state, cfg, pill, scale, alpha);
    }

    /// Minimal bottom-right Search (Spotlight) icon button with hover tooltip,
    /// shared consistently across all 8 expanded notch tabs.
    fn draw_spotlight_corner_button(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let btn = super::state::spotlight_corner_btn_rect(pill, scale);
        let (cx, cy) = btn.center();
        let hovered = state.spotlight_corner_hovered;

        if hovered {
            let rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(btn),
                radiusX: btn.height() * 0.5,
                radiusY: btn.height() * 0.5,
            };
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, 0.08 * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.12 * alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
            }
        }

        // Crisp ~12px minimalist magnifying glass glyph.
        let r = 3.8 * scale;
        let lens_cx = cx - 1.1 * scale;
        let lens_cy = cy - 1.1 * scale;
        let fg = self.palette.foreground;
        let icon_a = (if hovered { 0.96 } else { 0.50 }) * alpha;
        self.set_raw_color(fg[0], fg[1], fg[2], icon_a);
        let stroke = (1.35 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: lens_cx,
                        y: lens_cy,
                    },
                    radiusX: r,
                    radiusY: r,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            let h_start = r * 0.72;
            let h_end = r + 3.1 * scale;
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: lens_cx + h_start,
                    y: lens_cy + h_start,
                },
                Vector2 {
                    x: lens_cx + h_end,
                    y: lens_cy + h_end,
                },
                &self.accent_brush,
                stroke,
                st,
            );
        }

        if hovered {
            self.draw_plain_tooltip(
                "Alt + Space",
                cx,
                btn.bottom + 2.0 * scale,
                pill,
                is_light,
                scale,
                alpha,
            );
        }
    }

    /// Renders a frameless plain-text tooltip (no card, fill, or border) centered at `anchor_cx`
    /// starting at `top_y`, clamped cleanly inside the notch horizontal bounds.
    fn draw_plain_tooltip(
        &self,
        text: &str,
        anchor_cx: f32,
        top_y: f32,
        pill: PillRect,
        is_light: bool,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let tip_w = 110.0 * scale;
        let tip_h = 15.0 * scale;
        let min_left = pill.left + 8.0 * scale;
        let max_left = (pill.right - 8.0 * scale - tip_w).max(min_left);
        let tip_left = (anchor_cx - tip_w * 0.5).clamp(min_left, max_left);
        let tip_top = top_y.min((pill.bottom - tip_h - 2.0 * scale).max(pill.top + 2.0 * scale));
        let tip_rc = D2D_RECT_F {
            left: tip_left,
            top: tip_top,
            right: tip_left + tip_w,
            bottom: tip_top + tip_h,
        };
        if is_light {
            self.set_raw_color(0.12, 0.14, 0.18, 0.88 * alpha);
        } else {
            self.set_raw_color(0.95, 0.96, 0.99, 0.88 * alpha);
        }
        let prev_align = unsafe { tf.seek_time_left.GetTextAlignment() };
        unsafe {
            let _ = tf
                .seek_time_left
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            self.d2d_ctx.DrawText(
                &utf16,
                &tf.seek_time_left,
                &tip_rc,
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = tf.seek_time_left.SetTextAlignment(prev_align);
        }
    }

    fn draw_slide_nav_controls(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let nav = SlideNavLayout::compute(pill, scale);
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let stroke = (1.45 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();

        // Outer translucent segmented-pill capsule enclosing all 8 icons.
        let cap_r = nav.capsule_rect.height() * 0.5;
        let cap_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(nav.capsule_rect),
            radiusX: cap_r,
            radiusY: cap_r,
        };
        if is_light {
            self.set_raw_color(0.0, 0.0, 0.0, 0.065 * alpha);
        } else {
            self.set_raw_color(1.0, 1.0, 1.0, 0.08 * alpha);
        }
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&cap_rr, &self.accent_brush);
        }
        if is_light {
            self.set_raw_color(0.0, 0.0, 0.0, 0.09 * alpha);
        } else {
            self.set_raw_color(1.0, 1.0, 1.0, 0.08 * alpha);
        }
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&cap_rr, &self.accent_brush, (1.0 * scale).max(1.0), None);
        }

        // Left arrow `‹` (Prev) outside the capsule (`26×26 DIP` hitbox).
        let prev_hover = state.hovered_slide_nav == Some(SlideNavHit::Prev);
        if prev_hover {
            let bg = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(nav.prev_rect),
                radiusX: nav.prev_rect.height() * 0.5,
                radiusY: nav.prev_rect.height() * 0.5,
            };
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, 0.08 * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.12 * alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&bg, &self.accent_brush);
            }
        }
        let pcx = (nav.prev_rect.left + nav.prev_rect.right) * 0.5;
        let pcy = (nav.prev_rect.top + nav.prev_rect.bottom) * 0.5;
        let ch_dx = 2.8 * scale;
        let ch_dy = 4.2 * scale;
        let fg = self.palette.foreground;
        self.set_raw_color(fg[0], fg[1], fg[2], (if prev_hover { 0.96 } else { 0.55 }) * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 { x: pcx + ch_dx * 0.5, y: pcy - ch_dy },
                Vector2 { x: pcx - ch_dx * 0.5, y: pcy },
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: pcx - ch_dx * 0.5, y: pcy },
                Vector2 { x: pcx + ch_dx * 0.5, y: pcy + ch_dy },
                &self.accent_brush,
                stroke,
                st,
            );
        }

        // Right arrow `›` (Next) outside the capsule (`26×26 DIP` hitbox).
        let next_hover = state.hovered_slide_nav == Some(SlideNavHit::Next);
        if next_hover {
            let bg = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(nav.next_rect),
                radiusX: nav.next_rect.height() * 0.5,
                radiusY: nav.next_rect.height() * 0.5,
            };
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, 0.08 * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.12 * alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&bg, &self.accent_brush);
            }
        }
        let ncx = (nav.next_rect.left + nav.next_rect.right) * 0.5;
        let ncy = (nav.next_rect.top + nav.next_rect.bottom) * 0.5;
        self.set_raw_color(fg[0], fg[1], fg[2], (if next_hover { 0.96 } else { 0.55 }) * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 { x: ncx - ch_dx * 0.5, y: ncy - ch_dy },
                Vector2 { x: ncx + ch_dx * 0.5, y: ncy },
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: ncx + ch_dx * 0.5, y: ncy },
                Vector2 { x: ncx - ch_dx * 0.5, y: ncy + ch_dy },
                &self.accent_brush,
                stroke,
                st,
            );
        }

        // Sliding solid active pill inside the capsule (follows `ease_out_cubic(slide_anim_progress)`).
        let active_idx = state.active_slide.index();
        let eased_t = ease_out_cubic(safe_clamp_f32(state.slide_anim_progress, 0.0, 1.0));
        let prev_idx_opt = state
            .prev_slide
            .filter(|_| state.slide_anim_progress < 0.999)
            .map(|s| s.index());

        let active_rect = nav.icon_rects[active_idx];
        let pill_rect = if let Some(prev_idx) = prev_idx_opt {
            let prev_rect = nav.icon_rects[prev_idx];
            PillRect {
                left: prev_rect.left + (active_rect.left - prev_rect.left) * eased_t,
                top: active_rect.top,
                right: prev_rect.right + (active_rect.right - prev_rect.right) * eased_t,
                bottom: active_rect.bottom,
            }
        } else {
            active_rect
        };
        let active_pill_r = pill_rect.height() * 0.5;
        let active_pill_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(pill_rect),
            radiusX: active_pill_r,
            radiusY: active_pill_r,
        };
        if is_light {
            self.set_raw_color(0.09, 0.10, 0.12, 0.94 * alpha);
        } else {
            self.set_raw_color(1.0, 1.0, 1.0, 0.98 * alpha);
        }
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&active_pill_rr, &self.accent_brush);
        }

        // Subtle hover pill for inactive items.
        let inactive_rgb = if is_light {
            [0.12, 0.14, 0.18]
        } else {
            [1.0, 1.0, 1.0]
        };
        let active_icon_rgb = if is_light {
            [1.0, 1.0, 1.0]
        } else {
            [0.08, 0.09, 0.11]
        };
        let icon_stroke = (1.35 * scale).max(1.0);
        let icon_scale = scale * 1.0;

        for (i, slide) in NotchSlide::ALL.iter().enumerate() {
            let rect = nav.icon_rects[i];
            let cx = (rect.left + rect.right) * 0.5;
            let icon_cy = (rect.top + rect.bottom) * 0.5;
            let activeness = if i == active_idx {
                if prev_idx_opt.is_some() {
                    eased_t
                } else {
                    1.0
                }
            } else if prev_idx_opt == Some(i) {
                1.0 - eased_t
            } else {
                0.0
            };
            let hovered = state.hovered_slide_nav == Some(SlideNavHit::Dot(*slide));
            if hovered && activeness < 0.5 {
                let h_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(rect),
                    radiusX: rect.height() * 0.5,
                    radiusY: rect.height() * 0.5,
                };
                if is_light {
                    self.set_raw_color(0.0, 0.0, 0.0, 0.06 * alpha);
                } else {
                    self.set_raw_color(1.0, 1.0, 1.0, 0.08 * alpha);
                }
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&h_rr, &self.accent_brush);
                }
            }

            let rgb = [
                inactive_rgb[0] + (active_icon_rgb[0] - inactive_rgb[0]) * activeness,
                inactive_rgb[1] + (active_icon_rgb[1] - inactive_rgb[1]) * activeness,
                inactive_rgb[2] + (active_icon_rgb[2] - inactive_rgb[2]) * activeness,
            ];
            let base_inactive_a = if hovered { 0.90 } else { 0.58 };
            let icon_alpha = (base_inactive_a + (0.98 - base_inactive_a) * activeness) * alpha;
            self.draw_slide_icon(*slide, cx, icon_cy, icon_scale, icon_stroke, rgb, icon_alpha);
        }

        // Ask Gemini Sparkle tab icon at index 7 (right next to `Translate`).
        let ask_rect = nav.ask_gemini_rect;
        let ask_cx = (ask_rect.left + ask_rect.right) * 0.5;
        let ask_cy = (ask_rect.top + ask_rect.bottom) * 0.5;
        let ask_hovered = state.hovered_slide_nav == Some(SlideNavHit::AskGemini);
        if ask_hovered {
            let h_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(ask_rect),
                radiusX: ask_rect.height() * 0.5,
                radiusY: ask_rect.height() * 0.5,
            };
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, 0.06 * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.08 * alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&h_rr, &self.accent_brush);
            }
        }
        let sparkle_rgb = if ask_hovered {
            [0.32, 0.60, 1.0]
        } else {
            inactive_rgb
        };
        let sparkle_alpha = (if ask_hovered { 0.96 } else { 0.58 }) * alpha;
        self.draw_gemini_sparkle_icon(ask_cx, ask_cy, 5.6 * scale, sparkle_rgb, sparkle_alpha, true);
    }

    /// Thin-line monochrome vector glyphs for the top segmented-pill navigation row.
    fn draw_slide_icon(
        &self,
        slide: NotchSlide,
        cx: f32,
        cy: f32,
        scale: f32,
        stroke: f32,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let s = scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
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
            NotchSlide::Translate => {
                // Crisp vector `文A` glyph (no CJK font dependency, no background circle).
                // Left: `文` centered at `lx = cx - 3.6 * s`.
                let lx = cx - 3.6 * s;
                line(lx, cy - 4.7 * s, lx, cy - 3.0 * s);
                line(lx - 3.2 * s, cy - 2.9 * s, lx + 3.2 * s, cy - 2.9 * s);
                line(lx + 1.9 * s, cy - 2.7 * s, lx - 2.9 * s, cy + 4.3 * s);
                line(lx - 1.9 * s, cy - 2.7 * s, lx + 2.9 * s, cy + 4.3 * s);

                // Right: `A` centered at `ax = cx + 3.9 * s`.
                let ax = cx + 3.9 * s;
                line(ax - 2.8 * s, cy + 4.3 * s, ax, cy - 4.3 * s);
                line(ax, cy - 4.3 * s, ax + 2.8 * s, cy + 4.3 * s);
                line(ax - 1.7 * s, cy + 1.2 * s, ax + 1.7 * s, cy + 1.2 * s);
            }
            NotchSlide::ScreenTime => {
                // Screen Time glyph: clean donut/pie chart ring with a quarter slice divider.
                let ring = D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: 4.6 * s,
                    radiusY: 4.6 * s,
                };
                unsafe {
                    self.d2d_ctx.DrawEllipse(&ring, &self.accent_brush, stroke, None);
                }
                line(cx, cy, cx, cy - 4.5 * s);
                line(cx, cy, cx + 3.8 * s, cy + 2.2 * s);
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

        // Symmetrical adjuster row: `-5m  -1m  -30s  -5s  ·  +5s  +30s  +1m  +5m` (typographic-first, no borders).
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

        // Dark body card starting directly below the top status strip (no redundant "Notes" title).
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
            let hint: Vec<u16> = "Click to type\u{2026}".encode_utf16().collect();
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

        // Right side of Clipboard title row: subtle item count beside the Clear button.
        let total_items = state.clipboard_history.len() + state.file_shelf.len();
        if total_items > 0 {
            let count_str = if total_items == 1 {
                "1 item".to_owned()
            } else {
                format!("{total_items} items")
            };
            let count_w: Vec<u16> = count_str.encode_utf16().collect();
            let count_rc = D2D_RECT_F {
                left: (layout.clear_rect.left - 80.0 * scale).max(layout.title_rect.left + 72.0 * scale),
                top: layout.title_rect.top,
                right: (layout.clear_rect.left - 8.0 * scale).max(layout.title_rect.left + 72.0 * scale),
                bottom: layout.title_rect.bottom,
            };
            self.set_accent(1.0, 1.0, 1.0, 0.48 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &count_w,
                    &tf.status_battery,
                    &count_rc,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Clear-history action: plain text with soft red accent (no border or pill background).
        let clear_w: Vec<u16> = "Clear".encode_utf16().collect();
        let is_light_clip = self.palette.foreground[0] < 0.5;
        if is_light_clip {
            self.set_raw_color(0.86, 0.15, 0.15, 0.85 * alpha);
        } else {
            self.set_raw_color(0.97, 0.44, 0.44, 0.86 * alpha);
        }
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
        // Bind opacity smoothly to the notch's expansion width and measure against a fixed width
        // with safety slack so DirectWrite ellipsis/clipping never flickers during `Idle -> Expanded`.
        if !state.file_shelf.is_empty() {
            let expand_t = smoothstep(safe_clamp_f32(
                ((pill.width() / scale.max(0.01)) - 340.0) / 100.0,
                0.0,
                1.0,
            ));
            let hint_alpha = alpha * expand_t;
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
            let measured_w = self
                .measure_text_width_px(
                    &header_hint_text,
                    &tf.compact_date,
                    220.0 * scale,
                    header_rect.height().max(1.0),
                )
                .unwrap_or_else(|| header_hint_text.len() as f32 * 5.6 * scale);
            let header_hint_text_w = measured_w.ceil() + 4.0 * scale;
            let total_hint_w = header_hint_icon + header_hint_gap + header_hint_text_w;
            if hint_alpha > 0.01 && header_rect.width() >= total_hint_w {
                let header_hint_left = header_rect.right - total_hint_w;
                if drag_active {
                    self.set_accent(0.46, 0.72, 1.0, 0.92 * hint_alpha);
                } else {
                    self.set_accent(1.0, 1.0, 1.0, 0.42 * hint_alpha);
                }
                self.draw_drop_tray_icon(
                    Vector2 {
                        x: header_hint_left + header_hint_icon * 0.5,
                        y: (header_rect.top + header_rect.bottom) * 0.5,
                    },
                    header_hint_icon,
                    (1.15 * scale).max(1.0),
                );
                let header_hint_rect = D2D_RECT_F {
                    left: header_hint_left + header_hint_icon + header_hint_gap,
                    top: header_rect.top,
                    right: header_rect.right + 2.0 * scale,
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
        cfg: &NotchConfig,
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

        // 1. Left Column Title: "Todo List" in crisp theme-aware white/dark ink.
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
        self.set_accent(0.97, 0.98, 0.99, alpha);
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

        // Small Google Calendar external-link button in the top-right corner of the Todo header
        let gcal_hover = state.gcal_header_link_hovered;
        let gcal_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.gcal_link_rect),
            radiusX: 5.5 * scale,
            radiusY: 5.5 * scale,
        };
        if gcal_hover {
            self.set_raw_color(96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, 0.22 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&gcal_rr, &self.accent_brush);
            }
        }
        let (gcx, gcy) = layout.gcal_link_rect.center();
        let ghalf = 4.6 * scale;
        let gstroke = (1.3 * scale).max(1.0);
        if gcal_hover {
            self.set_raw_color(96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, 0.98 * alpha);
        } else {
            self.set_accent(1.0, 1.0, 1.0, 0.58 * alpha);
        }
        unsafe {
            let st = self.round_stroke_style.as_ref();
            // Open box bottom-left + diagonal launch arrow `↗`
            self.d2d_ctx.DrawLine(
                Vector2 { x: gcx - ghalf, y: gcy - ghalf * 0.4 },
                Vector2 { x: gcx - ghalf, y: gcy + ghalf },
                &self.accent_brush,
                gstroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: gcx - ghalf, y: gcy + ghalf },
                Vector2 { x: gcx + ghalf * 0.4, y: gcy + ghalf },
                &self.accent_brush,
                gstroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: gcx - ghalf * 0.2, y: gcy + ghalf * 0.2 },
                Vector2 { x: gcx + ghalf, y: gcy - ghalf },
                &self.accent_brush,
                gstroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: gcx + ghalf * 0.15, y: gcy - ghalf },
                Vector2 { x: gcx + ghalf, y: gcy - ghalf },
                &self.accent_brush,
                gstroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: gcx + ghalf, y: gcy - ghalf },
                Vector2 { x: gcx + ghalf, y: gcy - ghalf * 0.15 },
                &self.accent_brush,
                gstroke,
                st,
            );
        }

        let all_agenda = state.visible_agenda_items();
        let active_ics_count = all_agenda.iter().filter(|a| a.is_ics && !a.completed).count();
        let done = state.tasks.done_count();
        let total = state.tasks.total_count() + active_ics_count;

        // Calendar header right: segmented pill "Week | Month" (clipped cleanly with full right margin)
        if cal_t > 0.05 {
            let cal_alpha = alpha * smoothstep(cal_t);
            let seg_clip = D2D_RECT_F {
                left: (layout.divider_x - 1.0 * scale).max(pill.left),
                top: layout.task_card_rect.top - 2.0 * scale,
                right: (pill.right - 16.0 * scale).max(layout.divider_x),
                bottom: layout.task_card_rect.bottom + 2.0 * scale,
            };
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&seg_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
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
                self.d2d_ctx.PopAxisAlignedClip();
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
                let due_display = if state.new_task_no_date {
                    "No Date"
                } else {
                    state.new_task_due_date.as_str()
                };
                let dt: Vec<u16> = due_display.encode_utf16().collect();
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

        // Scrollable Unified Timeline Rows (Local Todo + Google Calendar `.ics`) inside `#111317` card
        let scroll = state
            .task_scroll_offset
            .min(all_agenda.len().saturating_sub(1));
        if all_agenda.is_empty() {
            let empty_rect = D2D_RECT_F {
                left: layout.task_card_rect.left + 12.0 * scale,
                top: layout.task_card_rect.top
                    + (if state.is_adding_task { 56.0 } else { 18.0 }) * scale,
                right: (layout.task_card_rect.right - 12.0 * scale)
                    .max(layout.task_card_rect.left + 20.0 * scale),
                bottom: layout.task_card_rect.bottom - 8.0 * scale,
            };
            let empty_text = if cfg.effective_google_calendar_ics_url().is_none() {
                "No tasks \u{2014} click + Add Task\nCalendar belum diatur \u{2014} tambahkan di Settings \u{2192} Integrations (lokal & private)."
            } else {
                "No tasks \u{2014} click + Add Task"
            };
            let msg: Vec<u16> = empty_text.encode_utf16().collect();
            self.set_accent(0.75, 0.77, 0.82, 0.50 * alpha);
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
            for (item, (_key, row_rect, _check_rect, del_rect, local_id)) in
                all_agenda.iter().skip(scroll).zip(layout.row_rects.iter())
            {
                let row_rect = *row_rect;
                let del_rect = *del_rect;
                let can_delete = state.is_editing_tasks && local_id.is_some();
                let row_bg = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(row_rect),
                    radiusX: 7.0 * scale,
                    radiusY: 7.0 * scale,
                };
                if item.completed {
                    self.set_raw_color(14.0 / 255.0, 42.0 / 255.0, 26.0 / 255.0, 0.92 * alpha);
                } else if item.phase == UrgencyPhase::Red {
                    self.set_raw_color(239.0 / 255.0, 68.0 / 255.0, 68.0 / 255.0, 0.08 * alpha);
                } else if item.phase == UrgencyPhase::Amber {
                    self.set_raw_color(245.0 / 255.0, 158.0 / 255.0, 11.0 / 255.0, 0.07 * alpha);
                } else {
                    self.set_raw_color(1.0, 1.0, 1.0, 0.045 * alpha);
                }
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&row_bg, &self.accent_brush);
                }

                // Checkbox circle: solid blue with white checkmark when completed; phase/task ring when open
                let cb_cx = row_rect.left + 12.0 * scale;
                let cb_cy = (row_rect.top + row_rect.bottom) * 0.5;
                let cb_r = 6.0 * scale;
                if item.completed {
                    self.set_raw_color(10.0 / 255.0, 132.0 / 255.0, 1.0, alpha);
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
                    self.set_raw_color(1.0, 1.0, 1.0, alpha);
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
                    let [r, g, b] = if item.phase != UrgencyPhase::None {
                        item.phase.rgb()
                    } else {
                        parse_hex_rgb(&item.color_hex)
                    };
                    self.set_raw_color(r, g, b, alpha);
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

                // Right-edge `H-x` urgency pill badge when `phase != None` and not completed
                let mut right_edge = if can_delete {
                    (del_rect.left - 4.0 * scale).max(row_rect.left + 36.0 * scale)
                } else {
                    row_rect.right - 7.0 * scale
                };
                if !item.completed && item.phase != UrgencyPhase::None {
                    if let Some(hx) = item.hx_label() {
                        let bw = 32.0 * scale;
                        let bh = 15.5 * scale;
                        let b_top = (row_rect.top + row_rect.bottom - bh) * 0.5;
                        let b_rect = PillRect {
                            left: (right_edge - bw).max(row_rect.left + 30.0 * scale),
                            top: b_top,
                            right: right_edge,
                            bottom: b_top + bh,
                        };
                        self.draw_hx_pill_badge(b_rect, &hx, item.phase, scale, alpha, tf);
                        right_edge = (b_rect.left - 6.0 * scale).max(row_rect.left + 28.0 * scale);
                    }
                }

                let text_left = row_rect.left + 25.0 * scale;
                let text_right = right_edge.max(text_left + 12.0 * scale);

                // Optional subtitle line (time range / date / `.ics` source tag)
                let meta_line: Option<String> = if let Some(ref tr) = item.time_range {
                    if state.selected_date.is_none() && !item.due_date.is_empty() {
                        Some(format!(
                            "{}{} · {tr}",
                            if item.is_ics { "GCal · " } else { "" },
                            item.due_date
                        ))
                    } else if item.is_ics {
                        Some(format!("GCal · {tr}"))
                    } else {
                        Some(tr.clone())
                    }
                } else if state.selected_date.is_none() && !item.due_date.is_empty() {
                    Some(if item.is_ics {
                        format!("GCal · {}", item.due_date)
                    } else {
                        item.due_date.clone()
                    })
                } else if item.is_ics {
                    Some("GCal".to_owned())
                } else {
                    None
                };

                let (title_rect, meta_rect_opt) = if meta_line.is_some() && row_rect.height() >= 32.0 * scale {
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
                    0.98,
                    0.98,
                    0.99,
                    (if item.completed { 0.48 } else { 0.94 }) * alpha,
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

                if item.completed {
                    let strike_y = (title_rect.top + title_rect.bottom) * 0.5;
                    let approx_w = ((item.title.chars().count() as f32) * 5.8 * scale)
                        .min((title_rect.right - title_rect.left).max(0.0));
                    if approx_w > 2.0 {
                        self.set_raw_color(0.75, 0.85, 0.78, 0.55 * alpha);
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

                if let (Some(meta), Some(m_rect)) = (meta_line.as_deref(), meta_rect_opt) {
                    let mw: Vec<u16> = meta.encode_utf16().collect();
                    if item.is_ics {
                        self.set_raw_color(0.56, 0.74, 0.96, 0.72 * alpha);
                    } else {
                        self.set_raw_color(0.68, 0.72, 0.78, 0.62 * alpha);
                    }
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &mw,
                            &tf.seek_time_left,
                            &m_rect,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                if can_delete {
                    let x_w: Vec<u16> = "×".encode_utf16().collect();
                    self.set_raw_color(0.95, 0.40, 0.38, 0.85 * alpha);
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

        // Inline mini notice (`Done · Update di Google Tasks`) at bottom of task card when active
        if let (Some(bar), Some(prefix), Some(link)) = (
            layout.notice_bar_rect,
            layout.notice_prefix_rect,
            layout.google_tasks_link_rect,
        ) {
            self.draw_google_tasks_inline_notice(
                bar,
                prefix,
                link,
                state.google_tasks_link_hovered,
                true,
                scale,
                alpha,
                tf,
            );
        }

        // 4. Right Column: Thin Vertical Divider + Calendar Panel (clipped smoothly as `calendar_progress` animates)
        if cal_t > 0.05 {
            let cal_alpha = alpha * smoothstep(cal_t);
            let cal_clip = D2D_RECT_F {
                left: (layout.divider_x - 1.0 * scale).max(pill.left),
                top: layout.task_card_rect.top - 2.0 * scale,
                right: (pill.right - 16.0 * scale).max(layout.divider_x),
                bottom: layout.task_card_rect.bottom + 2.0 * scale,
            };
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&cal_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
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
            self.set_accent(0.95, 0.96, 0.98, 0.92 * cal_alpha);
            let chev_stroke = (1.35 * scale).max(1.0);
            let chev_dx = 2.4 * scale;
            let chev_dy = 3.8 * scale;
            let (plx, ply) = layout.cal_prev_rect.center();
            let (nrx, nry) = layout.cal_next_rect.center();
            let st = self.round_stroke_style.as_ref();
            unsafe {
                // Crisp Direct2D vector `<` chevron for previous month
                self.d2d_ctx.DrawLine(
                    Vector2 { x: plx + chev_dx * 0.5, y: ply - chev_dy },
                    Vector2 { x: plx - chev_dx * 0.5, y: ply },
                    &self.accent_brush,
                    chev_stroke,
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: plx - chev_dx * 0.5, y: ply },
                    Vector2 { x: plx + chev_dx * 0.5, y: ply + chev_dy },
                    &self.accent_brush,
                    chev_stroke,
                    st,
                );
                self.d2d_ctx.DrawText(
                    &m_title,
                    &tf.spotlight_badge,
                    &to_d2d_rect(layout.cal_title_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                // Crisp Direct2D vector `>` chevron for next month
                self.d2d_ctx.DrawLine(
                    Vector2 { x: nrx - chev_dx * 0.5, y: nry - chev_dy },
                    Vector2 { x: nrx + chev_dx * 0.5, y: nry },
                    &self.accent_brush,
                    chev_stroke,
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: nrx + chev_dx * 0.5, y: nry },
                    Vector2 { x: nrx - chev_dx * 0.5, y: nry + chev_dy },
                    &self.accent_brush,
                    chev_stroke,
                    st,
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
            let week_t = ease_out_cubic(safe_clamp_f32(state.calendar_week_progress, 0.0, 1.0));
            let other_row_alpha = cal_alpha * (1.0 - (week_t / 0.65).clamp(0.0, 1.0));
            let week_detail_alpha =
                cal_alpha * smoothstep(((week_t - 0.25) / 0.75).clamp(0.0, 1.0));
            let is_light = cfg.effective_theme() == NotchTheme::Light;

            // Subtle 1px vertical column dividers in Week mode (between the 7 day columns).
            if week_detail_alpha > 0.01 {
                if is_light {
                    self.set_raw_color(0.0, 0.0, 0.0, 0.09 * week_detail_alpha);
                } else {
                    self.set_raw_color(1.0, 1.0, 1.0, 0.075 * week_detail_alpha);
                }
                for col_i in 1..7 {
                    let vx = cal_left + (col_i as f32) * col_w;
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 { x: vx, y: dow_top },
                            Vector2 {
                                x: vx,
                                y: layout.cal_grid_bottom,
                            },
                            &self.accent_brush,
                            (1.0 * scale).max(1.0),
                            None,
                        );
                    }
                }
            }

            for (idx, &(cell, rect)) in layout.cal_cells.iter().enumerate() {
                let row = idx / 7;
                let is_active_row = row == layout.cal_active_week_row;
                let cell_alpha = if is_active_row {
                    cal_alpha
                } else {
                    other_row_alpha
                };
                if cell_alpha <= 0.005 {
                    continue;
                }

                let iso = format_ymd(cell.year, cell.month, cell.day);
                let is_today = cell.year == ty && cell.month == tm && cell.day == td;
                let is_selected = state.selected_date.as_deref() == Some(iso.as_str());

                // In Week mode, the date badge occupies the top `19 DIP` of the column.
                let date_band_h = if is_active_row {
                    let month_h = rect.height();
                    let week_h = (19.0 * scale).min(month_h);
                    month_h + (week_h - month_h) * week_t
                } else {
                    rect.height()
                };

                if is_selected || is_today {
                    let cx = (rect.left + rect.right) * 0.5;
                    let cy = rect.top + date_band_h * 0.45;
                    let rad = (date_band_h * 0.38).min(rect.width() * 0.36);
                    self.set_accent(
                        GREEN_R,
                        GREEN_G,
                        GREEN_B,
                        (if is_selected { 0.96 } else { 0.80 }) * cell_alpha,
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
                    bottom: rect.top + date_band_h * 0.86,
                };
                let day_w: Vec<u16> = cell.day.to_string().encode_utf16().collect();
                if is_selected || is_today {
                    self.set_accent(0.05, 0.08, 0.06, cell_alpha);
                } else if cell.in_current_month {
                    self.set_accent(0.95, 0.96, 0.98, 0.84 * cell_alpha);
                } else {
                    self.set_accent(0.70, 0.72, 0.78, 0.32 * cell_alpha);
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

                // Month mode dots (fade out smoothly as Week details fade in).
                let month_dots_alpha = cell_alpha * (1.0 - (week_t / 0.55).clamp(0.0, 1.0));
                if month_dots_alpha > 0.01 {
                    let colors = state.tasks.colors_for_date_with_ics(
                        &iso,
                        &state.ics_events,
                        today_wib_ymd(),
                    );
                    if !colors.is_empty() {
                        let dot_r = 1.8 * scale;
                        let dot_gap = 2.2 * scale;
                        let n = colors.len() as f32;
                        let span = n * (dot_r * 2.0) + (n - 1.0).max(0.0) * dot_gap;
                        let mut dx = (rect.left + rect.right - span) * 0.5 + dot_r;
                        let dy = rect.top + date_band_h - dot_r - 1.0 * scale;
                        for hex in colors {
                            let [r, g, b] = parse_hex_rgb(hex);
                            self.set_accent(r, g, b, month_dots_alpha);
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

                // Week mode per-day task list: up to 4 colored-bullet tasks + 1 gray summary row.
                if is_active_row && week_detail_alpha > 0.01 {
                    let day_items = super::tasks::build_unified_timeline(
                        &state.tasks,
                        &state.ics_events,
                        Some(&iso),
                        today_wib_ymd(),
                    );
                    if !day_items.is_empty() {
                        let list_top = rect.top + date_band_h + 3.0 * scale;
                        let avail_h = (rect.bottom - list_top).max(0.0);
                        let row_h = (13.5 * scale).min((avail_h / 5.0).max(11.0 * scale));
                        let bullet_r = 1.9 * scale;
                        let col_pad = 3.0 * scale;
                        let max_shown = 4usize;
                        let shown = day_items.len().min(max_shown);
                        let fg = self.palette.foreground;
                        let sec = self.palette.secondary;

                        for (ti, item) in day_items.iter().take(shown).enumerate() {
                            let ry = list_top + (ti as f32) * row_h;
                            if ry + row_h > rect.bottom + 2.0 * scale {
                                break;
                            }
                            let bx = rect.left + col_pad + bullet_r;
                            let by = ry + row_h * 0.5;
                            let [r, g, b] = parse_hex_rgb(&item.color_hex);
                            self.set_raw_color(r, g, b, 0.92 * week_detail_alpha);
                            unsafe {
                                self.d2d_ctx.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { x: bx, y: by },
                                        radiusX: bullet_r,
                                        radiusY: bullet_r,
                                    },
                                    &self.accent_brush,
                                );
                            }
                            let text_rc = D2D_RECT_F {
                                left: bx + bullet_r + 2.5 * scale,
                                top: ry,
                                right: (rect.right - col_pad).max(bx + bullet_r + 4.0 * scale),
                                bottom: ry + row_h,
                            };
                            let title_w: Vec<u16> = item.title.encode_utf16().collect();
                            let txt_a = (if item.completed { 0.42 } else { 0.86 }) * week_detail_alpha;
                            self.set_raw_color(fg[0], fg[1], fg[2], txt_a);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &title_w,
                                    &tf.seek_time_left,
                                    &text_rc,
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }

                        if day_items.len() > max_shown {
                            let rem = day_items.len() - max_shown;
                            let ry = list_top + (max_shown as f32) * row_h;
                            if ry + 8.0 * scale <= rect.bottom + 2.0 * scale {
                                let bx = rect.left + col_pad + bullet_r;
                                let by = ry + row_h * 0.5;
                                self.set_raw_color(sec[0], sec[1], sec[2], 0.65 * week_detail_alpha);
                                unsafe {
                                    self.d2d_ctx.FillEllipse(
                                        &D2D1_ELLIPSE {
                                            point: Vector2 { x: bx, y: by },
                                            radiusX: bullet_r,
                                            radiusY: bullet_r,
                                        },
                                        &self.accent_brush,
                                    );
                                }
                                let summary = if rem == 1 {
                                    "1 other task".to_owned()
                                } else {
                                    format!("{rem} other tasks")
                                };
                                let summary_w: Vec<u16> = summary.encode_utf16().collect();
                                let text_rc = D2D_RECT_F {
                                    left: bx + bullet_r + 2.5 * scale,
                                    top: ry,
                                    right: (rect.right - col_pad).max(bx + bullet_r + 4.0 * scale),
                                    bottom: ry + row_h,
                                };
                                self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * week_detail_alpha);
                                unsafe {
                                    self.d2d_ctx.DrawText(
                                        &summary_w,
                                        &tf.seek_time_left,
                                        &text_rc,
                                        &self.accent_brush,
                                        text_opts,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
        }

        // Topmost Z-order frameless hover tooltip for the Google Calendar external-link (`↗`) icon:
        // `"Open "` (normal, theme text) + `"Google Calendar"` (italic, soft hyperlink blue).
        if gcal_hover {
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let open_w: Vec<u16> = "Open ".encode_utf16().collect();
            let gcal_w: Vec<u16> = "Google Calendar".encode_utf16().collect();
            let tip_h = 16.0 * scale;
            let max_measure_w = 180.0 * scale;
            let open_px = self
                .measure_text_width_px(&open_w, &tf.seek_time_left, max_measure_w, tip_h)
                .unwrap_or(28.0 * scale);
            let gcal_px = self
                .measure_text_width_px(&gcal_w, &tf.seek_time_left, max_measure_w, tip_h)
                .unwrap_or(82.0 * scale);
            let total_w = open_px + gcal_px + 2.0 * scale;
            let tip_left = (gcx - total_w * 0.5).clamp(
                pill.left + 12.0 * scale,
                (pill.right - 12.0 * scale - total_w).max(pill.left + 12.0 * scale),
            );
            let tip_bottom = (layout.gcal_link_rect.top - 4.0 * scale).max(pill.top + 4.0 * scale);
            let tip_top = (tip_bottom - tip_h).max(pill.top + 2.0 * scale);

            let open_rc = D2D_RECT_F {
                left: tip_left,
                top: tip_top,
                right: tip_left + open_px + 4.0 * scale,
                bottom: tip_top + tip_h,
            };
            if is_light {
                self.set_raw_color(0.18, 0.20, 0.25, 0.88 * alpha);
            } else {
                self.set_raw_color(0.86, 0.88, 0.92, 0.88 * alpha);
            }
            let prev_align = unsafe { tf.seek_time_left.GetTextAlignment() };
            unsafe {
                let _ = tf
                    .seek_time_left
                    .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                self.d2d_ctx.DrawText(
                    &open_w,
                    &tf.seek_time_left,
                    &open_rc,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if is_light {
                self.set_raw_color(0.11, 0.36, 0.86, 0.98 * alpha);
            } else {
                self.set_raw_color(0.45, 0.72, 1.0, 0.98 * alpha);
            }
            if let Ok(dwrite_layout) = unsafe {
                self.dwrite_factory.CreateTextLayout(
                    &gcal_w,
                    &tf.seek_time_left,
                    gcal_px + 10.0 * scale,
                    tip_h,
                )
            } {
                let full_range = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: gcal_w.len() as u32,
                };
                unsafe {
                    let _ = dwrite_layout.SetFontStyle(
                        windows::Win32::Graphics::DirectWrite::DWRITE_FONT_STYLE_ITALIC,
                        full_range,
                    );
                    let _ = dwrite_layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                    self.d2d_ctx.DrawTextLayout(
                        Vector2 {
                            x: tip_left + open_px,
                            y: tip_top,
                        },
                        &dwrite_layout,
                        &self.accent_brush,
                        text_opts,
                    );
                }
            }
            unsafe {
                let _ = tf.seek_time_left.SetTextAlignment(prev_align);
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
        cfg: &NotchConfig,
        _pill: PillRect,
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

        // Mini 4-bar equalizer at the right edge of the title row (animated while playing, calm idle when paused).
        let eq_bar_w = 2.4 * scale;
        let eq_gap = 2.0 * scale;
        let eq_total_w = eq_bar_w * 4.0 + eq_gap * 3.0;
        let eq_right = layout.title_rect.right;
        let eq_left = (eq_right - eq_total_w).max(layout.title_rect.left + 40.0 * scale);
        let draw_eq = layout.title_rect.width() >= 76.0 * scale;
        let title_draw_right = if draw_eq {
            (eq_left - 8.0 * scale).max(layout.title_rect.left + 24.0 * scale)
        } else {
            layout.title_rect.right
        };

        if let Some(ref tf) = self.text_formats {
            let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

            self.set_accent(1.0, 1.0, 1.0, 0.95 * alpha);
            let title_utf16: Vec<u16> = title_text.encode_utf16().collect();
            let title_d2d = D2D_RECT_F {
                left: layout.title_rect.left,
                top: layout.title_rect.top,
                right: title_draw_right,
                bottom: layout.title_rect.bottom,
            };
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

        if draw_eq {
            const EQ_FREQ: [f32; 4] = [1.0, 1.35, 1.15, 1.45];
            const EQ_PHASE: [f32; 4] = [0.0, 1.5, 3.1, 4.6];
            let playing = state.media.has_session && state.media.is_playing;
            let eq_cy = (layout.title_rect.top + layout.title_rect.bottom) * 0.5;
            let bar_r = eq_bar_w * 0.5;
            let eq_rgb = cfg
                .lyco_palet
                .solid_rgb()
                .or_else(|| {
                    if state.media.has_session && state.media.thumbnail.is_some() {
                        Some(state.spectrum_accent_rgb)
                    } else {
                        None
                    }
                })
                .unwrap_or(self.palette.foreground);
            let eq_alpha = (if playing { 0.88 } else { 0.34 }) * alpha;
            self.set_raw_color(eq_rgb[0], eq_rgb[1], eq_rgb[2], eq_alpha);
            for i in 0..4 {
                let h = if playing {
                    let wave = 0.5 + 0.5 * (state.spectrum_phase * EQ_FREQ[i] + EQ_PHASE[i]).sin();
                    (3.4 + wave * 9.0) * scale
                } else {
                    3.2 * scale
                };
                let x0 = eq_left + i as f32 * (eq_bar_w + eq_gap);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: eq_cy - h * 0.5,
                        right: x0 + eq_bar_w,
                        bottom: eq_cy + h * 0.5,
                    },
                    radiusX: bar_r,
                    radiusY: bar_r,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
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
        // Neutral white used throughout the existing renderer represents primary ink. On light
        // surfaces, low-alpha white fills become subtle black hover/divider tints.
        let neutral = r >= 0.97 && g >= 0.97 && b >= 0.97;
        let ink = if a < 0.20 { self.palette.divider } else if a < 0.70 { self.palette.secondary } else { self.palette.foreground };
        let (r, g, b) = if neutral { (ink[0], ink[1], ink[2]) } else { (r, g, b) };
        unsafe {
            self.accent_brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
        }
    }

    fn set_raw_color(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe {
            self.accent_brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
        }
    }

    /// Draws the collapsed urgency indicator pill (`● N`) in Red (`#EF4444`) or Amber (`#F59E0B`).
    fn draw_compact_urgency_badge(
        &self,
        rect: PillRect,
        phase: UrgencyPhase,
        count: usize,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let [pr, pg, pb] = phase.rgb();
        let r = rect.height() * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: r,
            radiusY: r,
        };
        self.set_raw_color(pr, pg, pb, 0.16 * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
        }
        self.set_raw_color(pr, pg, pb, 0.36 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        let cy = (rect.top + rect.bottom) * 0.5;
        let dot_r = 2.6 * scale;
        let dot_cx = rect.left + 6.4 * scale;
        self.set_raw_color(pr, pg, pb, 0.98 * alpha);
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: dot_cx, y: cy },
                    radiusX: dot_r,
                    radiusY: dot_r,
                },
                &self.accent_brush,
            );
        }

        let label_str = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let label_w: Vec<u16> = label_str.encode_utf16().collect();
        let text_rect = D2D_RECT_F {
            left: dot_cx + dot_r + 1.5 * scale,
            top: rect.top,
            right: rect.right - 2.0 * scale,
            bottom: rect.bottom,
        };
        let fg = self.palette.foreground;
        self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &label_w,
                &tf.spotlight_badge,
                &text_rect,
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_hx_pill_badge(
        &self,
        rect: PillRect,
        label: &str,
        phase: UrgencyPhase,
        scale: f32,
        alpha: f32,
        tf: &CachedTextFormats,
    ) {
        let [pr, pg, pb] = phase.rgb();
        let r = rect.height() * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: r,
            radiusY: r,
        };
        self.set_raw_color(pr, pg, pb, 0.20 * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
        }
        self.set_raw_color(pr, pg, pb, 0.48 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }
        let wide: Vec<u16> = label.encode_utf16().collect();
        // High-legibility tinted label
        let (tr, tg, tb) = match phase {
            UrgencyPhase::Red => (0.99, 0.55, 0.55),
            UrgencyPhase::Amber => (0.98, 0.78, 0.30),
            UrgencyPhase::None => (0.60, 0.80, 0.98),
        };
        self.set_raw_color(tr, tg, tb, 0.98 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &wide,
                &tf.translate_badge,
                &to_d2d_rect(rect),
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Renders a soft bottom radial ambient glow in any RGB color (used by Red/Amber urgency phases).
    fn draw_phase_bottom_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        rgb: [f32; 3],
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let peak_alpha = (if is_light { 0.18 } else { 0.28 }) * alpha;
        if peak_alpha <= 0.002 {
            return;
        }
        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 3.0 * scale;
        let rx = (pill.width() * 0.48).max(32.0 * scale);
        let ry = 32.0 * scale;

        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.55,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.42,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: 0.0,
                },
            },
        ];
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        };
        if let Ok(stop_coll) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            if let Ok(grad_brush) =
                unsafe { self.d2d_ctx.CreateRadialGradientBrush(&props, None, &stop_coll) }
            {
                let glow_band = D2D_RECT_F {
                    left: pill.left,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&glow_band, &grad_brush);
                }
            }
        }
    }

    /// Renders the inline `"Done · Update di Google Tasks"` mini notice with clickable `#60A5FA` link.
    #[allow(clippy::too_many_arguments)]
    fn draw_google_tasks_inline_notice(
        &self,
        bar_rect: PillRect,
        prefix_rect: PillRect,
        link_rect: PillRect,
        link_hovered: bool,
        on_dark_card: bool,
        scale: f32,
        alpha: f32,
        tf: &CachedTextFormats,
    ) {
        let r = bar_rect.height() * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(bar_rect),
            radiusX: r,
            radiusY: r,
        };
        self.set_raw_color(96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, 0.11 * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
        }
        self.set_raw_color(96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, 0.28 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        let prefix_w: Vec<u16> = "Done · Update di".encode_utf16().collect();
        if on_dark_card {
            self.set_raw_color(0.86, 0.88, 0.93, 0.86 * alpha);
        } else {
            let fg = self.palette.foreground;
            self.set_raw_color(fg[0], fg[1], fg[2], 0.82 * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawText(
                &prefix_w,
                &tf.seek_time_right,
                &to_d2d_rect(prefix_rect),
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Phrase `"Google Tasks"` in `#60A5FA` (`96, 165, 250`), underlined on hover
        let link_str = "Google Tasks";
        let link_w: Vec<u16> = link_str.encode_utf16().collect();
        self.set_raw_color(
            96.0 / 255.0,
            165.0 / 255.0,
            250.0 / 255.0,
            (if link_hovered { 1.0 } else { 0.94 }) * alpha,
        );
        unsafe {
            self.d2d_ctx.DrawText(
                &link_w,
                &tf.seek_time_left,
                &to_d2d_rect(link_rect),
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        if link_hovered {
            let text_w = self
                .measure_text_width_px(
                    &link_w,
                    &tf.seek_time_left,
                    link_rect.width(),
                    link_rect.height(),
                )
                .unwrap_or(68.0 * scale)
                .min(link_rect.width());
            let ul_y = (link_rect.top + link_rect.bottom) * 0.5 + 6.0 * scale;
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: link_rect.left,
                        y: ul_y,
                    },
                    Vector2 {
                        x: link_rect.left + text_w,
                        y: ul_y,
                    },
                    &self.accent_brush,
                    (1.1 * scale).max(1.0),
                    None,
                );
            }
        }
    }

    /// Renders `NotchMode::UrgencyPeek`: thin warning header + up to 4 urgent rows (`checkbox + H-x + title`)
    /// + `+{n} lainnya` overflow + optional `"Done · Update di Google Tasks"` notice + bottom phase glow.
    fn draw_urgency_peek_contents(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = UrgencyPeekLayout::compute(pill, state, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let active_phase = if state.highest_urgency != UrgencyPhase::None {
            state.highest_urgency
        } else {
            UrgencyPhase::None
        };
        let phase_rgb = active_phase.rgb();

        // Bottom ambient glow matching highest active urgency phase (`#EF4444` Red or `#F59E0B` Amber)
        self.draw_phase_bottom_glow(cfg, pill, phase_rgb, scale, alpha);

        // 1. Thin Header: Warning triangle icon + `"Upcoming Deadlines"`
        if layout.header_rect.height() > 1.0 {
            let hcy = (layout.header_rect.top + layout.header_rect.bottom) * 0.5;
            let tri_cx = layout.header_rect.left + 7.5 * scale;
            let tri_half_w = 6.2 * scale;
            let tri_top = hcy - 5.4 * scale;
            let tri_bot = hcy + 5.2 * scale;
            let stroke = (1.45 * scale).max(1.0);
            let style = self.round_stroke_style.as_ref();

            self.set_raw_color(phase_rgb[0], phase_rgb[1], phase_rgb[2], 0.96 * alpha);
            unsafe {
                // Warning triangle outline
                self.d2d_ctx.DrawLine(
                    Vector2 { x: tri_cx, y: tri_top },
                    Vector2 {
                        x: tri_cx + tri_half_w,
                        y: tri_bot,
                    },
                    &self.accent_brush,
                    stroke,
                    style,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: tri_cx + tri_half_w,
                        y: tri_bot,
                    },
                    Vector2 {
                        x: tri_cx - tri_half_w,
                        y: tri_bot,
                    },
                    &self.accent_brush,
                    stroke,
                    style,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: tri_cx - tri_half_w,
                        y: tri_bot,
                    },
                    Vector2 { x: tri_cx, y: tri_top },
                    &self.accent_brush,
                    stroke,
                    style,
                );
                // `!` stem + dot
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: tri_cx,
                        y: hcy - 1.6 * scale,
                    },
                    Vector2 {
                        x: tri_cx,
                        y: hcy + 1.4 * scale,
                    },
                    &self.accent_brush,
                    (1.3 * scale).max(1.0),
                    style,
                );
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: tri_cx,
                            y: hcy + 3.4 * scale,
                        },
                        radiusX: 0.9 * scale,
                        radiusY: 0.9 * scale,
                    },
                    &self.accent_brush,
                );
            }

            let hdr_text_rect = D2D_RECT_F {
                left: layout.header_rect.left + 19.0 * scale,
                top: layout.header_rect.top,
                right: layout.header_rect.right - 26.0 * scale,
                bottom: layout.header_rect.bottom,
            };
            let hdr_w: Vec<u16> = "Upcoming Deadlines".encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.95 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &hdr_w,
                    &tf.spotlight_title,
                    &hdr_text_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if !state.urgent_items_cache.is_empty() {
                let cnt_w: Vec<u16> = state
                    .urgent_items_cache
                    .len()
                    .to_string()
                    .encode_utf16()
                    .collect();
                let cnt_rect = D2D_RECT_F {
                    left: (layout.header_rect.right - 28.0 * scale).max(hdr_text_rect.left),
                    top: layout.header_rect.top,
                    right: layout.header_rect.right,
                    bottom: layout.header_rect.bottom,
                };
                self.set_raw_color(phase_rgb[0], phase_rgb[1], phase_rgb[2], 0.92 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &cnt_w,
                        &tf.seek_time_right,
                        &cnt_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Thin header divider
            self.set_accent(1.0, 1.0, 1.0, 0.08 * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: layout.header_rect.left,
                        y: layout.header_rect.bottom + 1.5 * scale,
                    },
                    Vector2 {
                        x: layout.header_rect.right,
                        y: layout.header_rect.bottom + 1.5 * scale,
                    },
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    None,
                );
            }
        }

        // 2. Up to 4 urgent rows: `[ checkbox ]  [ H-x badge ]  [ Task Title ... ]`
        for (item, (key, _row_rect, check_rect, badge_rect, title_rect)) in state
            .urgent_items_cache
            .iter()
            .take(URGENCY_PEEK_MAX_ROWS)
            .zip(layout.rows.iter())
        {
            let check_hovered =
                state.hovered_peek_hit.as_ref() == Some(&UrgencyPeekHit::CheckItem(key.clone()));
            let (cbx, cby) = check_rect.center();
            let cbr = 5.5 * scale;
            let [ir, ig, ib] = item.phase.rgb();
            if check_hovered {
                self.set_raw_color(ir, ig, ib, 0.24 * alpha);
                unsafe {
                    self.d2d_ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: cbx, y: cby },
                            radiusX: cbr,
                            radiusY: cbr,
                        },
                        &self.accent_brush,
                    );
                }
            }
            self.set_raw_color(ir, ig, ib, (if check_hovered { 1.0 } else { 0.85 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: cbx, y: cby },
                        radiusX: cbr,
                        radiusY: cbr,
                    },
                    &self.accent_brush,
                    (1.45 * scale).max(1.0),
                    None,
                );
            }
            if check_hovered {
                let ck_s = (1.25 * scale).max(1.0);
                self.set_raw_color(1.0, 1.0, 1.0, 0.90 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: cbx - 2.3 * scale,
                            y: cby + 0.2 * scale,
                        },
                        Vector2 {
                            x: cbx - 0.5 * scale,
                            y: cby + 2.0 * scale,
                        },
                        &self.accent_brush,
                        ck_s,
                        None,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: cbx - 0.5 * scale,
                            y: cby + 2.0 * scale,
                        },
                        Vector2 {
                            x: cbx + 2.6 * scale,
                            y: cby - 1.8 * scale,
                        },
                        &self.accent_brush,
                        ck_s,
                        None,
                    );
                }
            }

            let hx = item.hx_label().unwrap_or_else(|| "H-0".to_owned());
            self.draw_hx_pill_badge(*badge_rect, &hx, item.phase, scale, alpha, tf);

            let title_w: Vec<u16> = item.title.encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.93 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &title_w,
                    &tf.artist,
                    &to_d2d_rect(*title_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 3. Overflow `+{n} lainnya`
        if let Some(more_r) = layout.more_rect {
            let extra = state
                .urgent_items_cache
                .len()
                .saturating_sub(URGENCY_PEEK_MAX_ROWS);
            let more_str = format!("+{extra} lainnya");
            let more_w: Vec<u16> = more_str.encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &more_w,
                    &tf.seek_time_left,
                    &to_d2d_rect(more_r),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 4. Inline `"Done · Update di Google Tasks"` mini notice when an `.ics` item was just checked
        if let (Some(bar), Some(prefix), Some(link)) = (
            layout.notice_bar_rect,
            layout.notice_prefix_rect,
            layout.google_tasks_link_rect,
        ) {
            self.draw_google_tasks_inline_notice(
                bar,
                prefix,
                link,
                state.google_tasks_link_hovered,
                false,
                scale,
                alpha,
                tf,
            );
        }
    }

    /// Reusable smooth focal radial glow drawn strictly inside `pill` and behind UI content.
    fn draw_focal_radial_glow(
        &self,
        pill: PillRect,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rgb: [f32; 3],
        peak_alpha: f32,
    ) {
        if peak_alpha <= 0.003 || rx <= 1.0 || ry <= 1.0 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.34,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.56,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.68,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.18,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: 0.0,
                },
            },
        ];
        if let Ok(stop_coll) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            if let Ok(brush) = unsafe {
                self.d2d_ctx
                    .CreateRadialGradientBrush(&props, None, &stop_coll)
            } {
                let bg_rc = to_d2d_rect(pill);
                unsafe {
                    self.d2d_ctx.FillRectangle(&bg_rc, &brush);
                }
            }
        }
    }

    /// Ultra-soft 5-stop focal radial glow with a gentler falloff curve to `0.0`
    /// so wide background glows never show a hard edge or harsh center hotspot.
    #[allow(clippy::too_many_arguments)]
    fn draw_soft_focal_radial_glow(
        &self,
        pill: PillRect,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rgb: [f32; 3],
        peak_alpha: f32,
    ) {
        if peak_alpha <= 0.003 || rx <= 1.0 || ry <= 1.0 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.25,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.62,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.50,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.30,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.09,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: 0.0,
                },
            },
        ];
        if let Ok(stop_coll) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            if let Ok(brush) = unsafe {
                self.d2d_ctx
                    .CreateRadialGradientBrush(&props, None, &stop_coll)
            } {
                let bg_rc = to_d2d_rect(pill);
                unsafe {
                    self.d2d_ctx.FillRectangle(&bg_rc, &brush);
                }
            }
        }
    }

    /// Soft bottom ambient radial aura matching Translate's elegance, driven by `lyco-palet`.
    fn draw_panel_ambient_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        rgb: [f32; 3],
        dark_peak: f32,
        light_peak: f32,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let peak_alpha = (if is_light { light_peak } else { dark_peak }) * alpha;
        if peak_alpha <= 0.002 {
            return;
        }

        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 6.0 * scale;
        let rx = (pill.width() * 0.64).max(60.0 * scale);
        let ry = (72.0 * scale).min((pill.height() * 0.88).max(28.0 * scale));

        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.25,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.68,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.52,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.34,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.11,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: 0.0,
                },
            },
        ];

        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        };

        if let Ok(stop_collection) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            if let Ok(radial_brush) = unsafe {
                self.d2d_ctx
                    .CreateRadialGradientBrush(&props, None, &stop_collection)
            } {
                let glow_rect = D2D_RECT_F {
                    left: pill.left,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&glow_rect, &radial_brush);
                }
            }
        }
    }

    /// Renders a soft blue-indigo ambient glow along the bottom edge of the panel while Translate is open.
    fn draw_translate_ambient_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let peak_alpha = (if is_light { 0.12 } else { 0.19 }) * alpha;
        if peak_alpha <= 0.002 {
            return;
        }

        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 8.0 * scale;
        let rx = (pill.width() * 0.68).max(60.0 * scale);
        let ry = (76.0 * scale).min((pill.height() * 0.90).max(28.0 * scale));

        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: 0.26,
                    g: 0.50,
                    b: 0.98,
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.26,
                color: D2D1_COLOR_F {
                    r: 0.30,
                    g: 0.44,
                    b: 0.96,
                    a: peak_alpha * 0.66,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.54,
                color: D2D1_COLOR_F {
                    r: 0.36,
                    g: 0.36,
                    b: 0.94,
                    a: peak_alpha * 0.34,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.80,
                color: D2D1_COLOR_F {
                    r: 0.38,
                    g: 0.34,
                    b: 0.94,
                    a: peak_alpha * 0.10,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: 0.38,
                    g: 0.34,
                    b: 0.94,
                    a: 0.0,
                },
            },
        ];

        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        };

        if let Ok(stop_collection) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            if let Ok(grad_brush) =
                unsafe { self.d2d_ctx.CreateRadialGradientBrush(&props, None, &stop_collection) }
            {
                let glow_band = D2D_RECT_F {
                    left: pill.left,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&glow_band, &grad_brush);
                }
            }
        }
    }

    fn draw_translate_slide(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = TranslatePaneLayout::compute(pill, scale);
        let tr = &state.translate;
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        let stroke_1px = (1.0 * scale).max(1.0);

        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let is_pitch = !is_light && cfg.surface_style == NotchSurfaceStyle::Pitch;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let (surf_rgb, card_fill_a, card_focus_a, card_border_a, pill_fill_a, pill_hover_a) =
            if is_light {
                ([0.07, 0.10, 0.18], 0.055, 0.085, 0.12, 0.060, 0.125)
            } else if is_pitch {
                ([1.0, 1.0, 1.0], 0.055, 0.082, 0.115, 0.068, 0.135)
            } else {
                // Slightly brighter elevated cards on Dark (#1E2024)
                ([1.0, 1.0, 1.0], 0.080, 0.115, 0.135, 0.095, 0.165)
            };
        let accent_blue = if is_light {
            [0.16, 0.42, 0.92]
        } else {
            [0.26, 0.54, 0.98]
        };

        // ── 1. LANGUAGE SELECTOR BAR: `[ < Source > ]  [ ⇄ ]  [ < Target > ]` (no redundant title) ──
        self.draw_translate_lang_pill(
            layout.source_pill_rect,
            layout.source_prev_rect,
            layout.source_label_rect,
            layout.source_next_rect,
            tr.source_lang_name(),
            tr.hovered_hit == Some(TranslateHit::SourcePrev),
            tr.hovered_hit == Some(TranslateHit::SourceNext),
            surf_rgb,
            pill_fill_a,
            pill_hover_a,
            card_border_a,
            fg,
            sec,
            scale,
            alpha,
            tf,
        );
        self.draw_translate_lang_pill(
            layout.target_pill_rect,
            layout.target_prev_rect,
            layout.target_label_rect,
            layout.target_next_rect,
            tr.target_lang_name(),
            tr.hovered_hit == Some(TranslateHit::TargetPrev),
            tr.hovered_hit == Some(TranslateHit::TargetNext),
            surf_rgb,
            pill_fill_a,
            pill_hover_a,
            card_border_a,
            fg,
            sec,
            scale,
            alpha,
            tf,
        );

        // Center Swap button (`⇄`)
        let swap_hovered = tr.hovered_hit == Some(TranslateHit::SwapLanguages);
        let swap_r = layout.swap_btn_rect.height() * 0.5;
        let swap_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.swap_btn_rect),
            radiusX: swap_r,
            radiusY: swap_r,
        };
        if swap_hovered {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.22 * alpha);
        } else {
            self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], pill_fill_a * alpha);
        }
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&swap_rr, &self.accent_brush);
        }
        if swap_hovered {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.55 * alpha);
        } else {
            self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], card_border_a * alpha);
        }
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&swap_rr, &self.accent_brush, stroke_1px, None);
        }
        let (scx, scy) = layout.swap_btn_rect.center();
        let sw_half = 5.4 * scale;
        let sw_dy = 2.6 * scale;
        let sw_tip = 2.4 * scale;
        let sw_stroke = (1.4 * scale).max(1.0);
        if swap_hovered {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.98 * alpha);
        } else {
            self.set_raw_color(fg[0], fg[1], fg[2], 0.82 * alpha);
        }
        unsafe {
            let st = self.round_stroke_style.as_ref();
            // Top right-pointing arrow
            let ty = scy - sw_dy;
            self.d2d_ctx.DrawLine(
                Vector2 { x: scx - sw_half, y: ty },
                Vector2 { x: scx + sw_half, y: ty },
                &self.accent_brush,
                sw_stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: scx + sw_half - sw_tip,
                    y: ty - sw_tip,
                },
                Vector2 { x: scx + sw_half, y: ty },
                &self.accent_brush,
                sw_stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: scx + sw_half - sw_tip,
                    y: ty + sw_tip,
                },
                Vector2 { x: scx + sw_half, y: ty },
                &self.accent_brush,
                sw_stroke,
                st,
            );
            // Bottom left-pointing arrow
            let by = scy + sw_dy;
            self.d2d_ctx.DrawLine(
                Vector2 { x: scx + sw_half, y: by },
                Vector2 { x: scx - sw_half, y: by },
                &self.accent_brush,
                sw_stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: scx - sw_half + sw_tip,
                    y: by - sw_tip,
                },
                Vector2 { x: scx - sw_half, y: by },
                &self.accent_brush,
                sw_stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: scx - sw_half + sw_tip,
                    y: by + sw_tip,
                },
                Vector2 { x: scx - sw_half, y: by },
                &self.accent_brush,
                sw_stroke,
                st,
            );
        }

        // ── 3A. LEFT CARD (INPUT): word-wrapped editor, blinking caret, `{len} / 800` ──
        let card_r = 12.0 * scale;
        let input_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.input_card_rect),
            radiusX: card_r,
            radiusY: card_r,
        };
        let input_hovered = tr.hovered_hit == Some(TranslateHit::InputCard);
        let in_fill = if tr.editing || input_hovered {
            card_focus_a
        } else {
            card_fill_a
        };
        self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], in_fill * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&input_rr, &self.accent_brush);
        }
        if tr.editing {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.68 * alpha);
        } else {
            self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], card_border_a * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &input_rr,
                &self.accent_brush,
                (if tr.editing { 1.3 * scale } else { stroke_1px }).max(1.0),
                None,
            );
        }

        let in_box = layout.input_text_rect;
        let in_w = in_box.width().max(8.0);
        let in_h = in_box.height().max(12.0);
        let in_clip = to_d2d_rect(in_box);
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&in_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        if tr.input_text.is_empty() {
            let placeholder: Vec<u16> = "Type or paste text to translate…".encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.52 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &placeholder,
                    &tf.translate_body,
                    &in_clip,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if tr.editing && tr.caret_visible {
                let caret_h = (15.5 * scale).min(in_h);
                self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.96 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: in_box.left + 0.8 * scale,
                            y: in_box.top + 1.0 * scale,
                        },
                        Vector2 {
                            x: in_box.left + 0.8 * scale,
                            y: in_box.top + caret_h,
                        },
                        &self.accent_brush,
                        (1.6 * scale).max(1.0),
                        None,
                    );
                }
            }
        } else {
            let wide: Vec<u16> = tr.input_text.encode_utf16().collect();
            if let Ok(dwrite_layout) = unsafe {
                self.dwrite_factory
                    .CreateTextLayout(&wide, &tf.translate_body, in_w, 4096.0)
            } {
                let cursor_u16 = tr.cursor_utf16_offset();
                let mut caret_x = 0.0f32;
                let mut caret_y = 0.0f32;
                let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
                let _ = unsafe {
                    dwrite_layout.HitTestTextPosition(
                        cursor_u16,
                        false,
                        &mut caret_x,
                        &mut caret_y,
                        &mut hit_m,
                    )
                };
                let caret_h = if hit_m.height > 1.0 {
                    hit_m.height
                } else {
                    16.0 * scale
                };

                // Compute smooth auto-scroll so the active caret line stays visible inside `in_box`.
                let mut total_m = DWRITE_TEXT_METRICS::default();
                let total_h = if unsafe { dwrite_layout.GetMetrics(&mut total_m) }.is_ok() {
                    total_m.height.max(caret_y + caret_h)
                } else {
                    caret_y + caret_h
                };
                let max_scroll = (total_h - in_h).max(0.0);
                let mut scroll_y = safe_clamp_f32(tr.input_scroll_px, 0.0, max_scroll);
                if tr.editing {
                    if caret_y + caret_h > scroll_y + in_h {
                        scroll_y = (caret_y + caret_h - in_h).min(max_scroll);
                    } else if caret_y < scroll_y {
                        scroll_y = caret_y.max(0.0);
                    }
                }

                // Selection highlight (`Ctrl+A` / `Shift+Arrow`)
                if let Some((sel_start, sel_len)) = tr.selection_utf16_range() {
                    let mut actual_count = 0u32;
                    let _ = unsafe {
                        dwrite_layout.HitTestTextRange(
                            sel_start,
                            sel_len,
                            in_box.left,
                            in_box.top - scroll_y,
                            None,
                            &mut actual_count,
                        )
                    };
                    if actual_count > 0 && actual_count <= 256 {
                        let mut sel_boxes =
                            vec![DWRITE_HIT_TEST_METRICS::default(); actual_count as usize];
                        if unsafe {
                            dwrite_layout.HitTestTextRange(
                                sel_start,
                                sel_len,
                                in_box.left,
                                in_box.top - scroll_y,
                                Some(&mut sel_boxes),
                                &mut actual_count,
                            )
                        }
                        .is_ok()
                        {
                            self.set_raw_color(
                                accent_blue[0],
                                accent_blue[1],
                                accent_blue[2],
                                0.28 * alpha,
                            );
                            for b in sel_boxes.iter().take(actual_count as usize) {
                                let r = D2D_RECT_F {
                                    left: b.left,
                                    top: b.top,
                                    right: b.left + b.width.max(3.0 * scale),
                                    bottom: b.top + b.height,
                                };
                                unsafe {
                                    self.d2d_ctx.FillRectangle(&r, &self.accent_brush);
                                }
                            }
                        }
                    }
                }

                self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
                unsafe {
                    self.d2d_ctx.DrawTextLayout(
                        Vector2 {
                            x: in_box.left,
                            y: in_box.top - scroll_y,
                        },
                        &dwrite_layout,
                        &self.accent_brush,
                        text_opts,
                    );
                }

                if tr.editing && tr.caret_visible {
                    let cx_px = safe_clamp_f32(in_box.left + caret_x, in_box.left, in_box.right - 1.0);
                    let cy_top = in_box.top + caret_y - scroll_y;
                    self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.98 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: cx_px,
                                y: cy_top + 1.0 * scale,
                            },
                            Vector2 {
                                x: cx_px,
                                y: cy_top + caret_h - 1.0 * scale,
                            },
                            &self.accent_brush,
                            (1.6 * scale).max(1.0),
                            None,
                        );
                    }
                }
            }
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }

        // Character counter `{len} / 800` at bottom-right of input card
        let char_len = tr.input_char_count();
        let counter_str = format!("{char_len} / {TRANSLATE_MAX_CHARS}");
        let counter_w: Vec<u16> = counter_str.encode_utf16().collect();
        if char_len >= TRANSLATE_MAX_CHARS {
            self.set_raw_color(0.95, 0.42, 0.38, 0.92 * alpha);
        } else if char_len >= TRANSLATE_MAX_CHARS - 50 {
            self.set_raw_color(0.94, 0.70, 0.30, 0.88 * alpha);
        } else {
            self.set_raw_color(sec[0], sec[1], sec[2], 0.65 * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawText(
                &counter_w,
                &tf.seek_time_right,
                &to_d2d_rect(layout.char_counter_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // ── 3B. RIGHT CARD (OUTPUT): word-wrapped output, thin loading bar, `Copy` pill ──
        let output_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.output_card_rect),
            radiusX: card_r,
            radiusY: card_r,
        };
        self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], card_fill_a * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&output_rr, &self.accent_brush);
        }
        self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], card_border_a * alpha);
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&output_rr, &self.accent_brush, stroke_1px, None);
        }

        // Thin animated loading bar along top inner edge while waiting for Gemini response
        if tr.status == TranslateStatus::Loading {
            let track_inset = 10.0 * scale;
            let track_l = layout.output_card_rect.left + track_inset;
            let track_r = (layout.output_card_rect.right - track_inset).max(track_l + 16.0 * scale);
            let track_w = track_r - track_l;
            let track_top = layout.output_card_rect.top + 2.5 * scale;
            let track_h = (2.0 * scale).max(1.5);
            let base_bar = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track_l,
                    top: track_top,
                    right: track_r,
                    bottom: track_top + track_h,
                },
                radiusX: track_h * 0.5,
                radiusY: track_h * 0.5,
            };
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.16 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&base_bar, &self.accent_brush);
            }

            let seg_w = track_w * 0.34;
            let phase = tr.loading_phase.clamp(0.0, 1.0);
            let travel = track_w + seg_w;
            let raw_l = track_l - seg_w + travel * phase;
            let cl_l = raw_l.clamp(track_l, track_r);
            let cl_r = (raw_l + seg_w).clamp(track_l, track_r);
            if cl_r - cl_l > 1.0 {
                let active_bar = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cl_l,
                        top: track_top,
                        right: cl_r,
                        bottom: track_top + track_h,
                    },
                    radiusX: track_h * 0.5,
                    radiusY: track_h * 0.5,
                };
                self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.92 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&active_bar, &self.accent_brush);
                }
            }
        }

        let out_box = layout.output_text_rect;
        let out_w = out_box.width().max(8.0);
        let out_h = out_box.height().max(12.0);
        let out_clip = to_d2d_rect(out_box);
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&out_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        match tr.status {
            TranslateStatus::Error(ref err_msg) => {
                let wide: Vec<u16> = err_msg.encode_utf16().collect();
                if is_light {
                    self.set_raw_color(0.82, 0.24, 0.22, 0.94 * alpha);
                } else {
                    self.set_raw_color(0.98, 0.52, 0.48, 0.94 * alpha);
                }
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.translate_body,
                        &out_clip,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            TranslateStatus::Loading if tr.output_text.is_empty() => {
                let wide: Vec<u16> = "Translating…".encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.65 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.translate_body,
                        &out_clip,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            TranslateStatus::Idle if tr.output_text.is_empty() => {
                let wide: Vec<u16> = "Translation".encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.45 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.translate_body,
                        &out_clip,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            _ => {
                let wide: Vec<u16> = tr.output_text.encode_utf16().collect();
                if let Ok(out_layout) = unsafe {
                    self.dwrite_factory
                        .CreateTextLayout(&wide, &tf.translate_body, out_w, 4096.0)
                } {
                    let mut out_m = DWRITE_TEXT_METRICS::default();
                    let total_h = if unsafe { out_layout.GetMetrics(&mut out_m) }.is_ok() {
                        out_m.height
                    } else {
                        out_h
                    };
                    let max_scroll = (total_h - out_h).max(0.0);
                    let scroll_y = safe_clamp_f32(tr.output_scroll_px, 0.0, max_scroll);
                    let text_alpha = if tr.status == TranslateStatus::Loading {
                        0.58 * alpha
                    } else {
                        0.95 * alpha
                    };
                    self.set_raw_color(fg[0], fg[1], fg[2], text_alpha);
                    unsafe {
                        self.d2d_ctx.DrawTextLayout(
                            Vector2 {
                                x: out_box.left,
                                y: out_box.top - scroll_y,
                            },
                            &out_layout,
                            &self.accent_brush,
                            text_opts,
                        );
                    }
                }
            }
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }

        // Bottom-right `Copy` / `Copied` pill button
        let copied_fresh = tr.is_copied_fresh(Instant::now());
        let can_copy = !tr.output_text.is_empty() && !matches!(tr.status, TranslateStatus::Error(_));
        let copy_hovered = can_copy && tr.hovered_hit == Some(TranslateHit::CopyOutput);
        let copy_r = layout.copy_btn_rect.height() * 0.5;
        let copy_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.copy_btn_rect),
            radiusX: copy_r,
            radiusY: copy_r,
        };
        if copied_fresh {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.24 * alpha);
        } else if copy_hovered {
            self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], pill_hover_a * 1.25 * alpha);
        } else {
            self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], pill_fill_a * alpha);
        }
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&copy_rr, &self.accent_brush);
        }
        if copied_fresh {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.65 * alpha);
        } else {
            self.set_raw_color(
                surf_rgb[0],
                surf_rgb[1],
                surf_rgb[2],
                (if can_copy { card_border_a * 1.2 } else { card_border_a * 0.6 }) * alpha,
            );
        }
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&copy_rr, &self.accent_brush, stroke_1px, None);
        }
        let copy_label: Vec<u16> = if copied_fresh { "Copied" } else { "Copy" }
            .encode_utf16()
            .collect();
        if copied_fresh {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.98 * alpha);
        } else if can_copy {
            self.set_raw_color(
                fg[0],
                fg[1],
                fg[2],
                (if copy_hovered { 0.98 } else { 0.84 }) * alpha,
            );
        } else {
            self.set_raw_color(sec[0], sec[1], sec[2], 0.36 * alpha);
        }
        unsafe {
            self.d2d_ctx.DrawText(
                &copy_label,
                &tf.spotlight_badge,
                &to_d2d_rect(layout.copy_btn_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // ── 4. FOOTER: `Translated by Gemini · Ctrl+Z undo · Ctrl+Shift+Z redo` ──
        let footer_w: Vec<u16> = "Translated by Gemini · Ctrl+Z undo · Ctrl+Shift+Z redo"
            .encode_utf16()
            .collect();
        self.set_raw_color(sec[0], sec[1], sec[2], 0.62 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &footer_w,
                &tf.seek_time_left,
                &to_d2d_rect(layout.footer_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // ── 5. TOPMOST LANGUAGE DROPDOWN (above input/output cards & footer) ──
        if let Some(side) = tr.open_dropdown.or(tr.dropdown_anim_side) {
            let raw_t = safe_clamp_f32(tr.dropdown_anim_progress, 0.0, 1.0);
            let eased = ease_out_cubic(raw_t);
            let dd_alpha = alpha * eased;
            if dd_alpha <= 0.004 {
                return;
            }
            let (base_dd_rect, row_h, visible_rows) = layout.dropdown_geometry(pill, side, scale);
            // Lightweight fade + vertical translate only (no per-frame scale-Y re-rasterization).
            let slide_y = -(1.0 - eased) * 7.0 * scale;
            let dd_rect = PillRect {
                left: base_dd_rect.left,
                top: base_dd_rect.top + slide_y,
                right: base_dd_rect.right,
                bottom: base_dd_rect.bottom + slide_y,
            };
            let dd_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(dd_rect),
                radiusX: 10.0 * scale,
                radiusY: 10.0 * scale,
            };
            if is_light {
                self.set_raw_color(0.99, 0.99, 1.0, 0.98 * dd_alpha);
            } else if is_pitch {
                self.set_raw_color(0.06, 0.06, 0.08, 0.98 * dd_alpha);
            } else {
                self.set_raw_color(0.11, 0.12, 0.15, 0.98 * dd_alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&dd_rr, &self.accent_brush);
            }
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, 0.14 * dd_alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.14 * dd_alpha);
            }
            unsafe {
                self.d2d_ctx
                    .DrawRoundedRectangle(&dd_rr, &self.accent_brush, stroke_1px, None);
            }

            let range = super::translate::TranslateState::dropdown_indices(side);
            let total = range.len();
            let active_idx = match side {
                super::translate::TranslateDropdown::Source => tr.source_lang_idx,
                super::translate::TranslateDropdown::Target => tr.target_lang_idx,
            };
            let max_scroll_px = (total.saturating_sub(visible_rows) as f32 * row_h).max(0.0);
            let scroll_px = tr.dropdown_scroll_current.clamp(0.0, max_scroll_px);
            let inner_top = dd_rect.top + 4.0 * scale;
            let inner_bottom = dd_rect.bottom - 4.0 * scale;
            let row_pad_x = 8.0 * scale;

            let clip_rc = D2D_RECT_F {
                left: dd_rect.left,
                top: inner_top,
                right: dd_rect.right,
                bottom: inner_bottom,
            };
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }

            let prev_align = unsafe { tf.artist.GetTextAlignment() };
            unsafe {
                let _ = tf.artist.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }

            let first_i = (scroll_px / row_h).floor().max(0.0) as usize;
            let last_i = (((scroll_px + (inner_bottom - inner_top)) / row_h).ceil().max(0.0) as usize)
                .min(total);
            for i in first_i..last_i {
                let lang_idx = range.start + i;
                let Some(label) = super::translate::TRANSLATE_LANGUAGES.get(lang_idx) else {
                    break;
                };
                let ry = inner_top + i as f32 * row_h - scroll_px;
                let is_selected = lang_idx == active_idx;
                let is_hovered = tr.dropdown_hovered_idx == Some(lang_idx);
                let row_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: dd_rect.left + 4.0 * scale,
                        top: ry + 1.0 * scale,
                        right: dd_rect.right - (if total > visible_rows { 9.0 } else { 4.0 }) * scale,
                        bottom: ry + row_h - 1.0 * scale,
                    },
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                if is_selected {
                    self.set_raw_color(
                        accent_blue[0],
                        accent_blue[1],
                        accent_blue[2],
                        (if is_light { 0.18 } else { 0.24 }) * dd_alpha,
                    );
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                    }
                } else if is_hovered {
                    self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], pill_hover_a * dd_alpha);
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                    }
                }

                let text_rc = D2D_RECT_F {
                    left: dd_rect.left + row_pad_x + 2.0 * scale,
                    top: ry,
                    right: dd_rect.right - (if total > visible_rows { 12.0 } else { 8.0 }) * scale,
                    bottom: ry + row_h,
                };
                let wide: Vec<u16> = label.encode_utf16().collect();
                if is_selected {
                    self.set_raw_color(
                        if is_light { 0.10 } else { 0.56 },
                        if is_light { 0.34 } else { 0.78 },
                        if is_light { 0.86 } else { 1.0 },
                        0.98 * dd_alpha,
                    );
                } else {
                    self.set_raw_color(fg[0], fg[1], fg[2], (if is_hovered { 0.96 } else { 0.82 }) * dd_alpha);
                }
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.artist,
                        &text_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            unsafe {
                let _ = tf.artist.SetTextAlignment(prev_align);
            }

            // Thin scroll indicator when list overflows visible rows.
            if total > visible_rows && max_scroll_px > 0.0 {
                let track_top = inner_top + 2.0 * scale;
                let track_h = (visible_rows as f32 * row_h - 4.0 * scale).max(12.0 * scale);
                let thumb_h = ((visible_rows as f32 / total as f32) * track_h).clamp(12.0 * scale, track_h);
                let frac = (scroll_px / max_scroll_px).clamp(0.0, 1.0);
                let thumb_top = track_top + frac * (track_h - thumb_h);
                let thumb_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: dd_rect.right - 5.5 * scale,
                        top: thumb_top,
                        right: dd_rect.right - 3.0 * scale,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 1.2 * scale,
                    radiusY: 1.2 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.24 * dd_alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&thumb_rr, &self.accent_brush);
                }
            }

            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_translate_lang_pill(
        &self,
        pill_rect: PillRect,
        prev_rect: PillRect,
        label_rect: PillRect,
        next_rect: PillRect,
        lang_name: &str,
        prev_hovered: bool,
        next_hovered: bool,
        surf_rgb: [f32; 3],
        fill_a: f32,
        hover_a: f32,
        border_a: f32,
        fg: [f32; 3],
        sec: [f32; 3],
        scale: f32,
        alpha: f32,
        tf: &CachedTextFormats,
    ) {
        let r = pill_rect.height() * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(pill_rect),
            radiusX: r,
            radiusY: r,
        };
        self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], fill_a * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
        }
        self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], border_a * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &rr,
                &self.accent_brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }

        for (btn_rect, hovered, is_prev) in [
            (prev_rect, prev_hovered, true),
            (next_rect, next_hovered, false),
        ] {
            if hovered {
                let inset = 2.0 * scale;
                let h_rect = PillRect {
                    left: btn_rect.left + inset,
                    top: btn_rect.top + inset,
                    right: (btn_rect.right - inset).max(btn_rect.left + inset),
                    bottom: (btn_rect.bottom - inset).max(btn_rect.top + inset),
                };
                let hr = h_rect.height() * 0.5;
                self.set_raw_color(surf_rgb[0], surf_rgb[1], surf_rgb[2], hover_a * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: to_d2d_rect(h_rect),
                            radiusX: hr,
                            radiusY: hr,
                        },
                        &self.accent_brush,
                    );
                }
            }
            let (cx, cy) = btn_rect.center();
            let dx = 2.4 * scale;
            let dy = 3.8 * scale;
            let dir = if is_prev { -1.0f32 } else { 1.0f32 };
            if hovered {
                self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
            } else {
                self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * alpha);
            }
            let stroke = (1.45 * scale).max(1.0);
            let style = self.round_stroke_style.as_ref();
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx - dir * dx * 0.5,
                        y: cy - dy,
                    },
                    Vector2 {
                        x: cx + dir * dx * 0.5,
                        y: cy,
                    },
                    &self.accent_brush,
                    stroke,
                    style,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx + dir * dx * 0.5,
                        y: cy,
                    },
                    Vector2 {
                        x: cx - dir * dx * 0.5,
                        y: cy + dy,
                    },
                    &self.accent_brush,
                    stroke,
                    style,
                );
            }
        }

        let lang_w: Vec<u16> = lang_name.encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.95 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &lang_w,
                &tf.compact_date_centered,
                &to_d2d_rect(label_rect),
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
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

    /// Renders a smooth 4-point Gemini sparkle glyph centered at `(cx, cy)`.
    fn draw_gemini_sparkle_icon(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        rgb: [f32; 3],
        alpha: f32,
        with_glint: bool,
    ) {
        if alpha <= 0.005 || radius <= 0.5 {
            return;
        }
        let Ok(raw_path) = (unsafe { self.gpu.d2d_factory.CreatePathGeometry() }) else {
            return;
        };
        let path: ID2D1PathGeometry = raw_path.into();
        let Ok(sink) = (unsafe { path.Open() }) else {
            return;
        };

        let r = radius;
        let k = r * 0.24;
        let top = Vector2 { x: cx, y: cy - r };
        let right = Vector2 { x: cx + r, y: cy };
        let bottom = Vector2 { x: cx, y: cy + r };
        let left = Vector2 { x: cx - r, y: cy };

        unsafe {
            sink.BeginFigure(top, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { x: cx + k * 0.35, y: cy - k },
                point2: Vector2 { x: cx + k, y: cy - k * 0.35 },
                point3: right,
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { x: cx + k, y: cy + k * 0.35 },
                point2: Vector2 { x: cx + k * 0.35, y: cy + k },
                point3: bottom,
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { x: cx - k * 0.35, y: cy + k },
                point2: Vector2 { x: cx - k, y: cy + k * 0.35 },
                point3: left,
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { x: cx - k, y: cy - k * 0.35 },
                point2: Vector2 { x: cx - k * 0.35, y: cy - k },
                point3: top,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
        }

        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.FillGeometry(&path, &self.accent_brush, None);
            if with_glint {
                let gr = (r * 0.20).max(0.9);
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: cx + r * 0.70,
                            y: cy - r * 0.68,
                        },
                        radiusX: gr,
                        radiusY: gr,
                    },
                    &self.accent_brush,
                );
            }
        }
    }

    /// Enhanced blue-indigo bottom ambient aura for Ask Gemini (~20-25% thicker & richer than Translate).
    fn draw_ask_gemini_ambient_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let peak_alpha = (if is_light { 0.24 } else { 0.40 }) * alpha;
        if peak_alpha <= 0.002 {
            return;
        }

        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 6.0 * scale;
        let rx = (pill.width() * 0.66).max(62.0 * scale);
        let ry = (76.0 * scale).min((pill.height() * 0.88).max(32.0 * scale));

        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: 0.26,
                    g: 0.52,
                    b: 0.99,
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.54,
                color: D2D1_COLOR_F {
                    r: 0.38,
                    g: 0.35,
                    b: 0.95,
                    a: peak_alpha * 0.52,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: 0.38,
                    g: 0.35,
                    b: 0.95,
                    a: 0.0,
                },
            },
        ];

        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        };

        if let Ok(stop_collection) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            if let Ok(radial_brush) = unsafe {
                self.d2d_ctx
                    .CreateRadialGradientBrush(&props, None, &stop_collection)
            } {
                let glow_rect = D2D_RECT_F {
                    left: pill.left,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&glow_rect, &radial_brush);
                }
            }
        }
    }

    /// Renders one of the 3 naked thin-line action icons (`Copy`, `Regenerate`, `Clear`) below a Gemini reply.
    fn draw_chat_action_icon(
        &self,
        hit: ChatHit,
        rect: PillRect,
        copied_feedback: bool,
        hovered: bool,
        fg: [f32; 3],
        accent_blue: [f32; 3],
        scale: f32,
        alpha: f32,
    ) {
        let (cx, cy) = rect.center();
        let stroke = (1.3 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();

        if copied_feedback {
            self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.96 * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 { x: cx - 4.2 * scale, y: cy + 0.3 * scale },
                    Vector2 { x: cx - 1.2 * scale, y: cy + 3.2 * scale },
                    &self.accent_brush,
                    (1.5 * scale).max(1.0),
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: cx - 1.2 * scale, y: cy + 3.2 * scale },
                    Vector2 { x: cx + 4.4 * scale, y: cy - 2.8 * scale },
                    &self.accent_brush,
                    (1.5 * scale).max(1.0),
                    st,
                );
            }
            return;
        }

        let icon_alpha = (if hovered { 0.94 } else { 0.44 }) * alpha;
        match hit {
            ChatHit::CopyMessage(_) => {
                if hovered {
                    self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], icon_alpha);
                } else {
                    self.set_raw_color(fg[0], fg[1], fg[2], icon_alpha);
                }
                let front = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 2.6 * scale,
                        top: cy - 2.4 * scale,
                        right: cx + 4.2 * scale,
                        bottom: cy + 4.8 * scale,
                    },
                    radiusX: 1.5 * scale,
                    radiusY: 1.5 * scale,
                };
                unsafe {
                    self.d2d_ctx
                        .DrawRoundedRectangle(&front, &self.accent_brush, stroke, None);
                    // Back sheet corner L-lines
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: cx - 4.4 * scale, y: cy + 2.2 * scale },
                        Vector2 { x: cx - 4.4 * scale, y: cy - 4.4 * scale },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: cx - 4.4 * scale, y: cy - 4.4 * scale },
                        Vector2 { x: cx + 2.0 * scale, y: cy - 4.4 * scale },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                }
            }
            ChatHit::Regenerate(_) => {
                if hovered {
                    self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], icon_alpha);
                } else {
                    self.set_raw_color(fg[0], fg[1], fg[2], icon_alpha);
                }
                let r = 4.4 * scale;
                // Draw 270-degree circular arc with 7 short segments + arrowhead at top-right
                let start_deg = 40.0_f32.to_radians();
                let end_deg = 335.0_f32.to_radians();
                let steps = 8usize;
                unsafe {
                    for s_idx in 0..steps {
                        let t0 = start_deg + (end_deg - start_deg) * (s_idx as f32 / steps as f32);
                        let t1 =
                            start_deg + (end_deg - start_deg) * ((s_idx + 1) as f32 / steps as f32);
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: cx + r * t0.cos(),
                                y: cy + r * t0.sin(),
                            },
                            Vector2 {
                                x: cx + r * t1.cos(),
                                y: cy + r * t1.sin(),
                            },
                            &self.accent_brush,
                            stroke,
                            st,
                        );
                    }
                    let tip_x = cx + r * end_deg.cos();
                    let tip_y = cy + r * end_deg.sin();
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: tip_x - 2.6 * scale,
                            y: tip_y - 0.8 * scale,
                        },
                        Vector2 { x: tip_x, y: tip_y },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: tip_x - 0.5 * scale,
                            y: tip_y + 2.6 * scale,
                        },
                        Vector2 { x: tip_x, y: tip_y },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                }
            }
            ChatHit::ClearChat => {
                if hovered {
                    self.set_raw_color(0.95, 0.44, 0.42, icon_alpha);
                } else {
                    self.set_raw_color(fg[0], fg[1], fg[2], icon_alpha);
                }
                unsafe {
                    // Top lid + tiny handle
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: cx - 4.6 * scale, y: cy - 2.8 * scale },
                        Vector2 { x: cx + 4.6 * scale, y: cy - 2.8 * scale },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: cx - 1.8 * scale, y: cy - 4.4 * scale },
                        Vector2 { x: cx + 1.8 * scale, y: cy - 4.4 * scale },
                        &self.accent_brush,
                        stroke,
                        st,
                    );
                    // Can body
                    let body = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - 3.4 * scale,
                            top: cy - 2.6 * scale,
                            right: cx + 3.4 * scale,
                            bottom: cy + 4.6 * scale,
                        },
                        radiusX: 1.2 * scale,
                        radiusY: 1.2 * scale,
                    };
                    self.d2d_ctx
                        .DrawRoundedRectangle(&body, &self.accent_brush, stroke, None);
                }
            }
            _ => {}
        }
    }

    /// Renders the Spotlight-style floating Ask Gemini multi-turn chat panel.
    fn draw_ask_gemini_contents(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        self.chat_action_hits.borrow_mut().clear();
        let Some(ref tf) = self.text_formats else {
            return;
        };

        let layout = AskGeminiLayout::compute(pill, state, scale);
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let is_pitch = cfg.surface_style == NotchSurfaceStyle::Pitch && !is_light;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let accent_blue = if is_light {
            [0.16, 0.44, 0.92]
        } else {
            [0.32, 0.58, 0.99]
        };
        let stroke_1px = (1.0 * scale).max(1.0);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        // ── 1. TOP INPUT BAR: Back `‹` + Blue Sparkle + "Ask anything..." + shortcut badge + `×` ──
        let (bcx, bcy) = layout.back_btn_rect.center();
        if state.ask_gemini_back_hovered {
            let br = layout.back_btn_rect.width() * 0.5;
            self.set_raw_color(fg[0], fg[1], fg[2], 0.09 * alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: bcx, y: bcy },
                        radiusX: br,
                        radiusY: br,
                    },
                    &self.accent_brush,
                );
            }
        }
        let ch_dx = 3.2 * scale;
        let ch_dy = 4.6 * scale;
        self.set_raw_color(
            fg[0],
            fg[1],
            fg[2],
            (if state.ask_gemini_back_hovered { 0.92 } else { 0.48 }) * alpha,
        );
        unsafe {
            let st = self.round_stroke_style.as_ref();
            let ch_stroke = (1.45 * scale).max(1.0);
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: bcx + ch_dx * 0.5,
                    y: bcy - ch_dy,
                },
                Vector2 {
                    x: bcx - ch_dx * 0.5,
                    y: bcy,
                },
                &self.accent_brush,
                ch_stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: bcx - ch_dx * 0.5,
                    y: bcy,
                },
                Vector2 {
                    x: bcx + ch_dx * 0.5,
                    y: bcy + ch_dy,
                },
                &self.accent_brush,
                ch_stroke,
                st,
            );
        }

        let (sp_x, sp_y) = layout.sparkle_center;
        self.draw_gemini_sparkle_icon(sp_x, sp_y, 6.4 * scale, accent_blue, 0.96 * alpha, true);

        let in_box = layout.input_text_rect;
        let in_w = in_box.width().max(12.0);
        let in_h = in_box.height().max(14.0);
        let in_clip = to_d2d_rect(in_box);
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&in_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        if state.chat.input_text.is_empty() {
            let missing_api_key = cfg.effective_gemini_api_key().is_none();
            let placeholder_str = if missing_api_key {
                "API key belum diatur \u{2014} tambahkan di Settings \u{2192} Integrations (disimpan lokal & private)."
            } else {
                "Ask anything..."
            };
            let placeholder: Vec<u16> = placeholder_str.encode_utf16().collect();
            let placeholder_tf = if missing_api_key {
                &tf.spotlight_subtitle
            } else {
                &tf.chat_input
            };
            self.set_raw_color(sec[0], sec[1], sec[2], (if missing_api_key { 0.68 } else { 0.54 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &placeholder,
                    placeholder_tf,
                    &in_clip,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if state.chat.caret_visible {
                let caret_h = (16.5 * scale).min(in_h);
                self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.95 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: in_box.left + 0.8 * scale,
                            y: in_box.top + 1.0 * scale,
                        },
                        Vector2 {
                            x: in_box.left + 0.8 * scale,
                            y: in_box.top + caret_h,
                        },
                        &self.accent_brush,
                        (1.6 * scale).max(1.0),
                        None,
                    );
                }
            }
        } else {
            let wide: Vec<u16> = state.chat.input_text.encode_utf16().collect();
            if let Ok(dwrite_layout) = unsafe {
                self.dwrite_factory
                    .CreateTextLayout(&wide, &tf.chat_input, in_w, 2048.0)
            } {
                let cursor_u16 = state.chat.cursor_utf16_offset();
                let mut caret_x = 0.0f32;
                let mut caret_y = 0.0f32;
                let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
                let _ = unsafe {
                    dwrite_layout.HitTestTextPosition(
                        cursor_u16,
                        false,
                        &mut caret_x,
                        &mut caret_y,
                        &mut hit_m,
                    )
                };
                let caret_h = if hit_m.height > 1.0 {
                    hit_m.height
                } else {
                    17.0 * scale
                };

                let mut total_m = DWRITE_TEXT_METRICS::default();
                let total_h = if unsafe { dwrite_layout.GetMetrics(&mut total_m) }.is_ok() {
                    total_m.height.max(caret_y + caret_h)
                } else {
                    caret_y + caret_h
                };
                let max_in_scroll = (total_h - in_h).max(0.0);
                let mut in_scroll_y = 0.0f32;
                if caret_y + caret_h > in_h {
                    in_scroll_y = (caret_y + caret_h - in_h).min(max_in_scroll);
                }

                if let Some((sel_start, sel_len)) = state.chat.selection_utf16_range() {
                    let mut actual_count = 0u32;
                    let _ = unsafe {
                        dwrite_layout.HitTestTextRange(
                            sel_start,
                            sel_len,
                            in_box.left,
                            in_box.top - in_scroll_y,
                            None,
                            &mut actual_count,
                        )
                    };
                    if actual_count > 0 && actual_count <= 128 {
                        let mut sel_boxes =
                            vec![DWRITE_HIT_TEST_METRICS::default(); actual_count as usize];
                        if unsafe {
                            dwrite_layout.HitTestTextRange(
                                sel_start,
                                sel_len,
                                in_box.left,
                                in_box.top - in_scroll_y,
                                Some(&mut sel_boxes),
                                &mut actual_count,
                            )
                        }
                        .is_ok()
                        {
                            self.set_raw_color(
                                accent_blue[0],
                                accent_blue[1],
                                accent_blue[2],
                                0.26 * alpha,
                            );
                            for b in sel_boxes.iter().take(actual_count as usize) {
                                let sel_rc = D2D_RECT_F {
                                    left: b.left,
                                    top: b.top,
                                    right: b.left + b.width.max(2.0),
                                    bottom: b.top + b.height,
                                };
                                unsafe {
                                    self.d2d_ctx.FillRectangle(&sel_rc, &self.accent_brush);
                                }
                            }
                        }
                    }
                }

                self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                unsafe {
                    self.d2d_ctx.DrawTextLayout(
                        Vector2 {
                            x: in_box.left,
                            y: in_box.top - in_scroll_y,
                        },
                        &dwrite_layout,
                        &self.accent_brush,
                        text_opts,
                    );
                }

                if state.chat.caret_visible {
                    let cx_px = (in_box.left + caret_x).clamp(in_box.left, in_box.right - 1.0);
                    let cy_top = in_box.top + caret_y - in_scroll_y;
                    self.set_raw_color(accent_blue[0], accent_blue[1], accent_blue[2], 0.96 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 { x: cx_px, y: cy_top },
                            Vector2 {
                                x: cx_px,
                                y: cy_top + caret_h,
                            },
                            &self.accent_brush,
                            (1.6 * scale).max(1.0),
                            None,
                        );
                    }
                }
            }
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }

        // Subtle shortcut badge `Ctrl + Alt + Space`
        if layout.show_hotkey_badge {
            let badge_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(layout.hotkey_badge_rect),
                radiusX: 5.0 * scale,
                radiusY: 5.0 * scale,
            };
            let border_a = if is_light { 0.12 } else { 0.11 };
            self.set_raw_color(fg[0], fg[1], fg[2], border_a * alpha);
            unsafe {
                self.d2d_ctx
                    .DrawRoundedRectangle(&badge_rr, &self.accent_brush, stroke_1px, None);
            }
            let hk_w: Vec<u16> = "Ctrl + Alt + Space".encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.56 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &hk_w,
                    &tf.translate_badge,
                    &to_d2d_rect(layout.hotkey_badge_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Close button `×`
        let close_hovered = state.chat.hovered_hit == Some(ChatHit::Close);
        let (ccx, ccy) = layout.close_btn_rect.center();
        if close_hovered {
            let r = layout.close_btn_rect.width() * 0.5;
            self.set_raw_color(fg[0], fg[1], fg[2], 0.10 * alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: ccx, y: ccy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &self.accent_brush,
                );
            }
        }
        let x_arm = 4.0 * scale;
        self.set_raw_color(
            fg[0],
            fg[1],
            fg[2],
            (if close_hovered { 0.92 } else { 0.52 }) * alpha,
        );
        unsafe {
            let st = self.round_stroke_style.as_ref();
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: ccx - x_arm,
                    y: ccy - x_arm,
                },
                Vector2 {
                    x: ccx + x_arm,
                    y: ccy + x_arm,
                },
                &self.accent_brush,
                (1.4 * scale).max(1.0),
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: ccx + x_arm,
                    y: ccy - x_arm,
                },
                Vector2 {
                    x: ccx - x_arm,
                    y: ccy + x_arm,
                },
                &self.accent_brush,
                (1.4 * scale).max(1.0),
                st,
            );
        }

        // Thin horizontal divider below input bar (consistent 0.06 dark / 0.08 light).
        let div_a = if is_light { 0.08 } else { 0.06 };
        self.set_raw_color(fg[0], fg[1], fg[2], div_a * alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: pill.left + 16.0 * scale,
                    y: layout.divider_y,
                },
                Vector2 {
                    x: pill.right - 16.0 * scale,
                    y: layout.divider_y,
                },
                &self.accent_brush,
                stroke_1px,
                None,
            );
        }

        // ── 2. SCROLLABLE CONVERSATION AREA ──
        let view = layout.chat_viewport_rect;
        let view_w = view.width();
        let view_h = view.height();
        if view_h >= 24.0 * scale && view_w >= 80.0 * scale && state.chat.has_conversation() {
            enum MeasuredTurn {
                User {
                    idx: usize,
                    layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
                    bubble_w: f32,
                    bubble_h: f32,
                    block_h: f32,
                },
                Model {
                    idx: usize,
                    layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
                    text_h: f32,
                    block_h: f32,
                    is_error: bool,
                },
            }

            let user_max_text_w = (view_w * 0.72).max(80.0 * scale);
            let model_max_text_w = (view_w - 6.0 * scale).max(80.0 * scale);
            let mut measured: Vec<MeasuredTurn> = Vec::with_capacity(state.chat.messages.len());
            let mut total_h = 8.0 * scale;

            for (idx, msg) in state.chat.messages.iter().enumerate() {
                let wide: Vec<u16> = msg.display_text.encode_utf16().collect();
                let max_w = match msg.role {
                    ChatRole::User => user_max_text_w,
                    ChatRole::Model => model_max_text_w,
                };
                let Ok(dw_layout) = (unsafe {
                    self.dwrite_factory
                        .CreateTextLayout(&wide, &tf.translate_body, max_w, 16384.0)
                }) else {
                    continue;
                };
                let mut tm = DWRITE_TEXT_METRICS::default();
                let (tw, th) = if unsafe { dw_layout.GetMetrics(&mut tm) }.is_ok() {
                    (
                        tm.widthIncludingTrailingWhitespace.max(tm.width),
                        tm.height.max(16.0 * scale),
                    )
                } else {
                    (max_w * 0.5, 18.0 * scale)
                };

                match msg.role {
                    ChatRole::User => {
                        let bubble_w = (tw + 22.0 * scale)
                            .min(user_max_text_w + 22.0 * scale)
                            .max(42.0 * scale);
                        let bubble_h = th + 13.0 * scale;
                        let block_h = bubble_h + 15.0 * scale;
                        total_h += block_h + 10.0 * scale;
                        measured.push(MeasuredTurn::User {
                            idx,
                            layout: dw_layout,
                            bubble_w,
                            bubble_h,
                            block_h,
                        });
                    }
                    ChatRole::Model => {
                        // Header (`18*s`) + 4*s + text (`th`) + 6*s + naked action icons (`20*s`)
                        let block_h = 18.0 * scale + 4.0 * scale + th + 6.0 * scale + 20.0 * scale;
                        total_h += block_h + 12.0 * scale;
                        measured.push(MeasuredTurn::Model {
                            idx,
                            layout: dw_layout,
                            text_h: th,
                            block_h,
                            is_error: msg.is_error,
                        });
                    }
                }
            }

            if state.chat.status == ChatStatus::Loading {
                total_h += 46.0 * scale;
            }
            total_h += 4.0 * scale;

            let max_scroll = (total_h - view_h).max(0.0);
            self.chat_max_scroll_px.set(max_scroll);
            let scroll_y = if state.chat.auto_scroll_to_bottom {
                max_scroll
            } else {
                safe_clamp_f32(state.chat.scroll_px, 0.0, max_scroll)
            };

            let view_clip = to_d2d_rect(view);
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&view_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }

            let now = Instant::now();
            let mut cursor_y = view.top + 8.0 * scale - scroll_y;
            let mut hits_out = self.chat_action_hits.borrow_mut();

            for item in &measured {
                match item {
                    MeasuredTurn::User {
                        idx,
                        layout: dw_layout,
                        bubble_w,
                        bubble_h,
                        block_h,
                    } => {
                        if cursor_y + *block_h >= view.top - 8.0 * scale
                            && cursor_y <= view.bottom + 8.0 * scale
                        {
                            let b_right = view.right - 2.0 * scale;
                            let b_left = (b_right - *bubble_w).max(view.left);
                            let bubble_rect = PillRect {
                                left: b_left,
                                top: cursor_y,
                                right: b_right,
                                bottom: cursor_y + *bubble_h,
                            };
                            let bubble_rr = D2D1_ROUNDED_RECT {
                                rect: to_d2d_rect(bubble_rect),
                                radiusX: 11.5 * scale,
                                radiusY: 11.5 * scale,
                            };
                            if is_light {
                                self.set_raw_color(0.87, 0.89, 0.93, 0.88 * alpha);
                            } else if is_pitch {
                                self.set_raw_color(0.14, 0.16, 0.20, 0.95 * alpha);
                            } else {
                                self.set_raw_color(0.20, 0.22, 0.27, 0.92 * alpha);
                            }
                            unsafe {
                                self.d2d_ctx
                                    .FillRoundedRectangle(&bubble_rr, &self.accent_brush);
                            }

                            self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                            unsafe {
                                self.d2d_ctx.DrawTextLayout(
                                    Vector2 {
                                        x: b_left + 11.0 * scale,
                                        y: cursor_y + 6.5 * scale,
                                    },
                                    dw_layout,
                                    &self.accent_brush,
                                    text_opts,
                                );
                            }

                            if let Some(msg) = state.chat.messages.get(*idx) {
                                if !msg.timestamp.is_empty() {
                                    let ts_w: Vec<u16> = msg.timestamp.encode_utf16().collect();
                                    let ts_rc = D2D_RECT_F {
                                        left: (b_right - 90.0 * scale).max(view.left),
                                        top: cursor_y + *bubble_h + 1.5 * scale,
                                        right: b_right - 2.0 * scale,
                                        bottom: cursor_y + *block_h,
                                    };
                                    self.set_raw_color(sec[0], sec[1], sec[2], 0.46 * alpha);
                                    unsafe {
                                        self.d2d_ctx.DrawText(
                                            &ts_w,
                                            &tf.seek_time_right,
                                            &ts_rc,
                                            &self.accent_brush,
                                            text_opts,
                                            DWRITE_MEASURING_MODE_NATURAL,
                                        );
                                    }
                                }
                            }
                        }
                        cursor_y += *block_h + 10.0 * scale;
                    }
                    MeasuredTurn::Model {
                        idx,
                        layout: dw_layout,
                        text_h,
                        block_h,
                        is_error,
                    } => {
                        if cursor_y + *block_h >= view.top - 8.0 * scale
                            && cursor_y <= view.bottom + 8.0 * scale
                        {
                            // Plain Gemini header (NO card, NO pill): blue sparkle + "Gemini"
                            let hdr_cy = cursor_y + 9.0 * scale;
                            self.draw_gemini_sparkle_icon(
                                view.left + 6.0 * scale,
                                hdr_cy,
                                4.8 * scale,
                                accent_blue,
                                0.95 * alpha,
                                false,
                            );
                            let label_w: Vec<u16> = "Gemini".encode_utf16().collect();
                            let label_rc = D2D_RECT_F {
                                left: view.left + 15.0 * scale,
                                top: cursor_y,
                                right: view.left + 120.0 * scale,
                                bottom: cursor_y + 18.0 * scale,
                            };
                            self.set_raw_color(fg[0], fg[1], fg[2], 0.88 * alpha);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &label_w,
                                    &tf.status_clock,
                                    &label_rc,
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }

                            // Plain left-aligned reply text (NO card wrapper)
                            let text_top = cursor_y + 22.0 * scale;
                            if *is_error {
                                if is_light {
                                    self.set_raw_color(0.80, 0.24, 0.22, 0.94 * alpha);
                                } else {
                                    self.set_raw_color(0.98, 0.50, 0.46, 0.94 * alpha);
                                }
                            } else {
                                self.set_raw_color(fg[0], fg[1], fg[2], 0.92 * alpha);
                            }
                            unsafe {
                                self.d2d_ctx.DrawTextLayout(
                                    Vector2 {
                                        x: view.left + 2.0 * scale,
                                        y: text_top,
                                    },
                                    dw_layout,
                                    &self.accent_brush,
                                    text_opts,
                                );
                            }

                            // 3 icon-only action buttons (Copy, Regenerate, Clear) — zero border/card/text
                            let act_top = text_top + *text_h + 6.0 * scale;
                            let btn_s = 20.0 * scale;
                            let btn_gap = 6.0 * scale;
                            let actions = [
                                ChatHit::CopyMessage(*idx),
                                ChatHit::Regenerate(*idx),
                                ChatHit::ClearChat,
                            ];
                            let is_copied = state.chat.copied_msg.is_some_and(|(c_idx, at)| {
                                c_idx == *idx && now.duration_since(at).as_millis() < 1200
                            });

                            for (a_i, &act) in actions.iter().enumerate() {
                                let bx = view.left + a_i as f32 * (btn_s + btn_gap);
                                let btn_rect = PillRect {
                                    left: bx,
                                    top: act_top,
                                    right: bx + btn_s,
                                    bottom: act_top + btn_s,
                                };
                                let hovered = state.chat.hovered_hit == Some(act);
                                let show_check =
                                    is_copied && matches!(act, ChatHit::CopyMessage(_));
                                self.draw_chat_action_icon(
                                    act,
                                    btn_rect,
                                    show_check,
                                    hovered,
                                    sec,
                                    accent_blue,
                                    scale,
                                    alpha,
                                );

                                // Register clipped hit-test rect only for the visible portion inside `view`.
                                let clipped = PillRect {
                                    left: btn_rect.left.max(view.left),
                                    top: btn_rect.top.max(view.top),
                                    right: btn_rect.right.min(view.right),
                                    bottom: btn_rect.bottom.min(view.bottom),
                                };
                                if clipped.width() >= 6.0 && clipped.height() >= 6.0 {
                                    hits_out.push((act, clipped));
                                }
                            }
                        }
                        cursor_y += *block_h + 12.0 * scale;
                    }
                }
            }

            drop(hits_out);

            // Simple "Thinking..." indicator while waiting for Gemini API response
            if state.chat.status == ChatStatus::Loading
                && cursor_y <= view.bottom + 8.0 * scale
            {
                let pulse =
                    0.55 + 0.45 * (state.chat.loading_phase * std::f32::consts::TAU).sin().abs();
                let hdr_cy = cursor_y + 9.0 * scale;
                self.draw_gemini_sparkle_icon(
                    view.left + 6.0 * scale,
                    hdr_cy,
                    4.8 * scale,
                    accent_blue,
                    pulse * alpha,
                    false,
                );
                let label_w: Vec<u16> = "Gemini".encode_utf16().collect();
                let label_rc = D2D_RECT_F {
                    left: view.left + 15.0 * scale,
                    top: cursor_y,
                    right: view.left + 120.0 * scale,
                    bottom: cursor_y + 18.0 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.85 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &label_w,
                        &tf.status_clock,
                        &label_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let thinking_w: Vec<u16> = "Thinking...".encode_utf16().collect();
                let think_rc = D2D_RECT_F {
                    left: view.left + 2.0 * scale,
                    top: cursor_y + 21.0 * scale,
                    right: view.right,
                    bottom: cursor_y + 42.0 * scale,
                };
                self.set_raw_color(sec[0], sec[1], sec[2], (0.45 + 0.35 * pulse) * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &thinking_w,
                        &tf.translate_body,
                        &think_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Ultra-thin scroll thumb when conversation overflows viewport
            if max_scroll > 4.0 * scale {
                let track_h = (view_h - 8.0 * scale).max(16.0 * scale);
                let thumb_h = ((view_h / total_h.max(1.0)) * track_h)
                    .clamp(18.0 * scale, track_h);
                let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
                let thumb_top = view.top + 4.0 * scale + ratio * (track_h - thumb_h);
                let thumb_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pill.right - 6.5 * scale,
                        top: thumb_top,
                        right: pill.right - 4.0 * scale,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 1.2 * scale,
                    radiusY: 1.2 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.16 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&thumb_rr, &self.accent_brush);
                }
            }

            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
        } else {
            self.chat_max_scroll_px.set(0.0);
        }

        // ── 3. THIN FOOTER: Left hint only; right side intentionally empty ──
        if state.chat.has_conversation() {
            self.set_raw_color(fg[0], fg[1], fg[2], (if is_light { 0.06 } else { 0.05 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: pill.left + 16.0 * scale,
                        y: layout.footer_rect.top,
                    },
                    Vector2 {
                        x: pill.right - 16.0 * scale,
                        y: layout.footer_rect.top,
                    },
                    &self.accent_brush,
                    stroke_1px,
                    None,
                );
            }
        }

        let footer_w: Vec<u16> = "Press Enter to send \u{00B7} Shift+Enter for newline"
            .encode_utf16()
            .collect();
        self.set_raw_color(sec[0], sec[1], sec[2], 0.50 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &footer_w,
                &tf.seek_time_left,
                &to_d2d_rect(layout.footer_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Renders a soft bottom ambient aura inside a Dynamic Island toast pill.
    fn draw_toast_ambient_glow(
        &self,
        pill: PillRect,
        rgb: [f32; 3],
        peak_alpha: f32,
        scale: f32,
    ) {
        if peak_alpha <= 0.002 {
            return;
        }
        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 3.0 * scale;
        let rx = (pill.width() * 0.58).max(40.0 * scale);
        let ry = (pill.height() * 0.92).max(26.0 * scale);

        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.55,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: peak_alpha * 0.45,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: D2D1_COLOR_F {
                    r: rgb[0],
                    g: rgb[1],
                    b: rgb[2],
                    a: 0.0,
                },
            },
        ];

        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        };

        if let Ok(stop_collection) = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                &self.d2d_ctx,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        } {
            if let Ok(radial_brush) = unsafe {
                self.d2d_ctx
                    .CreateRadialGradientBrush(&props, None, &stop_collection)
            } {
                let glow_rect = D2D_RECT_F {
                    left: pill.left,
                    top: pill.top,
                    right: pill.right,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&glow_rect, &radial_brush);
                }
            }
        }
    }

    /// Renders a minimalist Dynamic Island-style WhatsApp notification toast pill respecting
    /// `cfg.whatsapp_notif_privacy` (`CountOnly`, `SenderOnly`, or `Full`), with a soft
    /// breathing green ambient aura (oscillating smoothly between 70% and 100% peak intensity).
    fn draw_whatsapp_toast_contents(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        if let Some(total_secs) = state.active_timer_toast {
            self.draw_timer_done_toast_contents(total_secs, state, cfg, pill, scale, alpha);
            return;
        }
        if let Some(evt) = state.active_battery_toast {
            self.draw_battery_toast_contents(evt, state, pill, scale, alpha);
            return;
        }
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let Some(ref notif) = state.whatsapp_toast else {
            return;
        };

        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let breath_phase =
            (state.whatsapp_toast_breath_secs / WHATSAPP_TOAST_BREATH_CYCLE_SECS)
                * std::f32::consts::TAU;
        // Gentle breathing range: 70%..=100% of peak aura opacity (no harsh blink).
        let breath = 0.70 + 0.30 * (0.5 + 0.5 * breath_phase.sin());
        let wa_peak = (if is_light { 0.18 } else { 0.28 }) * alpha * breath;
        self.draw_toast_ambient_glow(pill, [0.145, 0.827, 0.400], wa_peak, scale);

        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let cy = pill.top + pill.height() * 0.5;
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        // Subtle hover sheen across pill without adding an extra inner card.
        if state.whatsapp_toast_hovered {
            self.set_raw_color(fg[0], fg[1], fg[2], 0.05 * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRectangle(&to_d2d_rect(pill), &self.accent_brush);
            }
        }

        // Clip cleanly inside the pill padding so nothing overflows during expand/shrink animation.
        let inner_clip = D2D_RECT_F {
            left: pill.left + 8.0 * scale,
            top: pill.top + 2.0 * scale,
            right: (pill.right - 12.0 * scale).max(pill.left + 12.0 * scale),
            bottom: (pill.bottom - 2.0 * scale).max(pill.top + 4.0 * scale),
        };
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&inner_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // Left: Minimalist WhatsApp green circular badge (`#25D366`) with crisp white chat glyph.
        let badge_r = 11.5 * scale;
        let badge_cx = pill.left + 14.0 * scale + badge_r;
        self.set_raw_color(0.145, 0.827, 0.400, 0.96 * alpha);
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: badge_cx, y: cy },
                    radiusX: badge_r,
                    radiusY: badge_r,
                },
                &self.accent_brush,
            );
        }
        // Minimalist white chat bubble ring + tail inside the green circle.
        let bubble_r = 5.4 * scale;
        let bubble_stroke = (1.55 * scale).max(1.0);
        self.set_raw_color(1.0, 1.0, 1.0, 0.98 * alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: badge_cx + 0.3 * scale,
                        y: cy - 0.3 * scale,
                    },
                    radiusX: bubble_r,
                    radiusY: bubble_r * 0.90,
                },
                &self.accent_brush,
                bubble_stroke,
                None,
            );
            let st = self.round_stroke_style.as_ref();
            // Tiny bottom-left chat bubble tail
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: badge_cx - 3.6 * scale,
                    y: cy + 3.0 * scale,
                },
                Vector2 {
                    x: badge_cx - 5.4 * scale,
                    y: cy + 5.0 * scale,
                },
                &self.accent_brush,
                bubble_stroke,
                st,
            );
            // Tiny horizontal chat dot/dash inside bubble
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: badge_cx - 2.1 * scale,
                    y: cy - 0.3 * scale,
                },
                Vector2 {
                    x: badge_cx + 2.7 * scale,
                    y: cy - 0.3 * scale,
                },
                &self.accent_brush,
                (1.4 * scale).max(1.0),
                st,
            );
        }

        // Center/Main text area right of the WhatsApp badge.
        let text_left = badge_cx + badge_r + 10.0 * scale;
        let text_right = (pill.right - 14.0 * scale).max(text_left + 12.0 * scale);

        match cfg.whatsapp_notif_privacy {
            WhatsAppNotifPrivacy::CountOnly => {
                let count = notif.unread_count.max(1);
                let label = if count == 1 {
                    "1 notification".to_owned()
                } else {
                    format!("{count} notifications")
                };
                let wide: Vec<u16> = label.encode_utf16().collect();
                let rc = D2D_RECT_F {
                    left: text_left,
                    top: pill.top + 2.0 * scale,
                    right: text_right,
                    bottom: pill.bottom - 2.0 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.95 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &wide,
                        &tf.spotlight_title,
                        &rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            WhatsAppNotifPrivacy::SenderOnly | WhatsAppNotifPrivacy::Full => {
                let sender = if notif.sender.trim().is_empty() {
                    "WhatsApp"
                } else {
                    notif.sender.as_str()
                };
                let second_line = match cfg.whatsapp_notif_privacy {
                    WhatsAppNotifPrivacy::SenderOnly => "Message hidden",
                    WhatsAppNotifPrivacy::Full => {
                        if notif.body.trim().is_empty() {
                            "New message"
                        } else {
                            notif.body.as_str()
                        }
                    }
                    WhatsAppNotifPrivacy::CountOnly => "",
                };

                let sender_w: Vec<u16> = sender.encode_utf16().collect();
                let body_w: Vec<u16> = second_line.encode_utf16().collect();

                let line1_rc = D2D_RECT_F {
                    left: text_left,
                    top: cy - 16.5 * scale,
                    right: text_right,
                    bottom: cy + 1.0 * scale,
                };
                let line2_rc = D2D_RECT_F {
                    left: text_left,
                    top: cy - 0.5 * scale,
                    right: text_right,
                    bottom: cy + 16.0 * scale,
                };

                self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &sender_w,
                        &tf.spotlight_title,
                        &line1_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let sub_alpha = if cfg.whatsapp_notif_privacy == WhatsAppNotifPrivacy::SenderOnly {
                    0.56 * alpha
                } else {
                    0.78 * alpha
                };
                self.set_raw_color(sec[0], sec[1], sec[2], sub_alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &body_w,
                        &tf.spotlight_subtitle,
                        &line2_rc,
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

    /// Renders a minimalist Dynamic Island battery event toast (`Charging`, `On Battery`, `Low Battery`).
    fn draw_battery_toast_contents(
        &self,
        evt: BatteryToastEvent,
        state: &NotchState,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };

        let fg = self.palette.foreground;
        let cy = pill.top + pill.height() * 0.5;
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        if state.whatsapp_toast_hovered {
            self.set_raw_color(fg[0], fg[1], fg[2], 0.05 * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRectangle(&to_d2d_rect(pill), &self.accent_brush);
            }
        }

        let inner_clip = D2D_RECT_F {
            left: pill.left + 8.0 * scale,
            top: pill.top + 2.0 * scale,
            right: (pill.right - 12.0 * scale).max(pill.left + 12.0 * scale),
            bottom: (pill.bottom - 2.0 * scale).max(pill.top + 4.0 * scale),
        };
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&inner_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let (label, accent_rgb) = match evt.kind {
            BatteryToastKind::Charging => ("Charging", COLOR_CHARGING_RGB),
            BatteryToastKind::OnBattery => ("On Battery", fg),
            BatteryToastKind::LowBattery => ("Low Battery", COLOR_CRITICAL_RED_RGB),
        };

        // Left: Minimalist horizontal battery icon with colored charge fill.
        let icon_left = pill.left + 16.0 * scale;
        let bat_w = 21.0 * scale;
        let bat_h = 11.5 * scale;
        let bat_top = cy - bat_h * 0.5;
        let body_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: icon_left,
                top: bat_top,
                right: icon_left + bat_w,
                bottom: bat_top + bat_h,
            },
            radiusX: 2.8 * scale,
            radiusY: 2.8 * scale,
        };
        let border_alpha = if evt.kind == BatteryToastKind::OnBattery {
            0.55 * alpha
        } else {
            0.85 * alpha
        };
        self.set_raw_color(accent_rgb[0], accent_rgb[1], accent_rgb[2], border_alpha);
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&body_rr, &self.accent_brush, (1.25 * scale).max(1.0), None);
        }
        // Terminal nub on right side of battery body
        let cap_rc = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: icon_left + bat_w + 1.2 * scale,
                top: cy - 2.4 * scale,
                right: icon_left + bat_w + 3.0 * scale,
                bottom: cy + 2.4 * scale,
            },
            radiusX: 0.9 * scale,
            radiusY: 0.9 * scale,
        };
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&cap_rc, &self.accent_brush);
        }

        let inner_pad = 2.0 * scale;
        let fill_max_w = (bat_w - inner_pad * 2.0).max(2.0);
        let pct_ratio = (evt.percent as f32 / 100.0).clamp(0.08, 1.0);
        let fill_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: icon_left + inner_pad,
                top: bat_top + inner_pad,
                right: icon_left + inner_pad + fill_max_w * pct_ratio,
                bottom: bat_top + bat_h - inner_pad,
            },
            radiusX: 1.4 * scale,
            radiusY: 1.4 * scale,
        };
        let fill_alpha = if evt.kind == BatteryToastKind::OnBattery {
            0.72 * alpha
        } else {
            0.96 * alpha
        };
        self.set_raw_color(accent_rgb[0], accent_rgb[1], accent_rgb[2], fill_alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&fill_rr, &self.accent_brush);
        }

        // Tiny charging lightning bolt indicator just beside the battery icon when Charging.
        if evt.kind == BatteryToastKind::Charging {
            let bx = icon_left + bat_w * 0.5;
            let st = self.round_stroke_style.as_ref();
            self.set_raw_color(1.0, 1.0, 1.0, 0.96 * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 { x: bx + 0.8 * scale, y: cy - 3.2 * scale },
                    Vector2 { x: bx - 1.4 * scale, y: cy + 0.2 * scale },
                    &self.accent_brush,
                    (1.3 * scale).max(1.0),
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: bx - 1.4 * scale, y: cy + 0.2 * scale },
                    Vector2 { x: bx + 1.4 * scale, y: cy + 0.2 * scale },
                    &self.accent_brush,
                    (1.3 * scale).max(1.0),
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: bx + 1.4 * scale, y: cy + 0.2 * scale },
                    Vector2 { x: bx - 0.8 * scale, y: cy + 3.2 * scale },
                    &self.accent_brush,
                    (1.3 * scale).max(1.0),
                    st,
                );
            }
        }

        // Label on left + percentage right-aligned.
        let text_left = icon_left + bat_w + 11.0 * scale;
        let text_right = (pill.right - 16.0 * scale).max(text_left + 16.0 * scale);
        let pct_w = 48.0 * scale;
        let label_rc = D2D_RECT_F {
            left: text_left,
            top: pill.top + 2.0 * scale,
            right: (text_right - pct_w).max(text_left + 20.0 * scale),
            bottom: pill.bottom - 2.0 * scale,
        };
        let pct_rc = D2D_RECT_F {
            left: (text_right - pct_w).max(text_left),
            top: pill.top + 2.0 * scale,
            right: text_right,
            bottom: pill.bottom - 2.0 * scale,
        };

        let label_w: Vec<u16> = label.encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &label_w,
                &tf.spotlight_title,
                &label_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let pct_str = format!("{}%", evt.percent);
        let pct_wide: Vec<u16> = pct_str.encode_utf16().collect();
        self.set_raw_color(
            accent_rgb[0],
            accent_rgb[1],
            accent_rgb[2],
            if evt.kind == BatteryToastKind::OnBattery {
                0.86 * alpha
            } else {
                0.98 * alpha
            },
        );
        unsafe {
            self.d2d_ctx.DrawText(
                &pct_wide,
                &tf.status_battery,
                &pct_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }
    }

    /// Renders the enlarged, persistent Timer Done Dynamic Island popup with a soft red ambient aura.
    /// Horizontal damped-sine shake is applied to `pill` via `NotchState::current_pill_rect` so the
    /// entire capsule, aura, and clipped text shift together seamlessly without edge clipping.
    fn draw_timer_done_toast_contents(
        &self,
        total_secs: u32,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };

        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let cy = pill.top + pill.height() * 0.5;
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        // Soft red ambient bottom glow matching the Translate/Ask Gemini aura style.
        let red_peak = (if is_light { 0.22 } else { 0.34 }) * alpha;
        self.draw_toast_ambient_glow(pill, COLOR_CRITICAL_RED_RGB, red_peak, scale);

        if state.whatsapp_toast_hovered {
            self.set_raw_color(fg[0], fg[1], fg[2], 0.06 * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRectangle(&to_d2d_rect(pill), &self.accent_brush);
            }
        }

        let inner_clip = D2D_RECT_F {
            left: pill.left + 8.0 * scale,
            top: pill.top + 2.0 * scale,
            right: (pill.right - 12.0 * scale).max(pill.left + 12.0 * scale),
            bottom: (pill.bottom - 2.0 * scale).max(pill.top + 4.0 * scale),
        };
        unsafe {
            self.d2d_ctx
                .PushAxisAlignedClip(&inner_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // Left: Enlarged minimalist red timer circle icon (`13.0 * scale` radius).
        let badge_r = 13.0 * scale;
        let badge_cx = pill.left + 16.0 * scale + badge_r;
        self.set_raw_color(
            COLOR_CRITICAL_RED_RGB[0],
            COLOR_CRITICAL_RED_RGB[1],
            COLOR_CRITICAL_RED_RGB[2],
            0.94 * alpha,
        );
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: badge_cx, y: cy },
                    radiusX: badge_r,
                    radiusY: badge_r,
                },
                &self.accent_brush,
            );
        }
        // Crisp white stopwatch dial + crown + hands inside the red circle.
        let stroke = (1.6 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        self.set_raw_color(1.0, 1.0, 1.0, 0.98 * alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: badge_cx,
                        y: cy + 0.9 * scale,
                    },
                    radiusX: 5.4 * scale,
                    radiusY: 5.4 * scale,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: badge_cx - 2.2 * scale,
                    y: cy - 6.2 * scale,
                },
                Vector2 {
                    x: badge_cx + 2.2 * scale,
                    y: cy - 6.2 * scale,
                },
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: badge_cx,
                    y: cy + 0.9 * scale,
                },
                Vector2 {
                    x: badge_cx,
                    y: cy - 2.2 * scale,
                },
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: badge_cx,
                    y: cy + 0.9 * scale,
                },
                Vector2 {
                    x: badge_cx + 2.6 * scale,
                    y: cy + 0.9 * scale,
                },
                &self.accent_brush,
                stroke,
                st,
            );
        }

        // Center & Right: "Timer Done" title on left, duration label on right.
        let text_left = badge_cx + badge_r + 12.0 * scale;
        let text_right = (pill.right - 16.0 * scale).max(text_left + 16.0 * scale);
        let dur_label = if total_secs >= 3600 {
            let h = total_secs / 3600;
            let m = (total_secs % 3600) / 60;
            if m > 0 {
                format!("{h}h {m:02}m")
            } else {
                format!("{h}h")
            }
        } else if total_secs >= 60 {
            let m = total_secs / 60;
            let s = total_secs % 60;
            if s > 0 {
                format!("{m}m {s:02}s")
            } else {
                format!("{m}m")
            }
        } else {
            format!("{total_secs}s")
        };

        let dur_w = 56.0 * scale;
        let title_rc = D2D_RECT_F {
            left: text_left,
            top: pill.top + 2.0 * scale,
            right: (text_right - dur_w).max(text_left + 24.0 * scale),
            bottom: pill.bottom - 2.0 * scale,
        };
        let dur_rc = D2D_RECT_F {
            left: (text_right - dur_w).max(text_left),
            top: pill.top + 2.0 * scale,
            right: text_right,
            bottom: pill.bottom - 2.0 * scale,
        };

        let title_w: Vec<u16> = "Timer Done".encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.97 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &title_w,
                &tf.title,
                &title_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let dur_wide: Vec<u16> = dur_label.encode_utf16().collect();
        self.set_raw_color(sec[0], sec[1], sec[2], 0.80 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &dur_wide,
                &tf.status_battery,
                &dur_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }
    }

    /// Draws one clockwise donut arc segment from `start_angle` to `end_angle` (radians).
    fn draw_donut_arc_segment(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        stroke_w: f32,
        start_angle: f32,
        end_angle: f32,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let sweep = end_angle - start_angle;
        if sweep <= 0.005 || alpha <= 0.005 || radius <= 2.0 {
            return;
        }
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);

        // Full circle shortcut
        if sweep >= std::f32::consts::TAU - 0.015 {
            let ellipse = D2D1_ELLIPSE {
                point: Vector2 { x: cx, y: cy },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.d2d_ctx
                    .DrawEllipse(&ellipse, &self.accent_brush, stroke_w, None);
            }
            return;
        }

        let Ok(raw_path) = (unsafe { self.gpu.d2d_factory.CreatePathGeometry() }) else {
            return;
        };
        let path: ID2D1PathGeometry = raw_path.into();
        let Ok(sink) = (unsafe { path.Open() }) else {
            return;
        };

        let p0 = Vector2 {
            x: cx + radius * start_angle.cos(),
            y: cy + radius * start_angle.sin(),
        };
        let p1 = Vector2 {
            x: cx + radius * end_angle.cos(),
            y: cy + radius * end_angle.sin(),
        };
        let arc = D2D1_ARC_SEGMENT {
            point: p1,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep > std::f32::consts::PI {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        };

        unsafe {
            sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&arc);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                self.d2d_ctx
                    .DrawGeometry(&path, &self.accent_brush, stroke_w, None);
            }
        }
    }

    /// Renders the borderless 2-column Screen Time (Activity Monitor) slide:
    /// - Plain header: thin clock icon + `"Screen Time"` (left) and plain `"Today · Week"` toggle (right).
    /// - Left column (~55%): Top 5 apps with descending icon sizes (`32, 26, 22, 18, 15` DIP) in a
    ///   fixed-width centered icon column, app name, duration + %, and thin accent progress bar.
    /// - Right column (~45%): Donut chart (Top 5 + Others) with bold center `TOTAL` duration and Others legend.
    fn draw_screen_time_slide(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };

        // Calm, harmonious 5-app accent palette shared between Left Progress Bars & Right Donut Chart.
        const APP_PALETTE: [[f32; 3]; 5] = [
            [0.357, 0.608, 1.000], // #5B9BFF Calm Sky Blue
            [0.204, 0.827, 0.600], // #34D399 Soft Emerald
            [0.961, 0.620, 0.043], // #F59E0B Warm Amber
            [0.655, 0.545, 0.980], // #A78BFA Soft Lavender
            [0.957, 0.447, 0.714], // #F472B6 Muted Rose
        ];

        let layout = ScreenTimePaneLayout::compute(pill, scale);
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let others_rgb = if is_light {
            [0.45, 0.48, 0.54]
        } else {
            [0.58, 0.61, 0.67]
        };
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        // Gather Top 5 + Others data for Today
        let (total_secs, all_apps) = state.activity.summary_for(ActivityRange::Today);

        // ── 1. CLEAN HEADER: "Screen Time" flush left (duplicate total removed) ──
        let title_w: Vec<u16> = "Screen Time".encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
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
        let top_count = all_apps.len().min(5);
        let top_apps = &all_apps[..top_count];
        let other_apps = if all_apps.len() > 5 {
            &all_apps[5..]
        } else {
            &[]
        };
        let others_secs: u64 = other_apps.iter().map(|a| a.seconds).sum();

        // ── 2. LEFT COLUMN (~55%): Top 5 Apps (No Rank Numbers, Descending Icon Sizes) ──
        if top_apps.is_empty() || total_secs == 0 {
            let empty_w: Vec<u16> = "No activity recorded yet".encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.56 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &empty_w,
                    &tf.artist,
                    &to_d2d_rect(layout.left_col_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else {
            let track_alpha = if is_light { 0.10 } else { 0.09 };
            for (rank, app) in top_apps.iter().enumerate() {
                let row = layout.row_rects[rank];
                let row_cy = (row.top + row.bottom) * 0.5;
                let accent = APP_PALETTE[rank];

                // Fixed-width centered icon column (`36 DIP`) with strict descending icon sizes:
                // Rank 1: 32, Rank 2: 26, Rank 3: 22, Rank 4: 18, Rank 5: 15.
                let icon_size = (SCREEN_TIME_ICON_SIZES_DIP[rank] * scale)
                    .min(row.height() - 2.0 * scale)
                    .max(10.0 * scale);
                let icon_cx = row.left + layout.icon_col_width * 0.5;
                let icon_rc = D2D_RECT_F {
                    left: icon_cx - icon_size * 0.5,
                    top: row_cy - icon_size * 0.5,
                    right: icon_cx + icon_size * 0.5,
                    bottom: row_cy + icon_size * 0.5,
                };

                let cached_bmp = if !app.exe_path.is_empty() {
                    self.activity_icons
                        .get(&app.exe_path)
                        .and_then(|opt| opt.as_ref())
                } else {
                    None
                };

                if let Some(bmp) = cached_bmp {
                    unsafe {
                        self.d2d_ctx.DrawBitmap(
                            bmp,
                            Some(&icon_rc),
                            alpha,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                } else {
                    // Clean neutral rounded-square fallback icon with first initial
                    let tile_r = (icon_size * 0.24).clamp(2.5 * scale, 7.0 * scale);
                    let tile_rr = D2D1_ROUNDED_RECT {
                        rect: icon_rc,
                        radiusX: tile_r,
                        radiusY: tile_r,
                    };
                    self.set_raw_color(
                        fg[0],
                        fg[1],
                        fg[2],
                        (if is_light { 0.09 } else { 0.11 }) * alpha,
                    );
                    unsafe {
                        self.d2d_ctx
                            .FillRoundedRectangle(&tile_rr, &self.accent_brush);
                    }
                    let init_str: String = app
                        .display_name
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_else(|| "A".to_owned());
                    let init_w: Vec<u16> = init_str.encode_utf16().collect();
                    self.set_raw_color(fg[0], fg[1], fg[2], 0.78 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &init_w,
                            &tf.spotlight_badge,
                            &icon_rc,
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Right of fixed icon column: aligned app name + duration/percent + thin progress bar.
                let info_left = row.left + layout.icon_col_width + 8.0 * scale;
                let info_right = row.right;
                let dur_w = 88.0 * scale;
                let name_right = (info_right - dur_w - 4.0 * scale).max(info_left + 32.0 * scale);

                let text_band_top = row_cy - 11.5 * scale;
                let text_band_bottom = row_cy + 4.5 * scale;
                let name_rc = D2D_RECT_F {
                    left: info_left,
                    top: text_band_top,
                    right: name_right,
                    bottom: text_band_bottom,
                };
                let dur_rc = D2D_RECT_F {
                    left: name_right,
                    top: text_band_top,
                    right: info_right,
                    bottom: text_band_bottom,
                };

                let name_w: Vec<u16> = app.display_name.encode_utf16().collect();
                self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &name_w,
                        &tf.spotlight_title,
                        &name_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let pct = ((app.seconds as f64 / total_secs as f64) * 100.0).round() as u32;
                let meta_str = format!("{} ({pct}%)", format_activity_duration(app.seconds));
                let meta_w: Vec<u16> = meta_str.encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.80 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &meta_w,
                        &tf.screen_time_dur,
                        &dur_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Thin accent progress bar below name/duration
                let bar_h = (3.4 * scale).max(2.0);
                let bar_top = (row_cy + 6.5 * scale).min(row.bottom - bar_h - 1.0 * scale);
                let bar_w = (info_right - info_left).max(16.0 * scale);
                let track_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: info_left,
                        top: bar_top,
                        right: info_left + bar_w,
                        bottom: bar_top + bar_h,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], track_alpha * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&track_rr, &self.accent_brush);
                }

                let ratio = (app.seconds as f32 / total_secs as f32).clamp(0.02, 1.0);
                let fill_w = (bar_w * ratio).max(bar_h);
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: info_left,
                        top: bar_top,
                        right: info_left + fill_w,
                        bottom: bar_top + bar_h,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                };
                self.set_raw_color(accent[0], accent[1], accent[2], 0.92 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&fill_rr, &self.accent_brush);
                }
            }
        }

        // ── 3. RIGHT COLUMN (~45%): Donut Chart (Top 5 + Others) & Center TOTAL ──
        let rc = layout.right_col_rect;
        let legend_h = if others_secs > 0 { 36.0 * scale } else { 12.0 * scale };
        let ring_area_h = (rc.height() - legend_h).max(70.0 * scale);
        let ring_cx = (rc.left + rc.right) * 0.5;
        let ring_cy = rc.top + ring_area_h * 0.5;
        let ring_r = (ring_area_h.min(rc.width()) * 0.42).clamp(32.0 * scale, 56.0 * scale);
        let ring_stroke = (10.5 * scale).max(6.0);

        // Subtle empty/base track ring
        let base_ellipse = D2D1_ELLIPSE {
            point: Vector2 {
                x: ring_cx,
                y: ring_cy,
            },
            radiusX: ring_r,
            radiusY: ring_r,
        };
        self.set_raw_color(
            fg[0],
            fg[1],
            fg[2],
            (if is_light { 0.08 } else { 0.07 }) * alpha,
        );
        unsafe {
            self.d2d_ctx
                .DrawEllipse(&base_ellipse, &self.accent_brush, ring_stroke, None);
        }

        // Draw Top 5 + Others donut slices with crisp inter-segment gaps
        if total_secs > 0 {
            let mut slices: Vec<(u64, [f32; 3], f32)> = Vec::with_capacity(6);
            for (i, app) in top_apps.iter().enumerate() {
                if app.seconds > 0 {
                    slices.push((app.seconds, APP_PALETTE[i], 0.94 * alpha));
                }
            }
            if others_secs > 0 {
                slices.push((
                    others_secs,
                    others_rgb,
                    (if is_light { 0.48 } else { 0.44 }) * alpha,
                ));
            }

            let slice_count = slices.len();
            let gap_rad = if slice_count > 1 { 0.055f32 } else { 0.0 };
            let mut angle = -std::f32::consts::FRAC_PI_2;
            for (secs, rgb, seg_a) in slices {
                let raw_sweep = (secs as f32 / total_secs as f32) * std::f32::consts::TAU;
                let half_gap = (gap_rad * 0.5).min(raw_sweep * 0.25);
                let s_ang = angle + half_gap;
                let e_ang = angle + raw_sweep - half_gap;
                self.draw_donut_arc_segment(
                    ring_cx,
                    ring_cy,
                    ring_r,
                    ring_stroke,
                    s_ang,
                    e_ang,
                    rgb,
                    seg_a,
                );
                angle += raw_sweep;
            }
        }

        // Emphasized Center Text: uppercase muted "T O T A L" above bold total duration
        let inner_w = (ring_r * 1.65).max(52.0 * scale);
        let label_rc = D2D_RECT_F {
            left: ring_cx - inner_w * 0.5,
            top: ring_cy - 20.0 * scale,
            right: ring_cx + inner_w * 0.5,
            bottom: ring_cy - 6.0 * scale,
        };
        let total_lbl_w: Vec<u16> = "T O T A L".encode_utf16().collect();
        self.set_raw_color(sec[0], sec[1], sec[2], 0.62 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &total_lbl_w,
                &tf.translate_badge,
                &label_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let total_val_rc = D2D_RECT_F {
            left: ring_cx - inner_w * 0.5,
            top: ring_cy - 6.0 * scale,
            right: ring_cx + inner_w * 0.5,
            bottom: ring_cy + 20.0 * scale,
        };
        let total_str = format_activity_duration(total_secs);
        let total_val_w: Vec<u16> = total_str.encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.98 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &total_val_w,
                &tf.screen_time_total,
                &total_val_rc,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Below ring: concise `● Others · 14m (4%)` + comma-separated sample of remaining apps
        if others_secs > 0 && total_secs > 0 {
            let legend_top = (ring_cy + ring_r + ring_stroke * 0.5 + 8.0 * scale)
                .min(rc.bottom - 30.0 * scale);
            let others_pct = ((others_secs as f64 / total_secs as f64) * 100.0).round() as u32;
            let legend_str = format!(
                "\u{25CF} Others \u{00B7} {} ({others_pct}%)",
                format_activity_duration(others_secs)
            );
            let legend_w: Vec<u16> = legend_str.encode_utf16().collect();
            let legend_rc = D2D_RECT_F {
                left: rc.left,
                top: legend_top,
                right: rc.right,
                bottom: legend_top + 15.0 * scale,
            };
            self.set_raw_color(sec[0], sec[1], sec[2], 0.84 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &legend_w,
                    &tf.status_date,
                    &legend_rc,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Remaining app names list (up to 3 + ", etc.")
            let mut names: Vec<&str> = other_apps
                .iter()
                .take(3)
                .map(|a| a.display_name.as_str())
                .collect();
            let mut sub_str = names.join(", ");
            if other_apps.len() > 3 {
                sub_str.push_str(", etc.");
            }
            names.clear();
            if !sub_str.is_empty() {
                let sub_w: Vec<u16> = sub_str.encode_utf16().collect();
                let sub_rc = D2D_RECT_F {
                    left: rc.left + 4.0 * scale,
                    top: legend_top + 14.5 * scale,
                    right: rc.right - 4.0 * scale,
                    bottom: (legend_top + 28.5 * scale).min(rc.bottom),
                };
                self.set_raw_color(sec[0], sec[1], sec[2], 0.52 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &sub_w,
                        &tf.compact_date_small,
                        &sub_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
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

fn create_wrapped_text_format(
    factory: &IDWriteFactory,
    font_size_px: f32,
    weight: DWRITE_FONT_WEIGHT,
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

    let _ = unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP) };
    let _ = unsafe { format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR) };
    let _ = unsafe { format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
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

