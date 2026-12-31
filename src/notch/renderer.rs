use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Instant;

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::{FALSE, GENERIC_READ, HWND, LPARAM, WPARAM};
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
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR,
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
    IDWriteTextLayout,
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
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

/// Custom Win32 message posted by the background Lycoduck WebP decoder thread when a sheet is ready.
pub const WM_APP_NOTCH_LYCODUCK_READY: u32 = WM_APP + 111;
/// Custom Win32 message posted by the background Clipboard thumbnail worker when a preview is ready.
pub const WM_APP_NOTCH_CLIP_THUMB_READY: u32 = WM_APP + 113;

use crate::notch::activity::{ActivityRange, format_activity_duration};
use crate::notch::chat::{ChatHit, ChatRole, ChatStatus};
use crate::notch::config::{
    BatteryDisplayMode, CompactDateFormat, LycoPalette, NotchConfig, NotchSurfaceStyle, NotchTheme,
    WhatsAppNotifPrivacy,
};
use crate::notch::lyrics::LyricsStatus;
use crate::notch::providers::power::{
    BatteryToastEvent, BatteryToastKind, COLOR_CHARGING_RGB, COLOR_CRITICAL_RED_RGB,
    COLOR_SAVER_AMBER_RGB,
};
use crate::notch::providers::{BatterySnapshot, DecodedBitmap};
use crate::notch::state::{
    AskGeminiLayout, ClipboardPaneLayout, ExpandedMediaLayout, FileShelfItem, HiddenBehavior,
    HomeCardHit, HomeAudioRow, HomeAudioRowKind, HomePaneLayout, HomeSliderKind, HomeSubView,
    HomeSubViewLayout, LycoduckMode,
    LyricsSplitLayout, MediaButton, NotchMode, NotchSlide, NotchState, NotepadPaneLayout, PillRect,
    SCREEN_TIME_ICON_SIZES_DIP, SPOTLIGHT_INPUT_HEIGHT_DIP, SPOTLIGHT_MAX_VISIBLE_ROWS,
    SPOTLIGHT_RESULTS_PAD_DIP, SPOTLIGHT_ROW_HEIGHT_DIP, ScreenTimePaneLayout, SlideNavHit,
    SlideNavLayout, TIMER_ADJUST_DELTAS_SECS, TIMER_PRESETS_SECS, TOP_STATUS_STRIP_HEIGHT_DIP,
    TOP_STATUS_STRIP_TOP_PAD_DIP, TasksPaneLayout, TimerHit, TimerPaneLayout, TimerSegment,
    TranslatePaneLayout, URGENCY_PEEK_MAX_ROWS, URGENCY_PEEK_WIDTH_DIP, UrgencyPeekHit,
    UrgencyPeekLayout, WHATSAPP_TOAST_BREATH_CYCLE_SECS, compute_seek_ratio, ease_out_cubic,
    file_shelf_path_key, format_duration_ms,
};
use crate::win32::system_status::{PowerPerformanceMode, WifiStatus};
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
    lyric_single_marquee: IDWriteTextFormat,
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
    home_greeting: IDWriteTextFormat,
    home_nickname: IDWriteTextFormat,
    home_clock: IDWriteTextFormat,
    home_weekday: IDWriteTextFormat,
    #[allow(dead_code)]
    home_day_month: IDWriteTextFormat,
    home_question: IDWriteTextFormat,
    home_card_badge: IDWriteTextFormat,
    clip_card_name: IDWriteTextFormat,
}

struct CachedClipThumb {
    bitmap: ID2D1Bitmap1,
    is_photo: bool,
}

struct ClipThumbReq {
    key: String,
    path: PathBuf,
    is_image: bool,
}

struct DecodedClipThumb {
    key: String,
    bgra: Option<(Vec<u8>, u32, u32)>,
    is_photo: bool,
}

/// Embedded transparent 2D grid WebP Lycoduck sprite sheets (16 cols, 256×256 per frame).
const EMBEDDED_LYCODUCK_MORNING_WEBP: &[u8] =
    include_bytes!("../../assets/animation/morning_sheet.webp");
const EMBEDDED_LYCODUCK_AFTERNOON_WEBP: &[u8] =
    include_bytes!("../../assets/animation/afternoon_sheet.webp");
const EMBEDDED_LYCODUCK_EVENING_WEBP: &[u8] =
    include_bytes!("../../assets/animation/evening_sheet.webp");

/// Embedded static Lycoduck PNG fallback used if all WebP sheets fail to decode.
const EMBEDDED_LYCODUCK_PNG: &[u8] = include_bytes!("../../assets/icons/icon.png");

/// Fixed grid layout (16 cols × 15 rows = 240 frames) and playback rate (24 fps)
/// for the 2D Lycoduck WebP sprite grids. Cell dimensions are computed dynamically from sheet size.
const LYCODUCK_GRID_COLS: u32 = 16;
const LYCODUCK_GRID_ROWS: u32 = 15;
const LYCODUCK_PLAYBACK_FPS: f32 = 24.0;

struct LycoduckSpriteGrid {
    mode: LycoduckMode,
    bitmap: ID2D1Bitmap1,
    cols: u32,
    total_frames: usize,
    frame_w: u32,
    frame_h: u32,
    /// Tight union non-transparent bounding box across all frames inside `[0..frame_w) × [0..frame_h)`
    /// so transparent margins are cropped without ever clipping the jump peak or feet.
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
}

struct LycoduckStaticBitmap {
    bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
}

/// CPU-decoded premultiplied-BGRA WebP sprite grid produced on a background thread
/// so the UI/render thread never blocks on WebP decompression.
struct DecodedWebpSheet {
    mode: LycoduckMode,
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    cols: u32,
    total_frames: usize,
    frame_w: u32,
    frame_h: u32,
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
}

/// Duration (seconds) of the smooth ease-out cubic fade-in once a decoded Lycoduck
/// WebP sprite sheet finishes uploading to GPU.
const LYCODUCK_FADE_IN_SECS: f32 = 0.300;

/// Cached GPU asset holding at most ONE active Lycoduck WebP sprite grid matching the
/// current time/mode, plus a static icon used only when `home_animation_enabled = false`.
struct LycoduckAsset {
    active_sheet: Option<LycoduckSpriteGrid>,
    fade_started_at: Option<Instant>,
    static_fallback: Option<LycoduckStaticBitmap>,
}

impl LycoduckAsset {
    fn is_animated(&self) -> bool {
        self.active_sheet
            .as_ref()
            .is_some_and(|grid| grid.total_frames > 1)
    }

    /// Ease-out cubic fade-in opacity (`0.0 -> 1.0` over 300 ms) for the active WebP sheet.
    fn sheet_fade_alpha(&self) -> f32 {
        if self.active_sheet.is_none() {
            return 0.0;
        }
        match self.fade_started_at {
            Some(started) => {
                let t = (started.elapsed().as_secs_f32() / LYCODUCK_FADE_IN_SECS).clamp(0.0, 1.0);
                1.0 - (1.0 - t).powi(3)
            }
            None => 1.0,
        }
    }

    /// Computes `(bitmap, optional_source_rect, frame_width, frame_height)` for `mode`
    /// from wall-clock `start_time.elapsed()` at 24 fps. When `animation_enabled` is `true`
    /// and the WebP sheet is still decoding (`active_sheet == None`), returns `None` so the
    /// area stays clean instead of flashing a static placeholder.
    fn frame_at(
        &self,
        _mode: LycoduckMode,
        start_time: Instant,
        animation_enabled: bool,
    ) -> Option<(&ID2D1Bitmap1, Option<D2D_RECT_F>, u32, u32)> {
        if let Some(ref g) = self.active_sheet {
            if g.total_frames > 0 && g.cols > 0 && g.frame_w > 0 && g.frame_h > 0 {
                let frame_idx =
                    ((start_time.elapsed().as_secs_f32() * LYCODUCK_PLAYBACK_FPS) as usize)
                        % g.total_frames;
                let col = (frame_idx as u32) % g.cols;
                let row = (frame_idx as u32) / g.cols;
                let left = col
                    .saturating_mul(g.frame_w)
                    .saturating_add(g.crop_x) as f32;
                let top = row
                    .saturating_mul(g.frame_h)
                    .saturating_add(g.crop_y) as f32;
                let src_rect = D2D_RECT_F {
                    left,
                    top,
                    right: left + g.crop_w as f32,
                    bottom: top + g.crop_h as f32,
                };
                return Some((&g.bitmap, Some(src_rect), g.crop_w, g.crop_h));
            }
        }
        if animation_enabled {
            return None;
        }
        self.static_fallback
            .as_ref()
            .map(|s| (&s.bitmap, None, s.width, s.height))
    }
}

/// Isolated Direct2D / DirectWrite / DXGI / DirectComposition render stack dedicated to `lyco-notch`.
///
/// Field declaration order enforces safe RAII teardown before `gpu` is released.
/// Cached DirectWrite layout for the Notepad slide, rebuilt only when text/width/DPI changes.
struct CachedNotepadLayout {
    revision: u64,
    width_px: u32,
    scale_bits: u32,
    layout: IDWriteTextLayout,
}

pub struct NotchRenderer {
    palette: NotchPalette,
    cached_art: Option<CachedAlbumArt>,
    cached_art_revision: u64,
    lycoduck_asset: Option<LycoduckAsset>,
    lycoduck_pending_mode: Option<LycoduckMode>,
    lycoduck_failed_mode: Option<LycoduckMode>,
    lycoduck_decode_rx: Option<Receiver<DecodedWebpSheet>>,
    notify_hwnd_raw: isize,
    spotlight_icons: HashMap<String, Option<ID2D1Bitmap1>>,
    activity_icons: HashMap<String, Option<ID2D1Bitmap1>>,
    clip_thumbs: HashMap<String, Option<CachedClipThumb>>,
    clip_thumbs_pending: HashSet<String>,
    clip_thumb_tx: Option<Sender<ClipThumbReq>>,
    clip_thumb_rx: Option<Receiver<DecodedClipThumb>>,
    chat_action_hits: std::cell::RefCell<Vec<(ChatHit, PillRect)>>,
    chat_max_scroll_px: std::cell::Cell<f32>,
    notepad_layout_cache: std::cell::RefCell<Option<CachedNotepadLayout>>,
    notepad_last_scroll_y: std::cell::Cell<f32>,
    notepad_max_scroll_y: std::cell::Cell<f32>,
    translate_input_max_scroll_px: std::cell::Cell<f32>,
    translate_output_max_scroll_px: std::cell::Cell<f32>,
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

/// Lightweight UI string selector driven by `[notch].notch_language` (`En` vs `Id`).
#[inline]
const fn tr(is_id: bool, en: &'static str, id: &'static str) -> &'static str {
    if is_id { id } else { en }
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

