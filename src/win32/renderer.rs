use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::path::Path;
use std::rc::Rc;

use windows::Win32::Foundation::{
    CloseHandle, DXGI_STATUS_OCCLUDED, GENERIC_READ, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1BitmapBrush1,
    ID2D1DeviceContext, ID2D1Image, ID2D1LinearGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface,
    IDXGISwapChain1,
};

use super::gpu_context::SharedGpuContext;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapScaler, IWICBitmapSource,
    IWICFormatConverter, IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GCLP_HICON, GetClassLongPtrW, GetSystemMetrics, GetWindowThreadProcessId, HICON,
    ICON_BIG, ICON_SMALL2, IsWindow, SM_CXSCREEN, SM_CYSCREEN, SMTO_ABORTIFHUNG,
    SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageTimeoutW,
    SystemParametersInfoW, WM_GETICON,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR, w};

use crate::win32::desktops::VirtualDesktopState;
use crate::win32::enum_windows::WindowEntry;
use crate::win32::thumbnail::DwmThumbnail;

/// Shared Floating Dock layout constants in Device-Independent Pixels (DIPs).
pub const BASE_MARGIN_LEFT_DIP: f32 = 18.0;
pub const BASE_CARD_GAP_DIP: f32 = 14.0;
pub const LIST_PADDING_Y_DIP: f32 = 18.0;

/// Maximum unmagnified bounding box for each aspect-ratio-fitted live thumbnail (`thumb_rect`).
pub const MAX_THUMB_WIDTH_DIP: f32 = 264.0;
pub const MAX_THUMB_HEIGHT_DIP: f32 = 132.0;

/// Compact 16:9 fallback dimensions when a window cannot provide a live DWM thumbnail (e.g. UIPI).
pub const FALLBACK_THUMB_WIDTH_DIP: f32 = 224.0;
pub const FALLBACK_THUMB_HEIGHT_DIP: f32 = 126.0;

/// Compact floating title pill geometry positioned directly beneath `thumb_rect`.
pub const TITLE_PILL_GAP_DIP: f32 = 5.0;
pub const TITLE_PILL_HEIGHT_DIP: f32 = 22.0;
const TITLE_PILL_CORNER_RADIUS_DIP: f32 = 6.0;

/// Dock magnification constants at `emphasis = 1.0`.
pub const EMPHASIS_SCALE_GAIN: f32 = 0.20; // 1.00x -> 1.20x (~+9% over prior 1.10x)
pub const EMPHASIS_SHIFT_X_DIP: f32 = 24.0; // +24.0 DIP rightward pop so selected card stands out clearly

/// Total horizontal travel distance in DIPs so magnified thumbnails + shadows clear the left edge at `0.0`.
pub const SLIDE_TRAVEL_X_DIP: f32 = 360.0;

/// Horizontal dark gradient scrim drawn behind the left app-switcher strip (`BackdropStyle` ready).
pub const STRIP_SCRIM_COLOR_R: f32 = 0.0;
pub const STRIP_SCRIM_COLOR_G: f32 = 0.0;
pub const STRIP_SCRIM_COLOR_B: f32 = 0.0;
pub const STRIP_SCRIM_PEAK_ALPHA: f32 = 0.60; // ~153 / 255 at left edge (x = 0)
pub const STRIP_SCRIM_WIDTH_FRAC: f32 = 0.32; // fades smoothly to 0 alpha at 32% of screen width

const THUMB_SHADOW_RADIUS_DIP: f32 = 2.0;
const THUMB_ACTIVE_BORDER_STROKE_DIP: f32 = 1.25;
const THUMB_SELECTED_BORDER_STROKE_DIP: f32 = 2.0;
const FALLBACK_BOX_RADIUS_DIP: f32 = 4.0;
const SHADOW_CULL_MARGIN_DIP: f32 = 24.0;
const MAX_DRAW_ORDER_SLOTS: usize = 32;

/// Per-frame computed DIP geometry of a borderless floating window preview (`thumb_rect`)
/// paired with its separate compact floating title pill (`pill_rect`), before `slide_offset_x_dip`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardLayoutDip {
    pub thumb_left: f32,
    pub thumb_top: f32,
    pub thumb_right: f32,
    pub thumb_bottom: f32,
    pub pill_left: f32,
    pub pill_top: f32,
    pub pill_right: f32,
    pub pill_bottom: f32,
    pub emphasis: f32,
    pub scale: f32,
}

impl CardLayoutDip {
    pub const fn thumb_rect(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.thumb_left,
            top: self.thumb_top,
            right: self.thumb_right,
            bottom: self.thumb_bottom,
        }
    }

    pub const fn pill_rect(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.pill_left,
            top: self.pill_top,
            right: self.pill_right,
            bottom: self.pill_bottom,
        }
    }

    /// Combined top edge of the floating item (`thumb_rect` + gap + `pill_rect`).
    pub const fn item_top(&self) -> f32 {
        self.thumb_top
    }

    /// Combined bottom edge of the floating item (`thumb_rect` + gap + `pill_rect`).
    pub const fn item_bottom(&self) -> f32 {
        self.pill_bottom
    }

    /// Checks whether pointer coordinates `(local_x_dip, y_dip)` (already shifted by
    /// `-slide_offset_x_dip`) fall inside `thumb_rect`, the thin bridge gap, or `pill_rect`.
    pub fn contains_local_point(&self, local_x_dip: f32, y_dip: f32) -> bool {
        let min_x = self.thumb_left.min(self.pill_left);
        let max_x = self.thumb_right.max(self.pill_right);
        local_x_dip >= min_x
            && local_x_dip <= max_x
            && y_dip >= self.thumb_top
            && y_dip <= self.pill_bottom
    }
}

/// Single floating window entry binding metadata with an optional live DWM thumbnail.
pub struct SwitcherCard {
    pub entry: WindowEntry,
    pub thumbnail: Option<DwmThumbnail>,
}

/// Interactive target inside the GNOME Overview bottom Virtual Desktop strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopStripTarget {
    Desktop(usize),
    AddDesktop,
}

/// Computed DIP pill rectangle and target identity for one item in the bottom Desktop Strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesktopStripPill {
    pub rect: D2D_RECT_F,
    pub target: DesktopStripTarget,
}

/// Computes horizontally centered Virtual Desktop pills (`Desktop 1`, `Desktop 2`, ...) plus
/// a trailing `+` pill positioned at the TOP right beneath the Search Bar pill.
pub fn compute_desktop_strip_pills(
    overlay_w_dip: f32,
    search_bar_bottom_dip: f32,
    workspace_top_dip: f32,
    desktop_count: usize,
) -> Vec<DesktopStripPill> {
    const PILL_H: f32 = 26.0;
    const DEFAULT_DESKTOP_W: f32 = 104.0;
    const ADD_BTN_W: f32 = 30.0;
    const GAP: f32 = 8.0;

    let count = desktop_count.max(1);
    let band_h = (workspace_top_dip - search_bar_bottom_dip).max(PILL_H);
    let pill_h = PILL_H.min((band_h - 6.0).max(20.0));
    let top = search_bar_bottom_dip + ((band_h - pill_h) * 0.5).max(4.0);
    let bottom = top + pill_h;

    let max_bar_w = (overlay_w_dip - 64.0).max(160.0);
    let total_gaps = (count as f32) * GAP;
    let avail_for_desktops = (max_bar_w - ADD_BTN_W - total_gaps).max(56.0);
    let desktop_w = (avail_for_desktops / (count as f32))
        .min(DEFAULT_DESKTOP_W)
        .max(56.0);

    let total_w = (count as f32) * desktop_w + ADD_BTN_W + total_gaps;
    let mut x = ((overlay_w_dip - total_w) * 0.5).max(16.0);

    let mut pills = Vec::with_capacity(count + 1);
    for idx in 0..count {
        pills.push(DesktopStripPill {
            rect: D2D_RECT_F {
                left: x,
                top,
                right: x + desktop_w,
                bottom,
            },
            target: DesktopStripTarget::Desktop(idx),
        });
        x += desktop_w + GAP;
    }

    pills.push(DesktopStripPill {
        rect: D2D_RECT_F {
            left: x,
            top,
            right: x + ADD_BTN_W,
            bottom,
        },
        target: DesktopStripTarget::AddDesktop,
    });

    pills
}

/// Hit-tests pointer coordinates `(x_dip, y_dip)` against the Overview top Desktop Strip.
pub fn hit_test_desktop_strip(
    pills: &[DesktopStripPill],
    x_dip: f32,
    y_dip: f32,
) -> Option<DesktopStripTarget> {
    pills.iter().find_map(|pill| {
        if x_dip >= pill.rect.left
            && x_dip <= pill.rect.right
            && y_dip >= pill.rect.top
            && y_dip <= pill.rect.bottom
        {
            Some(pill.target)
        } else {
            None
        }
    })
}

/// macOS-style Bottom App Pill Dock constants (in DIPs).
pub const APP_DOCK_BASE_ICON_SIZE_DIP: f32 = 34.0;
pub const APP_DOCK_MAX_ICON_SIZE_DIP: f32 = 48.0;
pub const APP_DOCK_INFLUENCE_RADIUS_DIP: f32 = 90.0;
pub const APP_DOCK_PROXIMITY_Y_DIP: f32 = 24.0;

/// Single open-application icon slot inside the GNOME Overview bottom App Pill Dock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppDockItem {
    pub card_index: usize,
    pub icon_rect: D2D_RECT_F,
    pub hit_rect: D2D_RECT_F,
    pub rest_center_x: f32,
}

/// Computed DIP geometry of the bottom-center GNOME App Pill Dock.
#[derive(Debug, Clone, Default)]
pub struct AppDockLayout {
    pub container_rect: D2D_RECT_F,
    pub items: Vec<AppDockItem>,
}

impl AppDockLayout {
    /// Returns `true` if `(x_dip, y_dip)` falls inside the pill container or any lifted
    /// magnified icon's hit box.
    pub fn contains_point(&self, x_dip: f32, y_dip: f32) -> bool {
        if self.items.is_empty() {
            return false;
        }
        let in_pill = x_dip >= self.container_rect.left
            && x_dip <= self.container_rect.right
            && y_dip >= self.container_rect.top
            && y_dip <= self.container_rect.bottom;
        in_pill || self.hit_test_item(x_dip, y_dip).is_some()
    }

    /// Returns `true` if `(x_dip, y_dip)` is within the vertical & horizontal proximity band
    /// that activates macOS Dock magnification.
    pub fn is_in_magnification_zone(&self, x_dip: f32, y_dip: f32) -> bool {
        if self.items.is_empty() {
            return false;
        }
        x_dip >= self.container_rect.left - APP_DOCK_INFLUENCE_RADIUS_DIP * 0.5
            && x_dip <= self.container_rect.right + APP_DOCK_INFLUENCE_RADIUS_DIP * 0.5
            && y_dip >= self.container_rect.top - APP_DOCK_PROXIMITY_Y_DIP
            && y_dip <= self.container_rect.bottom + APP_DOCK_PROXIMITY_Y_DIP
    }

    /// Hit-tests `(x_dip, y_dip)` against each magnified icon's bounding rect.
    pub fn hit_test_item(&self, x_dip: f32, y_dip: f32) -> Option<usize> {
        self.items.iter().find_map(|item| {
            if x_dip >= item.hit_rect.left
                && x_dip <= item.hit_rect.right
                && y_dip >= item.hit_rect.top
                && y_dip <= item.hit_rect.bottom
            {
                Some(item.card_index)
            } else {
                None
            }
        })
    }
}

/// Computes the dynamic bottom-aligned macOS-style App Pill Dock centered in the bottom margin
/// of `rcWork`:
/// - Stable container pill height (`base_size + 20.0` = `54.0 DIP`), `corner_radius = 20.0 DIP`.
/// - Dynamic container width adapting to `sum(base_size * scales[i]) + gaps + 2 * pad_x`.
/// - Icons are bottom-aligned on a fixed baseline so magnified icons lift smoothly above the pill.
pub fn compute_app_dock_layout(
    overlay_w_dip: f32,
    overlay_h_dip: f32,
    workspace_bottom_dip: f32,
    scales: &[f32],
) -> AppDockLayout {
    let card_count = scales.len();
    if card_count == 0 {
        return AppDockLayout::default();
    }

    const PAD_X: f32 = 16.0;
    const GAP: f32 = 12.0;
    const BASE_SIZE: f32 = APP_DOCK_BASE_ICON_SIZE_DIP;
    const PILL_H: f32 = BASE_SIZE + 20.0; // 54.0 DIP stable pill height

    let bottom_band = (overlay_h_dip - workspace_bottom_dip).max(PILL_H);
    let pill_h = PILL_H.min((bottom_band - 4.0).max(44.0));
    let pill_bottom = (overlay_h_dip - 6.0).max(workspace_bottom_dip + pill_h);
    let pill_top = pill_bottom - pill_h;
    // Fixed baseline leaves 12 DIP below each icon for the running indicator dot.
    let icon_baseline_y = pill_bottom - 12.0;

    let max_dock_w = (overlay_w_dip - 48.0).max(120.0);
    let max_content_w = (max_dock_w - 2.0 * PAD_X).max(40.0);

    let rest_total_w =
        (card_count as f32) * BASE_SIZE + ((card_count.saturating_sub(1)) as f32) * GAP;
    let rest_shrink = (max_content_w / rest_total_w).min(1.0);
    let rest_icon_w = (BASE_SIZE * rest_shrink).max(20.0);
    let rest_gap = (GAP * rest_shrink).max(6.0);
    let rest_content_w =
        (card_count as f32) * rest_icon_w + ((card_count.saturating_sub(1)) as f32) * rest_gap;
    let rest_start_x = ((overlay_w_dip - (rest_content_w + 2.0 * PAD_X)) * 0.5).max(16.0) + PAD_X;

    let mut raw_scaled_sum = 0.0_f32;
    for &s in scales {
        let clamped_s = if s.is_finite() { s.clamp(1.0, 2.0) } else { 1.0 };
        raw_scaled_sum += BASE_SIZE * clamped_s;
    }
    let raw_total_w = raw_scaled_sum + ((card_count.saturating_sub(1)) as f32) * GAP;
    let shrink = (max_content_w / raw_total_w).min(1.0);
    let gap = (GAP * shrink).max(6.0);
    let content_w = raw_scaled_sum * shrink + ((card_count.saturating_sub(1)) as f32) * gap;

    let dock_w = content_w + 2.0 * PAD_X;
    let dock_left = ((overlay_w_dip - dock_w) * 0.5).max(16.0);
    let container_rect = D2D_RECT_F {
        left: dock_left,
        top: pill_top,
        right: dock_left + dock_w,
        bottom: pill_bottom,
    };

    let mut x = dock_left + PAD_X;
    let mut items = Vec::with_capacity(card_count);
    for (card_index, &s) in scales.iter().enumerate() {
        let clamped_s = if s.is_finite() { s.clamp(1.0, 2.0) } else { 1.0 };
        let icon_size = (BASE_SIZE * clamped_s * shrink).max(20.0);
        let icon_bottom = icon_baseline_y;
        let icon_top = icon_bottom - icon_size;

        let icon_rect = D2D_RECT_F {
            left: x,
            top: icon_top,
            right: x + icon_size,
            bottom: icon_bottom,
        };
        let half_gap = gap * 0.5;
        let hit_rect = D2D_RECT_F {
            left: (x - half_gap).max(container_rect.left),
            top: icon_top.min(container_rect.top),
            right: (x + icon_size + half_gap).min(container_rect.right),
            bottom: container_rect.bottom,
        };
        let rest_center_x =
            rest_start_x + (card_index as f32) * (rest_icon_w + rest_gap) + rest_icon_w * 0.5;

        items.push(AppDockItem {
            card_index,
            icon_rect,
            hit_rect,
            rest_center_x,
        });
        x += icon_size + gap;
    }

    AppDockLayout {
        container_rect,
        items,
    }
}

