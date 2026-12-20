use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Bitmap1,
    ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1Image, ID2D1SolidColorBrush,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::core::{Interface, w};

use crate::win32::enum_windows::WindowEntry;
use crate::win32::thumbnail::DwmThumbnail;

/// Outer panel layout constants in Device-Independent Pixels (DIPs).
const PANEL_MARGIN_LEFT_DIP: f32 = 12.0;
const PANEL_MARGIN_Y_DIP: f32 = 12.0;
const PANEL_WIDTH_DIP: f32 = 364.0;
const PANEL_CORNER_RADIUS_DIP: f32 = 16.0;
const PANEL_OFFSCREEN_PADDING_DIP: f32 = 6.0;

/// Vertical card stack constants in DIPs (sized so 5-7 cards fit cleanly across standard displays).
const PANEL_PADDING_X_DIP: f32 = 12.0;
const PANEL_PADDING_Y_DIP: f32 = 12.0;
const CARD_HEIGHT_DIP: f32 = 118.0;
const CARD_GAP_DIP: f32 = 8.0;
const CARD_CORNER_RADIUS_DIP: f32 = 11.0;
const CARD_INNER_PAD_X_DIP: f32 = 8.0;
const CARD_INNER_PAD_TOP_DIP: f32 = 7.0;
const PREVIEW_SLOT_HEIGHT_DIP: f32 = 80.0;
const PREVIEW_CORNER_RADIUS_DIP: f32 = 7.0;
const MAX_VISIBLE_CARDS: usize = 7;

/// Single visible application card binding window metadata with an optional live DWM thumbnail.
pub struct SwitcherCard {
    pub entry: WindowEntry,
    pub thumbnail: Option<DwmThumbnail>,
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
    glass_fill_brush: ID2D1SolidColorBrush,
    glass_border_brush: ID2D1SolidColorBrush,
    glass_inner_highlight_brush: ID2D1SolidColorBrush,
    glass_shadow_brush: ID2D1SolidColorBrush,
    card_fill_brush: ID2D1SolidColorBrush,
    card_border_brush: ID2D1SolidColorBrush,
    card_selected_fill_brush: ID2D1SolidColorBrush,
    card_selected_border_brush: ID2D1SolidColorBrush,
    preview_well_fill_brush: ID2D1SolidColorBrush,
    preview_well_border_brush: ID2D1SolidColorBrush,
    badge_fill_brush: ID2D1SolidColorBrush,
    text_primary_brush: ID2D1SolidColorBrush,
    text_secondary_brush: ID2D1SolidColorBrush,
    text_muted_brush: ID2D1SolidColorBrush,
    title_text_format: IDWriteTextFormat,
    badge_text_format: IDWriteTextFormat,
    _dwrite_factory: IDWriteFactory,
    target_bitmap: Option<ID2D1Bitmap1>,
    d2d_context: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    _d2d_factory: ID2D1Factory1,
    _dcomp_visual: IDCompositionVisual,
    dcomp_target: IDCompositionTarget,
    dcomp_device: IDCompositionDevice,
    swap_chain: IDXGISwapChain1,
    _d3d_context: ID3D11DeviceContext,
    _d3d_device: ID3D11Device,
    width_px: u32,
    height_px: u32,
    dpi: u32,
}

impl GpuRenderer {
    pub fn new(hwnd: HWND, width_px: u32, height_px: u32, dpi: u32) -> Result<Self, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi = dpi.max(48);