        let this = Self {
            palette: NotchPalette::from(NotchTheme::Dark, false),
            cached_art: None,
            cached_art_revision: 0,
            lycoduck_asset: None,
            lycoduck_pending_mode: None,
            lycoduck_failed_mode: None,
            lycoduck_decode_rx: None,
            notify_hwnd_raw: hwnd.0 as isize,
            spotlight_icons: HashMap::new(),
            activity_icons: HashMap::new(),
            clip_thumbs: HashMap::new(),
            clip_thumbs_pending: HashSet::new(),
            clip_thumb_tx: None,
            clip_thumb_rx: None,
            chat_action_hits: std::cell::RefCell::new(Vec::new()),
            chat_max_scroll_px: std::cell::Cell::new(0.0),
            notepad_layout_cache: std::cell::RefCell::new(None),
            notepad_last_scroll_y: std::cell::Cell::new(0.0),
            notepad_max_scroll_y: std::cell::Cell::new(0.0),
            translate_input_max_scroll_px: std::cell::Cell::new(0.0),
            translate_output_max_scroll_px: std::cell::Cell::new(0.0),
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
        };
        // Lazy-load only the 1 active Lycoduck WebP sheet on demand when Home is visible
        // to keep idle RAM minimal and respect `lyco-settings` mode overrides.
        Ok(this)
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
        let profile_notes = state.mode == NotchMode::MediaExpanded
            && state.active_slide == NotchSlide::Notepad;
        let t_render_start = if profile_notes {
            Some(Instant::now())
        } else {
            None
        };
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
        self.sync_audio_icons(state);
        if state.active_slide == NotchSlide::Clipboard
            || state.prev_slide == Some(NotchSlide::Clipboard)
        {
            self.sync_clip_thumbnails(&state.file_shelf);
        }
        if state.is_home_visible() {
            self.ensure_lycoduck_asset(state.active_lycoduck_mode(), cfg.home_animation_enabled);
        }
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
                let hanging_t = smoothstep(safe_clamp_f32(state.hanging_progress, 0.0, 1.0));
                if hanging_t <= 0.001 {
                    // Fully detached Dynamic Island-style 4-corner rounded pill (`height * 0.5` in
                    // Compact, smoothly animating to `~23 * dpi_scale` when expanded).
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
                } else if let Ok((fill_geo, border_geo, ear_r)) =
                    self.build_notch_geometries(pill, scale, bottom_r_px, stroke_px, hanging_t)
                {
                    // Hanging or morphing notch: fill the unified silhouette (body + concave ears)
                    // in ONE call with a single uniform alpha, then clip ALL inner contents & auras
                    // to `fill_geo` with `contentBounds` extended across both ears so ambient glows
                    // flow seamlessly to the outer ear tips without any vertical cutoff seam.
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

                    // Clip inner media contents & auras cleanly to the unified notch+ears silhouette.
                    let ear_pad = if ear_r > 0.0 { ear_r + 1.0 } else { 0.0 };
                    let layer_params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: D2D_RECT_F {
                            left: pill.left - ear_pad,
                            top: pill.top,
                            right: pill.right + ear_pad,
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

        let t_end_draw_start = t_render_start.map(|_| Instant::now());
        unsafe { self.d2d_ctx.EndDraw(None, None) }
            .map_err(|err| format!("ID2D1DeviceContext::EndDraw failed: {err}"))?;
        let end_draw_ms = t_end_draw_start.map(|t| t.elapsed().as_secs_f64() * 1000.0);

        let t_present_start = t_render_start.map(|_| Instant::now());
        // DirectComposition (`CreateSwapChainForComposition`) already synchronizes
        // composition to DWM VSync upon `dcomp_device.Commit()`. Using `SyncInterval = 0`
        // prevents blocking the Win32 UI thread for 16.7 ms on every keystroke/edit.
        let hr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        let present_ms = t_present_start.map(|t| t.elapsed().as_secs_f64() * 1000.0);
        if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
            return Err(format!("DXGI device lost during Present: {hr:?}"));
        }
        if hr.is_err() {
            return Err(format!("IDXGISwapChain1::Present failed: {hr:?}"));
        }

        let t_commit_start = t_render_start.map(|_| Instant::now());
        unsafe { self.gpu.dcomp_device.Commit() }
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))?;
        if let Some(t0) = t_render_start {
            let commit_ms = t_commit_start
                .map(|t| t.elapsed().as_secs_f64() * 1000.0)
                .unwrap_or(0.0);
            let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let ed = end_draw_ms.unwrap_or(0.0);
            let pr = present_ms.unwrap_or(0.0);
            let draw_ms = (total_ms - ed - pr - commit_ms).max(0.0);
            tracing::debug!(
                draw_ms = format_args!("{draw_ms:.3}"),
                end_draw_ms = format_args!("{ed:.3}"),
                present_ms = format_args!("{pr:.3}"),
                commit_ms = format_args!("{commit_ms:.3}"),
                total_ms = format_args!("{total_ms:.3}"),
                "notch notes render profile"
            );
        }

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
        let lyric_active_opt = create_wrapped_trimmed_text_format(
            &self.dwrite_factory,
            15.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
        );
        let lyric_dim_opt = create_wrapped_trimmed_text_format(
            &self.dwrite_factory,
            12.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
        );
        let lyric_single_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            13.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            true,
        );
        let lyric_single_marquee_opt = create_untrimmed_single_line_text_format(
            &self.dwrite_factory,
            13.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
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
        let home_greeting_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.4 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            false,
        );
        let home_nickname_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            18.2 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            false,
        );
        let home_clock_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            31.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_BOLD,
            false,
        );
        let home_weekday_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            12.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            false,
        );
        let home_day_month_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            11.0 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let home_question_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            11.6 * dpi_scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            false,
        );
        let home_card_badge_opt = create_trimmed_text_format(
            &self.dwrite_factory,
            10.5 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        let clip_card_name_opt = create_top_wrapped_trimmed_text_format(
            &self.dwrite_factory,
            9.8 * dpi_scale,
            DWRITE_FONT_WEIGHT_NORMAL,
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
            Some(lyric_single_marquee),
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
            Some(home_greeting),
            Some(home_nickname),
            Some(home_clock),
            Some(home_weekday),
            Some(home_day_month),
            Some(home_question),
            Some(home_card_badge),
            Some(clip_card_name),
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
            lyric_single_marquee_opt,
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
            home_greeting_opt,
            home_nickname_opt,
            home_clock_opt,
            home_weekday_opt,
            home_day_month_opt,
            home_question_opt,
            home_card_badge_opt,
            clip_card_name_opt,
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
                lyric_single_marquee,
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
                home_greeting,
                home_nickname,
                home_clock,
                home_weekday,
                home_day_month,
                home_question,
                home_card_badge,
                clip_card_name,
            });
        }
    }

    /// Returns `true` when an animated multi-frame Lycoduck GIF is loaded and ready to tick.
    pub fn has_animated_lycoduck(&self) -> bool {
        self.lycoduck_asset
            .as_ref()
            .is_some_and(LycoduckAsset::is_animated)
    }

    /// Returns `true` while the background WebP decode thread is still delivering sheets.
    pub fn is_lycoduck_decoding(&self) -> bool {
        self.lycoduck_decode_rx.is_some()
    }

    /// Returns `true` if any Lycoduck GPU bitmap or pending decode state is currently held.
    pub fn has_loaded_lycoduck_sheet(&self) -> bool {
        self.lycoduck_asset
            .as_ref()
            .is_some_and(|a| a.active_sheet.is_some() || a.static_fallback.is_some())
            || self.lycoduck_decode_rx.is_some()
    }

    /// Releases the GPU-resident Lycoduck WebP sprite sheet (~60 MiB) and any pending
    /// decode state after Home has been idle/hidden so memory is returned to the OS/GPU.
    pub fn evict_lycoduck_asset(&mut self) -> bool {
        let had_any = self.has_loaded_lycoduck_sheet()
            || !self.spotlight_icons.is_empty()
            || !self.activity_icons.is_empty();
        self.lycoduck_asset = None;
        self.lycoduck_pending_mode = None;
        self.lycoduck_failed_mode = None;
        self.lycoduck_decode_rx = None;
        self.spotlight_icons.clear();
        self.activity_icons.clear();
        if had_any {
            self.gpu.trim();
            tracing::info!("Evicted idle Lycoduck WebP sprite sheet and icon caches from GPU");
        }
        had_any
    }

    /// Non-blocking, single-sheet lazy Lycoduck asset manager:
    /// 1. When `animation_enabled == false` (RAM saver), drops `active_sheet` immediately,
    ///    never spawns the WebP worker, and keeps only the downscaled `256×256` (~0.25 MiB) static icon.
    /// 2. When `animation_enabled == true`, keeps at most ONE GPU-resident WebP sprite grid
    ///    (`active_mode`) in memory at a time, dropping any old sheet before loading a new phase.
    /// 3. Drops the decoded CPU `Vec<u8>` immediately after uploading to `ID2D1Bitmap1`, and
    ///    releases the temporary downscaled static fallback once the WebP sheet is ready.
    pub fn ensure_lycoduck_asset(&mut self, active_mode: LycoduckMode, animation_enabled: bool) {
        if !animation_enabled {
            self.lycoduck_pending_mode = None;
            self.lycoduck_failed_mode = None;
            self.lycoduck_decode_rx = None;
            if let Some(ref mut asset) = self.lycoduck_asset {
                asset.fade_started_at = None;
                if asset.active_sheet.take().is_some() {
                    self.gpu.trim();
                    tracing::info!(
                        "Dropped Lycoduck WebP sprite sheet (~60 MiB) because home_animation_enabled = false"
                    );
                }
            }
            let needs_fallback = self
                .lycoduck_asset
                .as_ref()
                .map_or(true, |a| a.static_fallback.is_none());
            if needs_fallback {
                let static_fallback = lycoduck_static_candidates()
                    .into_iter()
                    .filter(|p| p.is_file())
                    .find_map(|p| {
                        std::fs::read(&p)
                            .ok()
                            .and_then(|b| self.decode_lycoduck_static_png(&b))
                    })
                    .or_else(|| self.decode_lycoduck_static_png(EMBEDDED_LYCODUCK_PNG));
                let cache = self.lycoduck_asset.get_or_insert_with(|| LycoduckAsset {
                    active_sheet: None,
                    fade_started_at: None,
                    static_fallback: None,
                });
                cache.static_fallback = static_fallback;
            }
            return;
        }

        // 1. Poll background decode result non-blockingly and drop CPU buffer immediately after upload.
        if let Some(rx) = self.lycoduck_decode_rx.take() {
            match rx.try_recv() {
                Ok(decoded) => {
                    let decoded_mode = decoded.mode;
                    self.lycoduck_pending_mode = None;
                    if decoded_mode == active_mode {
                        // Release any old GPU bitmap before uploading the new 60 MiB texture.
                        if let Some(ref mut asset) = self.lycoduck_asset {
                            asset.active_sheet = None;
                            asset.fade_started_at = None;
                        }
                        if let Some(grid) = self.upload_decoded_webp_sheet(decoded) {
                            tracing::info!(
                                mode = ?grid.mode,
                                cols = grid.cols,
                                frames = grid.total_frames,
                                "Uploaded single active WebP Lycoduck sprite grid to GPU and dropped CPU buffer"
                            );
                            self.lycoduck_failed_mode = None;
                            let cache =
                                self.lycoduck_asset.get_or_insert_with(|| LycoduckAsset {
                                    active_sheet: None,
                                    fade_started_at: None,
                                    static_fallback: None,
                                });
                            cache.active_sheet = Some(grid);
                            cache.fade_started_at = Some(Instant::now());
                            cache.static_fallback = None;
                        } else {
                            self.lycoduck_failed_mode = Some(active_mode);
                        }
                    } else {
                        // Mode changed while decode was in flight; drop stale 60 MiB CPU buffer immediately.
                        drop(decoded);
                    }
                }
                Err(TryRecvError::Empty) => {
                    // Put receiver back only if it's still decoding the currently requested mode.
                    if self.lycoduck_pending_mode == Some(active_mode) {
                        self.lycoduck_decode_rx = Some(rx);
                    } else {
                        self.lycoduck_pending_mode = None;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    if self.lycoduck_pending_mode == Some(active_mode) {
                        self.lycoduck_failed_mode = Some(active_mode);
                    }
                    self.lycoduck_pending_mode = None;
                }
            }
        }

        // 2. Already displaying the GPU sprite grid for `active_mode`? Nothing to do.
        if self
            .lycoduck_asset
            .as_ref()
            .and_then(|a| a.active_sheet.as_ref())
            .is_some_and(|g| g.mode == active_mode)
        {
            return;
        }

        // 3. Already decoding this exact mode or already failed for it? Keep slot blank.
        if self.lycoduck_pending_mode == Some(active_mode)
            || self.lycoduck_failed_mode == Some(active_mode)
        {
            return;
        }

        // 4. Phase changed or first open: drop old GPU sheet FIRST so two sheets never coexist,
        //    and leave the Lycoduck slot blank (no static placeholder) while decoding.
        self.lycoduck_failed_mode = None;
        self.lycoduck_decode_rx = None;
        if let Some(ref mut asset) = self.lycoduck_asset {
            asset.active_sheet = None;
            asset.fade_started_at = None;
            asset.static_fallback = None;
        }

        // 5. Spawn a one-shot background thread to decode ONLY `active_mode`.
        let (tx, rx) = mpsc::channel();
        let notify_hwnd_raw = self.notify_hwnd_raw;
        match std::thread::Builder::new()
            .name("lycoduck-webp-decode".to_owned())
            .spawn(move || {
                let (rel_path, embedded_bytes): (&str, &'static [u8]) = match active_mode {
                    LycoduckMode::WakeUp => (
                        "assets/animation/morning_sheet.webp",
                        EMBEDDED_LYCODUCK_MORNING_WEBP,
                    ),
                    LycoduckMode::Productive => (
                        "assets/animation/afternoon_sheet.webp",
                        EMBEDDED_LYCODUCK_AFTERNOON_WEBP,
                    ),
                    LycoduckMode::Sleep => (
                        "assets/animation/evening_sheet.webp",
                        EMBEDDED_LYCODUCK_EVENING_WEBP,
                    ),
                };

                let mut decoded = None;
                for candidate in lycoduck_rel_candidates(rel_path) {
                    if !candidate.is_file() {
                        continue;
                    }
                    match std::fs::read(&candidate) {
                        Ok(bytes) => {
                            let sheet_opt = decode_webp_sheet_cpu(active_mode, &bytes);
                            drop(bytes);
                            if let Some(sheet) = sheet_opt {
                                tracing::info!(
                                    mode = ?active_mode,
                                    path = %candidate.display(),
                                    cols = sheet.cols,
                                    frames = sheet.total_frames,
                                    "Decoded active WebP Lycoduck sprite sheet from disk"
                                );
                                decoded = Some(sheet);
                                break;
                            } else {
                                tracing::warn!(
                                    mode = ?active_mode,
                                    path = %candidate.display(),
                                    "Disk WebP Lycoduck file failed to decode; trying next candidate"
                                );
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                mode = ?active_mode,
                                path = %candidate.display(),
                                error = %err,
                                "Could not read disk WebP Lycoduck file"
                            );
                        }
                    }
                }
                if decoded.is_none() {
                    decoded = decode_webp_sheet_cpu(active_mode, embedded_bytes);
                    if decoded.is_some() {
                        tracing::info!(
                            mode = ?active_mode,
                            "Decoded active embedded WebP Lycoduck sprite sheet"
                        );
                    }
                }
                if let Some(sheet) = decoded {
                    if tx.send(sheet).is_ok() && notify_hwnd_raw != 0 {
                        let _ = unsafe {
                            PostMessageW(
                                Some(HWND(notify_hwnd_raw as *mut c_void)),
                                WM_APP_NOTCH_LYCODUCK_READY,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                } else {
                    tracing::warn!(
                        mode = ?active_mode,
                        rel_path,
                        "WebP decode failed for active Lycoduck mode; keeping static fallback"
                    );
                }
            }) {
            Ok(_) => {
                self.lycoduck_pending_mode = Some(active_mode);
                self.lycoduck_decode_rx = Some(rx);
            }
            Err(err) => {
                self.lycoduck_failed_mode = Some(active_mode);
                tracing::warn!("Could not spawn Lycoduck WebP decoder thread: {err}");
            }
        }
    }

    /// Uploads a background-decoded premultiplied-BGRA WebP sprite sheet to a Direct2D GPU bitmap
    /// and immediately drops the CPU `Vec<u8>` buffer so CPU + GPU never double-hold 60 MiB.
    fn upload_decoded_webp_sheet(&self, decoded: DecodedWebpSheet) -> Option<LycoduckSpriteGrid> {
        let DecodedWebpSheet {
            mode,
            bgra,
            width,
            height,
            cols,
            total_frames,
            frame_w,
            frame_h,
            crop_x,
            crop_y,
            crop_w,
            crop_h,
        } = decoded;
        let stride = width.checked_mul(4)?;
        let expected_len = (stride as usize).checked_mul(height as usize)?;
        if bgra.len() < expected_len {
            drop(bgra);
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
        let bitmap_res = unsafe {
            self.d2d_ctx.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(bgra.as_ptr() as *const c_void),
                stride,
                &props,
            )
        };
        // Immediately release the ~60 MiB CPU staging buffer after GPU upload.
        drop(bgra);
        let bitmap = bitmap_res.ok()?;
        Some(LycoduckSpriteGrid {
            mode,
            bitmap,
            cols,
            total_frames,
            frame_w,
            frame_h,
            crop_x,
            crop_y,
            crop_w,
            crop_h,
        })
    }

    /// Decodes a static PNG fallback (`assets/icons/icon.png`) downscaled to `<= 256×256`
    /// (~0.25 MiB instead of 9 MiB) into a temporary Direct2D bitmap.
    fn decode_lycoduck_static_png(&self, bytes: &[u8]) -> Option<LycoduckStaticBitmap> {
        if bytes.is_empty() {
            return None;
        }
        let wic = self.wic_factory.as_ref()?;
        let stream = unsafe { wic.CreateStream() }.ok()?;
        unsafe { stream.InitializeFromMemory(bytes) }.ok()?;
        let decoder = unsafe {
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
        }
        .ok()?;
        let frame = unsafe { decoder.GetFrame(0) }.ok()?;
        let mut src_w = 0u32;
        let mut src_h = 0u32;
        unsafe { frame.GetSize(&mut src_w, &mut src_h) }.ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        const MAX_FALLBACK_DIM: u32 = 256;
        let source: IWICBitmapSource = if src_w > MAX_FALLBACK_DIM || src_h > MAX_FALLBACK_DIM {
            let scale = (MAX_FALLBACK_DIM as f64) / (src_w.max(src_h) as f64);
            let dst_w = ((src_w as f64 * scale).round() as u32).max(1);
            let dst_h = ((src_h as f64 * scale).round() as u32).max(1);
            let scaler = unsafe { wic.CreateBitmapScaler() }.ok()?;
            unsafe {
                scaler.Initialize(&frame, dst_w, dst_h, WICBitmapInterpolationModeFant)
            }
            .ok()?;
            scaler.into()
        } else {
            frame.into()
        };

        let converter = unsafe { wic.CreateFormatConverter() }.ok()?;
        unsafe {
            converter.Initialize(
                &source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        }
        .ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        unsafe { converter.GetSize(&mut w, &mut h) }.ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let bitmap = unsafe { self.d2d_ctx.CreateBitmapFromWicBitmap(&converter, None) }.ok()?;
        Some(LycoduckStaticBitmap {
            bitmap,
            width: w,
            height: h,
        })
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
        // - On exit (`mode != AskGemini`), Ask Gemini fades out cleanly in `1.0 -> 0.50` before the
        //   destination Notch/Compact content fades in during `0.50 -> 0.0`, preventing overlap.
        if state.mode == NotchMode::AskGemini || state.ask_gemini_progress > 0.004 {
            let raw_t = safe_clamp_f32(state.ask_gemini_progress, 0.0, 1.0);
            let entering = state.mode == NotchMode::AskGemini;
            let ask_t = ease_out_cubic(raw_t);
            let compact_h = cfg.compact_height * scale;

            if ask_t < 0.995 {
                let cross_with_expanded = matches!(
                    state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) || (entering && state.ask_gemini_from_expanded);
                let other_fade = if entering {
                    ease_out_cubic((1.0 - raw_t / 0.42).clamp(0.0, 1.0))
                } else {
                    ease_out_cubic(((0.50 - raw_t) / 0.50).clamp(0.0, 1.0))
                };
                if cross_with_expanded {
                    let other_alpha = opacity * other_fade;
                    if other_alpha > 0.01 {
                        self.draw_expanded_media(state, cfg, pill, scale, other_alpha);
                    }
                } else if matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    let compact_vis =
                        ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
                            .clamp(0.0, 1.0);
                    let c_alpha = opacity * compact_vis * other_fade;
                    if c_alpha > 0.01 {
                        if state.mode == NotchMode::LyricsSingle {
                            self.draw_lyrics_single(state, cfg.is_indonesian(), pill, scale, c_alpha);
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

            let time_fade = if entering {
                ease_out_cubic(((raw_t - 0.16) / 0.84).clamp(0.0, 1.0))
            } else {
                ease_out_cubic(((raw_t - 0.50) / 0.50).clamp(0.0, 1.0))
            };
            let chat_alpha = opacity * time_fade * geom_ready;
            if chat_alpha > 0.01 {
                // Blue ambient aura fades in/out smoothly anchored to the pill bottom (no jump).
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

        // Smooth Spotlight enter/exit cross-fade + vertical glide (`dy`):
        // Mirrors Ask Gemini's non-overlapping `ease_out_cubic` handoff so returning to an
        // expanded Notch tab or Compact/Hidden pill never cuts or overlaps content.
        if state.mode == NotchMode::Spotlight || state.spotlight_progress > 0.004 {
            let raw_t = safe_clamp_f32(state.spotlight_progress, 0.0, 1.0);
            let entering = state.mode == NotchMode::Spotlight;
            let spot_t = ease_out_cubic(raw_t);
            let compact_h = cfg.compact_height * scale;

            if spot_t < 0.995 {
                let other_fade = if entering {
                    ease_out_cubic((1.0 - raw_t / 0.42).clamp(0.0, 1.0))
                } else {
                    ease_out_cubic(((0.50 - raw_t) / 0.50).clamp(0.0, 1.0))
                };
                if matches!(
                    state.mode,
                    NotchMode::MediaExpanded | NotchMode::LyricsSplit
                ) {
                    let other_alpha = opacity * other_fade;
                    if other_alpha > 0.01 {
                        self.draw_expanded_media(state, cfg, pill, scale, other_alpha);
                    }
                } else if matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle) {
                    let compact_vis =
                        ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0))
                            .clamp(0.0, 1.0);
                    let c_alpha = opacity * compact_vis * other_fade;
                    if c_alpha > 0.01 {
                        if state.mode == NotchMode::LyricsSingle {
                            self.draw_lyrics_single(state, cfg.is_indonesian(), pill, scale, c_alpha);
                        } else {
                            self.draw_compact_contents(state, cfg, pill, scale, c_alpha);
                        }
                    }
                }
            }

            let target_w_px = cfg.spotlight_width * scale;
            let w_ready = ((pill.width() - target_w_px * 0.50) / (target_w_px * 0.30).max(1.0))
                .clamp(0.0, 1.0);
            let h_ready = ((pill.height() - SPOTLIGHT_INPUT_HEIGHT_DIP * scale * 0.65)
                / (SPOTLIGHT_INPUT_HEIGHT_DIP * scale * 0.35).max(1.0))
            .clamp(0.0, 1.0);
            let geom_ready = ease_out_cubic(w_ready.min(h_ready));

            let time_fade = if entering {
                ease_out_cubic(((raw_t - 0.16) / 0.84).clamp(0.0, 1.0))
            } else {
                ease_out_cubic(((raw_t - 0.50) / 0.50).clamp(0.0, 1.0))
            };
            let spotlight_alpha = opacity * time_fade * geom_ready;
            if spotlight_alpha > 0.01 {
                if !cfg.lyco_palet.is_disabled() {
                    let spot_rgb = cfg.lyco_palet.solid_rgb().unwrap_or([
                        0x94 as f32 / 255.0,
                        0xA3 as f32 / 255.0,
                        0xB8 as f32 / 255.0,
                    ]);
                    self.draw_panel_ambient_glow(
                        cfg,
                        pill,
                        spot_rgb,
                        0.18,
                        0.11,
                        scale,
                        spotlight_alpha,
                    );
                }

                let dy = -(1.0 - spot_t) * 6.0 * scale;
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
                    opacity: spotlight_alpha,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
                self.draw_spotlight_contents(state, pill, scale, 1.0);
                unsafe {
                    self.d2d_ctx.PopLayer();
                    self.d2d_ctx.SetTransform(&prev_xf);
                }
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
                        self.draw_lyrics_single(state, cfg.is_indonesian(), pill, scale, c_alpha);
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
        let home_collapse_open = state.home_collapse_open_fraction();
        let is_urgency_peek_transition = state.mode == NotchMode::UrgencyPeek
            || (home_collapse_open.is_none()
                && matches!(state.mode, NotchMode::Compact | NotchMode::LyricsSingle)
                && pill.height() > compact_h + 2.0 * scale
                && pill.width() <= (URGENCY_PEEK_WIDTH_DIP + 20.0) * scale
                && (!state.urgent_items_cache.is_empty()
                    || state.google_tasks_notice_remaining_ms > 0));
        if is_urgency_peek_transition {
            let peek_target_h = (state
                .urgency_peek_target_height_dip()
                .max(cfg.compact_height + 12.0))
                * scale;
            let peek_t = safe_clamp_f32(
                (pill.height() - compact_h) / (peek_target_h - compact_h).max(1.0),
                0.0,
                1.0,
            );
            let compact_fade = (1.0 - peek_t / 0.32).clamp(0.0, 1.0);
            if compact_fade > 0.01 {
                let c_alpha = opacity * smoothstep(compact_fade);
                if state.mode == NotchMode::LyricsSingle {
                    self.draw_lyrics_single(state, cfg.is_indonesian(), pill, scale, c_alpha);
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

        let expanded_h = if state.active_slide == NotchSlide::Home
            || state.prev_slide == Some(NotchSlide::Home)
        {
            super::state::HOME_SLIDE_HEIGHT_DIP * scale
        } else if state.active_slide == NotchSlide::Timer
            || state.prev_slide == Some(NotchSlide::Timer)
        {
            super::state::TIMER_SLIDE_HEIGHT_DIP * scale
        } else {
            cfg.expanded_height * scale
        };
        let denom = (expanded_h - compact_h).max(1.0);
        let expand_t = home_collapse_open
            .unwrap_or_else(|| ((pill.height() - compact_h) / denom).clamp(0.0, 1.0));
        let compact_vis =
            ((pill.height() - 16.0 * scale) / (compact_h - 16.0 * scale).max(1.0)).clamp(0.0, 1.0);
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
                    || (state.should_show_lyrics_single()
                        && pill.width() > (cfg.compact_width + 24.0) * scale);
                if show_single {
                    self.draw_lyrics_single(state, cfg.is_indonesian(), pill, scale, compact_alpha);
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

    fn sync_audio_icons(&mut self, state: &NotchState) {
        if !state.is_home_visible()
            || state.home_subview != HomeSubView::AudioOutput
            || !state.home_mixer_open
        {
            return;
        }
        for path in state
            .qc
            .audio_sessions
            .iter()
            .filter_map(|session| session.exe_path.as_ref())
        {
            if !self.activity_icons.contains_key(path) {
                let bitmap = self.extract_shell_icon_bitmap(path);
                self.activity_icons.insert(path.clone(), bitmap);
            }
        }
    }

    /// Releases all cached Clipboard file/image GPU thumbnails (called on Clear).
    pub fn clear_clip_thumbs(&mut self) {
        self.clip_thumbs.clear();
        self.clip_thumbs_pending.clear();
    }

    /// Drains decoded Clipboard thumbnails produced by the background WIC worker and uploads them
    /// as lightweight GPU `ID2D1Bitmap1`s. Returns `true` if any thumbnail became ready.
    pub fn drain_clip_thumbnails(&mut self) -> bool {
        let mut uploaded = false;
        let mut drained = Vec::new();
        if let Some(ref rx) = self.clip_thumb_rx {
            while let Ok(item) = rx.try_recv() {
                drained.push(item);
            }
        }
        for item in drained {
            self.clip_thumbs_pending.remove(&item.key);
            let cached = item.bgra.and_then(|(bgra, w, h)| {
                if w == 0 || h == 0 || bgra.len() < (w as usize) * (h as usize) * 4 {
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
                let bmp = unsafe {
                    self.d2d_ctx.CreateBitmap(
                        D2D_SIZE_U {
                            width: w,
                            height: h,
                        },
                        Some(bgra.as_ptr().cast::<c_void>()),
                        w * 4,
                        &props,
                    )
                }
                .ok()?;
                Some(CachedClipThumb {
                    bitmap: bmp,
                    is_photo: item.is_photo,
                })
            });
            self.clip_thumbs.insert(item.key, cached);
            uploaded = true;
        }
        uploaded
    }

    /// Synchronizes the Clipboard thumbnail cache with `items`, pruning removed entries and
    /// enqueuing missing image/icon decodes on the non-blocking background WIC worker.
    pub fn sync_clip_thumbnails(&mut self, items: &[FileShelfItem]) {
        self.drain_clip_thumbnails();
        if items.is_empty() {
            if !self.clip_thumbs.is_empty() || !self.clip_thumbs_pending.is_empty() {
                self.clip_thumbs.clear();
                self.clip_thumbs_pending.clear();
            }
            return;
        }
        let valid_keys: HashSet<String> = items
            .iter()
            .map(|it| file_shelf_path_key(&it.path))
            .collect();
        self.clip_thumbs.retain(|k, _| valid_keys.contains(k));
        self.clip_thumbs_pending.retain(|k| valid_keys.contains(k));

        let mut missing = Vec::new();
        for item in items {
            let key = file_shelf_path_key(&item.path);
            if !self.clip_thumbs.contains_key(&key) && !self.clip_thumbs_pending.contains(&key) {
                missing.push((key, item.path.clone(), item.is_image));
            }
        }
        if missing.is_empty() {
            return;
        }
        if self.clip_thumb_tx.is_none() {
            let (req_tx, req_rx) = mpsc::channel::<ClipThumbReq>();
            let (res_tx, res_rx) = mpsc::channel::<DecodedClipThumb>();
            let notify_hwnd_raw = self.notify_hwnd_raw;
            if std::thread::Builder::new()
                .name("lyco-notch-clip-thumbs".to_owned())
                .spawn(move || clip_thumb_worker_loop(notify_hwnd_raw, req_rx, res_tx))
                .is_ok()
            {
                self.clip_thumb_tx = Some(req_tx);
                self.clip_thumb_rx = Some(res_rx);
            }
        }
        if let Some(ref tx) = self.clip_thumb_tx {
            for (key, path, is_image) in missing {
                self.clip_thumbs_pending.insert(key.clone());
                let _ = tx.send(ClipThumbReq {
                    key,
                    path,
                    is_image,
                });
            }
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
        let show_back = state.spotlight_opened_from_notch;
        let left_shift = if show_back { 26.0 * scale } else { 0.0 };

        if show_back {
            let back_rect = super::state::spotlight_back_btn_rect(pill, scale);
            let (bcx, bcy) = back_rect.center();
            let fg = self.palette.foreground;
            if state.spotlight_back_hovered {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(back_rect),
                    radiusX: back_rect.height() * 0.5,
                    radiusY: back_rect.height() * 0.5,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.12 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }
            let ch_dx = 3.2 * scale;
            let ch_dy = 5.0 * scale;
            let ch_stroke = (1.6 * scale).max(1.0);
            let ch_alpha = (if state.spotlight_back_hovered {
                0.96
            } else {
                0.62
            }) * alpha;
            self.set_raw_color(fg[0], fg[1], fg[2], ch_alpha);
            let st = self.round_stroke_style.as_ref();
            unsafe {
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
        }

        let lens_cx = pill.left + 24.0 * scale + left_shift;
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

        let close_rect = super::state::spotlight_close_btn_rect(pill, scale);
        let input_left = pill.left + 44.0 * scale + left_shift;
        let input_rect = D2D_RECT_F {
            left: input_left,
            top: pill.top + 4.0 * scale,
            right: (close_rect.left - 8.0 * scale).max(input_left + 20.0 * scale),
            bottom: pill.top + input_h - 4.0 * scale,
        };

        // Close button `×` (Esc equivalent, visually aligned with Ask Gemini's `×` button).
        {
            let fg = self.palette.foreground;
            let (ccx, ccy) = close_rect.center();
            if state.spotlight_close_hovered {
                let r = close_rect.width() * 0.5;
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
                (if state.spotlight_close_hovered {
                    0.92
                } else {
                    0.52
                }) * alpha,
            );
            let st = self.round_stroke_style.as_ref();
            let x_stroke = (1.4 * scale).max(1.0);
            unsafe {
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
                    x_stroke,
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
                    x_stroke,
                    st,
                );
            }
        }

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
            let wide: Vec<u16> = state.spotlight_query.encode_utf16().collect();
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
            if state.spotlight_caret_visible {
                let input_w = (input_rect.right - input_rect.left).max(1.0);
                let mut caret_offset_x = 0.0f32;
                if let Ok(dwrite_layout) = unsafe {
                    self.dwrite_factory.CreateTextLayout(
                        &wide,
                        &formats.spotlight_query,
                        input_w,
                        input_h,
                    )
                } {
                    let cursor_u16 = state.spotlight_cursor_utf16_offset();
                    let mut caret_y = 0.0f32;
                    let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
                    let _ = unsafe {
                        dwrite_layout.HitTestTextPosition(
                            cursor_u16,
                            false,
                            &mut caret_offset_x,
                            &mut caret_y,
                            &mut hit_m,
                        )
                    };
                }
                let caret_x = safe_clamp_f32(
                    input_rect.left + caret_offset_x,
                    input_rect.left,
                    input_rect.right,
                );
                self.set_accent(0.38, 0.68, 1.0, 0.95 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 {
                            x: caret_x,
                            y: pill.top + 14.0 * scale,
                        },
                        Vector2 {
                            x: caret_x,
                            y: pill.top + input_h - 14.0 * scale,
                        },
                        &self.accent_brush,
                        (1.6 * scale).max(1.0),
                        None,
                    );
                }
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
        let bat_mode = cfg.battery_display;
        let bat_visible = state.battery.present && bat_mode != BatteryDisplayMode::None;
        let date_visible =
            !state.media.has_session && state.battery.present && cfg.compact_date_format != CompactDateFormat::None;
        let left_visible = state.media.has_session || date_visible;
        // Shift clock center slightly when only one side zone is active (e.g. battery or date = None)
        // so spacing remains balanced without awkward dead space.
        let center_x = if left_visible && !bat_visible {
            (pill.right - 20.0 * scale - clock_half_w).max(pill.left + pill.width() * 0.5)
        } else if !left_visible && bat_visible {
            (pill.left + 20.0 * scale + clock_half_w).min(pill.left + pill.width() * 0.5)
        } else {
            center_x
        };
        let clock_left = center_x - clock_half_w;
        let clock_right = center_x + clock_half_w;

        // Shared outer margin for `IconAndPercent` battery `%` right edge.
        let side_padding = 20.0 * scale;
        let is_single_right_element = matches!(
            bat_mode,
            BatteryDisplayMode::Icon | BatteryDisplayMode::Percent | BatteryDisplayMode::None
        );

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
        } else if date_visible {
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
                        BatteryDisplayMode::Percent
                        | BatteryDisplayMode::IconAndPercent
                        | BatteryDisplayMode::None => &tf.compact_date_centered,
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
        //    - `None`: hidden.
        if bat_visible {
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

    fn draw_lyrics_single(
        &self,
        state: &NotchState,
        is_id: bool,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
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
                    LyricsStatus::Loading => {
                        (tr(is_id, "Searching...", "Mencari..."), 0.50 * alpha, false)
                    }
                    LyricsStatus::OfflineUnavailable
                    | LyricsStatus::NotFound
                    | LyricsStatus::Idle => (
                        tr(is_id, "Not Available", "Tidak Tersedia"),
                        0.45 * alpha,
                        false,
                    ),
                    LyricsStatus::Ready(ref lines) => {
                        if let Some(line) =
                            state.lyrics_active_line.and_then(|idx| lines.get(idx))
                        {
                            (line.text.as_str(), 0.98 * alpha, true)
                        } else if let Some(first) = lines.first() {
                            (first.text.as_str(), 0.48 * alpha, false)
                        } else {
                            (
                                tr(is_id, "Not Available", "Tidak Tersedia"),
                                0.45 * alpha,
                                false,
                            )
                        }
                    }
                };

                let text_opts =
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

                unsafe {
                    self.d2d_ctx
                        .PushAxisAlignedClip(&text_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }

                let draw_single_lyric_line = |line_text: &str, line_alpha: f32, allow_marquee: bool| {
                    if line_alpha <= 0.005 || line_text.is_empty() {
                        return;
                    }
                    let utf16: Vec<u16> = line_text.encode_utf16().collect();
                    let avail_w = (text_rect.right - text_rect.left).max(1.0);
                    let avail_h = (text_rect.bottom - text_rect.top).max(1.0);
                    self.set_accent(1.0, 1.0, 1.0, line_alpha);

                    if allow_marquee {
                        if let Ok(layout) = unsafe {
                            self.dwrite_factory.CreateTextLayout(
                                &utf16,
                                &tf.lyric_single_marquee,
                                10_000.0,
                                avail_h,
                            )
                        } {
                            let mut metrics = DWRITE_TEXT_METRICS::default();
                            if unsafe { layout.GetMetrics(&mut metrics) }.is_ok()
                                && metrics.widthIncludingTrailingWhitespace > avail_w + 1.0
                            {
                                const MARQUEE_HOLD_SECS: f32 = 1.0;
                                const MARQUEE_SPEED_DIP_PER_SEC: f32 = 34.0;
                                let text_w = metrics.widthIncludingTrailingWhitespace;
                                let overflow_px = (text_w - avail_w + 10.0 * scale).max(0.0);
                                let elapsed = state.lyric_line_changed_at.elapsed().as_secs_f32();
                                let scroll_px = if elapsed <= MARQUEE_HOLD_SECS {
                                    0.0
                                } else {
                                    ((elapsed - MARQUEE_HOLD_SECS)
                                        * MARQUEE_SPEED_DIP_PER_SEC
                                        * scale)
                                        .min(overflow_px)
                                };
                                let scroll_rect = D2D_RECT_F {
                                    left: text_rect.left - scroll_px,
                                    top: text_rect.top,
                                    right: text_rect.left - scroll_px + text_w + 16.0 * scale,
                                    bottom: text_rect.bottom,
                                };
                                unsafe {
                                    self.d2d_ctx.DrawText(
                                        &utf16,
                                        &tf.lyric_single_marquee,
                                        &scroll_rect,
                                        &self.accent_brush,
                                        text_opts,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                                return;
                            }
                        }
                    }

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
                };

                if is_ready_line && state.lyric_anim_progress < 0.999 {
                    let eased = ease_out_cubic(state.lyric_anim_progress);
                    if !state.prev_lyric_text.is_empty() {
                        draw_single_lyric_line(&state.prev_lyric_text, text_alpha * (1.0 - eased), false);
                    }
                    draw_single_lyric_line(text, text_alpha * eased, true);
                } else {
                    draw_single_lyric_line(text, text_alpha, is_ready_line);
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
        cfg: &NotchConfig,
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

        // Left: two-line stacked date (symmetric with right side, 10 DIP gap before Home button):
        //   Line 1 (top):    `DD/MM/YYYY` (smaller, muted gray)
        //   Line 2 (bottom): full weekday e.g. `Saturday` (larger, full white, matches clock size)
        let home_btn = super::state::home_corner_btn_rect(pill, scale);
        let left_bound_right = (home_btn.left - 8.0 * scale)
            .min(nav.prev_rect.left - 8.0 * scale)
            .max(pill.left + pad_x);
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
                let weekday_str = if cfg.is_indonesian() {
                    state.home_weekday_id.as_str()
                } else {
                    state.header_weekday.as_str()
                };
                let weekday_utf16: Vec<u16> = weekday_str.encode_utf16().collect();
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

        // Right: two-line right-aligned stack symmetric with left side (10 DIP gap after Spotlight button):
        //   Line 1 (top):    `100% [battery icon]` (matches date size & muted tone)
        //   Line 2 (bottom): `21.28` (`HH.mm` clock, exact same font/size/white as weekday)
        let gemini_btn =
            super::state::gemini_corner_btn_rect_for_slide(pill, NotchSlide::Media, scale);
        let right_bound_left = (gemini_btn.right + 8.0 * scale)
            .max(nav.next_rect.right + 8.0 * scale)
            .min(pill.right - pad_x);
        let right_edge = (pill.right - pad_x).max(right_bound_left);
        if right_edge > right_bound_left + 16.0 * scale {

            // Line 1: percentage text to the left of a compact battery icon, flush right.
            if state.battery.present && cfg.battery_display != BatteryDisplayMode::None {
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
        if !bat.present || mode == BatteryDisplayMode::None {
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
        // Translate aura is essential and always stays enabled even when `lyco-palet = "disable"`.
        let translate_vis = slide_vis(NotchSlide::Translate);
        if translate_vis > 0.01 {
            self.draw_translate_ambient_glow(cfg, pill, scale, alpha * smoothstep(translate_vis));
        }

        let aura_disabled = cfg.lyco_palet.is_disabled();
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

        // Media Player: dynamic album art dominant color stays enabled even in `Disable` mode;
        // fallback green (when no album art) is suppressed when `Disable` is active.
        let has_media_art = state.media.has_session && state.media.thumbnail.is_some();
        if has_media_art || !aura_disabled {
            let media_default_rgb = if has_media_art {
                state.spectrum_accent_rgb
            } else {
                [0x1D as f32 / 255.0, 0xB9 as f32 / 255.0, 0x54 as f32 / 255.0]
            };
            draw_slide_aura(NotchSlide::Media, media_default_rgb, 0.24, 0.15);
        }

        // Todo (Tasks): urgency phase color in `default` mode when urgent, else Emerald (#10B981).
        let tasks_default_rgb = if cfg.lyco_palet == LycoPalette::Default
            && state.highest_urgency != UrgencyPhase::None
        {
            state.highest_urgency.rgb()
        } else {
            [0x10 as f32 / 255.0, 0xB9 as f32 / 255.0, 0x81 as f32 / 255.0]
        };

        // Timer (expanded tab): Amber (#F59E0B) while normal/running, Coral Red (#EF4444) when done.
        let timer_default_rgb = if state.timer_finished {
            [0xEF as f32 / 255.0, 0x44 as f32 / 255.0, 0x44 as f32 / 255.0]
        } else {
            [0xF5 as f32 / 255.0, 0x9E as f32 / 255.0, 0x0B as f32 / 255.0]
        };

        if !aura_disabled {
            // Home ambient auras:
            // - Root Home: wide, ultra-soft warm yellow glow radiating from the Lycoduck mascot.
            // - Sub-Views (Wi-Fi, Bluetooth, Audio): smooth top & bottom auras in user's accent
            //   (`cfg.lyco_palet`, defaulting to Blue `#3B82F6`), cross-faded cleanly on transition.
            let home_vis = slide_vis(NotchSlide::Home);
            if home_vis > 0.01 {
                let home_a = alpha * smoothstep(home_vis);
                let subview_t = {
                    let anim_eased =
                        ease_out_cubic(safe_clamp_f32(state.home_subview_anim_progress, 0.0, 1.0));
                    match (state.prev_home_subview, state.home_subview) {
                        (Some(HomeSubView::Root), cur) if cur != HomeSubView::Root => anim_eased,
                        (Some(prev), HomeSubView::Root) if prev != HomeSubView::Root => {
                            1.0 - anim_eased
                        }
                        (_, HomeSubView::Root) => 0.0,
                        _ => 1.0,
                    }
                };

                let duck_a = home_a * (1.0 - subview_t);
                if duck_a > 0.005
                    && let Some(frame) = state.home_root_frame(pill, scale)
                {
                    let has_nickname = !cfg.effective_home_nickname().is_empty();
                    let home_layout =
                        HomePaneLayout::compute(frame.layout_pill, has_nickname, scale);
                    let (mcx, mcy) = home_layout.mascot_rect.center();
                    let (x, y) = frame.map_point(mcx + 4.0 * scale, mcy + 4.0 * scale);
                    self.draw_home_duck_ambient_glow(cfg, pill, x, y, scale, duck_a);
                }

                let sub_a = home_a * subview_t;
                if sub_a > 0.005 {
                    let sub_rgb = solid_override.unwrap_or([
                        0x3B as f32 / 255.0,
                        0x82 as f32 / 255.0,
                        0xF6 as f32 / 255.0,
                    ]);
                    self.draw_home_subview_top_bottom_aura(cfg, pill, sub_rgb, scale, sub_a);
                }
            }

            draw_slide_aura(NotchSlide::Tasks, tasks_default_rgb, 0.24, 0.15);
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
        }

        // ── Z-Layer 1b: Focal radial glows (strictly ABOVE base notch background,
        //    BELOW header, cards, text, icons, and buttons) ──
        // 1) Media: album-art dominant color radial glow (essential — stays active in `Disable`).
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

        // 2) Todo / Calendar focal glows (suppressed when `lyco-palet = "disable"`).
        let tasks_tab_vis = slide_vis(NotchSlide::Tasks);
        if !aura_disabled && tasks_tab_vis > 0.01 {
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

        // 3) Timer focal glow (suppressed when `lyco-palet = "disable"`).
        let timer_tab_vis = slide_vis(NotchSlide::Timer);
        if !aura_disabled && timer_tab_vis > 0.01 {
            let tm_layout = TimerPaneLayout::compute(pill, scale);
            let (fcx, fcy) = tm_layout.display_rect.center();
            let rx = (pill.width() * 0.62).max(200.0 * scale);
            let ry = (pill.height() * 0.92).max(115.0 * scale);
            let timer_rgb = solid_override.unwrap_or(timer_default_rgb);
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let peak = (if is_light { 0.09 } else { 0.14 }) * alpha * smoothstep(timer_tab_vis);
            self.draw_soft_focal_radial_glow(pill, fcx, fcy, rx, ry, timer_rgb, peak);
        }

        // 4) Screen Time / Activity focal glow (suppressed when `lyco-palet = "disable"`).
        let st_tab_vis = slide_vis(NotchSlide::ScreenTime);
        if !aura_disabled && st_tab_vis > 0.01 {
            let st_layout = ScreenTimePaneLayout::compute(pill, state, scale);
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
            let rx = (pill.width() * 0.62).max(200.0 * scale);
            let ry = (pill.height() * 0.92).max(115.0 * scale);
            let st_rgb = solid_override
                .unwrap_or([0x8B as f32 / 255.0, 0x5C as f32 / 255.0, 0xF6 as f32 / 255.0]);
            let is_light = cfg.effective_theme() == NotchTheme::Light;
            let peak = (if is_light { 0.14 } else { 0.22 }) * alpha * smoothstep(st_tab_vis);
            self.draw_soft_focal_radial_glow(pill, fcx, fcy, rx, ry, st_rgb, peak);
        }

        // ── Z-Layer 2: Unified top status strip (hidden cleanly on Home tab) ──
        let home_vis = slide_vis(NotchSlide::Home);
        let status_strip_alpha = alpha * (1.0 - smoothstep(home_vis));
        if status_strip_alpha > 0.005 {
            let strip_pad = 16.0 - 2.0 * lyrics_t * media_vis;
            self.draw_top_status_strip(state, cfg, pill, strip_pad, scale, status_strip_alpha);
        }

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
                NotchSlide::Home => self.draw_home_slide(state, cfg, pill, scale, inner_alpha),
                NotchSlide::Media => {
                    let split_layout =
                        LyricsSplitLayout::compute_with_progress(pill, scale, lyrics_t);
                    self.draw_media_pane(state, cfg, pill, split_layout.media, true, scale, inner_alpha);
                    if lyrics_t > 0.02 {
                        let lyrics_alpha = inner_alpha * smoothstep(lyrics_t);
                        self.draw_lyrics_right_pane(
                            state,
                            cfg.is_indonesian(),
                            split_layout,
                            scale,
                            lyrics_alpha,
                        );
                    }
                }
                NotchSlide::Tasks => self.draw_tasks_slide(state, cfg, pill, scale, inner_alpha),
                NotchSlide::Timer => {
                    self.draw_timer_slide(state, cfg.is_indonesian(), pill, scale, inner_alpha);
                }
                NotchSlide::Notepad => {
                    self.draw_notepad_slide(state, cfg.is_indonesian(), pill, scale, inner_alpha);
                }
                NotchSlide::Clipboard => {
                    self.draw_clipboard_slide(state, cfg.is_indonesian(), pill, scale, inner_alpha);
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
        self.draw_home_corner_button(state, cfg, pill, scale, alpha);
        self.draw_settings_corner_button(state, cfg, pill, scale, alpha);
        self.draw_spotlight_corner_button(state, cfg, pill, scale, alpha);
        self.draw_gemini_corner_button(state, cfg, pill, scale, alpha);
    }

    /// Minimal top-left Home icon button, exact horizontal mirror of `draw_spotlight_corner_button`.
    fn draw_home_corner_button(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let btn = state.home_corner_btn_rect(pill, scale);
        let (cx, cy) = btn.center();
        let active_t = state.home_header_blend();
        let hovered = state.home_corner_hovered;

        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(btn),
            radiusX: btn.height() * 0.5,
            radiusY: btn.height() * 0.5,
        };
        if hovered && active_t < 0.98 {
            let hover_a = (if is_light { 0.08 } else { 0.12 }) * (1.0 - active_t) * alpha;
            if is_light {
                self.set_raw_color(0.0, 0.0, 0.0, hover_a);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, hover_a);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
            }
        }
        if active_t > 0.005 {
            if is_light {
                self.set_raw_color(0.09, 0.10, 0.12, 0.94 * active_t * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, 0.96 * active_t * alpha);
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
            }
        }

        let fg = self.palette.foreground;
        let active_rgb = if is_light {
            [1.0, 1.0, 1.0]
        } else {
            [0.08, 0.09, 0.11]
        };
        let rgb = [
            fg[0] + (active_rgb[0] - fg[0]) * active_t,
            fg[1] + (active_rgb[1] - fg[1]) * active_t,
            fg[2] + (active_rgb[2] - fg[2]) * active_t,
        ];
        let base_inactive_a = if hovered { 0.96 } else { 0.50 };
        let icon_a = (base_inactive_a + (0.98 - base_inactive_a) * active_t) * alpha;
        let stroke = (1.35 * scale).max(1.0);
        self.draw_slide_icon(NotchSlide::Home, cx, cy, scale * 0.94, stroke, rgb, icon_a);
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
        let btn = state.spotlight_corner_btn_rect(pill, scale);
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

        if state.spotlight_tooltip_alpha > 0.004 {
            self.draw_header_two_line_tooltip(
                "Search",
                "Alt + Space",
                cx,
                btn.bottom + 4.0 * scale,
                pill,
                is_light,
                scale,
                alpha * state.spotlight_tooltip_alpha,
            );
        }
    }

    fn draw_settings_corner_button(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let btn = state.settings_corner_btn_rect(pill, scale);
        let (cx, cy) = btn.center();
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let hovered = state.settings_corner_hovered;
        if hovered {
            let rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(btn),
                radiusX: btn.height() * 0.5,
                radiusY: btn.height() * 0.5,
            };
            let tone = if is_light { 0.0 } else { 1.0 };
            self.set_raw_color(
                tone,
                tone,
                tone,
                (if is_light { 0.08 } else { 0.12 }) * alpha,
            );
            unsafe { self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush) };
        }
        self.draw_qc_gear_icon(
            cx,
            cy,
            scale * 1.12,
            self.palette.foreground,
            (if hovered { 0.96 } else { 0.50 }) * alpha,
        );
        if hovered {
            self.draw_plain_tooltip(
                "Lyco Settings",
                cx,
                btn.bottom + 2.0 * scale,
                pill,
                is_light,
                scale,
                alpha,
            );
        }
    }

    fn draw_gemini_corner_button(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let btn = state.gemini_corner_btn_rect(pill, scale);
        let (cx, cy) = btn.center();
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let hovered = state.gemini_corner_hovered;
        if hovered {
            let rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(btn),
                radiusX: btn.height() * 0.5,
                radiusY: btn.height() * 0.5,
            };
            let tone = if is_light { 0.0 } else { 1.0 };
            self.set_raw_color(
                tone,
                tone,
                tone,
                (if is_light { 0.08 } else { 0.12 }) * alpha,
            );
            unsafe { self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush) };
        }
        let sparkle_rgb = if hovered {
            [0.32, 0.60, 1.0]
        } else {
            let fg = self.palette.foreground;
            [fg[0], fg[1], fg[2]]
        };
        let sparkle_alpha = (if hovered { 0.96 } else { 0.52 }) * alpha;
        self.draw_gemini_sparkle_icon(cx, cy, 5.6 * scale, sparkle_rgb, sparkle_alpha, true);
        if state.gemini_tooltip_alpha > 0.004 {
            self.draw_header_two_line_tooltip(
                "Gemini",
                "Ctrl + Alt + Space",
                cx,
                btn.bottom + 4.0 * scale,
                pill,
                is_light,
                scale,
                alpha * state.gemini_tooltip_alpha,
            );
        }
    }

    /// Renders a compact 2-line header tooltip (`title` + smaller muted `shortcut`)
    /// anchored horizontally to `anchor_cx`, positioned below the button, with a subtle
    /// translucent backdrop so text stays legible over any slide content. Clamped cleanly
    /// inside `pill` bounds so it is never clipped by the right or bottom Notch edges.
    #[allow(clippy::too_many_arguments)]
    fn draw_header_two_line_tooltip(
        &self,
        title: &str,
        shortcut: &str,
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
        let a = safe_clamp_f32(alpha, 0.0, 1.0);
        if a <= 0.004 {
            return;
        }
        let title_u16: Vec<u16> = title.encode_utf16().collect();
        let shortcut_u16: Vec<u16> = shortcut.encode_utf16().collect();

        let title_h = 15.0 * scale;
        let shortcut_h = 13.0 * scale;
        let max_measure_w = 180.0 * scale;
        let title_px = self
            .measure_text_width_px(&title_u16, &tf.home_question, max_measure_w, title_h)
            .unwrap_or(44.0 * scale);
        let shortcut_px = self
            .measure_text_width_px(
                &shortcut_u16,
                &tf.clip_card_name,
                max_measure_w,
                shortcut_h,
            )
            .unwrap_or(84.0 * scale);

        let pad_x = 10.0 * scale;
        let pad_y = 5.5 * scale;
        let line_gap = 1.0 * scale;
        let tip_w = (title_px.max(shortcut_px) + pad_x * 2.0)
            .clamp(78.0 * scale, (pill.width() - 16.0 * scale).max(78.0 * scale));
        let tip_h = pad_y * 2.0 + title_h + line_gap + shortcut_h;

        let min_left = pill.left + 8.0 * scale;
        let max_left = (pill.right - 8.0 * scale - tip_w).max(min_left);
        let tip_left = (anchor_cx - tip_w * 0.5).clamp(min_left, max_left);
        let slide_y = (1.0 - ease_out_cubic(a)) * (-3.0 * scale);
        let min_top = pill.top + 4.0 * scale;
        let max_top = (pill.bottom - 6.0 * scale - tip_h).max(min_top);
        let tip_top = (top_y + slide_y).clamp(min_top, max_top);

        let tip_rect = D2D_RECT_F {
            left: tip_left,
            top: tip_top,
            right: tip_left + tip_w,
            bottom: tip_top + tip_h,
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: tip_rect,
            radiusX: 8.0 * scale,
            radiusY: 8.0 * scale,
        };
        if is_light {
            self.set_raw_color(0.97, 0.98, 1.0, 0.94 * a);
        } else {
            self.set_raw_color(0.09, 0.10, 0.13, 0.94 * a);
        }
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
        }
        if is_light {
            self.set_raw_color(0.0, 0.0, 0.0, 0.10 * a);
        } else {
            self.set_raw_color(1.0, 1.0, 1.0, 0.13 * a);
        }
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&rr, &self.accent_brush, (1.0 * scale).max(0.75), None);
        }

        let title_rc = D2D_RECT_F {
            left: tip_left + 4.0 * scale,
            top: tip_top + pad_y,
            right: tip_left + tip_w - 4.0 * scale,
            bottom: tip_top + pad_y + title_h,
        };
        let shortcut_rc = D2D_RECT_F {
            left: tip_left + 4.0 * scale,
            top: title_rc.bottom + line_gap,
            right: tip_left + tip_w - 4.0 * scale,
            bottom: title_rc.bottom + line_gap + shortcut_h,
        };

        // Line 1: title (standard size, medium weight, clean white / dark ink).
        if is_light {
            self.set_raw_color(0.08, 0.10, 0.14, 0.96 * a);
        } else {
            self.set_raw_color(0.98, 0.99, 1.0, 0.96 * a);
        }
        let prev_title_align = unsafe { tf.home_question.GetTextAlignment() };
        unsafe {
            let _ = tf
                .home_question
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            self.d2d_ctx.DrawText(
                &title_u16,
                &tf.home_question,
                &title_rc,
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = tf.home_question.SetTextAlignment(prev_title_align);
        }

        // Line 2: shortcut (smaller size, regular weight, softer light gray / muted ink).
        if is_light {
            self.set_raw_color(0.24, 0.28, 0.35, 0.72 * a);
        } else {
            self.set_raw_color(0.78, 0.81, 0.87, 0.72 * a);
        }
        let prev_sub_align = unsafe { tf.clip_card_name.GetTextAlignment() };
        unsafe {
            let _ = tf
                .clip_card_name
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            self.d2d_ctx.DrawText(
                &shortcut_u16,
                &tf.clip_card_name,
                &shortcut_rc,
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = tf.clip_card_name.SetTextAlignment(prev_sub_align);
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
        // When `NotchSlide::Home` is active, no tab inside the capsule is highlighted.
        let active_pill_idx = state.active_slide.pill_index();
        let eased_t = ease_out_cubic(safe_clamp_f32(state.slide_anim_progress, 0.0, 1.0));
        let prev_pill_idx = state
            .prev_slide
            .filter(|_| state.slide_anim_progress < 0.999)
            .and_then(|s| s.pill_index());

        if let Some(active_idx) = active_pill_idx {
            let active_rect = nav.icon_rects[active_idx];
            let pill_rect = if let Some(prev_idx) = prev_pill_idx {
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

        for (i, slide) in NotchSlide::PILL_SLIDES.iter().enumerate() {
            let rect = nav.icon_rects[i];
            let cx = (rect.left + rect.right) * 0.5;
            let icon_cy = (rect.top + rect.bottom) * 0.5;
            let activeness = if active_pill_idx == Some(i) {
                if prev_pill_idx.is_some() {
                    eased_t
                } else {
                    1.0
                }
            } else if active_pill_idx.is_some() && prev_pill_idx == Some(i) {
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
            NotchSlide::Home => {
                // Minimalist house glyph: pitched roof + clean rectangular base.
                line(cx - 4.8 * s, cy - 0.3 * s, cx, cy - 4.7 * s);
                line(cx, cy - 4.7 * s, cx + 4.8 * s, cy - 0.3 * s);
                line(cx - 3.5 * s, cy - 1.0 * s, cx - 3.5 * s, cy + 4.4 * s);
                line(cx - 3.5 * s, cy + 4.4 * s, cx + 3.5 * s, cy + 4.4 * s);
                line(cx + 3.5 * s, cy + 4.4 * s, cx + 3.5 * s, cy - 1.0 * s);
            }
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

    fn draw_home_slide(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        if self.text_formats.is_none() {
            return;
        }
        let t = safe_clamp_f32(state.home_subview_anim_progress, 0.0, 1.0);
        let outgoing = state
            .prev_home_subview
            .filter(|&prev| t < 0.999 && prev != state.home_subview);
        if state.home_subview == HomeSubView::Root && outgoing.is_none() {
            // Root Home shares the outer pill mask and the carousel's clip and opacity.
            self.draw_home_root_frame(state, cfg, pill, scale, 0.0, alpha);
            return;
        }

        // Keep the Wi-Fi, Bluetooth and Audio layout stable during their own transitions.
        let base_pill = state.home_target_pill_rect(self.width_px as f32, scale, false);
        let audio_pill = state.home_target_pill_rect(self.width_px as f32, scale, true);
        let target_w = base_pill.width();
        let target_h = base_pill.height();

        // Compute normalized expand/collapse progress `open_t` (`0.0` = compact, `1.0` = full Home).
        let compact_w = cfg.compact_width * scale;
        let compact_h = cfg.compact_height * scale;
        let w_t = ((pill.width() - compact_w) / (target_w - compact_w).max(1.0)).clamp(0.0, 1.0);
        let h_t = ((pill.height() - compact_h) / (target_h - compact_h).max(1.0)).clamp(0.0, 1.0);
        let open_t = state
            .home_collapse_open_fraction()
            .unwrap_or_else(|| w_t.min(h_t));
        let is_expanding = matches!(
            state.mode,
            NotchMode::MediaExpanded | NotchMode::LyricsSplit
        ) && !state.is_home_subview_collapsing();

        // Synchronized in/out curves:
        // - Opening (`in`): staged opacity starting at `t ~ 0.28`, subtle scale `0.94 -> 1.0`,
        //   and gentle downward settle `-6 DIP -> 0 DIP` anchored at top-center of Home content.
        // - Closing (`out`): fast fade-out (`opacity -> 0` by `t = 0.62`) paired with subtle
        //   scale-down (`1.0 -> 0.95`) and upward lift (`0 DIP -> -5 DIP`) so nothing gets pinched.
        let (stage_alpha, content_scale, content_dy) = if is_expanding {
            let fade_t = ((open_t - 0.28) / 0.54).clamp(0.0, 1.0);
            let motion_t = ease_out_cubic(((open_t - 0.18) / 0.82).clamp(0.0, 1.0));
            let s = 0.94 + 0.06 * motion_t;
            let dy = -6.0 * scale * (1.0 - motion_t);
            (smoothstep(fade_t), s, dy)
        } else {
            let fade_t = ((open_t - 0.62) / 0.36).clamp(0.0, 1.0);
            let motion_t = ((open_t - 0.55) / 0.45).clamp(0.0, 1.0);
            let s = 0.95 + 0.05 * motion_t;
            let dy = -5.0 * scale * (1.0 - motion_t);
            (smoothstep(fade_t), s, dy)
        };

        // Clip strictly to the live animated Notch rounded-rect geometry below the top tab bar
        // so no Home element (duck, text, tiles, sliders) can ever leak outside the curved border.
        let content_top = pill.top + super::state::TOP_STATUS_STRIP_TOTAL_DIP * scale;
        if pill.bottom <= content_top + 1.0 || pill.width() <= 2.0 {
            return;
        }
        let pill_r = (state.corner_radius.value.max(2.0) * scale)
            .min(pill.height() * 0.5)
            .min(pill.width() * 0.5);
        let live_pill_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(pill),
            radiusX: pill_r,
            radiusY: pill_r,
        };
        let mut pushed_mask_layer = false;
        let mut mask_drop_slot: Option<windows::Win32::Graphics::Direct2D::ID2D1Geometry> = None;
        if let Ok(clip_geo) = unsafe {
            self.gpu
                .d2d_factory
                .CreateRoundedRectangleGeometry(&live_pill_rr)
        } {
            let clip_geo_base: windows::Win32::Graphics::Direct2D::ID2D1Geometry = clip_geo.into();
            let layer_params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: pill.left,
                    top: content_top,
                    right: pill.right,
                    bottom: pill.bottom,
                },
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_geo_base.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            unsafe { self.d2d_ctx.PushLayer(&layer_params, None) };
            pushed_mask_layer = true;
            mask_drop_slot = std::mem::ManuallyDrop::into_inner(layer_params.geometricMask);
        } else {
            let fallback_clip = D2D_RECT_F {
                left: pill.left,
                top: content_top,
                right: pill.right,
                bottom: pill.bottom,
            };
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&fallback_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
        }

        let anchor_x = pill.center().0;
        let anchor_y = content_top + (pill.bottom - content_top) * 0.25;
        let draw_view = |view: HomeSubView, dx: f32, view_alpha: f32| {
            if view == HomeSubView::Root {
                if view_alpha > 0.005 {
                    self.draw_home_root_frame(state, cfg, pill, scale, dx, view_alpha);
                }
                return;
            }
            let view_alpha = view_alpha * stage_alpha;
            if view_alpha <= 0.005 {
                return;
            }
            let target = if view == HomeSubView::AudioOutput {
                audio_pill
            } else {
                base_pill
            };
            let use_motion = content_scale != 1.0 || content_dy != 0.0 || dx != 0.0;
            let mut previous = Matrix3x2::identity();
            if use_motion {
                let motion = Matrix3x2 {
                    m11: content_scale,
                    m22: content_scale,
                    m31: anchor_x * (1.0 - content_scale) + dx,
                    m32: anchor_y * (1.0 - content_scale) + content_dy,
                    ..Matrix3x2::identity()
                };
                unsafe {
                    self.d2d_ctx.GetTransform(&mut previous);
                    self.d2d_ctx.SetTransform(&(motion * previous));
                }
            }
            self.draw_home_subview_for(view, state, cfg, target, scale, view_alpha);
            if use_motion {
                unsafe { self.d2d_ctx.SetTransform(&previous) };
            }
        };

        if let Some(prev) = outgoing {
            let eased = ease_out_cubic(t);
            let dir = if state.home_subview_anim_dir < 0.0 {
                -1.0
            } else {
                1.0
            };
            let slide_dist = 28.0 * scale;
            let out_dx = -dir * eased * slide_dist;
            let out_fade = smoothstep(safe_clamp_f32(1.0 - t / 0.52, 0.0, 1.0));
            draw_view(prev, out_dx, alpha * out_fade);

            let in_dx = dir * (1.0 - eased) * slide_dist;
            let in_fade = smoothstep(safe_clamp_f32((t - 0.14) / 0.86, 0.0, 1.0));
            draw_view(state.home_subview, in_dx, alpha * in_fade);
        } else {
            draw_view(state.home_subview, 0.0, alpha);
        }

        if pushed_mask_layer {
            unsafe {
                self.d2d_ctx.PopLayer();
            }
            drop(mask_drop_slot);
        } else {
            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
        }
    }

    fn draw_home_root_frame(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        slide_dx: f32,
        alpha: f32,
    ) {
        let Some(frame) = state.home_root_frame(pill, scale) else {
            return;
        };
        // Fit both axes to the live body before applying the inherited carousel motion.
        let transform = Matrix3x2 {
            m11: frame.scale_x,
            m22: frame.scale_y,
            m31: frame.origin_x + slide_dx,
            m32: frame.origin_y,
            ..Matrix3x2::identity()
        };
        let mut previous = Matrix3x2::identity();
        unsafe {
            self.d2d_ctx.GetTransform(&mut previous);
            self.d2d_ctx.SetTransform(&(transform * previous));
        }
        self.draw_home_root(state, cfg, frame.layout_pill, scale, alpha);
        unsafe { self.d2d_ctx.SetTransform(&previous) };
    }

    fn draw_home_root(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        layout_pill: PillRect,
        scale: f32,
        content_alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };

        let nickname = cfg.effective_home_nickname();
        let has_nickname = !nickname.is_empty();
        let layout = HomePaneLayout::compute(layout_pill, has_nickname, scale);
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let is_id = cfg.is_indonesian();
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        let active_mode = state.active_lycoduck_mode();
        let clock_rgb = cfg.lyco_palet.solid_rgb().unwrap_or([
            0xFB as f32 / 255.0,
            0xBF as f32 / 255.0,
            0x24 as f32 / 255.0,
        ]);

        let round_rect = |r: PillRect| -> PillRect {
            PillRect {
                left: r.left.round(),
                top: r.top.round(),
                right: r.right.round(),
                bottom: r.bottom.round(),
            }
        };

        // ── Subtle Vertical Column Divider ──
        self.set_raw_color(
            self.palette.divider[0],
            self.palette.divider[1],
            self.palette.divider[2],
            (if is_light { 0.10 } else { 0.08 }) * content_alpha,
        );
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

        // ═══════════════════════════════════════════════════════════════════════
        // LEFT COLUMN: Mascot, Greeting (+ Nickname), Clock + Date, Ask AI Hint
        // ═══════════════════════════════════════════════════════════════════════
        if let Some(ref asset) = self.lycoduck_asset {
            if let Some((bmp, src_rect, fw, fh)) = asset.frame_at(
                active_mode,
                state.home_anim_started_at,
                cfg.home_animation_enabled,
            ) {
                let mascot_alpha = if cfg.home_animation_enabled {
                    content_alpha * asset.sheet_fade_alpha()
                } else {
                    content_alpha
                };
                if mascot_alpha > 0.005 {
                    let dst = fit_aspect_rect(round_rect(layout.mascot_rect), fw, fh);
                    unsafe {
                        self.d2d_ctx.DrawBitmap(
                            bmp,
                            Some(&to_d2d_rect(dst)),
                            mascot_alpha,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            src_rect.as_ref().map(|r| r as *const D2D_RECT_F),
                            None,
                        );
                    }
                }
            }
        }

        let base_greeting = if state.home_lycoduck_override.is_some() {
            active_mode.greeting_for_lang(is_id)
        } else if is_id {
            state.home_greeting_id.as_str()
        } else {
            state.home_greeting.as_str()
        };

        if !base_greeting.is_empty() {
            let greet_text = if has_nickname {
                format!("{base_greeting},")
            } else {
                base_greeting.to_owned()
            };
            let greet_w: Vec<u16> = greet_text.encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.86 * content_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &greet_w,
                    &tf.home_greeting,
                    &to_d2d_rect(round_rect(layout.greeting_rect)),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if has_nickname && layout.nickname_rect.width() > 4.0 {
                let nick_w: Vec<u16> = format!("{nickname}!").encode_utf16().collect();
                self.set_raw_color(fg[0], fg[1], fg[2], 0.98 * content_alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &nick_w,
                        &tf.home_nickname,
                        &to_d2d_rect(round_rect(layout.nickname_rect)),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        // Middle Time Info Group: Clock + compact 1-line date (`Wed, 30 Dec`) directly beneath it
        // on the exact same left-aligned axis (no forced edge-to-edge justify).
        if !state.clock_text.is_empty() {
            let clock_w: Vec<u16> = state.clock_text.encode_utf16().collect();
            let c_rect = round_rect(layout.clock_rect);
            self.set_raw_color(
                clock_rgb[0],
                clock_rgb[1],
                clock_rgb[2],
                0.98 * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &clock_w,
                    &tf.home_clock,
                    &to_d2d_rect(c_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        let weekday_str = if is_id {
            state.home_weekday_id.as_str()
        } else {
            state.header_weekday.as_str()
        };
        let day_month_str = if is_id {
            state.home_day_month_id.as_str()
        } else {
            state.home_day_month.as_str()
        };
        let short_weekday: String = weekday_str.chars().take(3).collect();
        let compact_date = if !short_weekday.is_empty() && !day_month_str.is_empty() {
            let mut parts = day_month_str.split_whitespace();
            let day_part = parts.next().unwrap_or("");
            let month_short: String = parts.next().unwrap_or("").chars().take(3).collect();
            if !day_part.is_empty() && !month_short.is_empty() {
                format!("{short_weekday}, {day_part} {month_short}")
            } else {
                format!("{short_weekday}, {day_month_str}")
            }
        } else if !day_month_str.is_empty() {
            day_month_str.to_owned()
        } else {
            weekday_str.to_owned()
        };
        if !compact_date.is_empty() {
            let date_w: Vec<u16> = compact_date.encode_utf16().collect();
            let d_rc = round_rect(layout.weekday_rect);
            self.set_raw_color(sec[0], sec[1], sec[2], 0.80 * content_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &date_w,
                    &tf.home_weekday,
                    &to_d2d_rect(d_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Bottom Left Clean Clickable 2-Line Trigger (no pill box):
        // Line 1: `Have any question?` (larger, semi-bold)
        // Line 2: `Ctrl + Alt + Space` (smaller, lighter)
        {
            let hovered = state.hovered_home_card == Some(HomeCardHit::AskQuestion);
            let q_title_str = tr(is_id, "Have any question?", "Ada pertanyaan?");
            let q_title_w: Vec<u16> = q_title_str.encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], (if hovered { 0.98 } else { 0.90 }) * content_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &q_title_w,
                    &tf.spotlight_title,
                    &to_d2d_rect(round_rect(layout.question_title_rect)),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let shortcut_w: Vec<u16> = "Ctrl + Alt + Space".encode_utf16().collect();
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if hovered { 0.80 } else { 0.50 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &shortcut_w,
                    &tf.home_card_badge,
                    &to_d2d_rect(round_rect(layout.question_shortcut_rect)),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // ═══════════════════════════════════════════════════════════════════════
        // RIGHT COLUMN: 2×2 Quick Control Grid + 2 Sliders + Settings Button
        // ═══════════════════════════════════════════════════════════════════════
        let qc = &state.qc;
        let tile_radius = 9.0 * scale;

        let fill_surface = |rect: PillRect, radius: f32, opacity: f32| {
            let surface = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(round_rect(rect)),
                radiusX: radius,
                radiusY: radius,
            };
            self.set_raw_color(fg[0], fg[1], fg[2], opacity * content_alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&surface, &self.accent_brush)
            };
        };
        let draw_tile_bg = |rect: PillRect, fill: f32, hovered: bool| {
            let inactive = if hovered { 0.11 } else { 0.06 };
            let active = if hovered { 0.24 } else { 0.19 };
            let blend = ease_out_cubic(fill.clamp(0.0, 1.0));
            fill_surface(rect, tile_radius, inactive + (active - inactive) * blend);
        };
        let draw_split_chevron = |rect: PillRect, hovered: bool| {
            if hovered {
                fill_surface(
                    PillRect {
                        left: rect.left + 1.0 * scale,
                        right: rect.right - 2.0 * scale,
                        top: rect.top + 5.0 * scale,
                        bottom: rect.bottom - 5.0 * scale,
                    },
                    7.0 * scale,
                    0.11,
                );
            }
            let (cx, cy) = rect.center();
            let opacity = if hovered { 0.98 } else { 0.70 };
            self.draw_qc_chevron(
                cx,
                cy,
                3.6 * scale,
                true,
                sec,
                opacity * content_alpha,
                scale,
            );
        };

        // 1) Wi-Fi Split Tile (strictly driven by Wi-Fi radio state, never wired Ethernet)
        {
            let wifi_on = qc.wifi_radio_on;
            let wifi_signal = if wifi_on {
                match qc.wifi_status {
                    WifiStatus::Connected { signal_quality, .. } => signal_quality,
                    _ => 0,
                }
            } else {
                0
            };
            let hov_toggle = state.hovered_home_card == Some(HomeCardHit::WifiToggle);
            let hov_chev = state.hovered_home_card == Some(HomeCardHit::WifiChevron);
            draw_tile_bg(layout.wifi_tile_rect, state.qc_wifi_fill, hov_toggle);
            draw_split_chevron(layout.wifi_chevron_rect, hov_chev);

            let icon_cx = layout.wifi_toggle_rect.left + 15.0 * scale;
            let icon_cy = layout.wifi_toggle_rect.center().1 + 1.0 * scale;
            self.draw_qc_wifi_icon(
                icon_cx,
                icon_cy,
                scale,
                wifi_on,
                wifi_signal,
                if wifi_on { fg } else { sec },
                content_alpha,
            );

            let text_left = layout.wifi_toggle_rect.left + 29.0 * scale;
            let text_right = (layout.wifi_toggle_rect.right - 4.0 * scale).max(text_left + 10.0);
            let mid_y = layout.wifi_toggle_rect.center().1;
            let title_rc = PillRect {
                left: text_left,
                top: layout.wifi_toggle_rect.top + 4.0 * scale,
                right: text_right,
                bottom: mid_y + 1.0 * scale,
            };
            let sub_rc = PillRect {
                left: text_left,
                top: mid_y - 1.0 * scale,
                right: text_right,
                bottom: layout.wifi_toggle_rect.bottom - 4.0 * scale,
            };
            let w_title: Vec<u16> = "Wi-Fi".encode_utf16().collect();
            let w_sub: Vec<u16> = qc.wifi_subtitle(is_id).encode_utf16().collect();
            self.set_raw_color(
                fg[0],
                fg[1],
                fg[2],
                (if wifi_on { 0.98 } else { 0.78 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &w_title,
                    &tf.home_question,
                    &to_d2d_rect(title_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if wifi_on { 0.84 } else { 0.56 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &w_sub,
                    &tf.home_card_badge,
                    &to_d2d_rect(sub_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 2) Bluetooth Split Tile
        {
            let bt_on = qc.bt_radio_on;
            let hov_toggle = state.hovered_home_card == Some(HomeCardHit::BluetoothToggle);
            let hov_chev = state.hovered_home_card == Some(HomeCardHit::BluetoothChevron);
            draw_tile_bg(layout.bt_tile_rect, state.qc_bt_fill, hov_toggle);
            draw_split_chevron(layout.bt_chevron_rect, hov_chev);

            let icon_cx = layout.bt_toggle_rect.left + 15.0 * scale;
            let icon_cy = layout.bt_toggle_rect.center().1;
            self.draw_qc_bt_icon(
                icon_cx,
                icon_cy,
                scale,
                if bt_on { fg } else { sec },
                (if bt_on { 0.96 } else { 0.62 }) * content_alpha,
            );

            let text_left = layout.bt_toggle_rect.left + 29.0 * scale;
            let text_right = (layout.bt_toggle_rect.right - 4.0 * scale).max(text_left + 10.0);
            let mid_y = layout.bt_toggle_rect.center().1;
            let title_rc = PillRect {
                left: text_left,
                top: layout.bt_toggle_rect.top + 4.0 * scale,
                right: text_right,
                bottom: mid_y + 1.0 * scale,
            };
            let sub_rc = PillRect {
                left: text_left,
                top: mid_y - 1.0 * scale,
                right: text_right,
                bottom: layout.bt_toggle_rect.bottom - 4.0 * scale,
            };
            let b_title: Vec<u16> = "Bluetooth".encode_utf16().collect();
            let b_sub: Vec<u16> = qc.bluetooth_subtitle(is_id).encode_utf16().collect();
            self.set_raw_color(
                fg[0],
                fg[1],
                fg[2],
                (if bt_on { 0.98 } else { 0.78 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &b_title,
                    &tf.home_question,
                    &to_d2d_rect(title_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if bt_on { 0.84 } else { 0.56 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &b_sub,
                    &tf.home_card_badge,
                    &to_d2d_rect(sub_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 3) DND Toggle Tile
        {
            let dnd_on = qc.dnd_enabled;
            let hov = state.hovered_home_card == Some(HomeCardHit::DndToggle);
            draw_tile_bg(layout.dnd_tile_rect, state.qc_dnd_fill, hov);

            let icon_cx = layout.dnd_tile_rect.left + 15.0 * scale;
            let icon_cy = layout.dnd_tile_rect.center().1;
            self.draw_qc_dnd_icon(
                icon_cx,
                icon_cy,
                scale,
                if dnd_on { fg } else { sec },
                (if dnd_on { 0.98 } else { 0.65 }) * content_alpha,
            );

            let text_left = layout.dnd_tile_rect.left + 29.0 * scale;
            let text_right = (layout.dnd_tile_rect.right - 8.0 * scale).max(text_left + 10.0);
            let mid_y = layout.dnd_tile_rect.center().1;
            let title_rc = PillRect {
                left: text_left,
                top: layout.dnd_tile_rect.top + 4.0 * scale,
                right: text_right,
                bottom: mid_y + 1.0 * scale,
            };
            let sub_rc = PillRect {
                left: text_left,
                top: mid_y - 1.0 * scale,
                right: text_right,
                bottom: layout.dnd_tile_rect.bottom - 4.0 * scale,
            };
            let d_title: Vec<u16> = tr(is_id, "Do Not Disturb", "Jangan Ganggu")
                .encode_utf16()
                .collect();
            let d_sub: Vec<u16> = if dnd_on {
                tr(is_id, "On", "Aktif")
            } else {
                tr(is_id, "Off", "Mati")
            }
            .encode_utf16()
            .collect();
            self.set_raw_color(
                fg[0],
                fg[1],
                fg[2],
                (if dnd_on { 0.98 } else { 0.78 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &d_title,
                    &tf.home_question,
                    &to_d2d_rect(title_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if dnd_on { 0.86 } else { 0.56 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &d_sub,
                    &tf.home_card_badge,
                    &to_d2d_rect(sub_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 4) Battery / Performance Tile
        {
            let hov = state.hovered_home_card == Some(HomeCardHit::PowerModeCycle);
            let mode = qc.power_mode;
            let is_highlighted =
                mode != PowerPerformanceMode::Balanced || state.battery.is_charging;
            draw_tile_bg(layout.power_tile_rect, state.qc_power_fill, hov);

            let icon_cx = layout.power_tile_rect.left + 15.0 * scale;
            let icon_cy = layout.power_tile_rect.center().1;
            self.draw_qc_power_icon(
                icon_cx,
                icon_cy,
                scale,
                state.battery,
                if is_highlighted { fg } else { sec },
                (if is_highlighted { 0.96 } else { 0.78 }) * content_alpha,
            );

            let text_left = layout.power_tile_rect.left + 30.0 * scale;
            let text_right = (layout.power_tile_rect.right - 8.0 * scale).max(text_left + 10.0);
            let mid_y = layout.power_tile_rect.center().1;
            let title_rc = PillRect {
                left: text_left,
                top: layout.power_tile_rect.top + 4.0 * scale,
                right: text_right,
                bottom: mid_y + 1.0 * scale,
            };
            let sub_rc = PillRect {
                left: text_left,
                top: mid_y - 1.0 * scale,
                right: text_right,
                bottom: layout.power_tile_rect.bottom - 4.0 * scale,
            };
            let p_title_str = if state.battery.present {
                if state.battery.is_charging {
                    format!("{}% \u{26A1}\u{FE0E}", state.battery.percent)
                } else {
                    format!("{}%", state.battery.percent)
                }
            } else {
                tr(is_id, "Power", "Daya").to_owned()
            };
            let p_title: Vec<u16> = p_title_str.encode_utf16().collect();
            let p_sub: Vec<u16> = mode.label(is_id).encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * content_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &p_title,
                    &tf.home_question,
                    &to_d2d_rect(title_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.set_raw_color(sec[0], sec[1], sec[2], 0.78 * content_alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &p_sub,
                    &tf.home_card_badge,
                    &to_d2d_rect(sub_rc),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 5) Brightness Slider
        {
            let br_pct = qc.brightness_percent.min(100);
            let br_hov = state.hovered_home_card == Some(HomeCardHit::BrightnessSlider)
                || state.home_dragging_slider == Some(HomeSliderKind::Brightness);
            let (icx, icy) = layout.brightness_icon_rect.center();
            self.draw_qc_sun_icon(
                icx,
                icy,
                scale,
                fg,
                (if br_hov { 0.96 } else { 0.74 }) * content_alpha,
            );
            self.draw_qc_slider_track(
                layout.brightness_track_rect,
                br_pct as f32 / 100.0,
                br_hov,
                sec,
                is_light,
                3.8 * scale,
                content_alpha,
            );
            let pct_w: Vec<u16> = format!("{br_pct}%").encode_utf16().collect();
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if br_hov { 0.96 } else { 0.76 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &pct_w,
                    &tf.seek_time_right,
                    &to_d2d_rect(layout.brightness_pct_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 6) Volume Slider
        {
            let vol_pct = if qc.volume_muted {
                0
            } else {
                qc.volume_percent.min(100)
            };
            let vol_hov = state.hovered_home_card == Some(HomeCardHit::VolumeSlider)
                || state.home_dragging_slider == Some(HomeSliderKind::Volume);
            let mute_hov = state.hovered_home_card == Some(HomeCardHit::VolumeMuteToggle);
            let (icx, icy) = layout.volume_mute_rect.center();
            self.draw_qc_volume_icon(
                icx,
                icy,
                scale,
                qc.volume_muted || vol_pct == 0,
                vol_pct,
                if qc.volume_muted { sec } else { fg },
                (if mute_hov || vol_hov { 0.98 } else { 0.76 }) * content_alpha,
            );
            self.draw_qc_slider_track(
                layout.volume_track_rect,
                vol_pct as f32 / 100.0,
                vol_hov,
                sec,
                is_light,
                3.8 * scale,
                content_alpha,
            );
            let pct_str = if qc.volume_muted {
                "Mute".to_owned()
            } else {
                format!("{vol_pct}%")
            };
            let pct_w: Vec<u16> = pct_str.encode_utf16().collect();
            self.set_raw_color(
                sec[0],
                sec[1],
                sec[2],
                (if vol_hov { 0.96 } else { 0.76 }) * content_alpha,
            );
            unsafe {
                self.d2d_ctx.DrawText(
                    &pct_w,
                    &tf.seek_time_right,
                    &to_d2d_rect(layout.volume_pct_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Quick Audio Output switcher chevron `>` at right end of Volume row
            let vc_hov = state.hovered_home_card == Some(HomeCardHit::VolumeChevron);
            if vc_hov {
                fill_surface(
                    layout.volume_chevron_rect,
                    layout.volume_chevron_rect.height() * 0.5,
                    0.11,
                );
            }
            let (vcx, vcy) = layout.volume_chevron_rect.center();
            self.draw_qc_chevron(
                vcx,
                vcy,
                3.4 * scale,
                true,
                if vc_hov { fg } else { sec },
                (if vc_hov { 0.98 } else { 0.74 }) * content_alpha,
                scale,
            );
        }

        // A compact footer action aligned with the right edge of the controls.
        let settings = layout.settings_rect;
        let hovered = state.hovered_home_card == Some(HomeCardHit::Settings);
        if hovered {
            fill_surface(settings, settings.height() * 0.5, 0.10);
        }
        let label: Vec<u16> = tr(is_id, "Windows Settings", "Pengaturan Windows")
            .encode_utf16()
            .collect();
        let chevron_x = settings.right - 8.0 * scale;
        let text_right = chevron_x - 8.0 * scale;
        let text_min_left = settings.left + 23.0 * scale;
        let text_max_width = (text_right - text_min_left).max(1.0);
        let text_width = self
            .measure_text_width_px(&label, &tf.home_question, text_max_width, settings.height())
            .unwrap_or(text_max_width)
            .min(text_max_width);
        let text_left = text_right - text_width;
        let y = settings.center().1;
        let color = if hovered { fg } else { sec };
        let opacity = (if hovered { 0.98 } else { 0.85 }) * content_alpha;
        self.draw_qc_gear_icon(text_left - 10.0 * scale, y, scale * 0.9, color, opacity);
        self.draw_qc_chevron(chevron_x, y, 2.7 * scale, true, color, opacity, scale);
        self.set_raw_color(color[0], color[1], color[2], opacity);
        let label_rect = PillRect {
            left: text_left,
            right: text_right,
            ..settings
        };
        unsafe {
            self.d2d_ctx.DrawText(
                &label,
                &tf.home_question,
                &to_d2d_rect(label_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Reusable Full-Home-Swap sub-view renderer for Wi-Fi, Bluetooth, and Audio Output.
    /// Occupies the entire area below the Notch tab bar while preserving the exact Home dimensions.
    fn draw_home_subview_for(
        &self,
        subview: HomeSubView,
        state: &NotchState,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = HomeSubViewLayout::compute(pill, scale);
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let is_id = cfg.is_indonesian();
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        let accent_rgb = cfg.lyco_palet.solid_rgb().unwrap_or([
            0x38 as f32 / 255.0,
            0xBD as f32 / 255.0,
            0xF8 as f32 / 255.0,
        ]);
        let is_wifi = subview == HomeSubView::Wifi;
        let is_audio = subview == HomeSubView::AudioOutput;
        let radio_on = match subview {
            HomeSubView::Wifi => state.qc.wifi_radio_on,
            HomeSubView::Bluetooth => state.qc.bt_radio_on,
            HomeSubView::AudioOutput => !state.qc.volume_muted,
            HomeSubView::Root => true,
        };

        // ── 1. Header (1 Row): Back `‹` + Title (Left), Refresh + On/Off Switch (Right) ──
        {
            let back_hov = state.hovered_home_card == Some(HomeCardHit::SubViewBack);
            if back_hov {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(layout.back_rect),
                    radiusX: 7.0 * scale,
                    radiusY: 7.0 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.12 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }
            let (bcx, bcy) = layout.back_rect.center();
            self.draw_qc_chevron(
                bcx,
                bcy,
                4.2 * scale,
                false,
                fg,
                (if back_hov { 0.98 } else { 0.80 }) * alpha,
                scale,
            );

            let title_str = match subview {
                HomeSubView::Wifi => "Wi-Fi",
                HomeSubView::Bluetooth => "Bluetooth",
                HomeSubView::AudioOutput => "Audio",
                HomeSubView::Root => "",
            };
            let title_w: Vec<u16> = title_str.encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.98 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &title_w,
                    &tf.spotlight_title,
                    &to_d2d_rect(layout.title_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if is_audio {
                let button = layout.mixer_toggle_rect;
                let hover = state.hovered_home_card == Some(HomeCardHit::AudioMixerToggle);
                let color = if state.home_mixer_open {
                    accent_rgb
                } else {
                    fg
                };
                if hover || state.home_mixer_open {
                    let r = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(button),
                        radiusX: 6.0 * scale,
                        radiusY: 6.0 * scale,
                    };
                    self.set_raw_color(color[0], color[1], color[2], 0.16 * alpha);
                    unsafe { self.d2d_ctx.FillRoundedRectangle(&r, &self.accent_brush) };
                }
                self.set_raw_color(
                    color[0],
                    color[1],
                    color[2],
                    (if hover { 1.0 } else { 0.83 }) * alpha,
                );
                let (cx, cy) = button.center();
                for (dx, dy) in [(-4.0, 1.5), (0.0, -2.0), (4.0, 0.5)] {
                    let x = cx + dx * scale;
                    let y = cy + dy * scale;
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x,
                                y: cy - 5.0 * scale,
                            },
                            Vector2 {
                                x,
                                y: cy + 5.0 * scale,
                            },
                            &self.accent_brush,
                            scale,
                            self.round_stroke_style.as_ref(),
                        );
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: x - 1.5 * scale,
                                y,
                            },
                            Vector2 {
                                x: x + 1.5 * scale,
                                y,
                            },
                            &self.accent_brush,
                            1.5 * scale,
                            self.round_stroke_style.as_ref(),
                        );
                    }
                }
            }

            // Subtle refresh icon button
            let ref_hov = state.hovered_home_card == Some(HomeCardHit::SubViewRefresh);
            if ref_hov {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(layout.refresh_rect),
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                self.set_raw_color(fg[0], fg[1], fg[2], 0.11 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }
            let (rcx, rcy) = layout.refresh_rect.center();
            self.draw_qc_refresh_icon(
                rcx,
                rcy,
                scale,
                if state.qc.wifi_scanning && is_wifi {
                    accent_rgb
                } else {
                    sec
                },
                (if ref_hov || (state.qc.wifi_scanning && is_wifi) {
                    0.95
                } else {
                    0.65
                }) * alpha,
            );

            // On/Off Toggle Switch
            let tog_hov = state.hovered_home_card == Some(HomeCardHit::SubViewToggle);
            let tr = layout.toggle_rect;
            let track_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(tr),
                radiusX: tr.height() * 0.5,
                radiusY: tr.height() * 0.5,
            };
            if radio_on {
                self.set_raw_color(
                    accent_rgb[0],
                    accent_rgb[1],
                    accent_rgb[2],
                    (if tog_hov { 0.96 } else { 0.84 }) * alpha,
                );
            } else {
                self.set_raw_color(
                    fg[0],
                    fg[1],
                    fg[2],
                    (if tog_hov { 0.24 } else { 0.16 }) * alpha,
                );
            }
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&track_rr, &self.accent_brush);
            }
            let knob_r = tr.height() * 0.5 - 2.5 * scale;
            let knob_cx = if radio_on {
                tr.right - knob_r - 2.5 * scale
            } else {
                tr.left + knob_r + 2.5 * scale
            };
            let knob_cy = tr.center().1;
            self.set_raw_color(1.0, 1.0, 1.0, 0.98 * alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: knob_cx,
                            y: knob_cy,
                        },
                        radiusX: knob_r,
                        radiusY: knob_r,
                    },
                    &self.accent_brush,
                );
            }

            // Header divider
            self.set_raw_color(
                self.palette.divider[0],
                self.palette.divider[1],
                self.palette.divider[2],
                (if is_light { 0.10 } else { 0.08 }) * alpha,
            );
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: layout.body_rect.left,
                        y: layout.header_divider_y,
                    },
                    Vector2 {
                        x: layout.body_rect.right,
                        y: layout.header_divider_y,
                    },
                    &self.accent_brush,
                    (1.0 * scale).max(1.0),
                    None,
                );
            }
        }

        // ── 2. Scrollable Body (Clipped) ──
        let (rows, max_scroll) = layout.compute_rows_for(state, subview);

        unsafe {
            self.d2d_ctx.PushAxisAlignedClip(
                &to_d2d_rect(layout.body_rect),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        if !radio_on && !is_audio {
            let msg = if is_wifi {
                tr(is_id, "Wi-Fi is turned off", "Wi-Fi dimatikan")
            } else {
                tr(is_id, "Bluetooth is turned off", "Bluetooth dimatikan")
            };
            let msg_w: Vec<u16> = msg.encode_utf16().collect();
            self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &msg_w,
                    &tf.lyric_status,
                    &to_d2d_rect(layout.body_rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else if is_wifi {
            if state.qc.wifi_networks.is_empty() {
                let msg = if state.qc.wifi_scanning {
                    tr(is_id, "Scanning Wi-Fi networks...", "Memindai jaringan Wi-Fi...")
                } else {
                    tr(is_id, "No Wi-Fi networks found", "Tidak ada jaringan Wi-Fi")
                };
                let msg_w: Vec<u16> = msg.encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &msg_w,
                        &tf.lyric_status,
                        &to_d2d_rect(layout.body_rect),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                for idx in state.home_row_paint_order(subview, rows.len()) {
                    let (net, r) = (&state.qc.wifi_networks[idx], &rows[idx]);
                    if r.row_rect.bottom < layout.body_rect.top
                        || r.row_rect.top > layout.body_rect.bottom
                    {
                        continue;
                    }
                    let expanded = r.password_input_rect.is_some();
                    let row_hov = matches!(
                        state.hovered_home_card,
                        Some(HomeCardHit::WifiRow(i)) if i == idx
                    );
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(r.row_rect),
                        radiusX: 8.0 * scale,
                        radiusY: 8.0 * scale,
                    };
                    if net.connected {
                        self.set_raw_color(
                            accent_rgb[0],
                            accent_rgb[1],
                            accent_rgb[2],
                            (if row_hov { 0.22 } else { 0.16 }) * alpha,
                        );
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                        }
                    } else if expanded || row_hov {
                        self.set_raw_color(
                            fg[0],
                            fg[1],
                            fg[2],
                            (if expanded { 0.095 } else { 0.075 }) * alpha,
                        );
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                        }
                    }

                    // Wi-Fi signal icon (+ tiny lock badge when secured)
                    let icx = r.main_rect.left + 16.0 * scale;
                    let icy = r.main_rect.center().1 + 1.0 * scale;
                    self.draw_qc_wifi_icon(
                        icx,
                        icy,
                        scale,
                        true,
                        net.signal_quality,
                        if net.connected { accent_rgb } else { fg },
                        (if net.connected { 0.98 } else { 0.80 }) * alpha,
                    );
                    if net.secured {
                        self.draw_qc_lock_icon(
                            icx + 7.5 * scale,
                            icy + 3.5 * scale,
                            scale * 0.85,
                            sec,
                            0.78 * alpha,
                        );
                    }

                    let text_left = r.main_rect.left + 34.0 * scale;
                    let text_right = r
                        .action_rect
                        .map(|a| a.left - 6.0 * scale)
                        .or_else(|| r.info_rect.map(|ir| ir.left - 6.0 * scale))
                        .unwrap_or(r.main_rect.right - 10.0 * scale)
                        .max(text_left + 20.0 * scale);
                    let mid_y = r.main_rect.center().1;
                    let name_rc = PillRect {
                        left: text_left,
                        top: r.main_rect.top + 3.0 * scale,
                        right: text_right,
                        bottom: mid_y + 1.0 * scale,
                    };
                    let sub_rc = PillRect {
                        left: text_left,
                        top: mid_y - 1.0 * scale,
                        right: text_right,
                        bottom: r.main_rect.bottom - 3.0 * scale,
                    };

                    let ssid_w: Vec<u16> = net.ssid.encode_utf16().collect();
                    self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &ssid_w,
                            &tf.home_question,
                            &to_d2d_rect(name_rc),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    let is_connecting = state
                        .qc
                        .wifi_connecting_ssid
                        .as_deref()
                        .is_some_and(|s| s == net.ssid);
                    let err_msg = state
                        .qc
                        .wifi_error
                        .as_ref()
                        .and_then(|(s, m)| (s == &net.ssid).then_some(m.as_str()));
                    let (sub_str, sub_col) = if let Some(err) = err_msg {
                        (err.to_owned(), COLOR_CRITICAL_RED_RGB)
                    } else if is_connecting {
                        (tr(is_id, "Connecting...", "Menghubungkan...").to_owned(), accent_rgb)
                    } else if net.connected {
                        (tr(is_id, "Connected", "Terhubung").to_owned(), accent_rgb)
                    } else if net.secured {
                        if net.has_profile {
                            (tr(is_id, "Saved • Secured", "Tersimpan • Aman").to_owned(), sec)
                        } else {
                            (tr(is_id, "Secured", "Terproteksi").to_owned(), sec)
                        }
                    } else {
                        (tr(is_id, "Open", "Terbuka").to_owned(), sec)
                    };
                    let sub_w: Vec<u16> = sub_str.encode_utf16().collect();
                    self.set_raw_color(sub_col[0], sub_col[1], sub_col[2], 0.86 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &sub_w,
                            &tf.home_card_badge,
                            &to_d2d_rect(sub_rc),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    // Connected row `Disconnect` button
                    if let Some(act_rc) = r.action_rect {
                        let disc_hov = matches!(
                            state.hovered_home_card,
                            Some(HomeCardHit::WifiDisconnect(i)) if i == idx
                        );
                        let act_rr = D2D1_ROUNDED_RECT {
                            rect: to_d2d_rect(act_rc),
                            radiusX: 6.0 * scale,
                            radiusY: 6.0 * scale,
                        };
                        self.set_raw_color(
                            fg[0],
                            fg[1],
                            fg[2],
                            (if disc_hov { 0.22 } else { 0.12 }) * alpha,
                        );
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&act_rr, &self.accent_brush);
                        }
                        let disc_w: Vec<u16> = tr(is_id, "Disconnect", "Putuskan")
                            .encode_utf16()
                            .collect();
                        self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &disc_w,
                                &tf.spotlight_badge,
                                &to_d2d_rect(act_rc),
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }

                    // Info `(i)` button on right side of every Wi-Fi row
                    if let Some(info_rc) = r.info_rect {
                        let info_hov = matches!(
                            state.hovered_home_card,
                            Some(HomeCardHit::WifiInfo(i)) if i == idx
                        );
                        let menu_open_here = state
                            .wifi_context_menu
                            .as_ref()
                            .is_some_and(|m| m.ssid == net.ssid);
                        if info_hov || menu_open_here {
                            let ir = D2D1_ROUNDED_RECT {
                                rect: to_d2d_rect(info_rc),
                                radiusX: info_rc.height() * 0.5,
                                radiusY: info_rc.height() * 0.5,
                            };
                            self.set_raw_color(fg[0], fg[1], fg[2], 0.14 * alpha);
                            unsafe {
                                self.d2d_ctx.FillRoundedRectangle(&ir, &self.accent_brush);
                            }
                        }
                        let (ix, iy) = info_rc.center();
                        self.draw_qc_info_icon(
                            ix,
                            iy,
                            scale,
                            if info_hov || menu_open_here { accent_rgb } else { sec },
                            (if info_hov || menu_open_here { 0.98 } else { 0.64 }) * alpha,
                        );
                    }

                    // Inline Password Input + Eye Toggle + Connect Button (when expanded)
                    if let (Some(inp_rc), Some(rev_rc), Some(conn_rc)) = (
                        r.password_input_rect,
                        r.password_reveal_rect,
                        r.password_connect_rect,
                    ) {
                        let inp_rr = D2D1_ROUNDED_RECT {
                            rect: to_d2d_rect(inp_rc),
                            radiusX: 6.0 * scale,
                            radiusY: 6.0 * scale,
                        };
                        self.set_raw_color(
                            if is_light { 1.0 } else { 0.0 },
                            if is_light { 1.0 } else { 0.0 },
                            if is_light { 1.0 } else { 0.0 },
                            (if is_light { 0.65 } else { 0.34 }) * alpha,
                        );
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&inp_rr, &self.accent_brush);
                        }
                        if state.wifi_password_focused {
                            self.set_raw_color(
                                accent_rgb[0],
                                accent_rgb[1],
                                accent_rgb[2],
                                0.85 * alpha,
                            );
                        } else {
                            self.set_raw_color(
                                self.palette.divider[0],
                                self.palette.divider[1],
                                self.palette.divider[2],
                                0.18 * alpha,
                            );
                        }
                        unsafe {
                            self.d2d_ctx.DrawRoundedRectangle(
                                &inp_rr,
                                &self.accent_brush,
                                (1.2 * scale).max(1.0),
                                None,
                            );
                        }

                        // Masked / plaintext password text + blinking caret
                        let txt_rc = PillRect {
                            left: inp_rc.left + 8.0 * scale,
                            top: inp_rc.top,
                            right: (rev_rc.left - 4.0 * scale).max(inp_rc.left + 16.0 * scale),
                            bottom: inp_rc.bottom,
                        };
                        let display_text = if state.wifi_password_input.is_empty() {
                            None
                        } else if state.wifi_password_revealed {
                            Some(state.wifi_password_input.clone())
                        } else {
                            Some(
                                "\u{2022}"
                                    .repeat(state.wifi_password_input.chars().count()),
                            )
                        };
                        if let Some(ref shown) = display_text {
                            let shown_w: Vec<u16> = shown.encode_utf16().collect();
                            self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &shown_w,
                                    &tf.home_question,
                                    &to_d2d_rect(txt_rc),
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if state.wifi_password_focused && state.wifi_password_caret_visible {
                                let text_w = self
                                    .measure_text_width_px(
                                        &shown_w,
                                        &tf.home_question,
                                        txt_rc.width(),
                                        txt_rc.height(),
                                    )
                                    .unwrap_or(0.0);
                                let cx = (txt_rc.left + text_w + 1.5 * scale)
                                    .min(txt_rc.right - 1.0 * scale);
                                self.set_raw_color(accent_rgb[0], accent_rgb[1], accent_rgb[2], 0.95 * alpha);
                                unsafe {
                                    self.d2d_ctx.DrawLine(
                                        Vector2 {
                                            x: cx,
                                            y: inp_rc.top + 6.0 * scale,
                                        },
                                        Vector2 {
                                            x: cx,
                                            y: inp_rc.bottom - 6.0 * scale,
                                        },
                                        &self.accent_brush,
                                        (1.4 * scale).max(1.0),
                                        None,
                                    );
                                }
                            }
                        } else {
                            let ph_w: Vec<u16> =
                                tr(is_id, "Enter password...", "Masukkan kata sandi...")
                                    .encode_utf16()
                                    .collect();
                            self.set_raw_color(sec[0], sec[1], sec[2], 0.56 * alpha);
                            unsafe {
                                self.d2d_ctx.DrawText(
                                    &ph_w,
                                    &tf.home_card_badge,
                                    &to_d2d_rect(txt_rc),
                                    &self.accent_brush,
                                    text_opts,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if state.wifi_password_focused && state.wifi_password_caret_visible {
                                let cx = txt_rc.left + 1.0 * scale;
                                self.set_raw_color(accent_rgb[0], accent_rgb[1], accent_rgb[2], 0.95 * alpha);
                                unsafe {
                                    self.d2d_ctx.DrawLine(
                                        Vector2 {
                                            x: cx,
                                            y: inp_rc.top + 6.0 * scale,
                                        },
                                        Vector2 {
                                            x: cx,
                                            y: inp_rc.bottom - 6.0 * scale,
                                        },
                                        &self.accent_brush,
                                        (1.4 * scale).max(1.0),
                                        None,
                                    );
                                }
                            }
                        }

                        // Reveal eye icon
                        let rev_hov =
                            state.hovered_home_card == Some(HomeCardHit::WifiPasswordReveal);
                        let (ecx, ecy) = rev_rc.center();
                        self.draw_qc_eye_icon(
                            ecx,
                            ecy,
                            scale,
                            state.wifi_password_revealed,
                            if rev_hov { fg } else { sec },
                            (if rev_hov { 0.95 } else { 0.68 }) * alpha,
                        );

                        // Connect button
                        let conn_hov =
                            state.hovered_home_card == Some(HomeCardHit::WifiPasswordConnect);
                        let can_connect = !state.wifi_password_input.is_empty();
                        let conn_rr = D2D1_ROUNDED_RECT {
                            rect: to_d2d_rect(conn_rc),
                            radiusX: 6.0 * scale,
                            radiusY: 6.0 * scale,
                        };
                        if can_connect {
                            self.set_raw_color(
                                accent_rgb[0],
                                accent_rgb[1],
                                accent_rgb[2],
                                (if conn_hov { 0.98 } else { 0.84 }) * alpha,
                            );
                        } else {
                            self.set_raw_color(fg[0], fg[1], fg[2], 0.12 * alpha);
                        }
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&conn_rr, &self.accent_brush);
                        }
                        let conn_w: Vec<u16> = tr(is_id, "Connect", "Sambung")
                            .encode_utf16()
                            .collect();
                        if can_connect {
                            self.set_raw_color(0.06, 0.08, 0.10, 0.96 * alpha);
                        } else {
                            self.set_raw_color(sec[0], sec[1], sec[2], 0.56 * alpha);
                        }
                        unsafe {
                            self.d2d_ctx.DrawText(
                                &conn_w,
                                &tf.spotlight_badge,
                                &to_d2d_rect(conn_rc),
                                &self.accent_brush,
                                text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                }
            }
        } else if subview == HomeSubView::Bluetooth {
            // Bluetooth paired devices list
            if state.qc.bt_devices.is_empty() {
                let msg = tr(
                    is_id,
                    "No paired Bluetooth devices",
                    "Belum ada perangkat Bluetooth terpasang",
                );
                let msg_w: Vec<u16> = msg.encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.72 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &msg_w,
                        &tf.lyric_status,
                        &to_d2d_rect(layout.body_rect),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                let bt_tint = [0x3B as f32 / 255.0, 0x82 as f32 / 255.0, 0xF6 as f32 / 255.0];
                for idx in state.home_row_paint_order(subview, rows.len()) {
                    let (dev, r) = (&state.qc.bt_devices[idx], &rows[idx]);
                    if r.row_rect.bottom < layout.body_rect.top
                        || r.row_rect.top > layout.body_rect.bottom
                    {
                        continue;
                    }
                    let row_hov = matches!(
                        state.hovered_home_card,
                        Some(HomeCardHit::BluetoothRow(i)) if i == idx
                    );
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(r.row_rect),
                        radiusX: 8.0 * scale,
                        radiusY: 8.0 * scale,
                    };
                    if dev.connected {
                        self.set_raw_color(
                            bt_tint[0],
                            bt_tint[1],
                            bt_tint[2],
                            (if row_hov { 0.24 } else { 0.16 }) * alpha,
                        );
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                        }
                    } else if row_hov {
                        self.set_raw_color(fg[0], fg[1], fg[2], 0.08 * alpha);
                        unsafe {
                            self.d2d_ctx.FillRoundedRectangle(&row_rr, &self.accent_brush);
                        }
                    }

                    let icx = r.main_rect.left + 16.0 * scale;
                    let icy = r.main_rect.center().1;
                    self.draw_qc_bt_icon(
                        icx,
                        icy,
                        scale,
                        if dev.connected { bt_tint } else { sec },
                        (if dev.connected { 0.98 } else { 0.72 }) * alpha,
                    );

                    let badge_w = 72.0 * scale;
                    let text_left = r.main_rect.left + 32.0 * scale;
                    let text_right = (r.main_rect.right - badge_w - 10.0 * scale).max(text_left + 20.0 * scale);
                    let mid_y = r.main_rect.center().1;
                    let name_rc = PillRect {
                        left: text_left,
                        top: r.main_rect.top + 3.0 * scale,
                        right: text_right,
                        bottom: mid_y + 1.0 * scale,
                    };
                    let sub_rc = PillRect {
                        left: text_left,
                        top: mid_y - 1.0 * scale,
                        right: text_right,
                        bottom: r.main_rect.bottom - 3.0 * scale,
                    };
                    let name_w: Vec<u16> = dev.name.encode_utf16().collect();
                    self.set_raw_color(fg[0], fg[1], fg[2], 0.96 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &name_w,
                            &tf.home_question,
                            &to_d2d_rect(name_rc),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    let is_busy = state.qc.bt_busy_addr == Some(dev.address);
                    let (sub_str, sub_col) = if is_busy {
                        (tr(is_id, "Updating...", "Memproses...").to_owned(), bt_tint)
                    } else if dev.connected {
                        (tr(is_id, "Connected", "Terhubung").to_owned(), bt_tint)
                    } else {
                        (tr(is_id, "Paired", "Terpasang").to_owned(), sec)
                    };
                    let sub_w: Vec<u16> = sub_str.encode_utf16().collect();
                    self.set_raw_color(sub_col[0], sub_col[1], sub_col[2], 0.84 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &sub_w,
                            &tf.home_card_badge,
                            &to_d2d_rect(sub_rc),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    // Right action pill (`Disconnect` / `Connect`)
                    let act_h = 22.0 * scale;
                    let act_rc = PillRect {
                        left: r.main_rect.right - 8.0 * scale - badge_w,
                        top: mid_y - act_h * 0.5,
                        right: r.main_rect.right - 8.0 * scale,
                        bottom: mid_y + act_h * 0.5,
                    };
                    let act_rr = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(act_rc),
                        radiusX: 6.0 * scale,
                        radiusY: 6.0 * scale,
                    };
                    self.set_raw_color(
                        fg[0],
                        fg[1],
                        fg[2],
                        (if row_hov { 0.16 } else { 0.09 }) * alpha,
                    );
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&act_rr, &self.accent_brush);
                    }
                    let act_label = if dev.connected {
                        tr(is_id, "Disconnect", "Putuskan")
                    } else {
                        tr(is_id, "Connect", "Sambung")
                    };
                    let act_w: Vec<u16> = act_label.encode_utf16().collect();
                    self.set_raw_color(fg[0], fg[1], fg[2], 0.90 * alpha);
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &act_w,
                            &tf.spotlight_badge,
                            &to_d2d_rect(act_rc),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        } else if is_audio {
            let (outputs, mixer) = layout.audio_columns(state);
            for (body, is_mixer) in [(Some(outputs), false), (mixer, true)] {
                let Some(body) = body else { continue };
                unsafe {
                    self.d2d_ctx
                        .PushAxisAlignedClip(&to_d2d_rect(body), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let (audio_rows, max_scroll) = layout.audio_rows(state, is_mixer);
                let scroll = if is_mixer {
                    state.home_mixer_scroll_px
                } else {
                    state.home_subview_scroll_px
                };
                let pane_alpha = if is_mixer {
                    alpha * state.home_mixer_progress()
                } else {
                    alpha
                };
                let (heading, items) = audio_rows.split_at(1);
                self.draw_home_audio_row(state, cfg, heading[0], scale, pane_alpha, accent_rgb);
                let view = if is_mixer { HomeSubView::Root } else { subview };
                for idx in state.home_row_paint_order(view, items.len()) {
                    let row = items[idx];
                    if row.rect.bottom > body.top && row.rect.top < body.bottom {
                        self.draw_home_audio_row(state, cfg, row, scale, pane_alpha, accent_rgb);
                    }
                }
                self.draw_home_list_scrollbar(body, max_scroll, scroll, scale, pane_alpha);
                unsafe { self.d2d_ctx.PopAxisAlignedClip() };
            }
            if let Some(mixer) = mixer {
                let x = (outputs.right + mixer.left) * 0.5;
                self.set_raw_color(
                    fg[0],
                    fg[1],
                    fg[2],
                    0.12 * alpha * state.home_mixer_progress(),
                );
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 { x, y: outputs.top },
                        Vector2 {
                            x,
                            y: outputs.bottom,
                        },
                        &self.accent_brush,
                        scale,
                        None,
                    );
                }
            }
        }

        if !is_audio {
            self.draw_home_list_scrollbar(
                layout.body_rect,
                max_scroll,
                state.home_subview_scroll_px,
                scale,
                alpha,
            );
        }

        unsafe {
            self.d2d_ctx.PopAxisAlignedClip();
        }

        // Floating Wi-Fi Info / Context Menu popover (`Forget` & `Properties`)
        if is_wifi && subview == state.home_subview {
            if let Some(ref menu) = state.wifi_context_menu {
                let m = layout.wifi_context_menu_rects(menu);
                let menu_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(m.menu_rect),
                    radiusX: 9.0 * scale,
                    radiusY: 9.0 * scale,
                };
                if is_light {
                    self.set_raw_color(0.98, 0.98, 0.99, 0.98 * alpha);
                } else {
                    self.set_raw_color(0.11, 0.12, 0.15, 0.98 * alpha);
                }
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&menu_rr, &self.accent_brush);
                }
                self.set_raw_color(
                    self.palette.divider[0],
                    self.palette.divider[1],
                    self.palette.divider[2],
                    (if is_light { 0.16 } else { 0.18 }) * alpha,
                );
                unsafe {
                    self.d2d_ctx.DrawRoundedRectangle(
                        &menu_rr,
                        &self.accent_brush,
                        (1.0 * scale).max(1.0),
                        None,
                    );
                }

                let ssid_w: Vec<u16> = menu.ssid.encode_utf16().collect();
                self.set_raw_color(fg[0], fg[1], fg[2], 0.98 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &ssid_w,
                        &tf.home_question,
                        &to_d2d_rect(m.header_rect),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let sec_label = if !menu.secured {
                    "Open"
                } else if menu.is_wpa3 {
                    "WPA3"
                } else {
                    "WPA2"
                };
                let det_str = format!("{}% \u{2022} {sec_label}", menu.signal_quality);
                let det_w: Vec<u16> = det_str.encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.78 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &det_w,
                        &tf.home_card_badge,
                        &to_d2d_rect(m.detail_rect),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                if let Some(forget_rc) = m.forget_rect {
                    let f_hov = state.hovered_home_card == Some(HomeCardHit::WifiContextForget);
                    let f_rr = D2D1_ROUNDED_RECT {
                        rect: to_d2d_rect(forget_rc),
                        radiusX: 6.0 * scale,
                        radiusY: 6.0 * scale,
                    };
                    self.set_raw_color(
                        COLOR_CRITICAL_RED_RGB[0],
                        COLOR_CRITICAL_RED_RGB[1],
                        COLOR_CRITICAL_RED_RGB[2],
                        (if f_hov { 0.24 } else { 0.10 }) * alpha,
                    );
                    unsafe {
                        self.d2d_ctx.FillRoundedRectangle(&f_rr, &self.accent_brush);
                    }
                    let f_txt = PillRect {
                        left: forget_rc.left + 8.0 * scale,
                        ..forget_rc
                    };
                    let f_w: Vec<u16> = tr(is_id, "Forget network", "Lupakan jaringan")
                        .encode_utf16()
                        .collect();
                    self.set_raw_color(
                        COLOR_CRITICAL_RED_RGB[0],
                        COLOR_CRITICAL_RED_RGB[1],
                        COLOR_CRITICAL_RED_RGB[2],
                        0.96 * alpha,
                    );
                    unsafe {
                        self.d2d_ctx.DrawText(
                            &f_w,
                            &tf.home_question,
                            &to_d2d_rect(f_txt),
                            &self.accent_brush,
                            text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                let p_hov = state.hovered_home_card == Some(HomeCardHit::WifiContextProperties);
                let p_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(m.properties_rect),
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                self.set_raw_color(
                    fg[0],
                    fg[1],
                    fg[2],
                    (if p_hov { 0.14 } else { 0.06 }) * alpha,
                );
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&p_rr, &self.accent_brush);
                }
                let p_txt = PillRect {
                    left: m.properties_rect.left + 8.0 * scale,
                    ..m.properties_rect
                };
                let p_w: Vec<u16> = tr(is_id, "Properties \u{203A}", "Properti \u{203A}")
                    .encode_utf16()
                    .collect();
                self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &p_w,
                        &tf.home_question,
                        &to_d2d_rect(p_txt),
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        // ── 3. Footer (1 Thin Row): `Open Network / Bluetooth / Sound Settings ›` ──
        let footer_hov = state.hovered_home_card == Some(HomeCardHit::SubViewFooterSettings);
        let footer_text = match subview {
            HomeSubView::Wifi => tr(
                is_id,
                "Open Network Settings \u{203A}",
                "Buka Pengaturan Jaringan \u{203A}",
            ),
            HomeSubView::Bluetooth => tr(
                is_id,
                "Open Bluetooth Settings \u{203A}",
                "Buka Pengaturan Bluetooth \u{203A}",
            ),
            HomeSubView::AudioOutput => tr(
                is_id,
                "Open Sound Settings \u{203A}",
                "Buka Pengaturan Suara \u{203A}",
            ),
            HomeSubView::Root => "",
        };
        let footer_w: Vec<u16> = footer_text.encode_utf16().collect();
        self.set_raw_color(
            if footer_hov { accent_rgb[0] } else { sec[0] },
            if footer_hov { accent_rgb[1] } else { sec[1] },
            if footer_hov { accent_rgb[2] } else { sec[2] },
            (if footer_hov { 0.98 } else { 0.74 }) * alpha,
        );
        unsafe {
            self.d2d_ctx.DrawText(
                &footer_w,
                &tf.home_card_badge,
                &to_d2d_rect(layout.footer_link_rect),
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    // ── Quick Control Vector Icons & Slider Track Helpers ─────────────────────

    fn draw_home_list_scrollbar(
        &self,
        body: PillRect,
        max_scroll: f32,
        scroll: f32,
        scale: f32,
        alpha: f32,
    ) {
        if max_scroll <= 1.0 {
            return;
        }
        let height = body.height();
        let thumb_height = (height * height / (height + max_scroll))
            .clamp(0.0, height)
            .max((18.0 * scale).min(height));
        let y = body.top + (height - thumb_height) * (scroll / max_scroll).clamp(0.0, 1.0);
        let bar_width = 2.6 * scale;
        let rect = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: body.right - bar_width,
                right: body.right,
                top: y,
                bottom: y + thumb_height,
            },
            radiusX: bar_width * 0.5,
            radiusY: bar_width * 0.5,
        };
        let fg = self.palette.foreground;
        self.set_raw_color(fg[0], fg[1], fg[2], 0.24 * alpha);
        unsafe { self.d2d_ctx.FillRoundedRectangle(&rect, &self.accent_brush) };
    }

    fn draw_home_audio_row(
        &self,
        state: &NotchState,
        cfg: &NotchConfig,
        row: HomeAudioRow,
        scale: f32,
        alpha: f32,
        accent: [f32; 3],
    ) {
        let Some(tf) = &self.text_formats else { return };
        let is_id = cfg.is_indonesian();
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let fg = self.palette.foreground;
        let secondary = self.palette.secondary;
        let r = row.rect;
        let cy = r.center().1;
        let text =
            |label: &str, format: &IDWriteTextFormat, rect: PillRect, rgb: [f32; 3], opacity| {
                let label: Vec<u16> = label.encode_utf16().collect();
                self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha * opacity);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &label,
                        format,
                        &to_d2d_rect(rect),
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            };
        let fill = |rect: PillRect, rgb: [f32; 3], opacity| {
            let rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(rect),
                radiusX: 7.0 * scale,
                radiusY: 7.0 * scale,
            };
            self.set_raw_color(rgb[0], rgb[1], rgb[2], opacity * alpha);
            unsafe { self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush) };
        };
        match row.kind {
            HomeAudioRowKind::Outputs => {
                text(
                    tr(is_id, "Output Devices", "Perangkat Output"),
                    &tf.home_question,
                    r,
                    fg,
                    0.94,
                );
                if state.qc.audio_switch_failed {
                    let status = PillRect {
                        left: r.right - 160.0 * scale,
                        ..r
                    };
                    text(
                        tr(is_id, "Could not switch output", "Gagal mengganti output"),
                        &tf.home_card_badge,
                        status,
                        COLOR_CRITICAL_RED_RGB,
                        0.95,
                    );
                }
            }
            HomeAudioRowKind::Mixer => {
                text(
                    tr(is_id, "App Mixer", "Mixer Aplikasi"),
                    &tf.home_question,
                    r,
                    fg,
                    0.94,
                );
            }
            HomeAudioRowKind::NoOutputs | HomeAudioRowKind::NoSessions => {
                let label = match row.kind {
                    HomeAudioRowKind::NoOutputs => {
                        tr(is_id, "No output devices", "Tidak ada perangkat output")
                    }
                    _ => tr(
                        is_id,
                        "No open audio sessions",
                        "Tidak ada sesi audio terbuka",
                    ),
                };
                text(label, &tf.home_card_badge, r, secondary, 0.85);
            }
            HomeAudioRowKind::Output(idx) => {
                let device = &state.qc.audio_devices[idx];
                let hover = state.hovered_home_card == Some(HomeCardHit::AudioOutputRow(idx));
                if device.is_default {
                    fill(r, accent, if hover { 0.23 } else { 0.15 });
                } else if hover {
                    fill(r, fg, 0.08);
                }
                self.draw_qc_volume_icon(
                    r.left + 16.0 * scale,
                    cy,
                    scale,
                    device.is_default && state.qc.volume_muted,
                    if device.is_default {
                        state.qc.volume_percent
                    } else {
                        70
                    },
                    if device.is_default { accent } else { secondary },
                    0.86 * alpha,
                );
                let name = PillRect {
                    left: r.left + 32.0 * scale,
                    right: r.right - 73.0 * scale,
                    ..r
                };
                text(&device.name, &tf.home_question, name, fg, 0.94);
                let busy = state.qc.audio_busy_id.as_deref() == Some(device.id.as_str());
                let label = if busy {
                    tr(is_id, "Switching...", "Mengganti...")
                } else if device.is_default {
                    tr(is_id, "Default", "Bawaan")
                } else {
                    tr(is_id, "Select", "Pilih")
                };
                let badge = PillRect {
                    left: name.right,
                    ..r
                };
                text(
                    label,
                    &tf.spotlight_badge,
                    badge,
                    if busy || device.is_default {
                        accent
                    } else {
                        secondary
                    },
                    0.96,
                );
            }
            HomeAudioRowKind::Session(idx) => {
                let session = &state.qc.audio_sessions[idx];
                let (mute, _, track) = row.mixer_controls(scale);
                let mute_hover = state.hovered_home_card == Some(HomeCardHit::AudioAppMute(idx));
                let slider_hover = state.hovered_home_card
                    == Some(HomeCardHit::AudioAppVolume(idx))
                    || state.home_audio_drag.as_ref() == Some(&session.key);
                if mute_hover || slider_hover {
                    fill(r, fg, 0.05);
                }
                if mute_hover || session.muted {
                    fill(mute, fg, if mute_hover { 0.14 } else { 0.08 });
                }
                self.draw_qc_slider_track(
                    track,
                    f32::from(session.percent) / 100.0,
                    slider_hover,
                    if session.muted { secondary } else { accent },
                    is_light,
                    5.0 * scale,
                    alpha,
                );

                let (mx, _) = mute.center();
                let icon = PillRect {
                    left: mx - 7.5 * scale,
                    right: mx + 7.5 * scale,
                    top: cy - 7.5 * scale,
                    bottom: cy + 7.5 * scale,
                };
                let bitmap = session
                    .exe_path
                    .as_ref()
                    .and_then(|path| self.activity_icons.get(path))
                    .and_then(Option::as_ref);
                if let Some(bitmap) = bitmap {
                    unsafe {
                        self.d2d_ctx.DrawBitmap(
                            bitmap,
                            Some(&to_d2d_rect(icon)),
                            if session.muted { alpha * 0.43 } else { alpha },
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                } else {
                    let (ix, iy) = icon.center();
                    self.draw_qc_volume_icon(
                        ix,
                        iy,
                        scale * 0.9,
                        session.muted,
                        session.percent,
                        secondary,
                        alpha,
                    );
                }
                if session.muted {
                    self.set_raw_color(
                        COLOR_CRITICAL_RED_RGB[0],
                        COLOR_CRITICAL_RED_RGB[1],
                        COLOR_CRITICAL_RED_RGB[2],
                        alpha,
                    );
                    unsafe {
                        self.d2d_ctx.DrawLine(
                            Vector2 {
                                x: icon.left,
                                y: icon.bottom,
                            },
                            Vector2 {
                                x: icon.right,
                                y: icon.top,
                            },
                            &self.accent_brush,
                            1.4 * scale,
                            self.round_stroke_style.as_ref(),
                        );
                    }
                }
                let name = PillRect {
                    left: mute.right + 4.0 * scale,
                    right: track.left - 5.0 * scale,
                    ..r
                };
                if name.width() >= 28.0 * scale {
                    text(&session.name, &tf.home_question, name, fg, 0.96);
                }
                let value = PillRect {
                    left: track.right + 4.0 * scale,
                    ..r
                };
                text(
                    &format!("{}%", session.percent),
                    &tf.seek_time_right,
                    value,
                    secondary,
                    0.96,
                );
            }
        }
    }

    fn draw_qc_slider_track(
        &self,
        track: PillRect,
        ratio: f32,
        hovered: bool,
        accent_rgb: [f32; 3],
        is_light: bool,
        thumb_radius: f32,
        alpha: f32,
    ) {
        let frac = ratio.clamp(0.0, 1.0);
        let r = track.height() * 0.5;
        let bg_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(track),
            radiusX: r,
            radiusY: r,
        };
        self.set_raw_color(
            if is_light { 0.0 } else { 1.0 },
            if is_light { 0.0 } else { 1.0 },
            if is_light { 0.0 } else { 1.0 },
            (if is_light { 0.12 } else { 0.14 }) * alpha,
        );
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&bg_rr, &self.accent_brush);
        }

        let fill_w = (track.width() * frac).max(if frac > 0.01 { track.height() } else { 0.0 });
        if fill_w > 0.5 {
            let fill_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track.left,
                    top: track.top,
                    right: (track.left + fill_w).min(track.right),
                    bottom: track.bottom,
                },
                radiusX: r,
                radiusY: r,
            };
            self.set_raw_color(
                accent_rgb[0],
                accent_rgb[1],
                accent_rgb[2],
                (if hovered { 0.98 } else { 0.86 }) * alpha,
            );
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&fill_rr, &self.accent_brush);
            }
        }

        let thumb_r = if hovered {
            thumb_radius * 1.2
        } else {
            thumb_radius
        };
        let thumb_x = (track.left + track.width() * frac).clamp(track.left + r, track.right - r);
        let thumb_y = track.center().1;
        self.set_raw_color(1.0, 1.0, 1.0, 0.98 * alpha);
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: thumb_x,
                        y: thumb_y,
                    },
                    radiusX: thumb_r,
                    radiusY: thumb_r,
                },
                &self.accent_brush,
            );
        }
    }

    fn draw_qc_chevron(
        &self,
        cx: f32,
        cy: f32,
        half_h: f32,
        right: bool,
        rgb: [f32; 3],
        alpha: f32,
        scale: f32,
    ) {
        let dx = if right { half_h * 0.55 } else { -half_h * 0.55 };
        let stroke = (1.45 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx - dx,
                    y: cy - half_h,
                },
                Vector2 {
                    x: cx + dx,
                    y: cy,
                },
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx + dx,
                    y: cy,
                },
                Vector2 {
                    x: cx - dx,
                    y: cy + half_h,
                },
                &self.accent_brush,
                stroke,
                st,
            );
        }
    }

    fn draw_qc_wifi_icon(
        &self,
        cx: f32,
        cy: f32,
        scale: f32,
        enabled: bool,
        signal: u8,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let base_y = cy + 3.8 * scale;
        let dot_r = 1.25 * scale;
        let stroke = (1.35 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let active_bars = if !enabled {
            0
        } else if signal >= 70 {
            3
        } else if signal >= 35 {
            2
        } else if signal > 0 {
            1
        } else {
            3
        };

        self.set_raw_color(rgb[0], rgb[1], rgb[2], (if enabled { 0.96 } else { 0.45 }) * alpha);
        unsafe {
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: base_y },
                    radiusX: dot_r,
                    radiusY: dot_r,
                },
                &self.accent_brush,
            );
        }

        let radii = [3.6 * scale, 6.2 * scale, 8.8 * scale];
        let angle = std::f32::consts::FRAC_PI_4; // ±45° upward fan
        for (i, rad) in radii.iter().enumerate() {
            let bar_a = if !enabled {
                0.35
            } else if i < active_bars {
                0.95
            } else {
                0.28
            };
            self.set_raw_color(rgb[0], rgb[1], rgb[2], bar_a * alpha);
            let dx = rad * angle.sin();
            let dy = rad * angle.cos();
            let start = Vector2 {
                x: cx - dx,
                y: base_y - dy,
            };
            let end = Vector2 {
                x: cx + dx,
                y: base_y - dy,
            };
            if let Ok(geom) = unsafe { self.gpu.d2d_factory.CreatePathGeometry() } {
                if let Ok(sink) = unsafe { geom.Open() } {
                    unsafe {
                        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: end,
                            size: D2D_SIZE_F {
                                width: *rad,
                                height: *rad,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        self.d2d_ctx.DrawGeometry(&geom, &self.accent_brush, stroke, st);
                    }
                }
            }
        }
        if !enabled {
            self.set_raw_color(rgb[0], rgb[1], rgb[2], 0.72 * alpha);
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx - 5.5 * scale,
                        y: cy - 5.0 * scale,
                    },
                    Vector2 {
                        x: cx + 5.5 * scale,
                        y: cy + 5.0 * scale,
                    },
                    &self.accent_brush,
                    stroke,
                    st,
                );
            }
        }
    }

    fn draw_qc_bt_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.3 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let h = 5.4 * scale;
        let w = 3.4 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        let pts = [
            Vector2 { x: cx - w * 0.8, y: cy - h * 0.45 },
            Vector2 { x: cx + w, y: cy + h * 0.45 },
            Vector2 { x: cx, y: cy + h },
            Vector2 { x: cx, y: cy - h },
            Vector2 { x: cx + w, y: cy - h * 0.45 },
            Vector2 { x: cx - w * 0.8, y: cy + h * 0.45 },
        ];
        for pair in pts.windows(2) {
            unsafe {
                self.d2d_ctx
                    .DrawLine(pair[0], pair[1], &self.accent_brush, stroke, st);
            }
        }
    }

    fn draw_qc_dnd_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.35 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let r = 5.2 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        if let Ok(geom) = unsafe { self.gpu.d2d_factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geom.Open() } {
                // Crisp crescent moon via two arcs
                let top = Vector2 {
                    x: cx + 1.0 * scale,
                    y: cy - r,
                };
                let bot = Vector2 {
                    x: cx + 4.4 * scale,
                    y: cy + 2.6 * scale,
                };
                unsafe {
                    sink.BeginFigure(top, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: bot,
                        size: D2D_SIZE_F { width: r, height: r },
                        rotationAngle: 0.0,
                        sweepDirection: windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_LARGE,
                    });
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: top,
                        size: D2D_SIZE_F {
                            width: r * 0.82,
                            height: r * 0.82,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.d2d_ctx.DrawGeometry(&geom, &self.accent_brush, stroke, st);
                }
            }
        }
    }

    fn draw_qc_power_icon(
        &self,
        cx: f32,
        cy: f32,
        scale: f32,
        battery: BatterySnapshot,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let stroke = (1.3 * scale).max(1.0);
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        if battery.present {
            let bw = 13.0 * scale;
            let bh = 7.6 * scale;
            let body = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - bw * 0.5 - 1.0 * scale,
                    top: cy - bh * 0.5,
                    right: cx + bw * 0.5 - 1.0 * scale,
                    bottom: cy + bh * 0.5,
                },
                radiusX: 2.0 * scale,
                radiusY: 2.0 * scale,
            };
            unsafe {
                self.d2d_ctx
                    .DrawRoundedRectangle(&body, &self.accent_brush, stroke, None);
            }
            // Positive terminal cap
            let cap = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: body.rect.right + 1.0 * scale,
                    top: cy - 1.8 * scale,
                    right: body.rect.right + 2.6 * scale,
                    bottom: cy + 1.8 * scale,
                },
                radiusX: 0.8 * scale,
                radiusY: 0.8 * scale,
            };
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&cap, &self.accent_brush);
            }
            let frac = (battery.percent.min(100) as f32) / 100.0;
            let pad = 1.8 * scale;
            let inner_w = ((bw - pad * 2.0) * frac).max(if frac > 0.02 { 1.5 * scale } else { 0.0 });
            if inner_w > 0.4 {
                let fill = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: body.rect.left + pad,
                        top: body.rect.top + pad,
                        right: body.rect.left + pad + inner_w,
                        bottom: body.rect.bottom - pad,
                    },
                    radiusX: 1.0 * scale,
                    radiusY: 1.0 * scale,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&fill, &self.accent_brush);
                }
            }
        } else {
            // Desktop: crisp lightning bolt
            let st = self.round_stroke_style.as_ref();
            let pts = [
                Vector2 { x: cx + 1.0 * scale, y: cy - 5.5 * scale },
                Vector2 { x: cx - 3.2 * scale, y: cy + 0.5 * scale },
                Vector2 { x: cx + 0.6 * scale, y: cy + 0.5 * scale },
                Vector2 { x: cx - 1.0 * scale, y: cy + 5.5 * scale },
            ];
            for pair in pts.windows(2) {
                unsafe {
                    self.d2d_ctx
                        .DrawLine(pair[0], pair[1], &self.accent_brush, stroke, st);
                }
            }
        }
    }

    fn draw_qc_sun_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.25 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let r = 2.6 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &self.accent_brush,
                stroke,
                None,
            );
        }
        let r_in = 4.2 * scale;
        let r_out = 5.6 * scale;
        for i in 0..8 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_4;
            let (sa, ca) = a.sin_cos();
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx + ca * r_in,
                        y: cy + sa * r_in,
                    },
                    Vector2 {
                        x: cx + ca * r_out,
                        y: cy + sa * r_out,
                    },
                    &self.accent_brush,
                    stroke,
                    st,
                );
            }
        }
    }

    fn draw_qc_volume_icon(
        &self,
        cx: f32,
        cy: f32,
        scale: f32,
        muted: bool,
        percent: u8,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let stroke = (1.3 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        // Speaker cone
        if let Ok(geom) = unsafe { self.gpu.d2d_factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geom.Open() } {
                let x0 = cx - 5.2 * scale;
                let x1 = cx - 2.6 * scale;
                let x2 = cx + 0.4 * scale;
                unsafe {
                    sink.BeginFigure(
                        Vector2 { x: x0, y: cy - 2.0 * scale },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(Vector2 { x: x1, y: cy - 2.0 * scale });
                    sink.AddLine(Vector2 { x: x2, y: cy - 4.4 * scale });
                    sink.AddLine(Vector2 { x: x2, y: cy + 4.4 * scale });
                    sink.AddLine(Vector2 { x: x1, y: cy + 2.0 * scale });
                    sink.AddLine(Vector2 { x: x0, y: cy + 2.0 * scale });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.d2d_ctx.FillGeometry(&geom, &self.accent_brush, None);
                }
            }
        }

        if muted {
            let x_l = cx + 2.4 * scale;
            let x_r = cx + 6.0 * scale;
            let dy = 2.0 * scale;
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 { x: x_l, y: cy - dy },
                    Vector2 { x: x_r, y: cy + dy },
                    &self.accent_brush,
                    stroke,
                    st,
                );
                self.d2d_ctx.DrawLine(
                    Vector2 { x: x_r, y: cy - dy },
                    Vector2 { x: x_l, y: cy + dy },
                    &self.accent_brush,
                    stroke,
                    st,
                );
            }
        } else {
            let wave_count = if percent > 55 { 2 } else { 1 };
            for i in 0..wave_count {
                let rad = (2.6 + i as f32 * 2.2) * scale;
                let wx = cx + 1.8 * scale + i as f32 * 1.4 * scale;
                if let Ok(geom) = unsafe { self.gpu.d2d_factory.CreatePathGeometry() } {
                    if let Ok(sink) = unsafe { geom.Open() } {
                        unsafe {
                            sink.BeginFigure(
                                Vector2 { x: wx, y: cy - rad * 0.72 },
                                D2D1_FIGURE_BEGIN_HOLLOW,
                            );
                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                point: Vector2 { x: wx, y: cy + rad * 0.72 },
                                size: D2D_SIZE_F { width: rad, height: rad },
                                rotationAngle: 0.0,
                                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                arcSize: D2D1_ARC_SIZE_SMALL,
                            });
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            let _ = sink.Close();
                            self.d2d_ctx.DrawGeometry(&geom, &self.accent_brush, stroke, st);
                        }
                    }
                }
            }
        }
    }

    fn draw_qc_gear_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.25 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let r = 3.0 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &self.accent_brush,
                stroke,
                None,
            );
        }
        let r_in = 3.4 * scale;
        let r_out = 5.0 * scale;
        for i in 0..6 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_3;
            let (sa, ca) = a.sin_cos();
            unsafe {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx + ca * r_in,
                        y: cy + sa * r_in,
                    },
                    Vector2 {
                        x: cx + ca * r_out,
                        y: cy + sa * r_out,
                    },
                    &self.accent_brush,
                    stroke,
                    st,
                );
            }
        }
    }

    fn draw_qc_lock_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.1 * scale).max(0.9);
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        let body = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 2.6 * scale,
                top: cy - 0.6 * scale,
                right: cx + 2.6 * scale,
                bottom: cy + 3.2 * scale,
            },
            radiusX: 1.0 * scale,
            radiusY: 1.0 * scale,
        };
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&body, &self.accent_brush);
        }
        let shackle = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 1.6 * scale,
                top: cy - 3.2 * scale,
                right: cx + 1.6 * scale,
                bottom: cy + 0.4 * scale,
            },
            radiusX: 1.6 * scale,
            radiusY: 1.6 * scale,
        };
        unsafe {
            self.d2d_ctx
                .DrawRoundedRectangle(&shackle, &self.accent_brush, stroke, None);
        }
    }

    fn draw_qc_eye_icon(
        &self,
        cx: f32,
        cy: f32,
        scale: f32,
        revealed: bool,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        let stroke = (1.2 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: 5.2 * scale,
                    radiusY: 3.0 * scale,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: 1.5 * scale,
                    radiusY: 1.5 * scale,
                },
                &self.accent_brush,
            );
            if !revealed {
                self.d2d_ctx.DrawLine(
                    Vector2 {
                        x: cx - 4.8 * scale,
                        y: cy - 3.8 * scale,
                    },
                    Vector2 {
                        x: cx + 4.8 * scale,
                        y: cy + 3.8 * scale,
                    },
                    &self.accent_brush,
                    stroke,
                    st,
                );
            }
        }
    }

    fn draw_qc_refresh_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.3 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let r = 4.4 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        if let Ok(geom) = unsafe { self.gpu.d2d_factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geom.Open() } {
                let start = Vector2 {
                    x: cx + r * 0.75,
                    y: cy - r * 0.65,
                };
                let end = Vector2 {
                    x: cx + r * 0.95,
                    y: cy + r * 0.25,
                };
                unsafe {
                    sink.BeginFigure(end, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: start,
                        size: D2D_SIZE_F { width: r, height: r },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_LARGE,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    self.d2d_ctx.DrawGeometry(&geom, &self.accent_brush, stroke, st);
                }
            }
        }
        // Tiny arrowhead at top-right
        let tip = Vector2 {
            x: cx + r * 0.85,
            y: cy - r * 0.55,
        };
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: tip.x - 2.6 * scale,
                    y: tip.y - 0.3 * scale,
                },
                tip,
                &self.accent_brush,
                stroke,
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: tip.x + 0.2 * scale,
                    y: tip.y - 2.7 * scale,
                },
                tip,
                &self.accent_brush,
                stroke,
                st,
            );
        }
    }

    fn draw_qc_info_icon(&self, cx: f32, cy: f32, scale: f32, rgb: [f32; 3], alpha: f32) {
        let stroke = (1.2 * scale).max(1.0);
        let st = self.round_stroke_style.as_ref();
        let r = 5.2 * scale;
        self.set_raw_color(rgb[0], rgb[1], rgb[2], alpha);
        unsafe {
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &self.accent_brush,
                stroke,
                None,
            );
            // Dot of 'i'
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: cx,
                        y: cy - 2.3 * scale,
                    },
                    radiusX: 0.85 * scale,
                    radiusY: 0.85 * scale,
                },
                &self.accent_brush,
            );
            // Stem of 'i'
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx,
                    y: cy - 0.4 * scale,
                },
                Vector2 {
                    x: cx,
                    y: cy + 2.8 * scale,
                },
                &self.accent_brush,
                stroke,
                st,
            );
        }
    }

    fn draw_timer_slide(
        &self,
        state: &NotchState,
        is_id: bool,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(frame) = state.timer_slide_frame(pill, scale) else {
            return;
        };
        // Fit both axes to the live animated body below the top header (same native
        // open/close behavior as Root Home) while composing with any carousel slide `dx`.
        let transform = Matrix3x2 {
            m11: frame.scale_x,
            m22: frame.scale_y,
            m31: frame.origin_x,
            m32: frame.origin_y,
            ..Matrix3x2::identity()
        };
        let mut previous = Matrix3x2::identity();
        unsafe {
            self.d2d_ctx.GetTransform(&mut previous);
            self.d2d_ctx.SetTransform(&(transform * previous));
        }
        self.draw_timer_slide_contents(state, is_id, frame.layout_pill, scale, alpha);
        unsafe { self.d2d_ctx.SetTransform(&previous) };
    }

    fn draw_timer_slide_contents(
        &self,
        state: &NotchState,
        is_id: bool,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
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

        // Big clean `HH : MM : SS` countdown with clickable inline-editable segments when stopped.
        let (hrs, mins, secs) = state.timer_display_hms();
        let seg_vals = [hrs, mins, secs];
        let can_edit = !state.timer_running;
        let is_editing = state.timer_edit_segment.is_some();
        for (idx, seg) in TimerSegment::ALL.into_iter().enumerate() {
            let rect = layout.segment_rects[idx];
            let active = state.timer_edit_segment == Some(seg);
            let hovered = can_edit && state.hovered_timer_btn == Some(TimerHit::Segment(seg));
            if active || hovered {
                let rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(rect),
                    radiusX: 8.0 * scale,
                    radiusY: 8.0 * scale,
                };
                self.set_accent(1.0, 1.0, 1.0, (if active { 0.11 } else { 0.05 }) * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.accent_brush);
                }
            }
            if active {
                let ul_pad = 10.0 * scale;
                let ul_h = (2.0 * scale).max(1.5);
                let ul = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left + ul_pad,
                        top: rect.bottom - ul_h - 2.0 * scale,
                        right: rect.right - ul_pad,
                        bottom: rect.bottom - 2.0 * scale,
                    },
                    radiusX: ul_h * 0.5,
                    radiusY: ul_h * 0.5,
                };
                self.set_accent(0.96, 0.72, 0.34, 0.92 * alpha);
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&ul, &self.accent_brush);
                }
            }

            let text = if active && state.timer_edit_buf.len() == 1 {
                format!("0{}", state.timer_edit_buf)
            } else {
                format!("{:02}", seg_vals[idx])
            };
            let text_w: Vec<u16> = text.encode_utf16().collect();
            if state.timer_finished {
                self.set_accent(
                    1.0,
                    0.44 + 0.36 * pulse,
                    0.38 + 0.32 * pulse,
                    (0.55 + 0.45 * pulse) * alpha,
                );
            } else if seg == TimerSegment::Hours && hrs == 0 && !active && !hovered && !is_editing {
                self.set_accent(1.0, 1.0, 1.0, 0.38 * alpha);
            } else if active {
                self.set_accent(1.0, 0.96, 0.86, 0.99 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.96 * alpha);
            }
            unsafe {
                self.d2d_ctx.DrawText(
                    &text_w,
                    &tf.timer_display,
                    &to_d2d_rect(rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        let colon_w: [u16; 1] = [b':' as u16];
        for (idx, rect) in layout.colon_rects.iter().enumerate() {
            if state.timer_finished {
                self.set_accent(
                    1.0,
                    0.44 + 0.36 * pulse,
                    0.38 + 0.32 * pulse,
                    (0.55 + 0.45 * pulse) * alpha,
                );
            } else if idx == 0 && hrs == 0 && !is_editing {
                self.set_accent(1.0, 1.0, 1.0, 0.36 * alpha);
            } else {
                self.set_accent(1.0, 1.0, 1.0, 0.82 * alpha);
            }
            unsafe {
                self.d2d_ctx.DrawText(
                    &colon_w,
                    &tf.timer_display,
                    &to_d2d_rect(*rect),
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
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
            (
                tr(is_id, "Pause", "Jeda"),
                0.04,
                if start_hover { 1.0 } else { 0.92 },
            )
        } else if is_paused {
            (
                tr(is_id, "Resume", "Lanjut"),
                0.04,
                if start_hover { 1.0 } else { 0.92 },
            )
        } else if state.timer_finished {
            (
                tr(is_id, "Restart", "Ulang"),
                0.95,
                if start_hover { 0.08 } else { 0.0 },
            )
        } else if remaining_now == 0 {
            (tr(is_id, "Start", "Mulai"), 0.55, 0.08)
        } else {
            (
                tr(is_id, "Start", "Mulai"),
                0.04,
                if start_hover { 1.0 } else { 0.92 },
            )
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
            let stop_w: Vec<u16> = tr(is_id, "Stop", "Henti").encode_utf16().collect();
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
            let reset_w: Vec<u16> = tr(is_id, "Reset", "Atur Ulang").encode_utf16().collect();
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

    pub fn last_notepad_scroll_px(&self) -> f32 {
        self.notepad_last_scroll_y.get()
    }

    pub fn last_notepad_max_scroll_px(&self) -> f32 {
        self.notepad_max_scroll_y.get()
    }

    pub fn last_translate_input_max_scroll_px(&self) -> f32 {
        self.translate_input_max_scroll_px.get()
    }

    pub fn last_translate_output_max_scroll_px(&self) -> f32 {
        self.translate_output_max_scroll_px.get()
    }

    /// Moves the Notepad caret up or down one visual line using the cached DirectWrite layout.
    pub fn notepad_vertical_target_byte(
        &self,
        state: &NotchState,
        scale: f32,
        move_up: bool,
    ) -> Option<usize> {
        if state.notepad_text.is_empty() {
            return None;
        }
        let cache_ref = self.notepad_layout_cache.borrow();
        let cached = cache_ref.as_ref()?;
        let cursor_u16 = state.notepad_cursor_utf16_offset();
        let mut cx = 0.0f32;
        let mut cy = 0.0f32;
        let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            cached
                .layout
                .HitTestTextPosition(cursor_u16, false, &mut cx, &mut cy, &mut hit_m)
        }
        .is_err()
        {
            return None;
        }
        let line_h = if hit_m.height > 1.0 {
            hit_m.height
        } else {
            16.0 * scale
        };
        let target_y = if move_up {
            (cy - line_h * 0.5).max(0.0)
        } else {
            cy + line_h * 1.5
        };
        let mut is_trailing = FALSE;
        let mut is_inside = FALSE;
        let mut dst_m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            cached
                .layout
                .HitTestPoint(cx, target_y, &mut is_trailing, &mut is_inside, &mut dst_m)
        }
        .is_err()
        {
            return None;
        }
        let target_u16 = if is_trailing.as_bool() {
            dst_m.textPosition.saturating_add(dst_m.length)
        } else {
            dst_m.textPosition
        };
        let mut acc_u16 = 0u32;
        for (byte_idx, ch) in state.notepad_text.char_indices() {
            if acc_u16 >= target_u16 {
                return Some(byte_idx);
            }
            acc_u16 = acc_u16.saturating_add(ch.len_utf16() as u32);
        }
        Some(state.notepad_text.len())
    }

    /// Maps a client pixel coordinate inside the Notepad body to a valid UTF-8 byte offset
    /// using the cached DirectWrite `IDWriteTextLayout::HitTestPoint`.
    pub fn hit_test_notepad_point(
        &self,
        state: &NotchState,
        pill: PillRect,
        scale: f32,
        x_px: f32,
        y_px: f32,
    ) -> Option<usize> {
        if state.notepad_text.is_empty() {
            return Some(0);
        }
        let s = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let layout = NotepadPaneLayout::compute(pill, s);
        let pad = 12.0 * s;
        let text_left = layout.body_rect.left + pad;
        let text_top = layout.body_rect.top + pad;
        let scroll_y = self.notepad_last_scroll_y.get();

        let cache_ref = self.notepad_layout_cache.borrow();
        let cached = cache_ref.as_ref()?;
        let mut is_trailing = FALSE;
        let mut is_inside = FALSE;
        let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            cached.layout.HitTestPoint(
                x_px - text_left,
                (y_px - text_top) + scroll_y,
                &mut is_trailing,
                &mut is_inside,
                &mut hit_m,
            )
        }
        .is_err()
        {
            return None;
        }
        let target_u16 = if is_trailing.as_bool() {
            hit_m.textPosition.saturating_add(hit_m.length)
        } else {
            hit_m.textPosition
        };
        let mut acc_u16 = 0u32;
        for (byte_idx, ch) in state.notepad_text.char_indices() {
            if acc_u16 >= target_u16 {
                return Some(byte_idx);
            }
            acc_u16 = acc_u16.saturating_add(ch.len_utf16() as u32);
        }
        Some(state.notepad_text.len())
    }

    fn draw_notepad_slide(
        &self,
        state: &NotchState,
        is_id: bool,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let t_notes_start = Instant::now();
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
        let text_left = layout.body_rect.left + pad;
        let text_top = layout.body_rect.top + pad;
        let text_w = (layout.body_rect.width() - pad * 2.0).max(8.0 * scale);
        let text_h = (layout.body_rect.height() - pad * 2.0).max(16.0 * scale);

        if state.notepad_text.is_empty() && !state.notepad_editing {
            let hint: Vec<u16> = tr(is_id, "Click to type\u{2026}", "Klik untuk mengetik\u{2026}")
                .encode_utf16()
                .collect();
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
            return;
        }

        // Reuse cached `IDWriteTextLayout` unless text revision, width, or DPI scale changed.
        let width_key = text_w.round().max(1.0) as u32;
        let scale_bits = scale.to_bits();
        let mut cache_ref = self.notepad_layout_cache.borrow_mut();
        let needs_rebuild = match cache_ref.as_ref() {
            Some(c) => {
                c.revision != state.notepad_revision
                    || c.width_px != width_key
                    || c.scale_bits != scale_bits
            }
            None => true,
        };
        if needs_rebuild {
            let wide: Vec<u16> = state.notepad_text.encode_utf16().collect();
            if let Ok(new_layout) = unsafe {
                self.dwrite_factory.CreateTextLayout(
                    &wide,
                    &tf.translate_body,
                    text_w,
                    4096.0,
                )
            } {
                *cache_ref = Some(CachedNotepadLayout {
                    revision: state.notepad_revision,
                    width_px: width_key,
                    scale_bits,
                    layout: new_layout,
                });
            }
        }

        if let Some(ref cached) = *cache_ref {
            let dwrite_layout = &cached.layout;
            let mut caret_x = 0.0f32;
            let mut caret_y = 0.0f32;
            let mut hit_m = DWRITE_HIT_TEST_METRICS::default();
            let cursor_u16 = state.notepad_cursor_utf16_offset();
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

            let mut total_m = DWRITE_TEXT_METRICS::default();
            let total_h = if unsafe { dwrite_layout.GetMetrics(&mut total_m) }.is_ok() {
                total_m.height.max(caret_y + caret_h)
            } else {
                caret_y + caret_h
            };
            let max_scroll = (total_h - text_h).max(0.0);
            self.notepad_max_scroll_y.set(max_scroll);
            let mut scroll_y = safe_clamp_f32(state.notepad_scroll_y, 0.0, max_scroll);
            if state.notepad_editing && state.notepad_follow_caret {
                if caret_y + caret_h > scroll_y + text_h {
                    scroll_y = (caret_y + caret_h - text_h).min(max_scroll);
                } else if caret_y < scroll_y {
                    scroll_y = caret_y.max(0.0);
                }
            }
            self.notepad_last_scroll_y.set(scroll_y);

            let clip_rect = D2D_RECT_F {
                left: text_left - 2.0 * scale,
                top: text_top - 1.0 * scale,
                right: text_left + text_w + 2.0 * scale,
                bottom: text_top + text_h + 1.0 * scale,
            };
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }

            // Selection highlight (`Ctrl+A` / `Shift+Arrow` / mouse drag) via cached `IDWriteTextLayout`.
            if state.notepad_editing {
                if let Some((sel_start, sel_len)) = state.notepad_selection_utf16_range() {
                    let mut actual_count = 0u32;
                    let _ = unsafe {
                        dwrite_layout.HitTestTextRange(
                            sel_start,
                            sel_len,
                            text_left,
                            text_top - scroll_y,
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
                                text_left,
                                text_top - scroll_y,
                                Some(&mut sel_boxes),
                                &mut actual_count,
                            )
                        }
                        .is_ok()
                        {
                            self.set_raw_color(0.32, 0.60, 1.0, 0.30 * alpha);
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
            }

            if !state.notepad_text.is_empty() {
                self.set_accent(1.0, 1.0, 1.0, 0.88 * alpha);
                unsafe {
                    self.d2d_ctx.DrawTextLayout(
                        Vector2 {
                            x: text_left,
                            y: text_top - scroll_y,
                        },
                        dwrite_layout,
                        &self.accent_brush,
                        text_opts,
                    );
                }
            }
            if state.notepad_editing {
                let cx = text_left + caret_x.min(text_w);
                let cy0 = text_top + caret_y - scroll_y + 1.5 * scale;
                let cy1 = text_top + caret_y + caret_h - scroll_y - 1.5 * scale;
                self.set_accent(1.0, 1.0, 1.0, 0.92 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: cx, y: cy0 },
                        Vector2 { x: cx, y: cy1 },
                        &self.accent_brush,
                        (1.4 * scale).max(1.0),
                        None,
                    );
                }
            }
            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
            tracing::debug!(
                notes_draw_ms = format_args!("{:.3}", t_notes_start.elapsed().as_secs_f64() * 1000.0),
                layout_rebuilt = needs_rebuild,
                chars = state.notepad_text.len(),
                "notch draw_notepad_slide profile"
            );
        }
    }

    fn draw_clipboard_slide(
        &self,
        state: &NotchState,
        is_id: bool,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let Some(ref tf) = self.text_formats else {
            return;
        };
        let layout = ClipboardPaneLayout::compute(pill, state, scale);
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        let title_w: Vec<u16> = tr(is_id, "Clipboard", "Papan Klip").encode_utf16().collect();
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
            let count_str = if is_id {
                format!("{total_items} item")
            } else if total_items == 1 {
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
        let clear_w: Vec<u16> = tr(is_id, "Clear", "Hapus").encode_utf16().collect();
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
                tr(is_id, "Drop to add to shelf", "Lepas untuk tambah ke rak")
            } else {
                tr(is_id, "Drag & drop", "Seret & lepas")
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
            // Soft blue outline around the populated tile grid while a drop is imminent.
            let grid = layout.file_shelf_grid_rect;
            let highlight = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: grid.left - 4.0 * scale,
                    top: grid.top - 4.0 * scale,
                    right: grid.right + 4.0 * scale,
                    bottom: grid.bottom + 4.0 * scale,
                },
                radiusX: 11.0 * scale,
                radiusY: 11.0 * scale,
            };
            self.set_accent(0.46, 0.72, 1.0, 0.72 * alpha);
            unsafe {
                self.d2d_ctx.DrawRoundedRectangle(
                    &highlight,
                    &self.accent_brush,
                    (1.2 * scale).max(1.0),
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
                tr(is_id, "Drop to add to shelf", "Lepas untuk tambah ke rak")
            } else {
                tr(is_id, "Drag & drop files", "Seret & lepas file")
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

        for ((idx, card), (_, remove_rect)) in layout
            .file_row_rects
            .iter()
            .zip(layout.file_remove_rects.iter())
        {
            let Some(item) = state.file_shelf.get(*idx) else {
                continue;
            };
            let hovered = state.file_shelf_hovered == Some(*idx);
            let rm_hovered = state.file_shelf_remove_hovered == Some(*idx);
            let card_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(*card),
                radiusX: 10.0 * scale,
                radiusY: 10.0 * scale,
            };
            if is_light_clip {
                self.set_raw_color(0.0, 0.0, 0.0, (if hovered { 0.095 } else { 0.05 }) * alpha);
            } else {
                self.set_raw_color(1.0, 1.0, 1.0, (if hovered { 0.115 } else { 0.06 }) * alpha);
            }
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&card_rr, &self.accent_brush);
            }

            // Preview area (top portion of the card).
            let pad = 5.0 * scale;
            let preview_h = 58.0 * scale;
            let preview_rect = PillRect {
                left: card.left + pad,
                top: card.top + pad,
                right: card.right - pad,
                bottom: (card.top + pad + preview_h).min(card.bottom - 24.0 * scale),
            };
            let preview_r = 7.0 * scale;
            let preview_rr = D2D1_ROUNDED_RECT {
                rect: to_d2d_rect(preview_rect),
                radiusX: preview_r,
                radiusY: preview_r,
            };
            if is_light_clip {
                self.set_raw_color(0.0, 0.0, 0.0, 0.055 * alpha);
            } else {
                self.set_raw_color(0.0, 0.0, 0.0, 0.24 * alpha);
            }
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&preview_rr, &self.accent_brush);
            }

            let path_key = file_shelf_path_key(&item.path);
            let cached = self.clip_thumbs.get(&path_key).and_then(|opt| opt.as_ref());
            if let Some(thumb) = cached {
                if thumb.is_photo {
                    // Aspect-fill crop with smooth rounded-rectangle clipping.
                    let bmp_sz = unsafe { thumb.bitmap.GetSize() };
                    let bw = bmp_sz.width.max(1.0);
                    let bh = bmp_sz.height.max(1.0);
                    let dst_w = preview_rect.width().max(1.0);
                    let dst_h = preview_rect.height().max(1.0);
                    let src_aspect = bw / bh;
                    let dst_aspect = dst_w / dst_h;
                    let src_rect = if src_aspect > dst_aspect {
                        let crop_w = bh * dst_aspect;
                        let dx = (bw - crop_w) * 0.5;
                        D2D_RECT_F {
                            left: dx,
                            top: 0.0,
                            right: dx + crop_w,
                            bottom: bh,
                        }
                    } else {
                        let crop_h = bw / dst_aspect;
                        let dy = (bh - crop_h) * 0.5;
                        D2D_RECT_F {
                            left: 0.0,
                            top: dy,
                            right: bw,
                            bottom: dy + crop_h,
                        }
                    };
                    if let Ok(geom) = unsafe {
                        self.gpu
                            .d2d_factory
                            .CreateRoundedRectangleGeometry(&preview_rr)
                    } {
                        let layer_params = D2D1_LAYER_PARAMETERS1 {
                            contentBounds: to_d2d_rect(preview_rect),
                            geometricMask: std::mem::ManuallyDrop::new(Some(geom.into())),
                            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: alpha,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                        };
                        unsafe {
                            self.d2d_ctx.PushLayer(&layer_params, None);
                            self.d2d_ctx.DrawBitmap(
                                &thumb.bitmap,
                                Some(&to_d2d_rect(preview_rect)),
                                1.0,
                                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                                Some(&src_rect),
                                None,
                            );
                            self.d2d_ctx.PopLayer();
                            let _ = std::mem::ManuallyDrop::into_inner(layer_params.geometricMask);
                            let _ = std::mem::ManuallyDrop::into_inner(layer_params.opacityBrush);
                        }
                    } else {
                        unsafe {
                            self.d2d_ctx.DrawBitmap(
                                &thumb.bitmap,
                                Some(&to_d2d_rect(preview_rect)),
                                alpha,
                                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                                Some(&src_rect),
                                None,
                            );
                        }
                    }
                } else {
                    // Non-image local shell icon centered nicely inside the preview well.
                    let icon_sz = (32.0 * scale).min(preview_rect.height() - 10.0 * scale);
                    let (pcx, pcy) = preview_rect.center();
                    let icon_rc = D2D_RECT_F {
                        left: pcx - icon_sz * 0.5,
                        top: pcy - icon_sz * 0.5 - 1.0 * scale,
                        right: pcx + icon_sz * 0.5,
                        bottom: pcy + icon_sz * 0.5 - 1.0 * scale,
                    };
                    unsafe {
                        self.d2d_ctx.DrawBitmap(
                            &thumb.bitmap,
                            Some(&icon_rc),
                            alpha,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    }
                }
            } else {
                // Clean procedural Direct2D document / folder glyph while loading or when shell icon unavailable.
                let (pcx, pcy) = preview_rect.center();
                self.draw_clip_file_fallback_glyph(pcx, pcy - 1.0 * scale, item.is_folder, scale, alpha);
            }

            // Format badge pill pinned to bottom-right of the preview area (e.g. `.mp4`, `.exe`, `.png`, `.winmd`).
            let badge_str = if item.is_folder {
                Some("dir")
            } else {
                item.ext_badge.as_deref()
            };
            if let Some(badge) = badge_str {
                let badge_w_u16: Vec<u16> = badge.encode_utf16().collect();
                let measured = self
                    .measure_text_width_px(
                        &badge_w_u16,
                        &tf.compact_date_small,
                        preview_rect.width(),
                        14.0 * scale,
                    )
                    .unwrap_or(badge.len() as f32 * 5.0 * scale);
                let pill_w = (measured + 8.0 * scale).min(preview_rect.width() - 6.0 * scale);
                let pill_h = 13.5 * scale;
                let b_pad = 3.5 * scale;
                let badge_rc = D2D_RECT_F {
                    left: preview_rect.right - b_pad - pill_w,
                    top: preview_rect.bottom - b_pad - pill_h,
                    right: preview_rect.right - b_pad,
                    bottom: preview_rect.bottom - b_pad,
                };
                let badge_rr = D2D1_ROUNDED_RECT {
                    rect: badge_rc,
                    radiusX: 4.0 * scale,
                    radiusY: 4.0 * scale,
                };
                self.set_raw_color(0.05, 0.06, 0.09, 0.80 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&badge_rr, &self.accent_brush);
                }
                self.set_raw_color(0.95, 0.97, 1.0, 0.94 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &badge_w_u16,
                        &tf.compact_date_small,
                        &badge_rc,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Filename below preview (1–2 lines, wrapped with ellipsis).
            let name_w: Vec<u16> = item.name.encode_utf16().collect();
            let name_rect = D2D_RECT_F {
                left: card.left + 6.0 * scale,
                top: preview_rect.bottom + 4.0 * scale,
                right: card.right - 6.0 * scale,
                bottom: card.bottom - 3.0 * scale,
            };
            self.set_accent(1.0, 1.0, 1.0, (if hovered { 0.94 } else { 0.78 }) * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &name_w,
                    &tf.clip_card_name,
                    &name_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Hover-only subtle delete button (`×`) in top-right corner of the card.
            if hovered {
                let rm_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(*remove_rect),
                    radiusX: remove_rect.height() * 0.5,
                    radiusY: remove_rect.height() * 0.5,
                };
                if rm_hovered {
                    self.set_raw_color(0.86, 0.24, 0.24, 0.90 * alpha);
                } else {
                    self.set_raw_color(0.06, 0.07, 0.10, 0.80 * alpha);
                }
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&rm_rr, &self.accent_brush);
                }
                let (rx, ry) = remove_rect.center();
                let d = 3.2 * scale;
                let st = self.round_stroke_style.as_ref();
                self.set_raw_color(1.0, 1.0, 1.0, 0.92 * alpha);
                unsafe {
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: rx - d, y: ry - d },
                        Vector2 { x: rx + d, y: ry + d },
                        &self.accent_brush,
                        (1.3 * scale).max(1.0),
                        st,
                    );
                    self.d2d_ctx.DrawLine(
                        Vector2 { x: rx + d, y: ry - d },
                        Vector2 { x: rx - d, y: ry + d },
                        &self.accent_brush,
                        (1.3 * scale).max(1.0),
                        st,
                    );
                }
            }
        }

        if state.clipboard_history.is_empty() {
            // Only show the empty text hint if there is room below the file grid (e.g. <= 1 row).
            let hint_top = if state.file_shelf.is_empty() {
                layout.file_shelf_empty_rect.bottom + 8.0 * scale
            } else {
                layout.file_shelf_grid_rect.bottom + 10.0 * scale
            };
            if pill.bottom - hint_top >= 24.0 * scale {
                let hint_text = tr(
                    is_id,
                    "No clipboard text yet",
                    "Belum ada riwayat papan klip",
                );
                let hint: Vec<u16> = hint_text.encode_utf16().collect();
                let hint_rect = D2D_RECT_F {
                    left: pill.left + 36.0 * scale,
                    top: hint_top,
                    right: pill.right - 36.0 * scale,
                    bottom: (pill.bottom - 14.0 * scale).max(hint_top + 16.0 * scale),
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
                let badge: Vec<u16> = tr(is_id, "Copied", "Disalin").encode_utf16().collect();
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
        let is_id = cfg.is_indonesian();

        // Green accent `#22C55E`
        const GREEN_R: f32 = 34.0 / 255.0;
        const GREEN_G: f32 = 197.0 / 255.0;
        const GREEN_B: f32 = 94.0 / 255.0;

        // 1. Left Column Title: "Todo List" / "Daftar Tugas" in crisp theme-aware white/dark ink.
        let todo_title_w: Vec<u16> = tr(is_id, "Todo List", "Daftar Tugas")
            .encode_utf16()
            .collect();
        self.set_accent(0.97, 0.98, 0.99, alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &todo_title_w,
                &tf.title,
                &to_d2d_rect(layout.header_brand_rect),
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

            let week_w: Vec<u16> = tr(is_id, "Week", "Minggu").encode_utf16().collect();
            let month_w: Vec<u16> = tr(is_id, "Month", "Bulan").encode_utf16().collect();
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

        // Subtitle "Task Done Today" / "Tugas Selesai Hari Ini"
        let sub_w: Vec<u16> = tr(is_id, "Task Done Today", "Tugas Selesai Hari Ini")
            .encode_utf16()
            .collect();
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

        // Bottom Left Pill Buttons: "Add Task" & "Edit Task"
        let add_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(layout.add_btn_rect),
            radiusX: 14.0 * scale,
            radiusY: 14.0 * scale,
        };
        let add_fill_a = if state.is_adding_task {
            if state.add_task_hovered { 0.28 } else { 0.22 }
        } else if state.add_task_hovered {
            0.20
        } else {
            0.10
        };
        self.set_accent(1.0, 1.0, 1.0, add_fill_a * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&add_rr, &self.accent_brush);
        }
        let add_lbl: Vec<u16> = (if state.is_adding_task {
            tr(is_id, "Cancel", "Batal")
        } else {
            tr(is_id, "Add Task", "Tambah Tugas")
        })
        .encode_utf16()
        .collect();
        self.set_accent(
            0.95,
            0.96,
            0.98,
            (if state.add_task_hovered || state.is_adding_task {
                1.0
            } else {
                0.92
            }) * alpha,
        );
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
        let edit_fill_a = if state.is_editing_tasks {
            if state.edit_task_hovered { 0.28 } else { 0.22 }
        } else if state.edit_task_hovered {
            0.20
        } else {
            0.10
        };
        self.set_accent(1.0, 1.0, 1.0, edit_fill_a * alpha);
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&edit_rr, &self.accent_brush);
        }
        let edit_lbl: Vec<u16> = (if state.is_editing_tasks {
            tr(is_id, "Done Edit", "Selesai Edit")
        } else {
            tr(is_id, "Edit Task", "Edit Tugas")
        })
        .encode_utf16()
        .collect();
        self.set_accent(
            0.95,
            0.96,
            0.98,
            (if state.edit_task_hovered || state.is_editing_tasks {
                1.0
            } else {
                0.92
            }) * alpha,
        );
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
                    (
                        tr(
                            is_id,
                            "Type task title + Enter...",
                            "Ketik judul tugas + Enter...",
                        )
                        .to_owned(),
                        0.45 * alpha,
                    )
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
                    tr(is_id, "No Date", "Tanpa Tanggal")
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
                let sv_lbl: Vec<u16> = tr(is_id, "Save", "Simpan").encode_utf16().collect();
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
                tr(
                    is_id,
                    "No tasks \u{2014} click Add Task\nCalendar not set \u{2014} add in Settings \u{2192} Integrations (local & private).",
                    "Belum ada tugas \u{2014} klik Tambah Tugas\nCalendar belum diatur \u{2014} tambahkan di Settings \u{2192} Integrations (lokal & private).",
                )
            } else {
                tr(
                    is_id,
                    "No tasks \u{2014} click Add Task",
                    "Belum ada tugas \u{2014} klik Tambah Tugas",
                )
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

            const DOW_EN: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];
            const DOW_ID: [&str; 7] = ["M", "S", "S", "R", "K", "J", "S"];
            let dow = if is_id { &DOW_ID } else { &DOW_EN };
            let cal_left = layout.cal_prev_rect.left;
            let cal_w = (layout.month_btn_rect.right - cal_left).max(70.0 * scale);
            let col_w = cal_w / 7.0;
            let dow_top = layout.cal_prev_rect.bottom + 2.0 * scale;
            self.set_accent(0.68, 0.72, 0.78, 0.65 * cal_alpha);
            for (i, label) in dow.iter().enumerate() {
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
        is_id: bool,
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

        // Top-right one-line lyrics toggle icon (`^` when OFF, `v` when ON).
        let min_hovered = state.hovered_button == Some(MediaButton::LyricsMinimizeSingle);
        self.draw_control_backdrop(
            layout.minimize_rect,
            min_hovered,
            state.lyrics_pinned_single,
            alpha,
        );
        self.draw_minimize_single_icon(
            layout.minimize_rect,
            state.lyrics_pinned_single,
            scale,
            if min_hovered || state.lyrics_pinned_single {
                0.96 * alpha
            } else {
                0.68 * alpha
            },
        );
        if min_hovered {
            if let Some(ref tf) = self.text_formats {
                let tip = if state.lyrics_pinned_single {
                    tr(is_id, "Turn off one-line lyrics", "Matikan lirik satu baris")
                } else {
                    tr(is_id, "Pin one-line lyrics", "Sematkan lirik satu baris")
                };
                let tip_w: Vec<u16> = tip.encode_utf16().collect();
                let tip_rc = D2D_RECT_F {
                    left: (layout.minimize_rect.left - 148.0 * scale).max(layout.divider_x + 6.0 * scale),
                    top: layout.minimize_rect.top,
                    right: layout.minimize_rect.left - 6.0 * scale,
                    bottom: layout.minimize_rect.bottom,
                };
                let fg = self.palette.foreground;
                self.set_raw_color(fg[0], fg[1], fg[2], 0.68 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &tip_w,
                        &tf.screen_time_dur,
                        &tip_rc,
                        &self.accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }

        // Right pane: 3 synced lyric lines or dimmed status text.
        if let Some(ref tf) = self.text_formats {
            let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            match state.lyrics_status {
                LyricsStatus::Loading => {
                    let utf16: Vec<u16> = tr(is_id, "Searching...", "Mencari...")
                        .encode_utf16()
                        .collect();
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
                    let utf16: Vec<u16> = tr(is_id, "Not Available", "Tidak Tersedia").encode_utf16().collect();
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
                        let utf16: Vec<u16> = tr(is_id, "Not Available", "Tidak Tersedia").encode_utf16().collect();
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

        let is_id = cfg.is_indonesian();
        let (title_text, artist_text) = if state.media.has_session {
            let t = if state.media.title.is_empty() {
                tr(is_id, "Unknown Title", "Judul Tidak Diketahui")
            } else {
                state.media.title.as_str()
            };
            let a = if state.media.artist.is_empty() {
                if state.media.is_playing {
                    tr(is_id, "Playing", "Memutar")
                } else {
                    tr(is_id, "Paused", "Dijeda")
                }
            } else {
                state.media.artist.as_str()
            };
            (t, a)
        } else {
            (
                tr(is_id, "Not Playing", "Tidak Memutar"),
                tr(is_id, "No active media session", "Tidak ada sesi media aktif"),
            )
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

    /// Draws a slim chevron toggle icon with round stroke caps:
    /// - `pinned_single == false`: upward chevron (`^`) to enable/pin one-line lyrics.
    /// - `pinned_single == true`: downward chevron (`v`) to disable one-line lyrics.
    fn draw_minimize_single_icon(
        &self,
        rect: PillRect,
        pinned_single: bool,
        scale: f32,
        alpha: f32,
    ) {
        let (cx, cy) = rect.center();
        let stroke = (1.7 * scale).max(1.2);
        let half_w = 5.0 * scale;
        let half_h = 2.8 * scale;
        let style = self.round_stroke_style.as_ref();
        let (edge_y, apex_y) = if pinned_single {
            (cy - half_h, cy + half_h)
        } else {
            (cy + half_h, cy - half_h)
        };

        self.set_accent(1.0, 1.0, 1.0, alpha);
        unsafe {
            self.d2d_ctx.DrawLine(
                Vector2 {
                    x: cx - half_w,
                    y: edge_y,
                },
                Vector2 { x: cx, y: apex_y },
                &self.accent_brush,
                stroke,
                style,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: cx, y: apex_y },
                Vector2 {
                    x: cx + half_w,
                    y: edge_y,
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
                let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
                let glow_band = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right + ear_pad,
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
                let ear_pad = (pill.width() * 0.14).max(24.0);
                let bg_rc = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: pill.top,
                    right: pill.right + ear_pad,
                    bottom: pill.bottom,
                };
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
                let ear_pad = (pill.width() * 0.14).max(24.0);
                let bg_rc = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: pill.top,
                    right: pill.right + ear_pad,
                    bottom: pill.bottom,
                };
                unsafe {
                    self.d2d_ctx.FillRectangle(&bg_rc, &brush);
                }
            }
        }
    }

    /// Wide, ultra-soft warm yellow ambient radial glows for Root Home:
    /// 1) Centered on the Lycoduck mascot on the left, and
    /// 2) Complementary soft glow radiating from the right corner (6-stop smooth falloff to `0.0`).
    fn draw_home_duck_ambient_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        cx: f32,
        cy: f32,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let rgb = [0xFB as f32 / 255.0, 0xBF as f32 / 255.0, 0x24 as f32 / 255.0];
        let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
        let glow_rect = D2D_RECT_F {
            left: pill.left - ear_pad,
            top: pill.top,
            right: pill.right + ear_pad,
            bottom: pill.bottom,
        };

        let draw_soft_radial = |gx: f32, gy: f32, rx: f32, ry: f32, peak_alpha: f32| {
            if peak_alpha <= 0.002 {
                return;
            }
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.20,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.68 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.42,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.38 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.64,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.17 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.84,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.05 },
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: 0.0 },
                },
            ];
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: gx, y: gy },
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
                    unsafe {
                        self.d2d_ctx.FillRectangle(&glow_rect, &radial_brush);
                    }
                }
            }
        };

        // 1) Warm duck glow on the left
        draw_soft_radial(
            cx,
            cy,
            (pill.width() * 0.56).max(150.0 * scale),
            (pill.height() * 1.15).max(130.0 * scale),
            (if is_light { 0.10 } else { 0.16 }) * alpha,
        );

        // 2) Complementary warm yellow glow radiating softly from the right corner
        draw_soft_radial(
            pill.right - 14.0 * scale,
            pill.bottom - 18.0 * scale,
            (pill.width() * 0.54).max(150.0 * scale),
            (pill.height() * 0.96).max(115.0 * scale),
            (if is_light { 0.09 } else { 0.14 }) * alpha,
        );
    }

    /// Smooth top & bottom ambient auras for Home sub-views (Wi-Fi, Bluetooth, Audio),
    /// defaulting to Blue (`#3B82F6`) and automatically tracking `cfg.lyco_palet` from `lyco-settings`.
    fn draw_home_subview_top_bottom_aura(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        rgb: [f32; 3],
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let cx = (pill.left + pill.right) * 0.5;
        let ear_pad = (24.0 * scale).max(pill.width() * 0.14);

        let draw_edge_glow = |cy: f32, rx: f32, ry: f32, peak: f32, top: f32, bottom: f32| {
            let peak_alpha = peak * alpha;
            if peak_alpha <= 0.002 {
                return;
            }
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.22,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.68 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.46,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.37 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.70,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.15 },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.88,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: peak_alpha * 0.04 },
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: D2D1_COLOR_F { r: rgb[0], g: rgb[1], b: rgb[2], a: 0.0 },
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
                        left: pill.left - ear_pad,
                        top,
                        right: pill.right + ear_pad,
                        bottom,
                    };
                    unsafe {
                        self.d2d_ctx.FillRectangle(&glow_rect, &radial_brush);
                    }
                }
            }
        };

        // Top ambient glow (brighter yet smooth)
        let top_rx = (pill.width() * 0.68).max(96.0 * scale);
        let top_ry = (pill.height() * 0.56).max(56.0 * scale);
        draw_edge_glow(
            pill.top - 8.0 * scale,
            top_rx,
            top_ry,
            if is_light { 0.13 } else { 0.20 },
            pill.top,
            (pill.top + top_ry).min(pill.bottom),
        );

        // Bottom ambient glow (brighter yet smooth)
        let bot_rx = (pill.width() * 0.72).max(100.0 * scale);
        let bot_ry = (pill.height() * 0.66).max(66.0 * scale);
        draw_edge_glow(
            pill.bottom + 8.0 * scale,
            bot_rx,
            bot_ry,
            if is_light { 0.15 } else { 0.24 },
            (pill.bottom - bot_ry).max(pill.top),
            pill.bottom,
        );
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
                let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
                let glow_rect = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right + ear_pad,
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
                let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
                let glow_band = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right + ear_pad,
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
            tr.hovered_hit == Some(TranslateHit::SourceLabel)
                || tr.open_dropdown == Some(crate::notch::translate::TranslateDropdown::Source),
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
            tr.hovered_hit == Some(TranslateHit::TargetLabel)
                || tr.open_dropdown == Some(crate::notch::translate::TranslateDropdown::Target),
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

        let is_id = cfg.is_indonesian();
        if tr.input_text.is_empty() {
            let placeholder: Vec<u16> = self::tr(
                is_id,
                "Type or paste text to translate\u{2026}",
                "Ketik atau tempel teks untuk diterjemahkan\u{2026}",
            )
            .encode_utf16()
            .collect();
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
                self.translate_input_max_scroll_px.set(max_scroll);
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
                let wide: Vec<u16> = self::tr(is_id, "Translating\u{2026}", "Menerjemahkan\u{2026}")
                    .encode_utf16()
                    .collect();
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
                    self.translate_output_max_scroll_px.set(max_scroll);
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
        let copy_label: Vec<u16> = if copied_fresh {
            self::tr(is_id, "Copied", "Disalin")
        } else {
            self::tr(is_id, "Copy", "Salin")
        }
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
        let footer_w: Vec<u16> = self::tr(
            is_id,
            "Translated by Gemini \u{00B7} Ctrl+Z undo \u{00B7} Ctrl+Shift+Z redo",
            "Diterjemahkan oleh Gemini \u{00B7} Ctrl+Z urung \u{00B7} Ctrl+Shift+Z ulang",
        )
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
                let min_thumb_h = (12.0 * scale).min(track_h);
                let thumb_h = safe_clamp_f32(
                    (visible_rows as f32 / total as f32) * track_h,
                    min_thumb_h,
                    track_h,
                );
                let frac = safe_clamp_f32(scroll_px / max_scroll_px.max(1.0), 0.0, 1.0);
                let thumb_top = track_top + frac * (track_h - thumb_h).max(0.0);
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
        label_hovered: bool,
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

        if label_hovered {
            let inset = 2.0 * scale;
            let h_rect = PillRect {
                left: label_rect.left + inset,
                top: label_rect.top + inset,
                right: (label_rect.right - inset).max(label_rect.left + inset),
                bottom: (label_rect.bottom - inset).max(label_rect.top + inset),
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
        let lang_w: Vec<u16> = lang_name.encode_utf16().collect();
        self.set_raw_color(
            fg[0],
            fg[1],
            fg[2],
            (if label_hovered { 1.0 } else { 0.92 }) * alpha,
        );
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
    /// Clean procedural Direct2D document or folder glyph shown for non-image file cards
    /// while the local shell icon loads or if no shell icon is available.
    fn draw_clip_file_fallback_glyph(
        &self,
        cx: f32,
        cy: f32,
        is_folder: bool,
        scale: f32,
        alpha: f32,
    ) {
        let s = scale;
        if is_folder {
            let tab = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - 12.0 * s,
                    top: cy - 9.5 * s,
                    right: cx - 2.0 * s,
                    bottom: cy - 4.0 * s,
                },
                radiusX: 2.0 * s,
                radiusY: 2.0 * s,
            };
            let body = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - 12.0 * s,
                    top: cy - 6.0 * s,
                    right: cx + 12.0 * s,
                    bottom: cy + 9.5 * s,
                },
                radiusX: 3.0 * s,
                radiusY: 3.0 * s,
            };
            self.set_raw_color(0.96, 0.76, 0.34, 0.78 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&tab, &self.accent_brush);
            }
            self.set_raw_color(0.98, 0.80, 0.40, 0.90 * alpha);
            unsafe {
                self.d2d_ctx.FillRoundedRectangle(&body, &self.accent_brush);
            }
            return;
        }
        // Clean folded-corner document tile.
        let doc = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 9.5 * s,
                top: cy - 12.0 * s,
                right: cx + 9.5 * s,
                bottom: cy + 12.0 * s,
            },
            radiusX: 2.5 * s,
            radiusY: 2.5 * s,
        };
        self.set_accent(1.0, 1.0, 1.0, 0.14 * alpha);
        unsafe {
            self.d2d_ctx.FillRoundedRectangle(&doc, &self.accent_brush);
        }
        self.set_accent(1.0, 1.0, 1.0, 0.46 * alpha);
        unsafe {
            self.d2d_ctx.DrawRoundedRectangle(
                &doc,
                &self.accent_brush,
                (1.1 * s).max(1.0),
                None,
            );
            let st = self.round_stroke_style.as_ref();
            self.d2d_ctx.DrawLine(
                Vector2 { x: cx - 5.2 * s, y: cy - 4.0 * s },
                Vector2 { x: cx + 5.2 * s, y: cy - 4.0 * s },
                &self.accent_brush,
                (1.15 * s).max(1.0),
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: cx - 5.2 * s, y: cy + 0.5 * s },
                Vector2 { x: cx + 5.2 * s, y: cy + 0.5 * s },
                &self.accent_brush,
                (1.15 * s).max(1.0),
                st,
            );
            self.d2d_ctx.DrawLine(
                Vector2 { x: cx - 5.2 * s, y: cy + 5.0 * s },
                Vector2 { x: cx + 2.0 * s, y: cy + 5.0 * s },
                &self.accent_brush,
                (1.15 * s).max(1.0),
                st,
            );
        }
    }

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

    /// Builds the filled notch silhouette and rim border path, smoothly morphing between:
    /// - `hanging_t = 1.0`: docked hardware notch with concave top ears fused to `pill.top`,
    /// - `hanging_t = 0.0`: detached 4-corner rounded floating pill.
    ///
    /// Returns `(fill_geo, border_geo, ear_r)` so the caller can size the layer `contentBounds`
    /// to include both concave ears.
    fn build_notch_geometries(
        &self,
        pill: PillRect,
        dpi_scale: f32,
        animated_bottom_r_px: f32,
        stroke_px: f32,
        hanging_t: f32,
    ) -> Result<(ID2D1PathGeometry, ID2D1PathGeometry, f32), String> {
        let w = pill.width();
        let h = pill.height();

        let expand_factor = ((h - 34.0 * dpi_scale) / (116.0 * dpi_scale)).clamp(0.0, 1.0);
        let target_ear_r = (11.0 + 5.0 * expand_factor) * dpi_scale;
        // Clamp ear radius proportionally to the active pill height & width so short alert pills
        // (e.g. Timer Done 52 DIP, Compact 34 DIP) keep a clean vertical side wall without pinching.
        let full_ear_r = target_ear_r.min(h * 0.28).min(w * 0.10);
        let full_pill_r = animated_bottom_r_px.min(h * 0.5).min(w * 0.5);

        let t = hanging_t.clamp(0.0, 1.0);
        let (ear_r, top_r) = if t >= 0.5 {
            let ear_t = (t - 0.5) * 2.0;
            (full_ear_r * ear_t, 0.0)
        } else {
            let round_t = (0.5 - t) * 2.0;
            (0.0, full_pill_r * round_t)
        };

        let max_bottom_r = if ear_r > 0.05 {
            // Reserve at least ~20% vertical side wall between concave top ear and bottom corner.
            (h - ear_r - (h * 0.18).max(4.0 * dpi_scale)).max(4.0 * dpi_scale)
        } else {
            (h - top_r).max(2.0)
        };
        let bottom_r = animated_bottom_r_px.min(max_bottom_r).min(w * 0.45);

        let fill_geo = create_notch_path(
            &self.gpu,
            pill.left,
            pill.top,
            pill.right,
            pill.bottom,
            ear_r,
            top_r,
            bottom_r,
            true,
        )?;

        let half_stroke = stroke_px * 0.5;
        let inset_left = pill.left + half_stroke;
        let inset_top = if ear_r > 0.05 {
            pill.top
        } else {
            pill.top + half_stroke
        };
        let inset_right = (pill.right - half_stroke).max(inset_left + 1.0);
        let inset_bottom = (pill.bottom - half_stroke).max(inset_top + 1.0);
        let inset_top_r = (top_r - half_stroke).max(0.0);
        let inset_bottom_r = (bottom_r - half_stroke).max(1.0);

        let border_geo = create_notch_path(
            &self.gpu,
            inset_left,
            inset_top,
            inset_right,
            inset_bottom,
            ear_r,
            inset_top_r,
            inset_bottom_r,
            false,
        )?;

        Ok((fill_geo, border_geo, ear_r))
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

    /// Smooth 5-stop blue-indigo bottom ambient aura for Ask Gemini, matching the
    /// soft banding-free falloff curve and gentle alpha profile of the Timer focal glow.
    fn draw_ask_gemini_ambient_glow(
        &self,
        cfg: &NotchConfig,
        pill: PillRect,
        scale: f32,
        alpha: f32,
    ) {
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let peak_alpha = (if is_light { 0.14 } else { 0.22 }) * alpha;
        if peak_alpha <= 0.003 {
            return;
        }

        let cx = (pill.left + pill.right) * 0.5;
        let cy = pill.bottom + 8.0 * scale;
        let rx = (pill.width() * 0.68).max(160.0 * scale);
        let ry = (pill.height() * 0.95).max(88.0 * scale);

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
                position: 0.25,
                color: D2D1_COLOR_F {
                    r: 0.30,
                    g: 0.46,
                    b: 0.98,
                    a: peak_alpha * 0.62,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.50,
                color: D2D1_COLOR_F {
                    r: 0.34,
                    g: 0.40,
                    b: 0.96,
                    a: peak_alpha * 0.30,
                },
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: D2D1_COLOR_F {
                    r: 0.38,
                    g: 0.35,
                    b: 0.95,
                    a: peak_alpha * 0.09,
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
                let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
                let glow_rect = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: (pill.bottom - ry).max(pill.top),
                    right: pill.right + ear_pad,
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
            let missing_api_key = !cfg.has_configured_gemini_api_key();
            let is_id = cfg.is_indonesian();
            let placeholder_str = if missing_api_key {
                tr(
                    is_id,
                    "API key not set \u{2014} add in Settings \u{2192} Integrations (stored locally & private).",
                    "API key belum diatur \u{2014} tambahkan di Settings \u{2192} Integrations (disimpan lokal & private).",
                )
            } else {
                tr(is_id, "Ask anything...", "Tanya apa saja...")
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
                    let cx_px = safe_clamp_f32(
                        in_box.left + caret_x,
                        in_box.left,
                        (in_box.right - 1.0).max(in_box.left),
                    );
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

        let is_id = cfg.is_indonesian();
        let thinking_w: Vec<u16> = tr(is_id, "Thinking...", "Berpikir...")
            .encode_utf16()
            .collect();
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
                let min_thumb_h = (18.0 * scale).min(track_h);
                let thumb_h = safe_clamp_f32(
                    (view_h / total_h.max(1.0)) * track_h,
                    min_thumb_h,
                    track_h,
                );
                let ratio = safe_clamp_f32(scroll_y / max_scroll.max(1.0), 0.0, 1.0);
                let thumb_top = view.top + 4.0 * scale + ratio * (track_h - thumb_h).max(0.0);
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

        let footer_w: Vec<u16> = tr(
            cfg.is_indonesian(),
            "Press Enter to send \u{00B7} Shift+Enter for newline",
            "Tekan Enter untuk kirim \u{00B7} Shift+Enter baris baru",
        )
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
                let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
                let glow_rect = D2D_RECT_F {
                    left: pill.left - ear_pad,
                    top: pill.top,
                    right: pill.right + ear_pad,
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
        if !cfg.lyco_palet.is_disabled() {
            let breath_phase =
                (state.whatsapp_toast_breath_secs / WHATSAPP_TOAST_BREATH_CYCLE_SECS)
                    * std::f32::consts::TAU;
            // Gentle breathing range: 70%..=100% of peak aura opacity (no harsh blink).
            let breath = 0.70 + 0.30 * (0.5 + 0.5 * breath_phase.sin());
            let wa_peak = (if is_light { 0.18 } else { 0.28 }) * alpha * breath;
            self.draw_toast_ambient_glow(pill, [0.145, 0.827, 0.400], wa_peak, scale);
        }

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
            let ear_pad = (24.0 * scale).max(pill.width() * 0.14);
            let hover_rc = D2D_RECT_F {
                left: pill.left - ear_pad,
                top: pill.top,
                right: pill.right + ear_pad,
                bottom: pill.bottom,
            };
            self.set_raw_color(fg[0], fg[1], fg[2], 0.06 * alpha);
            unsafe {
                self.d2d_ctx.FillRectangle(&hover_rc, &self.accent_brush);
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

    /// Renders the flat, borderless left-extend System Monitor panel (`CPU`, `Memory`, `Disk`, `GPU`).
    fn draw_sysmon_panel(
        &self,
        state: &NotchState,
        is_light: bool,
        panel: PillRect,
        scale: f32,
        alpha: f32,
        tf: &CachedTextFormats,
    ) {
        if alpha <= 0.01 || panel.width() < 24.0 * scale {
            return;
        }
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        let snap = &state.sysmon;

        // Calm header: "System" flush left.
        let hdr_rect = D2D_RECT_F {
            left: panel.left,
            top: panel.top,
            right: panel.right,
            bottom: panel.top + 22.0 * scale,
        };
        let hdr_w: Vec<u16> = "System".encode_utf16().collect();
        self.set_raw_color(fg[0], fg[1], fg[2], 0.90 * alpha);
        unsafe {
            self.d2d_ctx.DrawText(
                &hdr_w,
                &tf.title,
                &hdr_rect,
                &self.accent_brush,
                text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let mem_sub = if snap.memory_total_gb > 0.1 {
            format!("{:.1} / {:.0} GB", snap.memory_used_gb, snap.memory_total_gb)
        } else {
            String::new()
        };
        let gpu_sub = if snap.gpu_label.is_empty() {
            "GPU".to_owned()
        } else {
            snap.gpu_label.clone()
        };

        let metrics: [(&str, Option<f32>, &str, [f32; 3]); 4] = [
            ("CPU", snap.cpu_percent, "", [0.357, 0.608, 1.000]),
            ("Memory", snap.memory_percent, &mem_sub, [0.204, 0.827, 0.600]),
            ("Disk", snap.disk_percent, &snap.disk_detail, [0.961, 0.620, 0.043]),
            ("GPU", snap.gpu_percent, &gpu_sub, [0.655, 0.545, 0.980]),
        ];

        let list_top = panel.top + 28.0 * scale;
        let avail_h = (panel.bottom - list_top).max(80.0 * scale);
        let row_gap = 6.0 * scale;
        let row_h = ((avail_h - row_gap * 3.0) / 4.0).max(24.0 * scale);
        let track_alpha = if is_light { 0.10 } else { 0.09 };
        let bar_h = 3.0 * scale;

        for (i, (label, pct_opt, detail, accent)) in metrics.iter().enumerate() {
            let y0 = list_top + (i as f32) * (row_h + row_gap);
            let top_line_h = 14.0 * scale;

            // Left metric label
            let lbl_rect = D2D_RECT_F {
                left: panel.left,
                top: y0,
                right: (panel.right - 42.0 * scale).max(panel.left + 20.0 * scale),
                bottom: y0 + top_line_h,
            };
            let lbl_w: Vec<u16> = label.encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.90 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &lbl_w,
                    &tf.spotlight_title,
                    &lbl_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Right-aligned percentage (or "—" while warming up / unavailable)
            let pct_str = match pct_opt {
                Some(p) => format!("{:.0}%", p.clamp(0.0, 100.0)),
                None => "\u{2014}".to_owned(),
            };
            let pct_rect = D2D_RECT_F {
                left: (panel.right - 44.0 * scale).max(panel.left),
                top: y0,
                right: panel.right,
                bottom: y0 + top_line_h,
            };
            let pct_w: Vec<u16> = pct_str.encode_utf16().collect();
            self.set_raw_color(fg[0], fg[1], fg[2], 0.94 * alpha);
            unsafe {
                self.d2d_ctx.DrawText(
                    &pct_w,
                    &tf.screen_time_dur,
                    &pct_rect,
                    &self.accent_brush,
                    text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Optional compact detail line (e.g. "9.8 / 16 GB", "C: 182 GB free", "dGPU · RTX 4060")
            let bar_y = if !detail.is_empty() {
                let det_rect = D2D_RECT_F {
                    left: panel.left,
                    top: y0 + top_line_h + 1.0 * scale,
                    right: panel.right,
                    bottom: y0 + top_line_h + 13.0 * scale,
                };
                let det_w: Vec<u16> = detail.encode_utf16().collect();
                self.set_raw_color(sec[0], sec[1], sec[2], 0.62 * alpha);
                unsafe {
                    self.d2d_ctx.DrawText(
                        &det_w,
                        &tf.spotlight_subtitle,
                        &det_rect,
                        &self.accent_brush,
                        text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                (y0 + top_line_h + 15.0 * scale).min(y0 + row_h - bar_h - 1.0 * scale)
            } else {
                (y0 + top_line_h + 5.0 * scale).min(y0 + row_h - bar_h - 1.0 * scale)
            };

            // Thin flat progress bar track + accent fill
            let track_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: panel.left,
                    top: bar_y,
                    right: panel.right,
                    bottom: bar_y + bar_h,
                },
                radiusX: bar_h * 0.5,
                radiusY: bar_h * 0.5,
            };
            self.set_raw_color(fg[0], fg[1], fg[2], track_alpha * alpha);
            unsafe {
                self.d2d_ctx
                    .FillRoundedRectangle(&track_rr, &self.accent_brush);
            }

            let frac = pct_opt.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let fill_w = (panel.width() * frac).max(if frac > 0.005 { bar_h } else { 0.0 });
            if fill_w > 0.5 {
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: panel.left,
                        top: bar_y,
                        right: (panel.left + fill_w).min(panel.right),
                        bottom: bar_y + bar_h,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                };
                self.set_raw_color(accent[0], accent[1], accent[2], 0.88 * alpha);
                unsafe {
                    self.d2d_ctx
                        .FillRoundedRectangle(&fill_rr, &self.accent_brush);
                }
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

        let layout = ScreenTimePaneLayout::compute(pill, state, scale);
        let is_light = cfg.effective_theme() == NotchTheme::Light;
        let fg = self.palette.foreground;
        let sec = self.palette.secondary;
        let others_rgb = if is_light {
            [0.45, 0.48, 0.54]
        } else {
            [0.58, 0.61, 0.67]
        };
        let text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP;

        // ── 0. EXPANDABLE RIGHT PANEL: System Monitor (CPU, Memory, Disk, GPU) ──
        let sm_t = safe_clamp_f32(state.sysmon_progress, 0.0, 1.0);
        if sm_t > 0.01 && layout.sysmon_panel_rect.width() > 6.0 * scale {
            let sm_alpha = alpha * ease_out_cubic(sm_t);
            let clip_rc = to_d2d_rect(layout.sysmon_panel_rect);
            unsafe {
                self.d2d_ctx
                    .PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            self.draw_sysmon_panel(state, is_light, layout.sysmon_panel_rect, scale, sm_alpha, tf);
            unsafe {
                self.d2d_ctx.PopAxisAlignedClip();
            }
        }

        // Gather Top 5 + Others data for Today
        let (total_secs, all_apps) = state.activity.summary_for(ActivityRange::Today);

        let is_id = cfg.is_indonesian();
        // ── 1. CLEAN HEADER: "Activity" / "Aktivitas" flush left + System Monitor pulse icon toggle on right ──
        let title_w: Vec<u16> = tr(is_id, "Activity", "Aktivitas")
            .encode_utf16()
            .collect();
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

        // Minimalist pulse/activity waveform toggle button for System Monitor left-extend panel.
        let btn_hovered =
            state.hovered_screen_time_hit == Some(super::state::ScreenTimeHit::ToggleSysMon);
        let btn_active = state.show_sysmon;
        let (bcx, bcy) = layout.sysmon_btn_rect.center();
        if btn_hovered || btn_active {
            let r = layout.sysmon_btn_rect.width() * 0.5;
            let fill_a = if btn_active {
                if btn_hovered { 0.18 } else { 0.13 }
            } else {
                0.09
            };
            self.set_raw_color(fg[0], fg[1], fg[2], fill_a * alpha);
            unsafe {
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: bcx, y: bcy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &self.accent_brush,
                );
            }
        }
        let icon_a = if btn_active {
            0.96
        } else if btn_hovered {
            0.88
        } else {
            0.54
        } * alpha;
        self.set_raw_color(fg[0], fg[1], fg[2], icon_a);
        let st = self.round_stroke_style.as_ref();
        let sw = (1.35 * scale).max(1.0);
        let pts = [
            Vector2 { x: bcx - 6.0 * scale, y: bcy },
            Vector2 { x: bcx - 3.2 * scale, y: bcy },
            Vector2 { x: bcx - 1.5 * scale, y: bcy - 4.5 * scale },
            Vector2 { x: bcx + 1.2 * scale, y: bcy + 4.2 * scale },
            Vector2 { x: bcx + 3.0 * scale, y: bcy },
            Vector2 { x: bcx + 6.0 * scale, y: bcy },
        ];
        unsafe {
            for seg in pts.windows(2) {
                self.d2d_ctx
                    .DrawLine(seg[0], seg[1], &self.accent_brush, sw, st);
            }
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
            let empty_w: Vec<u16> = tr(
                is_id,
                "No activity recorded yet",
                "Belum ada aktivitas tercatat",
            )
            .encode_utf16()
            .collect();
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
                "\u{25CF} {} \u{00B7} {} ({others_pct}%)",
                tr(is_id, "Others", "Lainnya"),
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
        BatteryDisplayMode::Icon | BatteryDisplayMode::None => ((2.0 * scale).max(1.4), 2.2 * scale),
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
        BatteryDisplayMode::None => 0.0,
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

fn create_top_wrapped_trimmed_text_format(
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

#[allow(clippy::too_many_arguments)]
fn create_notch_path(
    gpu: &SharedGpuContext,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    ear_r: f32,
    top_r: f32,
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

    let c = 1.0 - BEZIER_KAPPA;

    unsafe {
        if ear_r > 0.05 {
            // Hanging / morphing concave top-ears silhouette anchored at `y = top`.
            let end_mode = if filled {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            };

            sink.BeginFigure(Vector2 { x: left - ear_r, y: top }, begin_mode);

            // Top-left concave bezel ear flare: (left - ear_r, top) -> (left, top + ear_r)
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 {
                    x: left - ear_r * c,
                    y: top,
                },
                point2: Vector2 {
                    x: left,
                    y: top + ear_r * c,
                },
                point3: Vector2 {
                    x: left,
                    y: top + ear_r,
                },
            });

            // Left vertical edge
            sink.AddLine(Vector2 {
                x: left,
                y: (bottom - bottom_r).max(top + ear_r),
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
                    y: (bottom - bottom_r).max(top + ear_r),
                },
            });

            // Right vertical edge
            sink.AddLine(Vector2 {
                x: right,
                y: top + ear_r,
            });

            // Top-right concave bezel ear flare: (right, top + ear_r) -> (right + ear_r, top)
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 {
                    x: right,
                    y: top + ear_r * c,
                },
                point2: Vector2 {
                    x: right + ear_r * c,
                    y: top,
                },
                point3: Vector2 {
                    x: right + ear_r,
                    y: top,
                },
            });

            sink.EndFigure(end_mode);
        } else {
            // Morphing convex top-corners phase (`ear_r == 0`, `top_r` smoothly growing to `pill_r`).
            let h = (bottom - top).max(1.0);
            let w = (right - left).max(1.0);
            let tr = top_r.clamp(0.0, (h * 0.5).min(w * 0.5));
            let br = bottom_r.clamp(0.0, (h - tr).max(0.0).min(w * 0.5));

            sink.BeginFigure(Vector2 { x: left + tr, y: top }, begin_mode);

            // Top horizontal edge
            sink.AddLine(Vector2 {
                x: (right - tr).max(left + tr),
                y: top,
            });

            // Top-right convex corner
            if tr > 0.05 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 {
                        x: right - tr * c,
                        y: top,
                    },
                    point2: Vector2 {
                        x: right,
                        y: top + tr * c,
                    },
                    point3: Vector2 {
                        x: right,
                        y: top + tr,
                    },
                });
            }

            // Right vertical edge
            sink.AddLine(Vector2 {
                x: right,
                y: (bottom - br).max(top + tr),
            });

            // Bottom-right convex corner
            if br > 0.05 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 {
                        x: right,
                        y: bottom - br * c,
                    },
                    point2: Vector2 {
                        x: right - br * c,
                        y: bottom,
                    },
                    point3: Vector2 {
                        x: right - br,
                        y: bottom,
                    },
                });
            }

            // Bottom horizontal edge
            sink.AddLine(Vector2 {
                x: (left + br).min(right - br),
                y: bottom,
            });

            // Bottom-left convex corner
            if br > 0.05 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 {
                        x: left + br * c,
                        y: bottom,
                    },
                    point2: Vector2 {
                        x: left,
                        y: bottom - br * c,
                    },
                    point3: Vector2 {
                        x: left,
                        y: (bottom - br).max(top + tr),
                    },
                });
            }

            // Left vertical edge
            sink.AddLine(Vector2 {
                x: left,
                y: top + tr,
            });

            // Top-left convex corner
            if tr > 0.05 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 {
                        x: left,
                        y: top + tr * c,
                    },
                    point2: Vector2 {
                        x: left + tr * c,
                        y: top,
                    },
                    point3: Vector2 {
                        x: left + tr,
                        y: top,
                    },
                });
            }

            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }

        sink.Close()
            .map_err(|err| format!("ID2D1GeometrySink::Close failed: {err}"))?;
    }

    Ok(path)
}