/// Single outgoing DWM thumbnail + physical destination rect rendered in a Dual-Swap frame.
pub struct DualSwapOutgoingRenderItem<'a> {
    pub thumb: &'a DwmThumbnail,
    pub rect_px: RECT,
    pub opacity: u8,
}

/// Per-card rendering data for one frame of GNOME-Style Overview (`OpeningOverview` /
/// `Overview` / `ClosingOverview`).
#[derive(Debug, Clone, Copy)]
pub struct OverviewRenderItem {
    pub thumb_rect_px: RECT,
    pub thumb_rect_dip: D2D_RECT_F,
    pub pill_rect_dip: D2D_RECT_F,
    pub opacity: u8,
    pub emphasis: f32,
    pub is_selected: bool,
    pub visible: bool,
}

/// Result of presenting a frame to the swapchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentOutcome {
    Presented,
    Occluded,
}

/// GPU compositing pipeline:
/// `D3D11Device` -> `IDXGISwapChain1 (PREMULTIPLIED)` -> `DirectComposition` -> `Direct2D` + `DirectWrite`.
///
/// Field declaration order enforces safe RAII drop ordering.
pub struct GpuRenderer {
    icon_cache: HashMap<isize, Option<ID2D1Bitmap1>>,
    wallpaper_brush: Option<ID2D1BitmapBrush1>,
    wallpaper_bitmap: Option<ID2D1Bitmap1>,
    wallpaper_path: Option<String>,
    scrim_brush: ID2D1SolidColorBrush,
    strip_scrim_brush: ID2D1LinearGradientBrush,
    switcher_scrim_enabled: bool,
    shadow_brush: ID2D1SolidColorBrush,
    fallback_fill_brush: ID2D1SolidColorBrush,
    thumb_border_brush: ID2D1SolidColorBrush,
    title_pill_brush: ID2D1SolidColorBrush,
    title_pill_border_brush: ID2D1SolidColorBrush,
    badge_fill_brush: ID2D1SolidColorBrush,
    text_title_brush: ID2D1SolidColorBrush,
    text_muted_brush: ID2D1SolidColorBrush,
    title_text_format: IDWriteTextFormat,
    badge_text_format: IDWriteTextFormat,
    search_placeholder_format: IDWriteTextFormat,
    search_query_format: IDWriteTextFormat,
    _dwrite_factory: IDWriteFactory,
    target_bitmap: std::cell::RefCell<Option<ID2D1Bitmap1>>,
    swap_chain_shrunk: std::cell::Cell<bool>,
    d2d_context: ID2D1DeviceContext,
    _dcomp_visual: IDCompositionVisual,
    dcomp_target: IDCompositionTarget,
    swap_chain: IDXGISwapChain1,
    width_px: u32,
    height_px: u32,
    dpi: u32,
    gpu: Rc<SharedGpuContext>,
}

impl GpuRenderer {
    pub fn new(
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: u32,
        gpu: Rc<SharedGpuContext>,
    ) -> Result<Self, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi = dpi.max(48);

        // Start with a tiny 16×16 idle swapchain (~2 KiB instead of 16–63 MiB fullscreen)
        // while keeping `dcomp_visual` bound; `ensure_swap_chain_ready()` lazily expands to
        // `self.width_px × self.height_px` on the first active frame.
        let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 16,
            Height: 16,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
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