        let (d3d_device, d3d_context) = create_d3d11_device()?;
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|err| format!("ID3D11Device -> IDXGIDevice cast failed: {err}"))?;

        // SAFETY: Queries the parent DXGI adapter and factory that created `d3d_device`.
        let dxgi_adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|err| format!("IDXGIDevice::GetAdapter failed: {err}"))?;
        let dxgi_factory: IDXGIFactory2 = unsafe { dxgi_adapter.GetParent() }
            .map_err(|err| format!("IDXGIAdapter::GetParent::<IDXGIFactory2> failed: {err}"))?;

        let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width_px,
            Height: height_px,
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
            dxgi_factory.CreateSwapChainForComposition(&d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("CreateSwapChainForComposition failed: {err}"))?;

        // SAFETY: Binds the composition swapchain to `hwnd` via DirectComposition visual tree.
        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .map_err(|err| format!("DCompositionCreateDevice failed: {err}"))?;
        let dcomp_target: IDCompositionTarget =
            unsafe { dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|err| format!("CreateTargetForHwnd failed: {err}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { dcomp_device.CreateVisual() }
            .map_err(|err| format!("IDCompositionDevice::CreateVisual failed: {err}"))?;
        unsafe { dcomp_visual.SetContent(&swap_chain) }
            .map_err(|err| format!("IDCompositionVisual::SetContent failed: {err}"))?;
        unsafe { dcomp_target.SetRoot(&dcomp_visual) }
            .map_err(|err| format!("IDCompositionTarget::SetRoot failed: {err}"))?;
        unsafe { dcomp_device.Commit() }
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))?;

        // SAFETY: Initializes single-threaded Direct2D factory, device, and device context.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|err| format!("D2D1CreateFactory failed: {err}"))?;
        let d2d_device: ID2D1Device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .map_err(|err| format!("ID2D1Factory1::CreateDevice failed: {err}"))?;
        let d2d_context: ID2D1DeviceContext =
            unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|err| format!("ID2D1Device::CreateDeviceContext failed: {err}"))?;

        unsafe {
            d2d_context.SetDpi(dpi as f32, dpi as f32);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let target_bitmap = create_target_bitmap(&d2d_context, &swap_chain, dpi)?;
        // SAFETY: Binds the swapchain's backbuffer bitmap as the active Direct2D render target.
        unsafe { d2d_context.SetTarget(&target_bitmap) };

        // SAFETY: Initializes DirectWrite shared factory and `Segoe UI` text formats with ellipsis trimming.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("DWriteCreateFactory failed: {err}"))?;
        let title_text_format = create_trimmed_text_format(
            &dwrite_factory,
            13.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let badge_text_format = create_trimmed_text_format(
            &dwrite_factory,
            10.5,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;

        // Dark glass palette (~0.89 opacity for crisp text contrast over bright desktop windows).
        let glass_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.071,
                g: 0.078,
                b: 0.098,
                a: 0.89,
            },
        )?;
        let glass_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.14,
            },
        )?;
        let glass_inner_highlight_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.045,
            },
        )?;
        let glass_shadow_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.34,
            },
        )?;

        // Application card & typography brushes.
        let card_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.045,
            },
        )?;
        let card_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.085,
            },
        )?;
        let card_selected_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.30,
                g: 0.60,
                b: 1.0,
                a: 0.16,
            },
        )?;
        let card_selected_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.42,
                g: 0.73,
                b: 1.0,
                a: 0.95,
            },
        )?;
        let preview_well_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.38,
            },
        )?;
        let preview_well_border_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.06,
            },
        )?;
        let badge_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.10,
            },
        )?;
        let text_primary_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.96,
                g: 0.97,
                b: 0.99,
                a: 0.98,
            },
        )?;
        let text_secondary_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.87,
                g: 0.90,
                b: 0.94,
                a: 0.88,
            },
        )?;
        let text_muted_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.72,
                g: 0.76,
                b: 0.82,
                a: 0.58,
            },
        )?;

        tracing::info!(
            width_px,
            height_px,
            dpi,
            "Initialized D3D11 + DXGI + DirectComposition + Direct2D + DirectWrite pipeline"
        );

        Ok(Self {
            glass_fill_brush,
            glass_border_brush,
            glass_inner_highlight_brush,
            glass_shadow_brush,
            card_fill_brush,
            card_border_brush,
            card_selected_fill_brush,
            card_selected_border_brush,
            preview_well_fill_brush,
            preview_well_border_brush,
            badge_fill_brush,
            text_primary_brush,
            text_secondary_brush,
            text_muted_brush,
            title_text_format,
            badge_text_format,
            _dwrite_factory: dwrite_factory,
            target_bitmap: Some(target_bitmap),
            d2d_context,
            _d2d_device: d2d_device,
            _d2d_factory: d2d_factory,
            _dcomp_visual: dcomp_visual,
            dcomp_target,
            dcomp_device,
            swap_chain,
            _d3d_context: d3d_context,
            _d3d_device: d3d_device,
            width_px,
            height_px,
            dpi,
        })
    }

    /// Computes how many vertical application cards fit cleanly within the current monitor height
    /// (capped at `MAX_VISIBLE_CARDS` = 7).
    pub fn max_visible_cards(&self) -> usize {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_h_dip = (self.height_px as f32) / scale;
        compute_max_visible_cards(overlay_h_dip)
    }

    /// Resizes the swapchain buffers and updates DPI when the static host window changes
    /// monitors while hidden.
    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: u32) -> Result<(), String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi = dpi.max(48);

        // Must release all Direct2D references to the backbuffer before `ResizeBuffers`.
        // SAFETY: Clears the active target before dropping `self.target_bitmap`.
        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        self.target_bitmap = None;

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
        .map_err(|err| format!("IDXGISwapChain1::ResizeBuffers failed: {err}"))?;

        unsafe { self.d2d_context.SetDpi(dpi as f32, dpi as f32) };
        let bitmap = create_target_bitmap(&self.d2d_context, &self.swap_chain, dpi)?;
        unsafe { self.d2d_context.SetTarget(&bitmap) };
        self.target_bitmap = Some(bitmap);

        self.width_px = width_px;
        self.height_px = height_px;
        self.dpi = dpi;
        Ok(())
    }

    /// Renders one frame of the dark glass panel + application cards via Direct2D/DirectWrite,
    /// synchronizes every live DWM thumbnail's physical `rcDestination` and `opacity` with the
    /// spring X-translation, and presents via `IDXGISwapChain1::Present(sync_interval, 0)`.
    pub fn render_frame(
        &self,
        progress: f32,
        cards: &[SwitcherCard],
        selected_index: Option<usize>,
        sync_interval: u32,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_w_dip = (self.width_px as f32) / scale;
        let overlay_h_dip = (self.height_px as f32) / scale;

        let panel_width =
            PANEL_WIDTH_DIP.min((overlay_w_dip - PANEL_MARGIN_LEFT_DIP - 4.0).max(120.0));
        let travel_x = PANEL_MARGIN_LEFT_DIP + panel_width + PANEL_OFFSCREEN_PADDING_DIP;
        let offset_x = (progress - 1.0) * travel_x;

        let panel_top = PANEL_MARGIN_Y_DIP;
        let panel_bottom = (overlay_h_dip - PANEL_MARGIN_Y_DIP).max(panel_top + 64.0);
        let panel_left = PANEL_MARGIN_LEFT_DIP;
        let panel_right = panel_left + panel_width;

        let visible_cards = cards.len().min(compute_max_visible_cards(overlay_h_dip));

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let draw_text_opts = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;

        // Track each card's preview slot in untransformed panel DIPs so we can update DWM
        // thumbnails in physical pixels immediately before `Present`.
        let mut preview_slots_dip = [D2D_RECT_F::default(); MAX_VISIBLE_CARDS];

        // SAFETY: `BeginDraw`/`EndDraw` bracket all Direct2D/DirectWrite draw calls on the UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            if panel_right + offset_x > -2.0 {
                // GPU-only horizontal slide via Direct2D matrix transform (no SetWindowPos!).
                set_d2d_translation(&self.d2d_context, offset_x, 0.0);

                // 1. Outer ambient shadow rim.
                let outer_shadow_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: panel_left - 1.0,
                        top: panel_top - 1.0,
                        right: panel_right + 1.0,
                        bottom: panel_bottom + 1.0,
                    },
                    radiusX: PANEL_CORNER_RADIUS_DIP + 1.0,
                    radiusY: PANEL_CORNER_RADIUS_DIP + 1.0,
                };
                self.d2d_context.DrawRoundedRectangle(
                    &outer_shadow_rect,
                    &self.glass_shadow_brush,
                    2.0,
                    None::<&ID2D1StrokeStyle>,
                );

                // 2. High-contrast dark glass background (~0.89 opacity).
                let panel_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: panel_left,
                        top: panel_top,
                        right: panel_right,
                        bottom: panel_bottom,
                    },
                    radiusX: PANEL_CORNER_RADIUS_DIP,
                    radiusY: PANEL_CORNER_RADIUS_DIP,
                };
                self.d2d_context
                    .FillRoundedRectangle(&panel_rounded, &self.glass_fill_brush);

                // 3. Soft inner sheen & crisp frost hairline border.
                let inner_sheen = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: panel_left + 1.5,
                        top: panel_top + 1.5,
                        right: panel_right - 1.5,
                        bottom: panel_bottom - 1.5,
                    },
                    radiusX: (PANEL_CORNER_RADIUS_DIP - 1.5).max(1.0),
                    radiusY: (PANEL_CORNER_RADIUS_DIP - 1.5).max(1.0),
                };
                self.d2d_context.DrawRoundedRectangle(
                    &inner_sheen,
                    &self.glass_inner_highlight_brush,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                let border_rounded = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: panel_left + 0.5,
                        top: panel_top + 0.5,
                        right: panel_right - 0.5,
                        bottom: panel_bottom - 0.5,
                    },
                    radiusX: (PANEL_CORNER_RADIUS_DIP - 0.5).max(1.0),
                    radiusY: (PANEL_CORNER_RADIUS_DIP - 0.5).max(1.0),
                };
                self.d2d_context.DrawRoundedRectangle(
                    &border_rounded,
                    &self.glass_border_brush,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                // 4. Vertical list of application cards (or empty state).
                if visible_cards == 0 && !cards.is_empty() {
                    // Fallback safety if tiny window height.
                } else if cards.is_empty() {
                    let empty_rect = D2D_RECT_F {
                        left: panel_left + PANEL_PADDING_X_DIP,
                        top: panel_top + PANEL_PADDING_Y_DIP,
                        right: panel_right - PANEL_PADDING_X_DIP,
                        bottom: panel_bottom - PANEL_PADDING_Y_DIP,
                    };
                    self.d2d_context.DrawText(
                        w!("No active windows").as_wide(),
                        &self.badge_text_format,
                        &empty_rect,
                        &self.text_muted_brush,
                        draw_text_opts,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                } else {
                    let card_left = panel_left + PANEL_PADDING_X_DIP;
                    let card_right = panel_right - PANEL_PADDING_X_DIP;

                    for (idx, card) in cards.iter().take(visible_cards).enumerate() {
                        let is_selected = selected_index == Some(idx);
                        let card_top = panel_top
                            + PANEL_PADDING_Y_DIP
                            + (idx as f32) * (CARD_HEIGHT_DIP + CARD_GAP_DIP);
                        let card_bottom = card_top + CARD_HEIGHT_DIP;

                        // Card container fill.
                        let card_rounded = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: card_left,
                                top: card_top,
                                right: card_right,
                                bottom: card_bottom,
                            },
                            radiusX: CARD_CORNER_RADIUS_DIP,
                            radiusY: CARD_CORNER_RADIUS_DIP,
                        };
                        let fill_brush = if is_selected {
                            &self.card_selected_fill_brush
                        } else {
                            &self.card_fill_brush
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&card_rounded, fill_brush);

                        // Preview stage well (top region of card).
                        let preview_rect = D2D_RECT_F {
                            left: card_left + CARD_INNER_PAD_X_DIP,
                            top: card_top + CARD_INNER_PAD_TOP_DIP,
                            right: card_right - CARD_INNER_PAD_X_DIP,
                            bottom: card_top + CARD_INNER_PAD_TOP_DIP + PREVIEW_SLOT_HEIGHT_DIP,
                        };
                        preview_slots_dip[idx] = D2D_RECT_F {
                            left: preview_rect.left + 1.0,
                            top: preview_rect.top + 1.0,
                            right: preview_rect.right - 1.0,
                            bottom: preview_rect.bottom - 1.0,
                        };

                        let preview_rounded = D2D1_ROUNDED_RECT {
                            rect: preview_rect,
                            radiusX: PREVIEW_CORNER_RADIUS_DIP,
                            radiusY: PREVIEW_CORNER_RADIUS_DIP,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&preview_rounded, &self.preview_well_fill_brush);
                        self.d2d_context.DrawRoundedRectangle(
                            &preview_rounded,
                            &self.preview_well_border_brush,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );

                        if card.thumbnail.is_none() {
                            self.d2d_context.DrawText(
                                w!("Preview unavailable").as_wide(),
                                &self.badge_text_format,
                                &preview_rect,
                                &self.text_muted_brush,
                                draw_text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }

                        // Window title row (bottom region of card).
                        let title_top = preview_rect.bottom + 4.0;
                        let title_bottom = card_bottom - 5.0;
                        let title_right = if card.entry.is_minimized {
                            let badge_rect = D2D_RECT_F {
                                left: (preview_rect.right - 36.0).max(preview_rect.left),
                                top: title_top + 2.0,
                                right: preview_rect.right,
                                bottom: (title_bottom - 2.0).max(title_top + 12.0),
                            };
                            let badge_rounded = D2D1_ROUNDED_RECT {
                                rect: badge_rect,
                                radiusX: 4.0,
                                radiusY: 4.0,
                            };
                            self.d2d_context
                                .FillRoundedRectangle(&badge_rounded, &self.badge_fill_brush);
                            self.d2d_context.DrawText(
                                w!("MIN").as_wide(),
                                &self.badge_text_format,
                                &badge_rect,
                                &self.text_muted_brush,
                                draw_text_opts,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                            (badge_rect.left - 6.0).max(preview_rect.left)
                        } else {
                            preview_rect.right
                        };

                        let title_rect = D2D_RECT_F {
                            left: preview_rect.left + 2.0,
                            top: title_top,
                            right: title_right,
                            bottom: title_bottom,
                        };
                        let title_brush = if is_selected {
                            &self.text_primary_brush
                        } else {
                            &self.text_secondary_brush
                        };
                        self.d2d_context.DrawText(
                            card.entry.display_title_utf16(),
                            &self.title_text_format,
                            &title_rect,
                            title_brush,
                            draw_text_opts,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );

                        // Card border (distinct accent highlight ring for selected card).
                        if is_selected {
                            let highlight_rect = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: card_left + 1.0,
                                    top: card_top + 1.0,
                                    right: card_right - 1.0,
                                    bottom: card_bottom - 1.0,
                                },
                                radiusX: (CARD_CORNER_RADIUS_DIP - 1.0).max(1.0),
                                radiusY: (CARD_CORNER_RADIUS_DIP - 1.0).max(1.0),
                            };
                            self.d2d_context.DrawRoundedRectangle(
                                &highlight_rect,
                                &self.card_selected_border_brush,
                                2.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        } else {
                            let subtle_border = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: card_left + 0.5,
                                    top: card_top + 0.5,
                                    right: card_right - 0.5,
                                    bottom: card_bottom - 0.5,
                                },
                                radiusX: (CARD_CORNER_RADIUS_DIP - 0.5).max(1.0),
                                radiusY: (CARD_CORNER_RADIUS_DIP - 0.5).max(1.0),
                            };
                            self.d2d_context.DrawRoundedRectangle(
                                &subtle_border,
                                &self.card_border_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        }
                    }
                }

                // Reset transform back to identity before finishing the command list.
                set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            } else {
                // Panel is completely off-screen left: still compute translated slot coords so
                // any active DWM thumbnails cleanly hide (`right <= 0`).
                let card_left = panel_left + PANEL_PADDING_X_DIP;
                let card_right = panel_right - PANEL_PADDING_X_DIP;
                for (idx, slot) in preview_slots_dip.iter_mut().take(visible_cards).enumerate() {
                    let card_top = panel_top
                        + PANEL_PADDING_Y_DIP
                        + (idx as f32) * (CARD_HEIGHT_DIP + CARD_GAP_DIP);
                    *slot = D2D_RECT_F {
                        left: card_left + CARD_INNER_PAD_X_DIP + 1.0,
                        top: card_top + CARD_INNER_PAD_TOP_DIP + 1.0,
                        right: card_right - CARD_INNER_PAD_X_DIP - 1.0,
                        bottom: card_top + CARD_INNER_PAD_TOP_DIP + PREVIEW_SLOT_HEIGHT_DIP - 1.0,
                    };
                }
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw failed: {err}"))?;
        }

        // Synchronize live DWM thumbnails in physical pixels + spring opacity right before Present.
        let thumb_opacity = spring_progress_to_opacity(progress);
        for (idx, card) in cards.iter().enumerate() {
            if let Some(thumb) = &card.thumbnail {
                if idx < visible_cards {
                    let slot_px =
                        preview_slot_to_physical_rect(preview_slots_dip[idx], offset_x, scale);
                    thumb.update_in_slot(slot_px, thumb_opacity);
                } else {
                    thumb.update_in_slot(RECT::default(), 0);
                }
            }
        }

        // SAFETY: Presents the rendered backbuffer; `sync_interval = 1` locks to display VSync.
        let hr = unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)) };
        if hr == DXGI_STATUS_OCCLUDED {
            return Ok(PresentOutcome::Occluded);
        }
        hr.ok()
            .map_err(|err| format!("IDXGISwapChain1::Present({sync_interval}, 0) failed: {err}"))?;

        Ok(PresentOutcome::Presented)
    }

    pub fn commit_composition(&self) -> Result<(), String> {
        // SAFETY: Flushes pending DirectComposition visual tree changes to DWM.
        unsafe { self.dcomp_device.Commit() }
            .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        // Detach Direct2D target and DirectComposition visual cleanly before COM objects drop.
        unsafe {
            self.d2d_context.SetTarget(None::<&ID2D1Image>);
            let _ = self.dcomp_target.SetRoot(None::<&IDCompositionVisual>);
            let _ = self.dcomp_device.Commit();
        }
    }
}