/// Computes an aspect-preserving centered destination rectangle inside `bounds`.
fn fit_aspect_rect(bounds: PillRect, src_w: u32, src_h: u32) -> PillRect {
    if src_w == 0 || src_h == 0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / src_w as f32).min(bounds.height() / src_h as f32);
    let draw_w = src_w as f32 * scale;
    let draw_h = src_h as f32 * scale;
    let left = bounds.left + (bounds.width() - draw_w) * 0.5;
    let top = bounds.top + (bounds.height() - draw_h) * 0.5;
    PillRect {
        left,
        top,
        right: left + draw_w,
        bottom: top + draw_h,
    }
}

fn asset_search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                roots.push(parent.to_path_buf());
                if let Some(grandparent) = parent.parent() {
                    roots.push(grandparent.to_path_buf());
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if !roots.contains(&cwd) {
            roots.push(cwd);
        }
    }
    roots
}

/// Candidate disk paths for a relative asset path under exe / workspace roots.
fn lycoduck_rel_candidates(rel_path: &str) -> Vec<PathBuf> {
    asset_search_roots()
        .into_iter()
        .map(|root| root.join(rel_path))
        .collect()
}

/// Pure-CPU WebP decoding + RGBA -> premultiplied BGRA conversion executed on the background worker thread.
fn decode_webp_sheet_cpu(mode: LycoduckMode, bytes: &[u8]) -> Option<DecodedWebpSheet> {
    if bytes.is_empty() {
        return None;
    }
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (sheet_w, sheet_h) = decoder.dimensions();
    let cols = LYCODUCK_GRID_COLS;
    let rows = LYCODUCK_GRID_ROWS;
    if sheet_w < cols || sheet_h < rows {
        return None;
    }
    let has_alpha = decoder.has_alpha();
    let out_size = decoder.output_buffer_size()?;
    let mut raw = vec![0u8; out_size];
    decoder.read_image(&mut raw).ok()?;

    let pixel_count = (sheet_w as usize).checked_mul(sheet_h as usize)?;
    let bgra_len = pixel_count.checked_mul(4)?;
    let bgra = if has_alpha {
        if raw.len() < bgra_len {
            return None;
        }
        // Convert RGBA -> premultiplied BGRA in-place to avoid allocating a second 60 MiB buffer.
        for px in raw[..bgra_len].chunks_exact_mut(4) {
            let r = px[0] as u32;
            let g = px[1] as u32;
            let b = px[2] as u32;
            let a = px[3] as u32;
            px[0] = ((b * a + 127) / 255) as u8;
            px[1] = ((g * a + 127) / 255) as u8;
            px[2] = ((r * a + 127) / 255) as u8;
        }
        raw.truncate(bgra_len);
        raw.shrink_to_fit();
        raw
    } else {
        let rgb_len = pixel_count.checked_mul(3)?;
        if raw.len() < rgb_len {
            return None;
        }
        let mut out = vec![0u8; bgra_len];
        for (src, dst) in raw[..rgb_len].chunks_exact(3).zip(out.chunks_exact_mut(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        drop(raw);
        out
    };

    let frame_w = sheet_w / cols;
    let frame_h = sheet_h / rows;
    if frame_w == 0 || frame_h == 0 {
        return None;
    }
    let total_frames = (cols as usize).saturating_mul(rows as usize);
    if total_frames == 0 {
        return None;
    }

    // Compute tight union non-transparent bounding box across all frames inside `[0..frame_w) × [0..frame_h)`
    // so transparent padding is stripped without clipping the jump peak or feet.
    let mut min_x = frame_w;
    let mut min_y = frame_h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    if has_alpha {
        for y in 0..sheet_h {
            let local_y = y % frame_h;
            let row_off = (y as usize) * (sheet_w as usize) * 4;
            for x in 0..sheet_w {
                let a = bgra[row_off + (x as usize) * 4 + 3];
                if a > 8 {
                    let local_x = x % frame_w;
                    if local_x < min_x {
                        min_x = local_x;
                    }
                    if local_x > max_x {
                        max_x = local_x;
                    }
                    if local_y < min_y {
                        min_y = local_y;
                    }
                    if local_y > max_y {
                        max_y = local_y;
                    }
                }
            }
        }
    }
    let (crop_x, crop_y, crop_w, crop_h) = if min_x <= max_x && min_y <= max_y {
        let cx = min_x.saturating_sub(1);
        let cy = min_y.saturating_sub(1);
        let cw = (max_x.saturating_add(2).min(frame_w)).saturating_sub(cx).max(1);
        let ch = (max_y.saturating_add(2).min(frame_h)).saturating_sub(cy).max(1);
        (cx, cy, cw, ch)
    } else {
        (0, 0, frame_w, frame_h)
    };

    Some(DecodedWebpSheet {
        mode,
        bgra,
        width: sheet_w,
        height: sheet_h,
        cols,
        total_frames,
        frame_w,
        frame_h,
        crop_x,
        crop_y,
        crop_w,
        crop_h,
    })
}

/// Creates a left-aligned, vertically centered wrapped text format with character ellipsis
/// trimming (used for expanded lyrics so long lines wrap cleanly up to 2 lines without overflow).
fn create_wrapped_trimmed_text_format(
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
            font_size_px.max(6.0),
            w!("en-US"),
        )
    }
    .ok()?;
    unsafe {
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        if let Ok(ellipsis) = factory.CreateEllipsisTrimmingSign(&format) {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = format.SetTrimming(&trimming, &ellipsis);
        }
    }
    Some(format)
}