        // SAFETY: Creates a DirectComposition flip-model swapchain with premultiplied alpha.
        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("CreateSwapChainForComposition failed: {err}"))?;

        // SAFETY: Binds the composition swapchain to `hwnd` via DirectComposition visual tree.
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
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))?;

        // SAFETY: Creates per-window Direct2D device context from the shared Direct2D device.
        let d2d_context: ID2D1DeviceContext =
            unsafe { gpu.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|err| format!("ID2D1Device::CreateDeviceContext failed: {err}"))?;

        unsafe {
            d2d_context.SetDpi(dpi as f32, dpi as f32);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // SAFETY: Initializes DirectWrite factory and prefers `Segoe UI Variable Text` (Windows 11)
        // with automatic fallback to `Segoe UI`.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("DWriteCreateFactory failed: {err}"))?;
        let ui_font_family = resolve_ui_font_family(&dwrite_factory);
        let title_text_format = create_trimmed_text_format(
            &dwrite_factory,
            ui_font_family,
            12.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let badge_text_format = create_trimmed_text_format(
            &dwrite_factory,
            ui_font_family,
            9.5,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let search_placeholder_format = create_trimmed_text_format(
            &dwrite_factory,
            ui_font_family,
            13.0,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let search_query_format = create_trimmed_text_format(
            &dwrite_factory,
            ui_font_family,
            13.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        let scrim_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 12.0 / 255.0,
                g: 12.0 / 255.0,
                b: 16.0 / 255.0,
                a: 0.80,
            },
        )?;
        let strip_scrim_brush = create_strip_scrim_gradient_brush(&d2d_context)?;
        let shadow_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.08,
            },
        )?;
        let fallback_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 20.0 / 255.0,
                g: 20.0 / 255.0,
                b: 24.0 / 255.0,
                a: 0.80,
            },
        )?;
        let thumb_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.55,
            },
        )?;
        let title_pill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 18.0 / 255.0,
                g: 18.0 / 255.0,
                b: 22.0 / 255.0,
                a: 0.82,
            },
        )?;
        let title_pill_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.12,
            },
        )?;
        let badge_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.14,
            },
        )?;
        let text_title_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.96,
                g: 0.97,
                b: 0.99,
                a: 0.96,
            },
        )?;
        let text_muted_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.78,
                g: 0.81,
                b: 0.86,
                a: 0.72,
            },
        )?;

        tracing::info!(
            width_px,
            height_px,
            dpi,
            "Initialized Pure Floating Thumbnail DirectComposition + Direct2D + DirectWrite pipeline"
        );

        let renderer = Self {
            icon_cache: HashMap::new(),
            wallpaper_brush: None,
            wallpaper_bitmap: None,
            wallpaper_path: None,
            scrim_brush,
            strip_scrim_brush,
            switcher_scrim_enabled: true,
            shadow_brush,
            fallback_fill_brush,
            thumb_border_brush,
            title_pill_brush,
            title_pill_border_brush,
            badge_fill_brush,
            text_title_brush,
            text_muted_brush,
            title_text_format,
            badge_text_format,
            search_placeholder_format,
            search_query_format,
            _dwrite_factory: dwrite_factory,
            target_bitmap: std::cell::RefCell::new(None),
            swap_chain_shrunk: std::cell::Cell::new(true),
            d2d_context,
            _dcomp_visual: dcomp_visual,
            dcomp_target,
            swap_chain,
            width_px,
            height_px,
            dpi,
            gpu,
        };
        // Lazy-load the desktop wallpaper only when Overview is actually opened
        // (and release it on close) to avoid holding ~8–33 MiB of GPU/D2D memory while idle.
        Ok(renderer)
    }

    /// Releases the cached desktop wallpaper `ID2D1Bitmap1` and `ID2D1BitmapBrush1`
    /// when Overview closes so GPU/private memory is returned while idle.
    pub fn release_wallpaper_cache(&mut self) {
        if self.wallpaper_bitmap.is_some() || self.wallpaper_brush.is_some() {
            self.wallpaper_brush = None;
            self.wallpaper_bitmap = None;
            self.wallpaper_path = None;
            tracing::debug!("Released Overview desktop wallpaper cache from GPU");
        }
    }

    /// Checks the active Windows desktop wallpaper path and decodes it via WIC into a cached
    /// `ID2D1Bitmap1` + `ID2D1BitmapBrush1` only on first load or when the wallpaper path changes.
    pub fn refresh_wallpaper_cache(&mut self) {
        let resolved_path = resolve_desktop_wallpaper_path();
        if resolved_path == self.wallpaper_path {
            return;
        }

        self.wallpaper_brush = None;
        self.wallpaper_bitmap = None;
        self.wallpaper_path = resolved_path.clone();

        let Some(path) = resolved_path else {
            tracing::debug!("No desktop wallpaper file found; Overview workspace card will use #1c1c22 fallback");
            return;
        };

        let screen_w = (unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32).max(self.width_px);
        let screen_h = (unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32).max(self.height_px);

        match load_wallpaper_bitmap_wic(&self.d2d_context, &path, screen_w, screen_h) {
            Ok((bitmap, brush)) => {
                tracing::info!(path = %path, "Loaded and cached Windows desktop wallpaper for Overview");
                self.wallpaper_bitmap = Some(bitmap);
                self.wallpaper_brush = Some(brush);
            }
            Err(err) => {
                tracing::warn!(
                    path = %path,
                    error = %err,
                    "Failed to decode desktop wallpaper via WIC; falling back to #1c1c22 surface"
                );
            }
        }
    }

    /// Extracts and caches `ID2D1Bitmap1` application icons (via `WM_GETICON` -> `GCLP_HICON` ->
    /// `SHGetFileInfoW` -> WIC `CreateBitmapFromHICON`) for all `hwnds` not yet present in cache.
    pub fn warm_window_icons(&mut self, hwnds: &[HWND]) {
        // Always evict closed HWNDs immediately so `ID2D1Bitmap1` textures never accumulate;
        // if cache still exceeds 64 live windows, trim strictly to the current active `hwnds` set.
        self.icon_cache.retain(|&key, _| {
            hwnds.iter().any(|h| (h.0 as isize) == key)
                || unsafe { IsWindow(Some(HWND(key as *mut c_void))) }.as_bool()
        });
        if self.icon_cache.len() > 64 {
            self.icon_cache
                .retain(|&key, _| hwnds.iter().any(|h| (h.0 as isize) == key));
        }

        for &hwnd in hwnds {
            let key = hwnd.0 as isize;
            if key == 0 || self.icon_cache.contains_key(&key) {
                continue;
            }
            let bitmap = extract_window_hicon(hwnd)
                .and_then(|icon| hicon_to_d2d_bitmap(&self.d2d_context, icon.hicon()).ok());
            self.icon_cache.insert(key, bitmap);
        }
    }

    pub fn set_switcher_scrim_enabled(&mut self, enabled: bool) {
        self.switcher_scrim_enabled = enabled;
    }

    pub fn viewport_width_dip(&self) -> f32 {
        let scale = (self.dpi as f32) / 96.0;
        (self.width_px as f32) / scale
    }

    pub fn viewport_height_dip(&self) -> f32 {
        let scale = (self.dpi as f32) / 96.0;
        (self.height_px as f32) / scale
    }

    pub const fn dpi_scale(&self) -> f32 {
        (self.dpi as f32) / 96.0
    }

    /// Shrinks the hidden overlay swapchain down to 16×16 (~2 KiB instead of 16–63 MiB),
    /// drops the wallpaper cache, and trims the shared DXGI device while keeping
    /// `dcomp_visual` bound for sub-millisecond reactivation.
    pub fn shrink_for_idle(&mut self) {
        self.release_wallpaper_cache();
        self.icon_cache.clear();
        if self.swap_chain_shrunk.get() {
            self.gpu.trim();
            return;
        }
        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        *self.target_bitmap.borrow_mut() = None;
        if let Err(err) = unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                16,
                16,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        } {
            tracing::debug!(error = %err, "OverlayRenderer shrink_for_idle ResizeBuffers(16x16) skipped");
            return;
        }
        self.swap_chain_shrunk.set(true);
        let _ = self.commit_composition();
        self.gpu.trim();
        tracing::debug!("Shrunk idle OverlayRenderer swapchain to 16x16 and trimmed DXGI device");
    }

    /// Lazily restores the overlay swapchain from its 16×16 idle state to `width_px × height_px`
    /// right before rendering an active Alt+Tab or Overview frame.
    fn ensure_swap_chain_ready(&self) -> Result<(), String> {
        if !self.swap_chain_shrunk.get() && self.target_bitmap.borrow().is_some() {
            return Ok(());
        }
        let w = self.width_px.max(1);
        let h = self.height_px.max(1);
        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        *self.target_bitmap.borrow_mut() = None;
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                w,
                h,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(|err| format!("IDXGISwapChain1::ResizeBuffers({w}x{h}) restore failed: {err}"))?;
        let bitmap = create_target_bitmap(&self.d2d_context, &self.swap_chain, self.dpi)?;
        unsafe { self.d2d_context.SetTarget(&bitmap) };
        *self.target_bitmap.borrow_mut() = Some(bitmap);
        self.swap_chain_shrunk.set(false);
        Ok(())
    }

    /// Dynamically resizes the DXGI swapchain buffers (`width_px × height_px`), releasing the
    /// Direct2D backbuffer target beforehand and committing DirectComposition afterward.
    pub fn resize(&mut self, width_px: u32, height_px: u32) -> Result<(), String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        if self.swap_chain_shrunk.get() {
            // Keep the swapchain shrunk while hidden; record target dimensions for next open.
            self.width_px = width_px;
            self.height_px = height_px;
            return Ok(());
        }
        if self.width_px == width_px && self.height_px == height_px {
            return Ok(());
        }

        // Must release all Direct2D references to the backbuffer before `ResizeBuffers`.
        // SAFETY: Unbinds and drops `ID2D1Bitmap1` before resizing swapchain buffers.
        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        *self.target_bitmap.borrow_mut() = None;

        // SAFETY: All buffer references have been released.
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width_px,
                height_px,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(|err| format!("IDXGISwapChain1::ResizeBuffers({width_px}x{height_px}) failed: {err}"))?;

        let bitmap = create_target_bitmap(&self.d2d_context, &self.swap_chain, self.dpi)?;
        unsafe { self.d2d_context.SetTarget(&bitmap) };
        *self.target_bitmap.borrow_mut() = Some(bitmap);

        self.width_px = width_px;
        self.height_px = height_px;
        self.commit_composition()?;
        Ok(())
    }

    /// Resizes the swapchain buffers and updates DPI when the overlay moves to a monitor
    /// with a different scaling factor.
    pub fn resize_with_dpi(&mut self, width_px: u32, height_px: u32, dpi: u32) -> Result<(), String> {
        let dpi = dpi.max(48);
        if self.dpi != dpi {
            self.dpi = dpi;
            unsafe { self.d2d_context.SetDpi(dpi as f32, dpi as f32) };
            // Force target bitmap recreation with updated DPI even if pixel dimensions match.
            self.width_px = 0;
        }
        self.resize(width_px, height_px)
    }

    /// Renders pure borderless floating window previews (`thumb_rect` shadow + optional active
    /// hairline border + separate compact floating title pill underneath), updates live DWM
    /// thumbnails, and presents via `Present(0, 0)` + `IDCompositionDevice::Commit()`, optionally
    /// synchronizing to the display's native refresh rate (`60/120/144Hz+`) via `DwmFlush()`.
    pub fn render_frame(
        &self,
        slide_progress: f32,
        cards: &[SwitcherCard],
        layouts: &[CardLayoutDip],
        selected_index: Option<usize>,
        focus_index: Option<usize>,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_h_dip = (self.height_px as f32) / scale;
        let slide_offset_x_dip = compute_slide_offset_x_dip(slide_progress);
        let slide_alpha = slide_progress.clamp(0.0, 1.0);

        let count = cards.len().min(layouts.len()).min(MAX_DRAW_ORDER_SLOTS);

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let draw_text_opts =
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

        // Zero-allocation stack draw order sorted ascending by `(is_focus, emphasis)` so the
        // focused item renders last with its soft shadow cleanly layered above neighbors.
        let mut draw_order_buf = [0usize; MAX_DRAW_ORDER_SLOTS];
        let mut draw_count = 0usize;
        for idx in 0..count {
            let l = &layouts[idx];
            if l.thumb_right.max(l.pill_right) + slide_offset_x_dip + SHADOW_CULL_MARGIN_DIP > 0.0
                && l.item_bottom() + SHADOW_CULL_MARGIN_DIP > 0.0
                && l.item_top() - SHADOW_CULL_MARGIN_DIP < overlay_h_dip
            {
                draw_order_buf[draw_count] = idx;
                draw_count += 1;
            }
        }
        let draw_order = &mut draw_order_buf[..draw_count];
        draw_order.sort_unstable_by(|&a, &b| {
            let a_sel = selected_index == Some(a);
            let b_sel = selected_index == Some(b);
            match a_sel.cmp(&b_sel) {
                Ordering::Equal => {
                    let a_focus = focus_index == Some(a);
                    let b_focus = focus_index == Some(b);
                    match a_focus.cmp(&b_focus) {
                        Ordering::Equal => layouts[a]
                            .emphasis
                            .partial_cmp(&layouts[b].emphasis)
                            .unwrap_or(Ordering::Equal),
                        ord => ord,
                    }
                }
                ord => ord,
            }
        });

        self.ensure_swap_chain_ready()?;
        // SAFETY: `BeginDraw`/`EndDraw` bracket all Direct2D/DirectWrite commands on the UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            // 100% transparent backdrop piercing straight through to desktop/apps behind.
            self.d2d_context.Clear(Some(&clear_transparent));

            if slide_alpha > 0.001 {
                self.draw_left_strip_scrim(overlay_h_dip, slide_alpha);
                set_d2d_translation(&self.d2d_context, slide_offset_x_dip, 0.0);

                if cards.is_empty() && slide_offset_x_dip > -SLIDE_TRAVEL_X_DIP + 4.0 {
                    let empty_pill = D2D_RECT_F {
                        left: BASE_MARGIN_LEFT_DIP,
                        top: (overlay_h_dip * 0.5 - 16.0).max(LIST_PADDING_Y_DIP),
                        right: BASE_MARGIN_LEFT_DIP + 176.0,
                        bottom: (overlay_h_dip * 0.5 + 16.0).max(LIST_PADDING_Y_DIP + 32.0),
                    };
                    self.draw_soft_drop_shadow(empty_pill, TITLE_PILL_CORNER_RADIUS_DIP, 0.0, slide_alpha);
                    self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                        r: 18.0 / 255.0,
                        g: 18.0 / 255.0,
                        b: 22.0 / 255.0,
                        a: 0.82 * slide_alpha,
                    });
                    let rounded = D2D1_ROUNDED_RECT {
                        rect: empty_pill,
                        radiusX: TITLE_PILL_CORNER_RADIUS_DIP,
                        radiusY: TITLE_PILL_CORNER_RADIUS_DIP,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&rounded, &self.title_pill_brush);
                    self.d2d_context.DrawText(
                        w!("No open windows").as_wide(),
                        &self.badge_text_format,
                        &empty_pill,
                        &self.text_muted_brush,
                        draw_text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                } else {
                    for &idx in &*draw_order {
                        let is_selected = selected_index == Some(idx);
                        self.draw_floating_preview_item(
                            &cards[idx],
                            &layouts[idx],
                            is_selected,
                            slide_alpha,
                            draw_text_opts,
                        );
                    }
                }

                set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw failed: {err}"))?;
        }

        // Present(0, 0) + Commit() first, then apply DwmUpdateThumbnailProperties immediately,
        // and finish with 1x DwmFlush() so DirectComposition and DWM thumbnails land on the same VSync.
        let thumb_opacity = spring_progress_to_opacity(slide_progress);
        let viewport_h_px = self.height_px as i32;

        self.present_commit_update_and_flush(wait_for_vblank, || {
            for (idx, card) in cards.iter().enumerate() {
                if let Some(thumb) = &card.thumbnail {
                    if let Some(layout) = layouts.get(idx) {
                        let thumb_px = preview_slot_to_physical_rect(
                            layout.thumb_rect(),
                            slide_offset_x_dip,
                            scale,
                        );
                        thumb.update_in_slot(thumb_px, viewport_h_px, thumb_opacity);
                    } else {
                        thumb.update_in_slot(RECT::default(), viewport_h_px, 0);
                    }
                }
            }
        })
    }

    /// Renders one frame of the Stage-Manager Dual-Swap transition (`t: 0.0 -> 1.0`) across
    /// the permanent `rcWork` overlay:
    /// - Keeps the overlay backdrop **100% transparent** so the live desktop wallpaper & user
    ///   widgets remain visible naturally while inactive windows are staged off-screen.
    /// - Submits `Present(0, 0)` + `IDCompositionDevice::Commit()` followed immediately by
    ///   `DwmUpdateThumbnailProperties` (all **outgoing** windows flying simultaneously + optional
    ///   **incoming** window) and 1x `DwmFlush()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_dual_swap_frame(
        &self,
        _t: f32,
        outgoing_items: &[DualSwapOutgoingRenderItem<'_>],
        animate_incoming: bool,
        incoming_thumb: Option<&DwmThumbnail>,
        incoming_rect_px: RECT,
        incoming_opacity: u8,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            // 100% transparent backdrop so the real desktop & widgets show through cleanly.
            self.d2d_context.Clear(Some(&clear_transparent));

            // Fallback dark surface ONLY when animating an incoming elevated window with no DWM thumbnail.
            if animate_incoming && incoming_thumb.is_none() {
                let incoming_dip = D2D_RECT_F {
                    left: (incoming_rect_px.left as f32) / scale,
                    top: (incoming_rect_px.top as f32) / scale,
                    right: (incoming_rect_px.right as f32) / scale,
                    bottom: (incoming_rect_px.bottom as f32) / scale,
                };
                self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 20.0 / 255.0,
                    g: 20.0 / 255.0,
                    b: 24.0 / 255.0,
                    a: 0.90,
                });
                let fallback_rounded = D2D1_ROUNDED_RECT {
                    rect: incoming_dip,
                    radiusX: 6.0,
                    radiusY: 6.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&fallback_rounded, &self.fallback_fill_brush);
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw (dual-swap) failed: {err}"))?;
        }

        let viewport_h_px = self.height_px as i32;
        self.present_commit_update_and_flush(wait_for_vblank, || {
            for item in outgoing_items {
                item.thumb
                    .update_dest_rect(item.rect_px, viewport_h_px, item.opacity);
            }
            if animate_incoming {
                if let Some(in_thumb) = incoming_thumb {
                    in_thumb.update_dest_rect(incoming_rect_px, viewport_h_px, incoming_opacity);
                }
            }
        })
    }

    /// Renders a static BGRA freeze-frame bitmap over `target_rect_px` (in overlay client pixels)
    /// on a transparent backdrop so a Chromium window can unstage and commit its Viz D3D offset
    /// behind an identical static image with zero visual shift.
    pub fn render_freeze_frame(
        &self,
        target_rect_px: RECT,
        width: u32,
        height: u32,
        bgra: &[u8],
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let pitch = width
            .checked_mul(4)
            .ok_or_else(|| "render_freeze_frame pitch overflow".to_owned())?;
        let required_bytes = (pitch as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "render_freeze_frame buffer size overflow".to_owned())?;
        if width == 0 || height == 0 || bgra.len() < required_bytes {
            return Err(
                "render_freeze_frame received invalid dimensions or short BGRA buffer".to_owned(),
            );
        }

        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi as f32,
            dpiY: self.dpi as f32,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let size = D2D_SIZE_U { width, height };
        // SAFETY: `bgra` has at least `pitch * height` bytes in B8G8R8A8 format.
        let bitmap = unsafe {
            self.d2d_context.CreateBitmap(
                size,
                Some(bgra.as_ptr().cast::<c_void>()),
                pitch,
                &props,
            )
        }
        .map_err(|err| format!("ID2D1DeviceContext::CreateBitmap (freeze-frame) failed: {err}"))?;

        let scale = (self.dpi as f32) / 96.0;
        let dest_dip = D2D_RECT_F {
            left: (target_rect_px.left as f32) / scale,
            top: (target_rect_px.top as f32) / scale,
            right: (target_rect_px.right as f32) / scale,
            bottom: (target_rect_px.bottom as f32) / scale,
        };
        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));
            self.d2d_context.DrawBitmap(
                &bitmap,
                Some(&dest_dip),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw (freeze-frame) failed: {err}"))?;
        }

        self.present_commit_update_and_flush(wait_for_vblank, || {})
    }

    /// Renders a soft dark wake mask (`#18181B`, `alpha = opacity`) strictly over `target_rect_px`
    /// on an otherwise 100% transparent backdrop (`corner_radius = 8.0 px` when floating, `0.0 px`
    /// when maximized) and commits DirectComposition. Used while a newly restored minimized window
    /// finishes waking its GPU surface behind the overlay.
    pub fn render_wake_mask_frame(
        &mut self,
        target_rect_px: RECT,
        is_maximized: bool,
        opacity: f32,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let alpha = opacity.clamp(0.0, 1.0);
        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            if alpha > 0.001
                && target_rect_px.right > target_rect_px.left
                && target_rect_px.bottom > target_rect_px.top
            {
                let rect_dip = D2D_RECT_F {
                    left: (target_rect_px.left as f32) / scale,
                    top: (target_rect_px.top as f32) / scale,
                    right: (target_rect_px.right as f32) / scale,
                    bottom: (target_rect_px.bottom as f32) / scale,
                };
                let radius_dip = if is_maximized { 0.0 } else { 8.0 / scale };
                self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 24.0 / 255.0,
                    g: 24.0 / 255.0,
                    b: 27.0 / 255.0,
                    a: alpha,
                });
                let rounded = D2D1_ROUNDED_RECT {
                    rect: rect_dip,
                    radiusX: radius_dip,
                    radiusY: radius_dip,
                };
                self.d2d_context
                    .FillRoundedRectangle(&rounded, &self.fallback_fill_brush);
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw (wake-mask) failed: {err}"))?;
        }

        self.present_commit_update_and_flush(wait_for_vblank, || {})
    }

    /// Renders one frame of Normal Mode's subtle Pop-In transition (`stage_manager_enabled == false`):
    /// - Keeps the overlay backdrop 100% transparent so the live desktop remains undisturbed.
    /// - Quickly fades out the remaining Floating Dock strip cards (`idx != incoming_index`).
    /// - Renders ONLY `incoming` scaling from `0.97 -> 1.0` and fading `~60 -> 255` centered on its
    ///   target window bounds.
    #[allow(clippy::too_many_arguments)]
    pub fn render_pop_in_frame(
        &self,
        strip_alpha: f32,
        strip_slide_x_dip: f32,
        cards: &[SwitcherCard],
        strip_layouts: &[CardLayoutDip],
        selected_index: Option<usize>,
        focus_index: Option<usize>,
        incoming_index: usize,
        incoming_rect_px: RECT,
        incoming_opacity: u8,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_h_dip = (self.height_px as f32) / scale;
        let strip_a = strip_alpha.clamp(0.0, 1.0);
        let count = cards.len().min(strip_layouts.len()).min(MAX_DRAW_ORDER_SLOTS);

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let draw_text_opts =
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            if strip_a > 0.001 && count > 0 {
                self.draw_left_strip_scrim(overlay_h_dip, strip_a);
                let mut draw_order_buf = [0usize; MAX_DRAW_ORDER_SLOTS];
                let mut draw_count = 0usize;
                for idx in 0..count {
                    if idx == incoming_index {
                        continue;
                    }
                    let l = &strip_layouts[idx];
                    if l.thumb_right.max(l.pill_right) + strip_slide_x_dip + SHADOW_CULL_MARGIN_DIP
                        > 0.0
                        && l.item_bottom() + SHADOW_CULL_MARGIN_DIP > 0.0
                        && l.item_top() - SHADOW_CULL_MARGIN_DIP < overlay_h_dip
                    {
                        draw_order_buf[draw_count] = idx;
                        draw_count += 1;
                    }
                }
                let draw_order = &mut draw_order_buf[..draw_count];
                draw_order.sort_unstable_by(|&a, &b| {
                    let a_sel = selected_index == Some(a);
                    let b_sel = selected_index == Some(b);
                    match a_sel.cmp(&b_sel) {
                        Ordering::Equal => {
                            let a_focus = focus_index == Some(a);
                            let b_focus = focus_index == Some(b);
                            match a_focus.cmp(&b_focus) {
                                Ordering::Equal => strip_layouts[a]
                                    .emphasis
                                    .partial_cmp(&strip_layouts[b].emphasis)
                                    .unwrap_or(Ordering::Equal),
                                ord => ord,
                            }
                        }
                        ord => ord,
                    }
                });

                set_d2d_translation(&self.d2d_context, strip_slide_x_dip, 0.0);
                for &idx in &*draw_order {
                    let is_selected = selected_index == Some(idx);
                    self.draw_floating_preview_item(
                        &cards[idx],
                        &strip_layouts[idx],
                        is_selected,
                        strip_a,
                        draw_text_opts,
                    );
                }
                set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            }

            // Fallback dark surface ONLY when incoming is an elevated window with no DWM thumbnail.
            if let Some(in_card) = cards.get(incoming_index) {
                if in_card.thumbnail.is_none() {
                    let incoming_dip = D2D_RECT_F {
                        left: (incoming_rect_px.left as f32) / scale,
                        top: (incoming_rect_px.top as f32) / scale,
                        right: (incoming_rect_px.right as f32) / scale,
                        bottom: (incoming_rect_px.bottom as f32) / scale,
                    };
                    self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                        r: 20.0 / 255.0,
                        g: 20.0 / 255.0,
                        b: 24.0 / 255.0,
                        a: 0.90 * (f32::from(incoming_opacity) / 255.0),
                    });
                    let fallback_rounded = D2D1_ROUNDED_RECT {
                        rect: incoming_dip,
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&fallback_rounded, &self.fallback_fill_brush);
                }
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw (pop-in) failed: {err}"))?;
        }

        let strip_thumb_opacity = spring_progress_to_opacity(strip_a);
        let viewport_h_px = self.height_px as i32;
        self.present_commit_update_and_flush(wait_for_vblank, || {
            for (idx, card) in cards.iter().enumerate() {
                if idx == incoming_index {
                    continue;
                }
                if let Some(thumb) = &card.thumbnail {
                    if strip_thumb_opacity > 0 {
                        if let Some(layout) = strip_layouts.get(idx) {
                            let thumb_px = preview_slot_to_physical_rect(
                                layout.thumb_rect(),
                                strip_slide_x_dip,
                                scale,
                            );
                            thumb.update_in_slot(thumb_px, viewport_h_px, strip_thumb_opacity);
                        } else {
                            thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                        }
                    } else {
                        thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                    }
                }
            }
            if let Some(in_thumb) = cards.get(incoming_index).and_then(|c| c.thumbnail.as_ref()) {
                in_thumb.update_dest_rect(incoming_rect_px, viewport_h_px, incoming_opacity);
            }
        })
    }


    /// Renders one frame of GNOME-Style Overview (`OpeningOverview` / `Overview` / `ClosingOverview`):
    /// - Matte dark gray full-screen canvas (`#26262a` / `rgba(38, 38, 42, 0.96)`).
    /// - Top-center rounded Search Pill bar (`~320 x 36 DIP`) with `"Type to search..."` or live query.
    /// - Centered rounded Workspace Card (`#1c1c22`, `corner_radius = 18 DIP`, subtle border `rgba(255,255,255,0.08)`).
    /// - Visible window cards with subtle drop shadow, hover/selection border, and title pill underneath.
    /// - Single-VBlank `Present(0, 0)` + `Commit()` + `DwmUpdateThumbnailProperties` + `DwmFlush()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_overview_frame(
        &self,
        canvas_progress: f32,
        ui_alpha: f32,
        workspace_rect_dip: D2D_RECT_F,
        search_bar_rect_dip: D2D_RECT_F,
        search_query_utf16: &[u16],
        visible_match_count: usize,
        desktops: &VirtualDesktopState,
        desktop_pills: &[DesktopStripPill],
        hovered_desktop: Option<DesktopStripTarget>,
        app_dock: &AppDockLayout,
        hovered_dock_card: Option<usize>,
        cards: &[SwitcherCard],
        items: &[OverviewRenderItem],
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_w_dip = (self.width_px as f32) / scale;
        let overlay_h_dip = (self.height_px as f32) / scale;
        let canvas_p = canvas_progress.clamp(0.0, 1.0);
        let ui_a = ui_alpha.clamp(0.0, 1.0);
        let count = cards.len().min(items.len()).min(MAX_DRAW_ORDER_SLOTS);

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let draw_text_opts =
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

        let mut draw_order_buf = [0usize; MAX_DRAW_ORDER_SLOTS];
        let mut draw_count = 0usize;
        for idx in 0..count {
            if items[idx].visible {
                draw_order_buf[draw_count] = idx;
                draw_count += 1;
            }
        }
        let draw_order = &mut draw_order_buf[..draw_count];
        draw_order.sort_unstable_by(|&a, &b| {
            match items[a].is_selected.cmp(&items[b].is_selected) {
                Ordering::Equal => items[a]
                    .emphasis
                    .partial_cmp(&items[b].emphasis)
                    .unwrap_or(Ordering::Equal),
                ord => ord,
            }
        });

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            // 1. 100% solid opaque matte dark gray outer canvas (`#26262a`, alpha = 1.0 from frame 0)
            //    so real desktop windows behind the overlay never bleed through during zoom animations.
            let full_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: overlay_w_dip,
                bottom: overlay_h_dip,
            };
            self.scrim_brush.SetColor(&D2D1_COLOR_F {
                r: 38.0 / 255.0,
                g: 38.0 / 255.0,
                b: 42.0 / 255.0,
                a: 1.0,
            });
            self.d2d_context.FillRectangle(&full_rect, &self.scrim_brush);

            // 2. Animated Workspace Card: zooms smoothly from fullscreen `rcWork` (radius 0.0 at t=0.0)
            //    to the centered Workspace Card (radius 18.0 at t=1.0), matching GNOME's natural zoom-out.
            let animated_ws_rect = lerp_d2d_rect(full_rect, workspace_rect_dip, canvas_p);
            let animated_ws_radius = 18.0 * canvas_p;
            self.draw_gnome_workspace_card(animated_ws_rect, animated_ws_radius, canvas_p);

            // 3. Top-center GNOME Search Pill bar + Top Desktop Strip right below it.
            if canvas_p > 0.001 {
                let top_slide_y = -14.0 * (1.0 - canvas_p);
                let animated_search_rect = D2D_RECT_F {
                    left: search_bar_rect_dip.left,
                    top: search_bar_rect_dip.top + top_slide_y,
                    right: search_bar_rect_dip.right,
                    bottom: search_bar_rect_dip.bottom + top_slide_y,
                };
                self.draw_gnome_search_pill(
                    animated_search_rect,
                    search_query_utf16,
                    canvas_p,
                    draw_text_opts,
                );

                // 3b. Top-center Virtual Desktop strip right underneath the Search Bar.
                self.draw_gnome_desktop_strip(
                    desktops,
                    desktop_pills,
                    hovered_desktop,
                    top_slide_y,
                    canvas_p,
                    draw_text_opts,
                );
            }

            // 4. Empty state or visible Overview window card chrome inside Workspace Card.
            if (cards.is_empty() || visible_match_count == 0) && ui_a > 0.005 {
                let msg = if cards.is_empty() {
                    w!("No open windows")
                } else {
                    w!("No matching windows")
                };
                let pill_w = 216.0_f32;
                let pill_h = 34.0_f32;
                let ws_cx = (workspace_rect_dip.left + workspace_rect_dip.right) * 0.5;
                let ws_cy = (workspace_rect_dip.top + workspace_rect_dip.bottom) * 0.5;
                let empty_pill = D2D_RECT_F {
                    left: ws_cx - pill_w * 0.5,
                    top: ws_cy - pill_h * 0.5,
                    right: ws_cx + pill_w * 0.5,
                    bottom: ws_cy + pill_h * 0.5,
                };
                self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                    r: 36.0 / 255.0,
                    g: 36.0 / 255.0,
                    b: 44.0 / 255.0,
                    a: 0.85 * ui_a,
                });
                let rounded = D2D1_ROUNDED_RECT {
                    rect: empty_pill,
                    radiusX: 10.0,
                    radiusY: 10.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&rounded, &self.title_pill_brush);
                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.78,
                    g: 0.81,
                    b: 0.86,
                    a: 0.86 * ui_a,
                });
                self.d2d_context.DrawText(
                    msg.as_wide(),
                    &self.search_placeholder_format,
                    &empty_pill,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            } else {
                for &idx in &*draw_order {
                    self.draw_overview_card_chrome(&cards[idx], &items[idx], ui_a, draw_text_opts);
                }
            }

            // 5. Bottom-center macOS-magnified App Pill Dock + floating tooltip drawn AFTER
            //    the Workspace Card and window card chrome so lifted icons & tooltips never clip.
            if canvas_p > 0.001 {
                let dock_slide_y = 14.0 * (1.0 - canvas_p);
                self.draw_gnome_app_dock(
                    app_dock,
                    cards,
                    hovered_dock_card,
                    dock_slide_y,
                    canvas_p,
                    draw_text_opts,
                );
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw (overview) failed: {err}"))?;
        }

        let viewport_h_px = self.height_px as i32;
        self.present_commit_update_and_flush(wait_for_vblank, || {
            for idx in 0..count {
                if let Some(thumb) = &cards[idx].thumbnail {
                    if items[idx].visible {
                        thumb.update_dest_rect(
                            items[idx].thumb_rect_px,
                            viewport_h_px,
                            items[idx].opacity,
                        );
                    } else {
                        thumb.update_dest_rect(RECT::default(), viewport_h_px, 0);
                    }
                }
            }
        })
    }

    /// Renders one frame of `TransitioningOverview` (`t: 0.0 -> 1.0`):
    /// - Fades out the GNOME matte canvas (`#26262a`) and centered Workspace Card (`#1c1c22`)
    ///   smoothly (no D2D shadows or pills behind fast-scaling DWM thumbnails to avoid 1-frame
    ///   D2D-vs-DWM desync).
    /// - Updates all fading-out sibling thumbnails and the selected expanding thumbnail atomically
    ///   in a single VBlank cycle.
    #[allow(clippy::too_many_arguments)]
    pub fn render_overview_transition_frame(
        &self,
        canvas_alpha: f32,
        workspace_rect_dip: D2D_RECT_F,
        cards: &[SwitcherCard],
        rects_px: &[RECT],
        opacities: &[u8],
        incoming_index: usize,
        wait_for_vblank: bool,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_w_dip = (self.width_px as f32) / scale;
        let overlay_h_dip = (self.height_px as f32) / scale;
        let canvas_a = canvas_alpha.clamp(0.0, 1.0);
        let count = cards.len().min(rects_px.len()).min(opacities.len());

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        self.ensure_swap_chain_ready()?;
        // SAFETY: Direct2D command recording on the main UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            // Keep outer `#26262a` canvas 100% solid opaque while zooming the Workspace Card
            // smoothly back out to full `rcWork` (`corner_radius = 0.0`) as `canvas_a: 1.0 -> 0.0`.
            let full_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: overlay_w_dip,
                bottom: overlay_h_dip,
            };
            self.scrim_brush.SetColor(&D2D1_COLOR_F {
                r: 38.0 / 255.0,
                g: 38.0 / 255.0,
                b: 42.0 / 255.0,
                a: 1.0,
            });
            self.d2d_context.FillRectangle(&full_rect, &self.scrim_brush);
            let animated_ws_rect = lerp_d2d_rect(full_rect, workspace_rect_dip, canvas_a);
            let animated_ws_radius = 18.0 * canvas_a;
            self.draw_gnome_workspace_card(animated_ws_rect, animated_ws_radius, canvas_a);

            if let Some(in_card) = cards.get(incoming_index) {
                if in_card.thumbnail.is_none() {
                    if let Some(&in_rect) = rects_px.get(incoming_index) {
                        let incoming_dip = D2D_RECT_F {
                            left: (in_rect.left as f32) / scale,
                            top: (in_rect.top as f32) / scale,
                            right: (in_rect.right as f32) / scale,
                            bottom: (in_rect.bottom as f32) / scale,
                        };
                        self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                            r: 20.0 / 255.0,
                            g: 20.0 / 255.0,
                            b: 24.0 / 255.0,
                            a: 0.90,
                        });
                        let fallback_rounded = D2D1_ROUNDED_RECT {
                            rect: incoming_dip,
                            radiusX: 6.0,
                            radiusY: 6.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&fallback_rounded, &self.fallback_fill_brush);
                    }
                }
            }

            self.d2d_context.EndDraw(None, None).map_err(|err| {
                format!("ID2D1DeviceContext::EndDraw (overview-transition) failed: {err}")
            })?;
        }

        let viewport_h_px = self.height_px as i32;
        self.present_commit_update_and_flush(wait_for_vblank, || {
            for idx in 0..count {
                if idx == incoming_index {
                    continue;
                }
                if let Some(thumb) = &cards[idx].thumbnail {
                    thumb.update_dest_rect(rects_px[idx], viewport_h_px, opacities[idx]);
                }
            }
            if incoming_index < count {
                if let Some(thumb) = &cards[incoming_index].thumbnail {
                    thumb.update_dest_rect(
                        rects_px[incoming_index],
                        viewport_h_px,
                        opacities[incoming_index],
                    );
                }
            }
        })
    }

    /// Draws the GNOME Workspace Card at its animated `workspace_rect` and `corner_radius`:
    /// - Wallpaper (or `#1c1c22` fallback) is always 100% solid opaque so it seamlessly matches
    ///   the real desktop at `t = 0.0` (fullscreen, radius `0.0`) and zooms cleanly into the
    ///   centered rounded card at `t = 1.0` (radius `18.0`).
    /// - Soft elevation shadow, subtle `rgba(0, 0, 0, 0.15)` readability vignette, and hairline
    ///   border `rgba(255, 255, 255, 0.08)` scale smoothly with `chrome_progress` (`0.0..=1.0`).
    unsafe fn draw_gnome_workspace_card(
        &self,
        workspace_rect: D2D_RECT_F,
        corner_radius: f32,
        chrome_progress: f32,
    ) {
        let radius = corner_radius.max(0.0);
        let chrome_t = chrome_progress.clamp(0.0, 1.0);

        let card_rounded = D2D1_ROUNDED_RECT {
            rect: workspace_rect,
            radiusX: radius,
            radiusY: radius,
        };

        unsafe {
            if chrome_t > 0.005 {
                self.draw_soft_drop_shadow(workspace_rect, radius, 0.35, chrome_t);
            }

            let mut drew_wallpaper = false;
            if let (Some(bitmap), Some(brush)) = (&self.wallpaper_bitmap, &self.wallpaper_brush) {
                let bmp_size = bitmap.GetSize();
                let ws_w = (workspace_rect.right - workspace_rect.left).max(1.0);
                let ws_h = (workspace_rect.bottom - workspace_rect.top).max(1.0);
                if bmp_size.width > 0.0 && bmp_size.height > 0.0 {
                    // Center-crop (aspect-fill) transform so the wallpaper fills the rounded card
                    // without stretching or letterboxing.
                    let fill_scale = (ws_w / bmp_size.width).max(ws_h / bmp_size.height);
                    let drawn_w = bmp_size.width * fill_scale;
                    let drawn_h = bmp_size.height * fill_scale;
                    let tx = workspace_rect.left + (ws_w - drawn_w) * 0.5;
                    let ty = workspace_rect.top + (ws_h - drawn_h) * 0.5;

                    set_brush_scale_translate(brush, fill_scale, tx, ty);
                    brush.SetOpacity(1.0);
                    self.d2d_context.FillRoundedRectangle(&card_rounded, brush);

                    // Subtle dark readability vignette (`rgba(0, 0, 0, 0.15)`) fades in with Overview
                    // so t=0.0 matches the real desktop brightness 1:1.
                    if chrome_t > 0.005 {
                        self.shadow_brush.SetColor(&D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.15 * chrome_t,
                        });
                        self.d2d_context
                            .FillRoundedRectangle(&card_rounded, &self.shadow_brush);
                    }
                    drew_wallpaper = true;
                }
            }

            if !drew_wallpaper {
                self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 28.0 / 255.0,
                    g: 28.0 / 255.0,
                    b: 34.0 / 255.0,
                    a: 1.0,
                });
                self.d2d_context
                    .FillRoundedRectangle(&card_rounded, &self.fallback_fill_brush);
            }

            if chrome_t > 0.005 {
                self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.08 * chrome_t,
                });
                let border_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: workspace_rect.left + 0.5,
                        top: workspace_rect.top + 0.5,
                        right: workspace_rect.right - 0.5,
                        bottom: workspace_rect.bottom - 0.5,
                    },
                    radiusX: (radius - 0.5).max(0.0),
                    radiusY: (radius - 0.5).max(0.0),
                };
                self.d2d_context.DrawRoundedRectangle(
                    &border_rounded,
                    &self.title_pill_border_brush,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );
            }
        }
    }

    /// Draws the top-center GNOME Search Pill bar (`~320 x 36 DIP`) with `"Type to search..."`
    /// placeholder or live typed search query text.
    unsafe fn draw_gnome_search_pill(
        &self,
        pill_rect: D2D_RECT_F,
        search_query_utf16: &[u16],
        alpha: f32,
        draw_text_opts: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let radius = ((pill_rect.bottom - pill_rect.top) * 0.5).max(8.0);
        let has_query = !search_query_utf16.is_empty();

        unsafe {
            self.draw_pill_shadow(pill_rect, if has_query { 0.35 } else { 0.0 }, a);

            let (bg_r, bg_g, bg_b) = if has_query {
                (22.0 / 255.0, 22.0 / 255.0, 28.0 / 255.0)
            } else {
                (28.0 / 255.0, 28.0 / 255.0, 34.0 / 255.0)
            };
            self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                r: bg_r,
                g: bg_g,
                b: bg_b,
                a: 0.94 * a,
            });
            let rounded = D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: radius,
                radiusY: radius,
            };
            self.d2d_context
                .FillRoundedRectangle(&rounded, &self.title_pill_brush);

            let border_a = if has_query { 0.28 } else { 0.12 } * a;
            self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: border_a,
            });
            let border_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pill_rect.left + 0.5,
                    top: pill_rect.top + 0.5,
                    right: pill_rect.right - 0.5,
                    bottom: pill_rect.bottom - 0.5,
                },
                radiusX: (radius - 0.5).max(1.0),
                radiusY: (radius - 0.5).max(1.0),
            };
            self.d2d_context.DrawRoundedRectangle(
                &border_rounded,
                &self.title_pill_border_brush,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );

            let text_rect = D2D_RECT_F {
                left: pill_rect.left + 16.0,
                top: pill_rect.top,
                right: (pill_rect.right - 16.0).max(pill_rect.left + 20.0),
                bottom: pill_rect.bottom,
            };

            if has_query {
                self.text_title_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.96,
                    g: 0.97,
                    b: 0.99,
                    a: 0.96 * a,
                });
                self.d2d_context.DrawText(
                    search_query_utf16,
                    &self.search_query_format,
                    &text_rect,
                    &self.text_title_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            } else {
                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.78,
                    g: 0.80,
                    b: 0.85,
                    a: 0.62 * a,
                });
                self.d2d_context.DrawText(
                    w!("Type to search...").as_wide(),
                    &self.search_placeholder_format,
                    &text_rect,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// Draws the centered bottom Virtual Desktop strip (`Desktop 1`, `Desktop 2`, ..., `+`)
    /// with active highlight and hover feedback.
    unsafe fn draw_gnome_desktop_strip(
        &self,
        desktops: &VirtualDesktopState,
        desktop_pills: &[DesktopStripPill],
        hovered_desktop: Option<DesktopStripTarget>,
        slide_y_dip: f32,
        alpha: f32,
        draw_text_opts: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 || desktop_pills.is_empty() {
            return;
        }

        for pill in desktop_pills {
            let rect = D2D_RECT_F {
                left: pill.rect.left,
                top: pill.rect.top + slide_y_dip,
                right: pill.rect.right,
                bottom: pill.rect.bottom + slide_y_dip,
            };
            let radius = ((rect.bottom - rect.top) * 0.5).max(8.0);
            let is_active = matches!(
                pill.target,
                DesktopStripTarget::Desktop(idx) if idx == desktops.active_index
            );
            let is_hovered = hovered_desktop == Some(pill.target);

            let (fill_color, border_color, border_w, text_color) = if is_active {
                (
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.20 * a,
                    },
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.58 * a,
                    },
                    1.25_f32,
                    D2D1_COLOR_F {
                        r: 0.98,
                        g: 0.99,
                        b: 1.0,
                        a: 0.98 * a,
                    },
                )
            } else if is_hovered {
                (
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.12 * a,
                    },
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.34 * a,
                    },
                    1.0_f32,
                    D2D1_COLOR_F {
                        r: 0.96,
                        g: 0.97,
                        b: 0.99,
                        a: 0.96 * a,
                    },
                )
            } else {
                (
                    D2D1_COLOR_F {
                        r: 28.0 / 255.0,
                        g: 28.0 / 255.0,
                        b: 34.0 / 255.0,
                        a: 0.88 * a,
                    },
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.12 * a,
                    },
                    1.0_f32,
                    D2D1_COLOR_F {
                        r: 0.80,
                        g: 0.82,
                        b: 0.87,
                        a: 0.80 * a,
                    },
                )
            };

            unsafe {
                self.title_pill_brush.SetColor(&fill_color);
                let rounded = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                };
                self.d2d_context
                    .FillRoundedRectangle(&rounded, &self.title_pill_brush);

                self.title_pill_border_brush.SetColor(&border_color);
                let inset = border_w * 0.5;
                let border_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left + inset,
                        top: rect.top + inset,
                        right: rect.right - inset,
                        bottom: rect.bottom - inset,
                    },
                    radiusX: (radius - inset).max(1.0),
                    radiusY: (radius - inset).max(1.0),
                };
                self.d2d_context.DrawRoundedRectangle(
                    &border_rounded,
                    &self.title_pill_border_brush,
                    border_w,
                    None::<&ID2D1StrokeStyle>,
                );

                self.text_title_brush.SetColor(&text_color);
                match pill.target {
                    DesktopStripTarget::Desktop(idx) => {
                        if let Some(info) = desktops.desktops.get(idx) {
                            let text_rect = D2D_RECT_F {
                                left: rect.left + 8.0,
                                top: rect.top,
                                right: (rect.right - 8.0).max(rect.left + 10.0),
                                bottom: rect.bottom,
                            };
                            self.d2d_context.DrawText(
                                &info.name_utf16,
                                &self.search_placeholder_format,
                                &text_rect,
                                &self.text_title_brush,
                                draw_text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                    DesktopStripTarget::AddDesktop => {
                        self.d2d_context.DrawText(
                            w!("+").as_wide(),
                            &self.search_placeholder_format,
                            &rect,
                            &self.text_title_brush,
                            draw_text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }
    }

    /// Draws the bottom-center GNOME App Pill Dock (`#1e1e24` alpha `0.85`, `corner_radius = 20 DIP`)
    /// containing cached application icons, running dots, hover highlight, and hover tooltip.
    unsafe fn draw_gnome_app_dock(
        &self,
        dock: &AppDockLayout,
        cards: &[SwitcherCard],
        hovered_dock_card: Option<usize>,
        slide_y_dip: f32,
        alpha: f32,
        draw_text_opts: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
    ) {
        const DOCK_RADIUS: f32 = 20.0;
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 || dock.items.is_empty() {
            return;
        }

        let container = D2D_RECT_F {
            left: dock.container_rect.left,
            top: dock.container_rect.top + slide_y_dip,
            right: dock.container_rect.right,
            bottom: dock.container_rect.bottom + slide_y_dip,
        };

        unsafe {
            self.draw_soft_drop_shadow(container, DOCK_RADIUS, 0.25, a);

            // Translucent dark pill background (`#1e1e24`, alpha 0.85) + crisp hairline border.
            self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                r: 30.0 / 255.0,
                g: 30.0 / 255.0,
                b: 36.0 / 255.0,
                a: 0.85 * a,
            });
            let dock_rounded = D2D1_ROUNDED_RECT {
                rect: container,
                radiusX: DOCK_RADIUS,
                radiusY: DOCK_RADIUS,
            };
            self.d2d_context
                .FillRoundedRectangle(&dock_rounded, &self.title_pill_brush);

            self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.14 * a,
            });
            let border_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: container.left + 0.5,
                    top: container.top + 0.5,
                    right: container.right - 0.5,
                    bottom: container.bottom - 0.5,
                },
                radiusX: DOCK_RADIUS - 0.5,
                radiusY: DOCK_RADIUS - 0.5,
            };
            self.d2d_context.DrawRoundedRectangle(
                &border_rounded,
                &self.title_pill_border_brush,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );

            let mut hovered_tooltip: Option<(f32, f32, &SwitcherCard)> = None;

            for item in &dock.items {
                let Some(card) = cards.get(item.card_index) else {
                    continue;
                };
                let icon_rect = D2D_RECT_F {
                    left: item.icon_rect.left,
                    top: item.icon_rect.top + slide_y_dip,
                    right: item.icon_rect.right,
                    bottom: item.icon_rect.bottom + slide_y_dip,
                };
                let is_hovered = hovered_dock_card == Some(item.card_index);

                if is_hovered {
                    let cx = (icon_rect.left + icon_rect.right) * 0.5;
                    hovered_tooltip = Some((cx, icon_rect.top, card));
                }

                // Draw cached WIC `ID2D1Bitmap1` icon or clean rounded fallback tile (no white hover box).
                let key = card.entry.hwnd.0 as isize;
                if let Some(Some(icon_bmp)) = self.icon_cache.get(&key) {
                    self.d2d_context.DrawBitmap(
                        icon_bmp,
                        Some(&icon_rect),
                        a,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                } else {
                    self.badge_fill_brush.SetColor(&D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.14 * a,
                    });
                    let fallback = D2D1_ROUNDED_RECT {
                        rect: icon_rect,
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    self.d2d_context
                        .FillRoundedRectangle(&fallback, &self.badge_fill_brush);
                }

                // Small running indicator dot centered below each open application icon.
                let dot_cx = (icon_rect.left + icon_rect.right) * 0.5;
                let dot_top = (container.bottom - 8.5).max(icon_rect.bottom + 3.0);
                let dot_r = 2.0_f32;
                let dot = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: dot_cx - dot_r,
                        top: dot_top,
                        right: dot_cx + dot_r,
                        bottom: dot_top + dot_r * 2.0,
                    },
                    radiusX: dot_r,
                    radiusY: dot_r,
                };
                self.text_title_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.94,
                    g: 0.96,
                    b: 1.0,
                    a: (if is_hovered { 0.98 } else { 0.72 }) * a,
                });
                self.d2d_context
                    .FillRoundedRectangle(&dot, &self.text_title_brush);
            }

            // Compact floating tooltip label positioned ~10 DIP above the peak of the magnified icon.
            if let Some((cx, icon_top, card)) = hovered_tooltip {
                let tip_w = 188.0_f32;
                let tip_h = 24.0_f32;
                let scale = (self.dpi as f32) / 96.0;
                let overlay_w_dip = (self.width_px as f32) / scale;
                let tip_left =
                    (cx - tip_w * 0.5).clamp(12.0, (overlay_w_dip - tip_w - 12.0).max(12.0));
                let tip_bottom = icon_top - 10.0;
                let tip_rect = D2D_RECT_F {
                    left: tip_left,
                    top: tip_bottom - tip_h,
                    right: tip_left + tip_w,
                    bottom: tip_bottom,
                };
                self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                    r: 20.0 / 255.0,
                    g: 20.0 / 255.0,
                    b: 26.0 / 255.0,
                    a: 0.92 * a,
                });
                let tip_rounded = D2D1_ROUNDED_RECT {
                    rect: tip_rect,
                    radiusX: 7.0,
                    radiusY: 7.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&tip_rounded, &self.title_pill_brush);

                self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.16 * a,
                });
                self.d2d_context.DrawRoundedRectangle(
                    &tip_rounded,
                    &self.title_pill_border_brush,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                let text_rect = D2D_RECT_F {
                    left: tip_rect.left + 8.0,
                    top: tip_rect.top,
                    right: tip_rect.right - 8.0,
                    bottom: tip_rect.bottom,
                };
                self.text_title_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.96,
                    g: 0.97,
                    b: 0.99,
                    a: 0.96 * a,
                });
                self.d2d_context.DrawText(
                    card.entry.display_title_utf16(),
                    &self.search_placeholder_format,
                    &text_rect,
                    &self.text_title_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// True single-VBlank DirectComposition + DWM thumbnail synchronization:
    /// 1. `Present(0, 0)` hands the rendered backbuffer to DirectComposition without DXGI stall.
    /// 2. `IDCompositionDevice::Commit()` flushes swapchain & visual updates atomically.
    /// 3. `update_thumbnails()` applies `DwmUpdateThumbnailProperties` immediately in the same tick.
    /// 4. When `wait_for_vblank` is `true`, `DwmFlush()` closes the cycle with **exactly one**
    ///    native DWM composition refresh (`60/120/144/240Hz`).
    fn present_commit_update_and_flush<F>(
        &self,
        wait_for_vblank: bool,
        update_thumbnails: F,
    ) -> Result<PresentOutcome, String>
    where
        F: FnOnce(),
    {
        // SAFETY: Non-blocking flip (`sync_interval = 0`) paired with `Commit()` + `DwmFlush()`.
        let hr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        let occluded = hr == DXGI_STATUS_OCCLUDED;
        if !occluded {
            hr.ok()
                .map_err(|err| format!("IDXGISwapChain1::Present(0, 0) failed: {err}"))?;
        }

        self.commit_composition()?;
        update_thumbnails();

        if wait_for_vblank {
            // SAFETY: Waits until DWM finishes the next hardware composition VBlank.
            if let Err(err) = unsafe { DwmFlush() } {
                tracing::debug!(error = %err, "DwmFlush returned an error");
            }
        }

        if occluded {
            Ok(PresentOutcome::Occluded)
        } else {
            Ok(PresentOutcome::Presented)
        }
    }

    /// Draws a 4-layer soft rounded drop shadow behind `target_rect` that deepens & widens
    /// smoothly as `emphasis` rises from `0.0` to `1.0`.
    unsafe fn draw_soft_drop_shadow(
        &self,
        target_rect: D2D_RECT_F,
        base_radius: f32,
        emphasis: f32,
        slide_alpha: f32,
    ) {
        let e = emphasis.clamp(0.0, 1.0);
        // (spread_dip, downward_y_bias_dip, layer_alpha)
        let layers: [(f32, f32, f32); 4] = [
            (9.0 + 7.0 * e, 3.0 + 3.5 * e, 0.032 + 0.024 * e),
            (6.0 + 4.5 * e, 2.2 + 2.4 * e, 0.050 + 0.034 * e),
            (3.2 + 2.4 * e, 1.4 + 1.4 * e, 0.074 + 0.046 * e),
            (1.4 + 0.9 * e, 0.7 + 0.7 * e, 0.105 + 0.060 * e),
        ];

        for (spread, y_bias, base_alpha) in layers {
            let shadow_color = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: (base_alpha * slide_alpha).clamp(0.0, 1.0),
            };
            unsafe {
                self.shadow_brush.SetColor(&shadow_color);
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: target_rect.left - spread,
                        top: target_rect.top - spread * 0.65 + y_bias,
                        right: target_rect.right + spread,
                        bottom: target_rect.bottom + spread + y_bias,
                    },
                    radiusX: base_radius + spread,
                    radiusY: base_radius + spread,
                };
                self.d2d_context
                    .FillRoundedRectangle(&rect, &self.shadow_brush);
            }
        }
    }

    /// Draws the horizontal ease-out dark scrim behind the left switcher strip
    /// (`x = 0` at `STRIP_SCRIM_PEAK_ALPHA * alpha` fading to `0` at `STRIP_SCRIM_WIDTH_FRAC`).
    unsafe fn draw_left_strip_scrim(&self, overlay_h_dip: f32, alpha: f32) {
        if !self.switcher_scrim_enabled {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let scale = (self.dpi as f32) / 96.0;
        let overlay_w_dip = (self.width_px as f32) / scale;
        let scrim_w_dip = (overlay_w_dip * STRIP_SCRIM_WIDTH_FRAC).max(1.0);

        let mut start = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default().startPoint;
        start.x = 0.0;
        start.y = 0.0;
        let mut end = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default().endPoint;
        end.x = scrim_w_dip;
        end.y = 0.0;

        let scrim_rect = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: scrim_w_dip,
            bottom: overlay_h_dip,
        };
        unsafe {
            self.strip_scrim_brush.SetStartPoint(start);
            self.strip_scrim_brush.SetEndPoint(end);
            self.strip_scrim_brush.SetOpacity(a);
            self.d2d_context
                .FillRectangle(&scrim_rect, &self.strip_scrim_brush);
        }
    }

    unsafe fn draw_floating_preview_item(
        &self,
        card: &SwitcherCard,
        layout: &CardLayoutDip,
        is_selected: bool,
        slide_alpha: f32,
        draw_text_opts: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
    ) {
        let e = layout.emphasis.clamp(0.0, 1.0);
        let thumb_rect = layout.thumb_rect();
        let pill_rect = layout.pill_rect();

        unsafe {
            // 1. Layered soft drop shadow directly behind `thumb_rect` (radius 2.0 DIP).
            self.draw_soft_drop_shadow(thumb_rect, THUMB_SHADOW_RADIUS_DIP, e, slide_alpha);

            // 2. Only draw a compact dark fallback box when DWM thumbnail registration failed.
            if card.thumbnail.is_none() {
                self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 20.0 / 255.0,
                    g: 20.0 / 255.0,
                    b: 24.0 / 255.0,
                    a: 0.80 * slide_alpha,
                });
                let fallback_rounded = D2D1_ROUNDED_RECT {
                    rect: thumb_rect,
                    radiusX: FALLBACK_BOX_RADIUS_DIP,
                    radiusY: FALLBACK_BOX_RADIUS_DIP,
                };
                self.d2d_context
                    .FillRoundedRectangle(&fallback_rounded, &self.fallback_fill_brush);

                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.78,
                    g: 0.81,
                    b: 0.86,
                    a: 0.68 * slide_alpha,
                });
                self.d2d_context.DrawText(
                    w!("Preview unavailable").as_wide(),
                    &self.badge_text_format,
                    &thumb_rect,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 3. No border on unselected resting items; draw a crisp white border (`2.0 DIP` when
            //    selected, `1.25 DIP` for emphasized neighbors; up to `rgba(255, 255, 255, 0.90)`
            //    at focus) hugging the outside edge of `thumb_rect` so DWM's live thumbnail never
            //    occludes the border.
            if let Some(border_alpha) = compute_active_thumb_border_alpha(is_selected, e) {
                self.thumb_border_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: (border_alpha * slide_alpha).clamp(0.0, 1.0),
                });
                let stroke = if is_selected {
                    THUMB_SELECTED_BORDER_STROKE_DIP
                } else {
                    THUMB_ACTIVE_BORDER_STROKE_DIP
                };
                let outset = stroke * 0.5;
                let border_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: thumb_rect.left - outset,
                        top: thumb_rect.top - outset,
                        right: thumb_rect.right + outset,
                        bottom: thumb_rect.bottom + outset,
                    },
                    radiusX: THUMB_SHADOW_RADIUS_DIP + outset,
                    radiusY: THUMB_SHADOW_RADIUS_DIP + outset,
                };
                self.d2d_context.DrawRoundedRectangle(
                    &border_rounded,
                    &self.thumb_border_brush,
                    stroke,
                    None::<&ID2D1StrokeStyle>,
                );
            }

            // 4. Separate compact floating title pill directly below `thumb_rect` (gap 5.0 DIP,
            //    `rgba(18, 18, 22, 0.82)`, radius `6.0 DIP`, width aligned with `thumb_rect`).
            self.draw_pill_shadow(pill_rect, e, slide_alpha);

            self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                r: 18.0 / 255.0,
                g: 18.0 / 255.0,
                b: 22.0 / 255.0,
                a: 0.82 * slide_alpha,
            });
            let pill_rounded = D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: TITLE_PILL_CORNER_RADIUS_DIP,
                radiusY: TITLE_PILL_CORNER_RADIUS_DIP,
            };
            self.d2d_context
                .FillRoundedRectangle(&pill_rounded, &self.title_pill_brush);

            // Subtle hairline edge on the floating title pill so it reads cleanly over dark apps.
            let pill_border_alpha = (0.10 + 0.18 * e) * slide_alpha;
            self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: pill_border_alpha.clamp(0.0, 1.0),
            });
            let pill_border_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pill_rect.left + 0.5,
                    top: pill_rect.top + 0.5,
                    right: pill_rect.right - 0.5,
                    bottom: pill_rect.bottom - 0.5,
                },
                radiusX: (TITLE_PILL_CORNER_RADIUS_DIP - 0.5).max(1.0),
                radiusY: (TITLE_PILL_CORNER_RADIUS_DIP - 0.5).max(1.0),
            };
            self.d2d_context.DrawRoundedRectangle(
                &pill_border_rounded,
                &self.title_pill_border_brush,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );

            // Compact `MIN` badge inside the right side of the title pill for minimized windows.
            let text_right = if card.entry.is_minimized {
                let badge_rect = D2D_RECT_F {
                    left: (pill_rect.right - 34.0).max(pill_rect.left + 4.0),
                    top: pill_rect.top + 3.0,
                    right: pill_rect.right - 4.0,
                    bottom: (pill_rect.bottom - 3.0).max(pill_rect.top + 11.0),
                };
                self.badge_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: (0.12 + 0.06 * e) * slide_alpha,
                });
                let badge_rounded = D2D1_ROUNDED_RECT {
                    rect: badge_rect,
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&badge_rounded, &self.badge_fill_brush);

                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.86,
                    g: 0.89,
                    b: 0.94,
                    a: 0.86 * slide_alpha,
                });
                self.d2d_context.DrawText(
                    w!("MIN").as_wide(),
                    &self.badge_text_format,
                    &badge_rect,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                (badge_rect.left - 5.0).max(pill_rect.left + 7.0)
            } else {
                pill_rect.right - 7.0
            };

            let title_text_rect = D2D_RECT_F {
                left: pill_rect.left + 7.0,
                top: pill_rect.top,
                right: text_right.max(pill_rect.left + 10.0),
                bottom: pill_rect.bottom,
            };
            self.text_title_brush.SetColor(&D2D1_COLOR_F {
                r: 0.96,
                g: 0.97,
                b: 0.99,
                a: (0.90 + 0.10 * e) * slide_alpha,
            });
            self.d2d_context.DrawText(
                card.entry.display_title_utf16(),
                &self.title_text_format,
                &title_text_rect,
                &self.text_title_brush,
                draw_text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draws drop shadow, subtle focus border, optional fallback surface, and floating title
    /// pill for a single Overview grid card.
    unsafe fn draw_overview_card_chrome(
        &self,
        card: &SwitcherCard,
        item: &OverviewRenderItem,
        ui_alpha: f32,
        draw_text_opts: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
    ) {
        let e = item.emphasis.clamp(0.0, 1.0);
        let thumb_rect = item.thumb_rect_dip;
        let pill_rect = item.pill_rect_dip;
        let thumb_alpha = (f32::from(item.opacity) / 255.0).clamp(0.0, 1.0);

        unsafe {
            if ui_alpha > 0.005 {
                self.draw_soft_drop_shadow(
                    thumb_rect,
                    THUMB_SHADOW_RADIUS_DIP,
                    e,
                    ui_alpha * thumb_alpha,
                );
            }

            if card.thumbnail.is_none() && thumb_alpha > 0.005 {
                self.fallback_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 22.0 / 255.0,
                    g: 22.0 / 255.0,
                    b: 28.0 / 255.0,
                    a: 0.86 * thumb_alpha,
                });
                let fallback_rounded = D2D1_ROUNDED_RECT {
                    rect: thumb_rect,
                    radiusX: FALLBACK_BOX_RADIUS_DIP,
                    radiusY: FALLBACK_BOX_RADIUS_DIP,
                };
                self.d2d_context
                    .FillRoundedRectangle(&fallback_rounded, &self.fallback_fill_brush);

                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.78,
                    g: 0.81,
                    b: 0.86,
                    a: 0.72 * thumb_alpha,
                });
                self.d2d_context.DrawText(
                    w!("Preview unavailable").as_wide(),
                    &self.badge_text_format,
                    &thumb_rect,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Subtle hairline border around every card (0.10 at rest -> 0.62 on hover/selection)
            // hugging outside `thumb_rect` so DWM live thumbnails never occlude it.
            if ui_alpha > 0.005 {
                let border_alpha = match compute_active_thumb_border_alpha(item.is_selected, e) {
                    Some(active_a) => (active_a + 0.07 * e).min(0.62),
                    None => 0.10,
                };
                let stroke_w = if item.is_selected || e > 0.1 {
                    1.5
                } else {
                    1.0
                };
                self.thumb_border_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: (border_alpha * ui_alpha * thumb_alpha).clamp(0.0, 1.0),
                });
                let outset = stroke_w * 0.5;
                let border_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: thumb_rect.left - outset,
                        top: thumb_rect.top - outset,
                        right: thumb_rect.right + outset,
                        bottom: thumb_rect.bottom + outset,
                    },
                    radiusX: THUMB_SHADOW_RADIUS_DIP + outset,
                    radiusY: THUMB_SHADOW_RADIUS_DIP + outset,
                };
                self.d2d_context.DrawRoundedRectangle(
                    &border_rounded,
                    &self.thumb_border_brush,
                    stroke_w,
                    None::<&ID2D1StrokeStyle>,
                );
            }

            if ui_alpha <= 0.005 {
                return;
            }

            // Floating title pill cleanly positioned below `thumb_rect`.
            self.draw_pill_shadow(pill_rect, e, ui_alpha);

            self.title_pill_brush.SetColor(&D2D1_COLOR_F {
                r: 18.0 / 255.0,
                g: 18.0 / 255.0,
                b: 24.0 / 255.0,
                a: (0.78 + 0.14 * e) * ui_alpha,
            });
            let pill_rounded = D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: TITLE_PILL_CORNER_RADIUS_DIP,
                radiusY: TITLE_PILL_CORNER_RADIUS_DIP,
            };
            self.d2d_context
                .FillRoundedRectangle(&pill_rounded, &self.title_pill_brush);

            let pill_border_alpha = (0.10 + 0.24 * e) * ui_alpha;
            self.title_pill_border_brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: pill_border_alpha.clamp(0.0, 1.0),
            });
            let pill_border_rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pill_rect.left + 0.5,
                    top: pill_rect.top + 0.5,
                    right: pill_rect.right - 0.5,
                    bottom: pill_rect.bottom - 0.5,
                },
                radiusX: (TITLE_PILL_CORNER_RADIUS_DIP - 0.5).max(1.0),
                radiusY: (TITLE_PILL_CORNER_RADIUS_DIP - 0.5).max(1.0),
            };
            self.d2d_context.DrawRoundedRectangle(
                &pill_border_rounded,
                &self.title_pill_border_brush,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );

            let text_right = if card.entry.is_minimized {
                let badge_rect = D2D_RECT_F {
                    left: (pill_rect.right - 34.0).max(pill_rect.left + 4.0),
                    top: pill_rect.top + 3.0,
                    right: pill_rect.right - 4.0,
                    bottom: (pill_rect.bottom - 3.0).max(pill_rect.top + 11.0),
                };
                self.badge_fill_brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: (0.12 + 0.08 * e) * ui_alpha,
                });
                let badge_rounded = D2D1_ROUNDED_RECT {
                    rect: badge_rect,
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&badge_rounded, &self.badge_fill_brush);

                self.text_muted_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.86,
                    g: 0.89,
                    b: 0.94,
                    a: 0.88 * ui_alpha,
                });
                self.d2d_context.DrawText(
                    w!("MIN").as_wide(),
                    &self.badge_text_format,
                    &badge_rect,
                    &self.text_muted_brush,
                    draw_text_opts,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                (badge_rect.left - 5.0).max(pill_rect.left + 8.0)
            } else {
                pill_rect.right - 8.0
            };

            let title_text_rect = D2D_RECT_F {
                left: pill_rect.left + 8.0,
                top: pill_rect.top,
                right: text_right.max(pill_rect.left + 12.0),
                bottom: pill_rect.bottom,
            };
            self.text_title_brush.SetColor(&D2D1_COLOR_F {
                r: 0.96,
                g: 0.97,
                b: 0.99,
                a: (0.82 + 0.18 * e) * ui_alpha,
            });
            self.d2d_context.DrawText(
                card.entry.display_title_utf16(),
                &self.title_text_format,
                &title_text_rect,
                &self.text_title_brush,
                draw_text_opts,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Subtle compact shadow beneath the separate floating title pill.
    unsafe fn draw_pill_shadow(&self, pill_rect: D2D_RECT_F, emphasis: f32, slide_alpha: f32) {
        let e = emphasis.clamp(0.0, 1.0);
        let layers: [(f32, f32, f32); 2] = [
            (4.5 + 2.5 * e, 2.0 + 1.0 * e, 0.045 + 0.025 * e),
            (1.8 + 1.0 * e, 1.0 + 0.5 * e, 0.085 + 0.035 * e),
        ];
        for (spread, y_bias, alpha) in layers {
            unsafe {
                self.shadow_brush.SetColor(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: (alpha * slide_alpha).clamp(0.0, 1.0),
                });
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pill_rect.left - spread,
                        top: pill_rect.top - spread * 0.4 + y_bias,
                        right: pill_rect.right + spread,
                        bottom: pill_rect.bottom + spread + y_bias,
                    },
                    radiusX: TITLE_PILL_CORNER_RADIUS_DIP + spread,
                    radiusY: TITLE_PILL_CORNER_RADIUS_DIP + spread,
                };
                self.d2d_context
                    .FillRoundedRectangle(&rect, &self.shadow_brush);
            }
        }
    }

    pub fn commit_composition(&self) -> Result<(), String> {
        // SAFETY: Flushes pending DirectComposition visual tree changes to DWM.
        unsafe { self.gpu.dcomp_device.Commit() }
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))
    }

    /// Blocks for `count` consecutive hardware DWM composition cycles via `DwmFlush()`.
    /// Used after activating the incoming window at the end of Dual-Swap so DWM finishes
    /// raising and compositing the real target window underneath before `SW_HIDE`.
    pub fn wait_dwm_vblanks(&self, count: u32) {
        for _ in 0..count {
            // SAFETY: Waits for one DWM composition VBlank cycle.
            if let Err(err) = unsafe { DwmFlush() } {
                tracing::debug!(error = %err, "DwmFlush returned an error during handoff wait");
                break;
            }
        }
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        // Detach Direct2D target and DirectComposition visual cleanly before COM objects drop.
        unsafe {
            self.d2d_context.SetTarget(None::<&ID2D1Image>);
            let _ = self.dcomp_target.SetRoot(None::<&IDCompositionVisual>);
            let _ = self.gpu.dcomp_device.Commit();
        }
    }
}

