use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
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
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::core::Interface;

/// Visual layout constants in Device-Independent Pixels (DIPs).
const PANEL_MARGIN_LEFT_DIP: f32 = 12.0;
const PANEL_MARGIN_Y_DIP: f32 = 12.0;
const PANEL_WIDTH_DIP: f32 = 364.0;
const PANEL_CORNER_RADIUS_DIP: f32 = 16.0;
/// Extra off-screen clearance so border and shadow are 100% hidden at `progress = 0.0`.
const PANEL_OFFSCREEN_PADDING_DIP: f32 = 6.0;

/// Result of presenting a frame to the swapchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentOutcome {
    Presented,
    Occluded,
}

/// GPU compositing pipeline:
/// `D3D11Device` -> `IDXGISwapChain1 (PREMULTIPLIED)` -> `DirectComposition` -> `Direct2D`.
///
/// Field order is intentional for safe RAII drop order (Direct2D resources release backbuffer
/// references first, then DirectComposition detaches from the HWND, then SwapChain & D3D11).
pub struct GpuRenderer {
    glass_fill_brush: ID2D1SolidColorBrush,
    glass_border_brush: ID2D1SolidColorBrush,
    glass_inner_highlight_brush: ID2D1SolidColorBrush,
    glass_shadow_brush: ID2D1SolidColorBrush,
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

        // Dark glass palette (obsidian translucent surface + subtle frost hairline border).
        let glass_fill_brush = create_brush(
            &d2d_context,
            D2D1_COLOR_F {
                r: 0.075,
                g: 0.082,
                b: 0.102,
                a: 0.86,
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
                a: 0.30,
            },
        )?;

        tracing::info!(
            width_px,
            height_px,
            dpi,
            "Initialized D3D11 + DXGI + DirectComposition + Direct2D pipeline"
        );

        Ok(Self {
            glass_fill_brush,
            glass_border_brush,
            glass_inner_highlight_brush,
            glass_shadow_brush,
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

    /// Renders one frame of the rounded dark glass panel translated along the X axis
    /// inside the GPU (`SetTransform`), then presents via `Present(sync_interval, 0)`.
    ///
    /// `progress`: `0.0` = completely off-screen left, `1.0` = resting open position.
    pub fn render_frame(
        &self,
        progress: f32,
        sync_interval: u32,
    ) -> Result<PresentOutcome, String> {
        let scale = (self.dpi as f32) / 96.0;
        let overlay_w_dip = (self.width_px as f32) / scale;
        let overlay_h_dip = (self.height_px as f32) / scale;

        let panel_width = PANEL_WIDTH_DIP.min((overlay_w_dip - PANEL_MARGIN_LEFT_DIP - 4.0).max(64.0));
        let travel_x = PANEL_MARGIN_LEFT_DIP + panel_width + PANEL_OFFSCREEN_PADDING_DIP;
        let offset_x = (progress - 1.0) * travel_x;

        let panel_top = PANEL_MARGIN_Y_DIP;
        let panel_bottom = (overlay_h_dip - PANEL_MARGIN_Y_DIP).max(panel_top + 48.0);
        let panel_left = PANEL_MARGIN_LEFT_DIP;
        let panel_right = panel_left + panel_width;

        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        // SAFETY: `BeginDraw`/`EndDraw` bracket all Direct2D drawing commands on the UI thread.
        unsafe {
            self.d2d_context.BeginDraw();
            set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            self.d2d_context.Clear(Some(&clear_transparent));

            // Only issue draw calls if any part of the panel could intersect the viewport.
            if panel_right + offset_x > -2.0 {
                // GPU-only horizontal slide via Direct2D matrix transform (no SetWindowPos!).
                set_d2d_translation(&self.d2d_context, offset_x, 0.0);

                // 1. Subtle outer ambient shadow rim for depth separation over dark wallpapers.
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

                // 2. Semi-transparent dark glass fill.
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

                // 3. Soft inner sheen inset by 1.5 DIP.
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

                // 4. Crisp 1.0 DIP translucent frost border aligned on half-pixel center.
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

                // Reset transform back to identity before finishing the command list.
                set_d2d_translation(&self.d2d_context, 0.0, 0.0);
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("ID2D1DeviceContext::EndDraw failed: {err}"))?;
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