/// Creates a single-line, left-aligned, vertically centered text format WITHOUT ellipsis trimming
/// so horizontal marquee scrolling can measure and render the full unconstrained lyric width.
fn create_untrimmed_single_line_text_format(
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
            font_size_px.max(6.0),
            w!("en-US"),
        )
    }
    .ok()?;
    unsafe {
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    Some(format)
}

/// Background worker thread decoding Clipboard image thumbnails via WIC (with `image-webp`
/// fallback for `.webp`) and local shell icons via `SHGetFileInfoW` without blocking the UI thread.
fn clip_thumb_worker_loop(
    notify_hwnd_raw: isize,
    req_rx: Receiver<ClipThumbReq>,
    res_tx: Sender<DecodedClipThumb>,
) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let wic: Option<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();

    while let Ok(req) = req_rx.recv() {
        let (bgra, is_photo) = if req.is_image {
            let decoded = wic
                .as_ref()
                .and_then(|w| decode_clip_image_wic(w, &req.path, 220))
                .or_else(|| decode_clip_webp_fallback(&req.path, 220));
            if decoded.is_some() {
                (decoded, true)
            } else {
                let icon = wic
                    .as_ref()
                    .and_then(|w| extract_clip_shell_icon_bgra(w, &req.path));
                (icon, false)
            }
        } else {
            let icon = wic
                .as_ref()
                .and_then(|w| extract_clip_shell_icon_bgra(w, &req.path));
            (icon, false)
        };

        if res_tx
            .send(DecodedClipThumb {
                key: req.key,
                bgra,
                is_photo,
            })
            .is_ok()
            && notify_hwnd_raw != 0
        {
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(notify_hwnd_raw as *mut c_void)),
                    WM_APP_NOTCH_CLIP_THUMB_READY,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    if com_ok {
        unsafe { CoUninitialize() };
    }
}