/// Computes the horizontal GPU slide-in offset in DIPs (`-SLIDE_TRAVEL_X_DIP` at `0.0`, `0.0` at `1.0`).
#[inline]
pub fn compute_slide_offset_x_dip(slide_progress: f32) -> f32 {
    (slide_progress - 1.0) * SLIDE_TRAVEL_X_DIP
}

/// Computes the backdrop scrim opacity (`0.0..=0.94` on `rgba(10, 10, 14, 0.94)`) across
/// Dual-Swap progress `t`:
/// - Fades in rapidly (`0.0..0.08`) to `0.94` to veil the static real outgoing window cleanly.
/// - Holds at `0.94` during mid-stage crossover (`0.08..=0.68`).
/// - Fades out gently (`0.68..0.995`) down to `0.0` before final foreground handoff.
pub fn compute_dual_swap_scrim_alpha(t: f32) -> f32 {
    const PEAK_SCRIM_ALPHA: f32 = 0.94;
    if !t.is_finite() {
        return 0.0;
    }
    let tc = t.clamp(0.0, 1.0);
    let envelope = if tc < 0.08 {
        let u = tc / 0.08;
        0.75 + 0.25 * (u * u * (3.0 - 2.0 * u))
    } else if tc <= 0.68 {
        1.0
    } else if tc < 0.995 {
        let u = (tc - 0.68) / (0.995 - 0.68);
        let smooth = u * u * (3.0 - 2.0 * u);
        1.0 - smooth
    } else {
        0.0
    };
    (PEAK_SCRIM_ALPHA * envelope).clamp(0.0, PEAK_SCRIM_ALPHA)
}