/// Computes how many cards fit vertically inside `overlay_h_dip`, clamped to `1..=MAX_VISIBLE_CARDS`.
pub fn compute_max_visible_cards(overlay_h_dip: f32) -> usize {
    let panel_h = (overlay_h_dip - 2.0 * PANEL_MARGIN_Y_DIP).max(0.0);
    let inner_h = (panel_h - 2.0 * PANEL_PADDING_Y_DIP).max(0.0);
    let count = ((inner_h + CARD_GAP_DIP) / (CARD_HEIGHT_DIP + CARD_GAP_DIP)).floor() as usize;
    count.clamp(1, MAX_VISIBLE_CARDS)
}

/// Converts a card preview slot in untransformed DIPs + GPU spring X-offset (in DIPs)
/// into physical pixel coordinates of the static destination `HWND`.
///
/// Computes `width` and `height` from the untranslated slot size and uses `(x + 0.5).floor()`
/// so physical dimensions remain 100% invariant (zero 1px shimmer) across negative/positive X.
pub fn preview_slot_to_physical_rect(slot_dip: D2D_RECT_F, offset_x_dip: f32, dpi_scale: f32) -> RECT {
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

fn create_trimmed_text_format(
    factory: &IDWriteFactory,
    font_size_dip: f32,
    horizontal_align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    // SAFETY: Creates a `Segoe UI` text format with single-line character ellipsis trimming.
    unsafe {
        let fmt = factory
            .CreateTextFormat(
                w!("Segoe UI"),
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

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let feature_levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];

    match try_create_d3d11_device(D3D_DRIVER_TYPE_HARDWARE, &feature_levels) {
        Ok(pair) => Ok(pair),
        Err(hw_err) => {
            tracing::warn!(
                error = %hw_err,
                "Hardware D3D11 device creation failed; falling back to WARP software rasterizer"
            );
            try_create_d3d11_device(D3D_DRIVER_TYPE_WARP, &feature_levels).map_err(|warp_err| {
                format!(
                    "D3D11CreateDevice failed for both HARDWARE ({hw_err}) and WARP ({warp_err})"
                )
            })
        }
    }
}

fn try_create_d3d11_device(
    driver_type: D3D_DRIVER_TYPE,
    feature_levels: &[D3D_FEATURE_LEVEL],
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut actual_level = D3D_FEATURE_LEVEL_11_0;

    // SAFETY: Out-pointers are valid stack variables; `BGRA_SUPPORT` is required for Direct2D.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            driver_type,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut actual_level),
            Some(&mut context),
        )
    }
    .map_err(|err| format!("{err}"))?;

    let device = device.ok_or_else(|| "D3D11CreateDevice returned null device".to_owned())?;
    let context = context.ok_or_else(|| "D3D11CreateDevice returned null context".to_owned())?;
    tracing::debug!(?driver_type, ?actual_level, "Created D3D11 device");
    Ok((device, context))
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
            left: 33.0,
            top: 32.0,
            right: 355.0,
            bottom: 110.0,
        };

        // At rest (`offset_x = 0.0`) under 150% DPI (`scale = 1.5`)
        let rest_px = preview_slot_to_physical_rect(slot, 0.0, 1.5);
        assert_eq!(rest_px.left, 50);
        assert_eq!(rest_px.top, 48);
        assert_eq!(rest_px.right, 533);
        assert_eq!(rest_px.bottom, 165);

        // Mid-slide (`offset_x = -200.0`) preserves exact physical width & height
        let slide_px = preview_slot_to_physical_rect(slot, -200.0, 1.5);
        assert_eq!(slide_px.right - slide_px.left, rest_px.right - rest_px.left);
        assert_eq!(slide_px.bottom - slide_px.top, rest_px.bottom - slide_px.top);
        assert!(slide_px.left < 0);
    }

    #[test]
    fn fits_five_to_seven_cards_across_standard_monitor_heights() {
        // 1080p @ 150% DPI (~672 DIP work height) -> 5 cards
        assert_eq!(compute_max_visible_cards(672.0), 5);
        // 1080p @ 125% DPI (~816 DIP work height) -> 6 cards
        assert_eq!(compute_max_visible_cards(816.0), 6);
        // 1080p @ 100% DPI (~1032 DIP work height) -> 7 cards (cap)
        assert_eq!(compute_max_visible_cards(1032.0), 7);
    }

    #[test]
    fn clamps_spring_progress_to_valid_u8_opacity() {
        assert_eq!(spring_progress_to_opacity(-0.1), 0);
        assert_eq!(spring_progress_to_opacity(0.0), 0);
        assert_eq!(spring_progress_to_opacity(0.5), 128);
        assert_eq!(spring_progress_to_opacity(1.0), 255);
        assert_eq!(spring_progress_to_opacity(1.04), 255);
    }
}