fn decode_clip_image_wic(
    wic: &IWICImagingFactory,
    path: &std::path::Path,
    max_dim: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let decoder = unsafe {
        wic.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }
    .ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    unsafe { frame.GetSize(&mut src_w, &mut src_h) }.ok()?;
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let (dst_w, dst_h) = if src_w.max(src_h) > max_dim {
        let scale = max_dim as f32 / src_w.max(src_h) as f32;
        (
            ((src_w as f32 * scale).round() as u32).max(1),
            ((src_h as f32 * scale).round() as u32).max(1),
        )
    } else {
        (src_w, src_h)
    };

    let source: IWICBitmapSource = if dst_w != src_w || dst_h != src_h {
        let scaler = unsafe { wic.CreateBitmapScaler() }.ok()?;
        unsafe { scaler.Initialize(&frame, dst_w, dst_h, WICBitmapInterpolationModeFant) }.ok()?;
        scaler.into()
    } else {
        frame.into()
    };

    let converter = unsafe { wic.CreateFormatConverter() }.ok()?;
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .ok()?;

    let stride = dst_w.checked_mul(4)?;
    let byte_len = (stride as usize).checked_mul(dst_h as usize)?;
    let mut buf = vec![0u8; byte_len];
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut buf) }.ok()?;
    Some((buf, dst_w, dst_h))
}