/// Returns `None` for unselected resting thumbnails (`!is_selected && emphasis <= 0.1`),
/// or a crisp white border opacity up to `0.90` when selected or actively emphasized.
#[inline]
pub fn compute_active_thumb_border_alpha(is_selected: bool, emphasis: f32) -> Option<f32> {
    let e = emphasis.clamp(0.0, 1.0);
    if !is_selected && e <= 0.1 {
        return None;
    }
    let effective = if is_selected { e.max(0.65) } else { e };
    let t = ((effective - 0.1) / 0.9).clamp(0.0, 1.0);
    Some(0.22 + (0.90 - 0.22) * t)
}

/// Converts a floating `thumb_rect` in untranslated DIPs + GPU spring X-offset (in DIPs)
/// into physical pixel coordinates of the static destination `HWND`.
///
/// Computes `width` and `height` from the slot size and uses `(x + 0.5).floor()`
/// so physical dimensions remain 100% invariant (zero 1px shimmer) across negative/positive X.
pub fn preview_slot_to_physical_rect(
    slot_dip: D2D_RECT_F,
    offset_x_dip: f32,
    dpi_scale: f32,
) -> RECT {
    let left = ((slot_dip.left + offset_x_dip) * dpi_scale + 0.5).floor() as i32;
    let top = (slot_dip.top * dpi_scale + 0.5).floor() as i32;
    let width = ((slot_dip.right - slot_dip.left) * dpi_scale).round().max(0.0) as i32;
    let height = ((slot_dip.bottom - slot_dip.top) * dpi_scale).round().max(0.0) as i32;

    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Maps spring progress (`0.0..=1.0`, allowing minor overshoot) to DWM `u8` opacity (`0..=255`).
pub fn spring_progress_to_opacity(progress: f32) -> u8 {
    if !progress.is_finite() {
        return 0;
    }
    (progress.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Checks whether Windows 11's `Segoe UI Variable Text` is installed, falling back to `Segoe UI`.
fn resolve_ui_font_family(factory: &IDWriteFactory) -> PCWSTR {
    let preferred = w!("Segoe UI Variable Text");
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: Queries installed system font collection for `Segoe UI Variable Text`.
    if unsafe { factory.GetSystemFontCollection(&mut collection, false) }.is_ok() {
        if let Some(col) = collection {
            let mut idx: u32 = 0;
            let mut exists = BOOL(0);
            if unsafe { col.FindFamilyName(preferred, &mut idx, &mut exists) }.is_ok()
                && exists.as_bool()
            {
                return preferred;
            }
        }
    }
    w!("Segoe UI")
}

fn create_trimmed_text_format(
    factory: &IDWriteFactory,
    font_family: PCWSTR,
    font_size_dip: f32,
    horizontal_align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    // SAFETY: Creates a single-line DirectWrite text format with character ellipsis trimming.
    unsafe {
        let fmt = factory
            .CreateTextFormat(
                font_family,
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size_dip,
                w!(""),
            )
            .map_err(|err| format!("IDWriteFactory::CreateTextFormat failed: {err}"))?;

        fmt.SetTextAlignment(horizontal_align)
            .map_err(|err| format!("SetTextAlignment failed: {err}"))?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
            .map_err(|err| format!("SetParagraphAlignment failed: {err}"))?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)
            .map_err(|err| format!("SetWordWrapping failed: {err}"))?;

        let ellipsis = factory
            .CreateEllipsisTrimmingSign(&fmt)
            .map_err(|err| format!("CreateEllipsisTrimmingSign failed: {err}"))?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        fmt.SetTrimming(&trimming, &ellipsis)
            .map_err(|err| format!("SetTrimming failed: {err}"))?;

        Ok(fmt)
    }
}

/// Linearly interpolates each edge of a Direct2D DIP rectangle between `from` (`t = 0.0`) and `to` (`t = 1.0`).
#[inline]
fn lerp_d2d_rect(from: D2D_RECT_F, to: D2D_RECT_F, t: f32) -> D2D_RECT_F {
    let tc = t.clamp(0.0, 1.0);
    D2D_RECT_F {
        left: from.left + (to.left - from.left) * tc,
        top: from.top + (to.top - from.top) * tc,
        right: from.right + (to.right - from.right) * tc,
        bottom: from.bottom + (to.bottom - from.bottom) * tc,
    }
}

/// Applies a 2D translation matrix (`m11 = 1, m22 = 1, m31 = x, m32 = y`) to `dc`.
///
/// Uses type inference from `ID2D1RenderTarget::SetTransform` so we construct the exact
/// `windows_numerics::Matrix3x2` value without requiring extra `Cargo.toml` features.
unsafe fn set_d2d_translation(dc: &ID2D1DeviceContext, x: f32, y: f32) {
    let mut matrix = Default::default();
    if false {
        // Unifies `matrix` with `windows_numerics::Matrix3x2` at compile time.
        unsafe { dc.SetTransform(&matrix) };
    }
    matrix.m11 = 1.0;
    matrix.m12 = 0.0;
    matrix.m21 = 0.0;
    matrix.m22 = 1.0;
    matrix.m31 = x;
    matrix.m32 = y;
    unsafe { dc.SetTransform(&matrix) };
}

/// Applies a uniform 2D scale + translation transform to a Direct2D bitmap brush for
/// center-crop (aspect-fill) rendering.
unsafe fn set_brush_scale_translate(
    brush: &ID2D1BitmapBrush1,
    scale: f32,
    tx: f32,
    ty: f32,
) {
    let mut matrix = Default::default();
    if false {
        unsafe { brush.SetTransform(&matrix) };
    }
    matrix.m11 = scale;
    matrix.m12 = 0.0;
    matrix.m21 = 0.0;
    matrix.m22 = scale;
    matrix.m31 = tx;
    matrix.m32 = ty;
    unsafe { brush.SetTransform(&matrix) };
}

/// Queries the active Windows desktop wallpaper path via `SPI_GETDESKWALLPAPER`, falling back
/// to `%APPDATA%\Microsoft\Windows\Themes\TranscodedWallpaper` when empty or missing.
fn resolve_desktop_wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is a valid mutable UTF-16 buffer whose length is passed as `uiparam`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();

    if ok {
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..nul_pos]).trim().to_owned();
        if !path.is_empty() && Path::new(&path).is_file() {
            return Some(path);
        }
    }

    if let Ok(appdata) = std::env::var("APPDATA") {
        let transcoded = format!("{appdata}\\Microsoft\\Windows\\Themes\\TranscodedWallpaper");
        if Path::new(&transcoded).is_file() {
            return Some(transcoded);
        }
    }

    None
}

/// Decodes a wallpaper image file with WIC (`GUID_WICPixelFormat32bppPBGRA`), downscaling
/// oversized sources (e.g. 4K/8K) via `IWICBitmapScaler` (`WICBitmapInterpolationModeFant`) to
/// cover `(target_w_px, target_h_px)` without upscaling smaller images, and uploads it to
/// Direct2D as a cached `ID2D1Bitmap1` + `ID2D1BitmapBrush1`.
fn load_wallpaper_bitmap_wic(
    d2d_context: &ID2D1DeviceContext,
    path: &str,
    target_w_px: u32,
    target_h_px: u32,
) -> Result<(ID2D1Bitmap1, ID2D1BitmapBrush1), String> {
    let path_wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let target_w = target_w_px.max(1);
    let target_h = target_h_px.max(1);

    // SAFETY: COM is initialized on the main UI thread via `ComGuard`; all WIC/D2D COM pointers
    // are owned by RAII wrappers and validated via `Result`.
    unsafe {
        let wic_factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("CoCreateInstance(CLSID_WICImagingFactory) failed: {err}"))?;

        let decoder = wic_factory
            .CreateDecoderFromFilename(
                PCWSTR(path_wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|err| format!("CreateDecoderFromFilename failed: {err}"))?;

        let frame = decoder
            .GetFrame(0)
            .map_err(|err| format!("IWICBitmapDecoder::GetFrame(0) failed: {err}"))?;

        let mut src_w: u32 = 0;
        let mut src_h: u32 = 0;
        frame
            .GetSize(&mut src_w, &mut src_h)
            .map_err(|err| format!("IWICBitmapFrameDecode::GetSize failed: {err}"))?;

        // Cover aspect-ratio scale: only downscale when BOTH source dimensions exceed target
        // (`cover_scale < 1.0`), ensuring smaller images are never upscaled.
        let source: IWICBitmapSource = if src_w > target_w && src_h > target_h {
            let cover_scale = ((target_w as f64) / (src_w as f64))
                .max((target_h as f64) / (src_h as f64));
            let scaled_w = ((src_w as f64) * cover_scale).round().max(1.0) as u32;
            let scaled_h = ((src_h as f64) * cover_scale).round().max(1.0) as u32;

            if scaled_w < src_w && scaled_h < src_h {
                let scaler: IWICBitmapScaler = wic_factory
                    .CreateBitmapScaler()
                    .map_err(|err| format!("CreateBitmapScaler failed: {err}"))?;
                scaler
                    .Initialize(&frame, scaled_w, scaled_h, WICBitmapInterpolationModeFant)
                    .map_err(|err| format!("IWICBitmapScaler::Initialize failed: {err}"))?;
                tracing::debug!(
                    src_w,
                    src_h,
                    scaled_w,
                    scaled_h,
                    "Downscaled oversized desktop wallpaper in WIC before D2D upload"
                );
                scaler
                    .cast()
                    .map_err(|err| format!("IWICBitmapScaler -> IWICBitmapSource failed: {err}"))?
            } else {
                frame
                    .cast()
                    .map_err(|err| format!("IWICBitmapFrameDecode -> IWICBitmapSource failed: {err}"))?
            }
        } else {
            frame
                .cast()
                .map_err(|err| format!("IWICBitmapFrameDecode -> IWICBitmapSource failed: {err}"))?
        };

        let converter: IWICFormatConverter = wic_factory
            .CreateFormatConverter()
            .map_err(|err| format!("CreateFormatConverter failed: {err}"))?;

        converter
            .Initialize(
                &source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .map_err(|err| format!("IWICFormatConverter::Initialize failed: {err}"))?;

        let bitmap: ID2D1Bitmap1 = d2d_context
            .CreateBitmapFromWicBitmap(&converter, None)
            .map_err(|err| format!("CreateBitmapFromWicBitmap failed: {err}"))?;

        let brush: ID2D1BitmapBrush1 = d2d_context
            .CreateBitmapBrush(&bitmap, None, None)
            .map_err(|err| format!("CreateBitmapBrush failed: {err}"))?;

        Ok((bitmap, brush))
    }
}

/// RAII wrapper distinguishing borrowed window `HICON`s (`WM_GETICON` / `GetClassLongPtrW`,
/// which MUST NOT be destroyed) from owned `HICON`s returned by `SHGetFileInfoW`.
enum ExtractedIcon {
    Borrowed(HICON),
    Owned(HICON),
}

impl ExtractedIcon {
    const fn hicon(&self) -> HICON {
        match *self {
            Self::Borrowed(h) | Self::Owned(h) => h,
        }
    }
}

impl Drop for ExtractedIcon {
    fn drop(&mut self) {
        if let Self::Owned(h) = *self {
            if !h.is_invalid() {
                // SAFETY: Only destroys icons freshly allocated by `SHGetFileInfoW`.
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
    }
}

struct ProcessHandleGuard(HANDLE);

impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closes process handle returned by `OpenProcess`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Extracts an `HICON` for `hwnd` using the 4-step fallback chain:
/// 1) `SendMessageTimeoutW(WM_GETICON, ICON_BIG, 50ms)`
/// 2) `SendMessageTimeoutW(WM_GETICON, ICON_SMALL2, 50ms)`
/// 3) `GetClassLongPtrW(GCLP_HICON)`
/// 4) Process executable path -> `SHGetFileInfoW(..., SHGFI_ICON | SHGFI_LARGEICON)`
fn extract_window_hicon(hwnd: HWND) -> Option<ExtractedIcon> {
    if hwnd.is_invalid() {
        return None;
    }

    for icon_kind in [ICON_BIG, ICON_SMALL2] {
        let mut raw_icon: usize = 0;
        // SAFETY: Non-blocking `SendMessageTimeoutW` with 50ms timeout avoids hanging on frozen apps.
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(icon_kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut raw_icon),
            )
        };
        if ok != LRESULT(0) && raw_icon != 0 {
            return Some(ExtractedIcon::Borrowed(HICON(raw_icon as *mut c_void)));
        }
    }

    // SAFETY: Queries window class icon handle (borrowed, owned by window class).
    let class_icon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
    if class_icon != 0 {
        return Some(ExtractedIcon::Borrowed(HICON(class_icon as *mut c_void)));
    }

    // Fallback 4: resolve process executable path and ask Shell for its large icon.
    let exe_wide = query_process_exe_path_wide(hwnd)?;
    let mut sfi = SHFILEINFOW::default();
    // SAFETY: `exe_wide` is NUL-terminated; `sfi` receives an owned `HICON` when `SHGFI_ICON` succeeds.
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(exe_wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if res != 0 && !sfi.hIcon.is_invalid() {
        Some(ExtractedIcon::Owned(sfi.hIcon))
    } else {
        None
    }
}

fn query_process_exe_path_wide(hwnd: HWND) -> Option<Vec<u16>> {
    let mut pid: u32 = 0;
    // SAFETY: Queries owning process ID of `hwnd`.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }

    // SAFETY: Requests minimal read-only query permission to inspect the executable image path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let guard = ProcessHandleGuard(handle);

    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is valid writable UTF-16 storage of length `len`.
    unsafe {
        QueryFullProcessImageNameW(guard.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .ok()?;

    let used = (len as usize).min(buf.len());
    if used == 0 {
        return None;
    }
    buf.truncate(used);
    buf.push(0);
    Some(buf)
}

/// Converts a Win32 `HICON` into a Direct2D `ID2D1Bitmap1` via WIC (`GUID_WICPixelFormat32bppPBGRA`).
fn hicon_to_d2d_bitmap(
    d2d_context: &ID2D1DeviceContext,
    hicon: HICON,
) -> Result<ID2D1Bitmap1, String> {
    // SAFETY: COM is initialized on the UI thread; all WIC/D2D interfaces are RAII-owned.
    unsafe {
        let wic_factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("CoCreateInstance(CLSID_WICImagingFactory) failed: {err}"))?;

        let wic_bmp = wic_factory
            .CreateBitmapFromHICON(hicon)
            .map_err(|err| format!("CreateBitmapFromHICON failed: {err}"))?;

        let converter: IWICFormatConverter = wic_factory
            .CreateFormatConverter()
            .map_err(|err| format!("CreateFormatConverter failed: {err}"))?;

        converter
            .Initialize(
                &wic_bmp,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .map_err(|err| format!("IWICFormatConverter::Initialize (icon) failed: {err}"))?;

        d2d_context
            .CreateBitmapFromWicBitmap(&converter, None)
            .map_err(|err| format!("CreateBitmapFromWicBitmap (icon) failed: {err}"))
    }
}

fn create_target_bitmap(
    d2d_context: &ID2D1DeviceContext,
    swap_chain: &IDXGISwapChain1,
    dpi: u32,
) -> Result<ID2D1Bitmap1, String> {
    // SAFETY: Buffer 0 of a flip-model swapchain exposes `IDXGISurface` for Direct2D interop.
    let dxgi_surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
        .map_err(|err| format!("IDXGISwapChain1::GetBuffer(0) failed: {err}"))?;

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: dpi as f32,
        dpiY: dpi as f32,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };

    // SAFETY: `dxgi_surface` and `props` match the swapchain's B8G8R8A8 premultiplied format.
    unsafe { d2d_context.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props)) }
        .map_err(|err| format!("CreateBitmapFromDxgiSurface failed: {err}"))
}

/// Captures the currently composited screen pixels inside `rect` (in physical screen coordinates)
/// as a top-down 32-bit BGRA slice via GDI `BitBlt(SRCCOPY)` and passes it directly to `f`
/// with zero heap allocation/copy before releasing all GDI handles.
pub fn with_captured_screen_rect_bgra<R>(
    rect: RECT,
    f: impl FnOnce(u32, u32, &[u8]) -> R,
) -> Option<R> {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return None;
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;

    // SAFETY: Acquires the primary desktop screen DC and cleans up every GDI handle on all paths.
    let screen_dc = unsafe { GetDC(None) };
    if screen_dc.is_invalid() {
        return None;
    }

    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    if mem_dc.is_invalid() {
        unsafe {
            let _ = ReleaseDC(None, screen_dc);
        }
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let hbitmap = match unsafe {
        CreateDIBSection(
            Some(mem_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        )
    } {
        Ok(bmp) if !bmp.is_invalid() && !bits_ptr.is_null() => bmp,
        Ok(bmp) => {
            unsafe {
                if !bmp.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
            }
            return None;
        }
        Err(_) => {
            unsafe {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
            }
            return None;
        }
    };

    let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(hbitmap.0)) };
    let result = if !prev_obj.is_invalid()
        && unsafe {
            BitBlt(
                mem_dc,
                0,
                0,
                width,
                height,
                Some(screen_dc),
                rect.left,
                rect.top,
                SRCCOPY,
            )
        }
        .is_ok()
    {
        // SAFETY: `bits_ptr` points to a valid top-down 32-bit DIB buffer of `byte_len` bytes
        // owned by `hbitmap` until `DeleteObject` is called below.
        let slice = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len) };
        Some(f(width as u32, height as u32, slice))
    } else {
        None
    };

    unsafe {
        if !prev_obj.is_invalid() {
            let _ = SelectObject(mem_dc, prev_obj);
        }
        let _ = DeleteObject(HGDIOBJ(hbitmap.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }

    result
}

fn create_strip_scrim_gradient_brush(
    d2d_context: &ID2D1DeviceContext,
) -> Result<ID2D1LinearGradientBrush, String> {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: D2D1_COLOR_F {
                r: STRIP_SCRIM_COLOR_R,
                g: STRIP_SCRIM_COLOR_G,
                b: STRIP_SCRIM_COLOR_B,
                a: STRIP_SCRIM_PEAK_ALPHA,
            },
        },
        D2D1_GRADIENT_STOP {
            position: 0.38,
            color: D2D1_COLOR_F {
                r: STRIP_SCRIM_COLOR_R,
                g: STRIP_SCRIM_COLOR_G,
                b: STRIP_SCRIM_COLOR_B,
                a: STRIP_SCRIM_PEAK_ALPHA * 0.62,
            },
        },
        D2D1_GRADIENT_STOP {
            position: 0.72,
            color: D2D1_COLOR_F {
                r: STRIP_SCRIM_COLOR_R,
                g: STRIP_SCRIM_COLOR_G,
                b: STRIP_SCRIM_COLOR_B,
                a: STRIP_SCRIM_PEAK_ALPHA * 0.22,
            },
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: D2D1_COLOR_F {
                r: STRIP_SCRIM_COLOR_R,
                g: STRIP_SCRIM_COLOR_G,
                b: STRIP_SCRIM_COLOR_B,
                a: 0.0,
            },
        },
    ];

    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            d2d_context,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )
    }
    .map_err(|err| format!("CreateGradientStopCollection(strip scrim) failed: {err}"))?;

    let mut props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();
    props.startPoint.x = 0.0;
    props.startPoint.y = 0.0;
    props.endPoint.x = 360.0;
    props.endPoint.y = 0.0;

    unsafe { d2d_context.CreateLinearGradientBrush(&props, None, &collection) }
        .map_err(|err| format!("CreateLinearGradientBrush(strip scrim) failed: {err}"))
}