fn decode_clip_webp_fallback(
    path: &std::path::Path,
    max_dim: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    let is_webp = path
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("webp"));
    if !is_webp {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (src_w, src_h) = decoder.dimensions();
    if src_w == 0 || src_h == 0 || src_w > 16384 || src_h > 16384 {
        return None;
    }
    let has_alpha = decoder.has_alpha();
    let bpp = if has_alpha { 4usize } else { 3usize };
    let mut raw = vec![0u8; (src_w as usize).checked_mul(src_h as usize)?.checked_mul(bpp)?];
    decoder.read_image(&mut raw).ok()?;

    let (dst_w, dst_h) = if src_w.max(src_h) > max_dim {
        let scale = max_dim as f32 / src_w.max(src_h) as f32;
        (
            ((src_w as f32 * scale).round() as u32).max(1),
            ((src_h as f32 * scale).round() as u32).max(1),
        )
    } else {
        (src_w, src_h)
    };
    let mut bgra = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for y in 0..dst_h {
        let sy = ((y as u64 * src_h as u64) / dst_h as u64).min(src_h as u64 - 1) as usize;
        for x in 0..dst_w {
            let sx = ((x as u64 * src_w as u64) / dst_w as u64).min(src_w as u64 - 1) as usize;
            let si = (sy * src_w as usize + sx) * bpp;
            let di = (y as usize * dst_w as usize + x as usize) * 4;
            let r = raw[si] as u16;
            let g = raw[si + 1] as u16;
            let b = raw[si + 2] as u16;
            let a = if has_alpha { raw[si + 3] as u16 } else { 255 };
            bgra[di] = ((b * a + 127) / 255) as u8;
            bgra[di + 1] = ((g * a + 127) / 255) as u8;
            bgra[di + 2] = ((r * a + 127) / 255) as u8;
            bgra[di + 3] = a as u8;
        }
    }
    Some((bgra, dst_w, dst_h))
}

fn extract_clip_shell_icon_bgra(
    wic: &IWICImagingFactory,
    path: &std::path::Path,
) -> Option<(Vec<u8>, u32, u32)> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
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
    let wic_bmp = unsafe { wic.CreateBitmapFromHICON(shfi.hIcon) }.ok();
    let _ = unsafe { DestroyIcon(shfi.hIcon) };
    let wic_bmp = wic_bmp?;
    let mut w = 0u32;
    let mut h = 0u32;
    unsafe { wic_bmp.GetSize(&mut w, &mut h) }.ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let converter = unsafe { wic.CreateFormatConverter() }.ok()?;
    unsafe {
        converter.Initialize(
            &wic_bmp,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .ok()?;
    let stride = w.checked_mul(4)?;
    let mut buf = vec![0u8; (stride as usize).checked_mul(h as usize)?];
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut buf) }.ok()?;
    Some((buf, w, h))
}

/// Candidate paths for the static fallback icon (`assets/icons/icon.png`).
fn lycoduck_static_candidates() -> Vec<PathBuf> {
    asset_search_roots()
        .into_iter()
        .map(|root| root.join("assets/icons/icon.png"))
        .collect()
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