fn create_brush(
    d2d_context: &ID2D1DeviceContext,
    color: D2D1_COLOR_F,
) -> Result<ID2D1SolidColorBrush, String> {
    // SAFETY: `color` is a valid stack `D2D1_COLOR_F`.
    unsafe { d2d_context.CreateSolidColorBrush(&color, None) }
        .map_err(|err| format!("CreateSolidColorBrush failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_preview_slot_to_dpi_scaled_physical_pixels() {
        let slot = D2D_RECT_F {
            left: 18.0,
            top: 32.0,
            right: 245.5,
            bottom: 160.0,
        };

        // At rest (`offset_x = 0.0`) under 150% DPI (`scale = 1.5`)
        let rest_px = preview_slot_to_physical_rect(slot, 0.0, 1.5);
        assert_eq!(rest_px.left, 27);
        assert_eq!(rest_px.top, 48);

        // Mid-slide (`offset_x = -200.0`) preserves exact physical width & height
        let slide_px = preview_slot_to_physical_rect(slot, -200.0, 1.5);
        assert_eq!(slide_px.right - slide_px.left, rest_px.right - rest_px.left);
        assert_eq!(slide_px.bottom - slide_px.top, rest_px.bottom - rest_px.top);
        assert!(slide_px.left < 0);
    }

    #[test]
    fn draws_hairline_border_only_for_selected_or_emphasized_thumbnails() {
        assert_eq!(compute_active_thumb_border_alpha(false, 0.0), None);
        assert_eq!(compute_active_thumb_border_alpha(false, 0.08), None);
        assert_eq!(compute_active_thumb_border_alpha(false, 0.1), None);

        let focused = compute_active_thumb_border_alpha(false, 1.0).unwrap();
        assert!((focused - 0.90).abs() < 1e-6);

        let selected_rest = compute_active_thumb_border_alpha(true, 0.0);
        assert!(selected_rest.is_some());

        let neighbor = compute_active_thumb_border_alpha(false, 0.32).unwrap();
        assert!(neighbor > 0.22 && neighbor < 0.90);
    }

    #[test]
    fn clamps_spring_progress_to_valid_u8_opacity() {
        assert_eq!(spring_progress_to_opacity(-0.1), 0);
        assert_eq!(spring_progress_to_opacity(0.0), 0);
        assert_eq!(spring_progress_to_opacity(0.5), 128);
        assert_eq!(spring_progress_to_opacity(1.0), 255);
        assert_eq!(spring_progress_to_opacity(1.04), 255);
    }

    #[test]
    fn dual_swap_scrim_curve_rises_fast_holds_and_fades_cleanly_at_touchdown() {
        let start = compute_dual_swap_scrim_alpha(0.02);
        let mid = compute_dual_swap_scrim_alpha(0.40);
        let landing = compute_dual_swap_scrim_alpha(0.995);
        assert!(start > 0.70, "expected strong initial scrim veil, got {start}");
        assert!((mid - 0.94).abs() < 1e-6);
        assert!(landing < 1e-5, "expected clean fade-out by t=0.995, got {landing}");
    }
}
