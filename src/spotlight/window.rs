use std::collections::HashMap;
use std::mem::{ManuallyDrop, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    IDWriteInlineObject, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, HGDIOBJ,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SetWindowRgn,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, SetFocus, UnregisterHotKey, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_RETURN, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, KillTimer,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::config::SpotlightConfig;
use crate::spotlight::actions::{ContextMenuOutcome, execute_entry, show_item_context_menu};
use crate::spotlight::indexer::{EntryKind, IndexEntry, SpotlightIndexer};
use crate::spotlight::search::{SearchResult, query_entries};
use crate::win32::gpu_context::SharedGpuContext;

const SPOTLIGHT_CLASS_NAME: PCWSTR = w!("LycoShellSpotlightWindow");
const HOTKEY_ID_SPOTLIGHT: i32 = 9001;
const CARET_TIMER_ID: usize = 9101;
const CARET_BLINK_MS: u32 = 530;

const PANEL_WIDTH_DIP: f32 = 640.0;
const SEARCH_BAR_HEIGHT_DIP: f32 = 56.0;
const ROW_HEIGHT_DIP: f32 = 48.0;
const PANEL_PAD_Y_DIP: f32 = 8.0;
const PANEL_RADIUS_DIP: f32 = 14.0;
const MAX_VISIBLE_ROWS: usize = 8;
const MAX_QUERY_CHARS: usize = 128;

#[inline]
fn safe_clamp(value: f32, min: f32, max: f32) -> f32 {
    let lo = min.min(max);
    let hi = min.max(max);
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

struct SpotlightRenderer {
    _gpu: Rc<SharedGpuContext>,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    swap_chain: IDXGISwapChain1,
    d2d_context: ID2D1DeviceContext,
    _target_bitmap: ID2D1Bitmap1,
    _dwrite_factory: IDWriteFactory,
    wic_factory: Option<IWICImagingFactory>,
    query_format: IDWriteTextFormat,
    title_format: IDWriteTextFormat,
    subtitle_format: IDWriteTextFormat,
    badge_format: IDWriteTextFormat,
    bg_brush: ID2D1SolidColorBrush,
    border_brush: ID2D1SolidColorBrush,
    divider_brush: ID2D1SolidColorBrush,
    row_selected_brush: ID2D1SolidColorBrush,
    row_hover_brush: ID2D1SolidColorBrush,
    text_primary_brush: ID2D1SolidColorBrush,
    text_muted_brush: ID2D1SolidColorBrush,
    accent_brush: ID2D1SolidColorBrush,
    icon_cache: HashMap<String, Option<ID2D1Bitmap1>>,
    dpi_scale: f32,
}

impl SpotlightRenderer {
    fn new(
        hwnd: HWND,
        gpu: Rc<SharedGpuContext>,
        width_px: u32,
        height_px: u32,
        dpi: u32,
    ) -> Result<Self, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi = dpi.max(48);
        let dpi_scale = (dpi as f32) / 96.0;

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

        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("Spotlight CreateSwapChainForComposition failed: {err}"))?;

        let dcomp_target: IDCompositionTarget =
            unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|err| format!("Spotlight CreateTargetForHwnd failed: {err}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { gpu.dcomp_device.CreateVisual() }
            .map_err(|err| format!("Spotlight CreateVisual failed: {err}"))?;
        unsafe { dcomp_visual.SetContent(&swap_chain) }
            .map_err(|err| format!("Spotlight SetContent failed: {err}"))?;
        unsafe { dcomp_target.SetRoot(&dcomp_visual) }
            .map_err(|err| format!("Spotlight SetRoot failed: {err}"))?;
        unsafe { gpu.dcomp_device.Commit() }
            .map_err(|err| format!("Spotlight Commit failed: {err}"))?;

        let d2d_context: ID2D1DeviceContext =
            unsafe { gpu.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|err| format!("Spotlight CreateDeviceContext failed: {err}"))?;
        unsafe {
            d2d_context.SetDpi(dpi as f32, dpi as f32);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
            .map_err(|err| format!("Spotlight swap_chain.GetBuffer(0) failed: {err}"))?;
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi as f32,
            dpiY: dpi as f32,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let target_bitmap: ID2D1Bitmap1 =
            unsafe { d2d_context.CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props)) }
                .map_err(|err| format!("Spotlight CreateBitmapFromDxgiSurface failed: {err}"))?;
        unsafe { d2d_context.SetTarget(&target_bitmap) };

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("Spotlight DWriteCreateFactory failed: {err}"))?;

        let wic_factory: Option<IWICImagingFactory> =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();

        let query_format = create_text_format(&dwrite_factory, 19.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        let title_format = create_text_format(&dwrite_factory, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        let subtitle_format = create_text_format(&dwrite_factory, 11.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        let badge_format = create_text_format(&dwrite_factory, 11.0, DWRITE_FONT_WEIGHT_MEDIUM)?;

        let bg_brush = create_brush(&d2d_context, 18.0 / 255.0, 18.0 / 255.0, 22.0 / 255.0, 0.95)?;
        let border_brush = create_brush(&d2d_context, 1.0, 1.0, 1.0, 0.12)?;
        let divider_brush = create_brush(&d2d_context, 1.0, 1.0, 1.0, 0.08)?;
        let row_selected_brush = create_brush(&d2d_context, 1.0, 1.0, 1.0, 0.13)?;
        let row_hover_brush = create_brush(&d2d_context, 1.0, 1.0, 1.0, 0.06)?;
        let text_primary_brush = create_brush(&d2d_context, 0.96, 0.96, 0.98, 1.0)?;
        let text_muted_brush = create_brush(&d2d_context, 0.72, 0.72, 0.78, 0.85)?;
        let accent_brush = create_brush(&d2d_context, 0.35, 0.65, 1.0, 1.0)?;

        Ok(Self {
            _gpu: gpu,
            _dcomp_target: dcomp_target,
            _dcomp_visual: dcomp_visual,
            swap_chain,
            d2d_context,
            _target_bitmap: target_bitmap,
            _dwrite_factory: dwrite_factory,
            wic_factory,
            query_format,
            title_format,
            subtitle_format,
            badge_format,
            bg_brush,
            border_brush,
            divider_brush,
            row_selected_brush,
            row_hover_brush,
            text_primary_brush,
            text_muted_brush,
            accent_brush,
            icon_cache: HashMap::new(),
            dpi_scale,
        })
    }

    fn get_or_extract_icon(&mut self, entry: &IndexEntry) -> Option<ID2D1Bitmap1> {
        if matches!(entry.kind, EntryKind::Calc | EntryKind::Command) {
            return None;
        }
        if let Some(cached) = self.icon_cache.get(&entry.path) {
            return cached.clone();
        }
        let extracted = self.extract_shell_icon_bitmap(&entry.path);
        if self.icon_cache.len() > 256 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(entry.path.clone(), extracted.clone());
        extracted
    }

    fn extract_shell_icon_bitmap(&self, path: &str) -> Option<ID2D1Bitmap1> {
        let wic = self.wic_factory.as_ref()?;
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);

        let mut shfi = SHFILEINFOW::default();
        let ret = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if ret == 0 || shfi.hIcon.is_invalid() {
            return None;
        }

        let bitmap = unsafe {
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
            self.d2d_context
                .CreateBitmapFromWicBitmap(&converter, None)
                .ok()
        };
        bitmap
    }

    fn render(
        &mut self,
        query: &str,
        results: &[SearchResult],
        selected_index: usize,
        hovered_index: Option<usize>,
        caret_visible: bool,
    ) -> Result<f32, String> {
        let visible_rows = results.len().min(MAX_VISIBLE_ROWS);
        let panel_h = compute_panel_height_dip(visible_rows);

        // Pre-fetch icons before BeginDraw so we don't mutate cache inside drawing commands.
        let mut row_icons: Vec<Option<ID2D1Bitmap1>> = Vec::with_capacity(visible_rows);
        for item in results.iter().take(visible_rows) {
            row_icons.push(self.get_or_extract_icon(&item.entry));
        }

        let clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let panel_rect = D2D_RECT_F {
            left: 1.0,
            top: 1.0,
            right: PANEL_WIDTH_DIP - 1.0,
            bottom: panel_h - 1.0,
        };
        let panel_rounded = D2D1_ROUNDED_RECT {
            rect: panel_rect,
            radiusX: PANEL_RADIUS_DIP,
            radiusY: PANEL_RADIUS_DIP,
        };

        unsafe {
            self.d2d_context.BeginDraw();
            self.d2d_context.Clear(Some(&clear));

            // Panel background + crisp border
            self.d2d_context
                .FillRoundedRectangle(&panel_rounded, &self.bg_brush);
            self.d2d_context
                .DrawRoundedRectangle(&panel_rounded, &self.border_brush, 1.0, None);

            // Search icon (magnifying glass vector) on left of input bar
            let lens_cx = 26.0;
            let lens_cy = SEARCH_BAR_HEIGHT_DIP * 0.5 - 1.0;
            self.d2d_context.DrawEllipse(
                &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: Vector2 {
                        x: lens_cx,
                        y: lens_cy,
                    },
                    radiusX: 7.0,
                    radiusY: 7.0,
                },
                &self.text_muted_brush,
                1.8,
                None,
            );
            self.d2d_context.DrawLine(
                Vector2 {
                    x: lens_cx + 5.0,
                    y: lens_cy + 5.0,
                },
                Vector2 {
                    x: lens_cx + 10.5,
                    y: lens_cy + 10.5,
                },
                &self.text_muted_brush,
                1.8,
                None,
            );

            // Search input text or placeholder
            let text_rect = D2D_RECT_F {
                left: 48.0,
                top: 6.0,
                right: PANEL_WIDTH_DIP - 20.0,
                bottom: SEARCH_BAR_HEIGHT_DIP - 4.0,
            };
            if query.is_empty() {
                let placeholder: Vec<u16> = "Search apps, files, math, or ? web..."
                    .encode_utf16()
                    .collect();
                self.d2d_context.DrawText(
                    &placeholder,
                    &self.query_format,
                    &text_rect,
                    &self.text_muted_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                if caret_visible {
                    self.d2d_context.DrawLine(
                        Vector2 { x: 48.0, y: 15.0 },
                        Vector2 {
                            x: 48.0,
                            y: SEARCH_BAR_HEIGHT_DIP - 15.0,
                        },
                        &self.accent_brush,
                        1.6,
                        None,
                    );
                }
            } else {
                let display = if caret_visible {
                    format!("{query}|")
                } else {
                    query.to_owned()
                };
                let wide: Vec<u16> = display.encode_utf16().collect();
                self.d2d_context.DrawText(
                    &wide,
                    &self.query_format,
                    &text_rect,
                    &self.text_primary_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Divider & Result rows
            if visible_rows > 0 {
                self.d2d_context.DrawLine(
                    Vector2 {
                        x: 14.0,
                        y: SEARCH_BAR_HEIGHT_DIP,
                    },
                    Vector2 {
                        x: PANEL_WIDTH_DIP - 14.0,
                        y: SEARCH_BAR_HEIGHT_DIP,
                    },
                    &self.divider_brush,
                    1.0,
                    None,
                );

                for (idx, item) in results.iter().take(visible_rows).enumerate() {
                    let row_top = SEARCH_BAR_HEIGHT_DIP + PANEL_PAD_Y_DIP + (idx as f32) * ROW_HEIGHT_DIP;
                    let row_rect = D2D_RECT_F {
                        left: 10.0,
                        top: row_top,
                        right: PANEL_WIDTH_DIP - 10.0,
                        bottom: row_top + ROW_HEIGHT_DIP - 4.0,
                    };
                    if idx == selected_index {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: row_rect,
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&rr, &self.row_selected_brush);
                    } else if hovered_index == Some(idx) {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: row_rect,
                            radiusX: 8.0,
                            radiusY: 8.0,
                        };
                        self.d2d_context
                            .FillRoundedRectangle(&rr, &self.row_hover_brush);
                    }

                    // Icon box (28x28 DIP)
                    let icon_size = 28.0;
                    let icon_left = row_rect.left + 10.0;
                    let icon_top = row_rect.top + ((ROW_HEIGHT_DIP - 4.0) - icon_size) * 0.5;
                    let icon_rect = D2D_RECT_F {
                        left: icon_left,
                        top: icon_top,
                        right: icon_left + icon_size,
                        bottom: icon_top + icon_size,
                    };

                    if let Some(Some(bmp)) = row_icons.get(idx) {
                        self.d2d_context.DrawBitmap(
                            bmp,
                            Some(&icon_rect),
                            1.0,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    } else {
                        self.draw_fallback_icon(item.entry.kind, icon_rect);
                    }

                    // Title & subtitle
                    let text_left = icon_rect.right + 12.0;
                    let text_right = row_rect.right - 14.0;
                    let title_rect = D2D_RECT_F {
                        left: text_left,
                        top: row_rect.top + 4.0,
                        right: text_right,
                        bottom: row_rect.top + 24.0,
                    };
                    let sub_rect = D2D_RECT_F {
                        left: text_left,
                        top: row_rect.top + 23.0,
                        right: text_right,
                        bottom: row_rect.bottom - 3.0,
                    };

                    let title_w: Vec<u16> = item.entry.title.encode_utf16().collect();
                    self.d2d_context.DrawText(
                        &title_w,
                        &self.title_format,
                        &title_rect,
                        &self.text_primary_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    if !item.subtitle.is_empty() {
                        let sub_w: Vec<u16> = item.subtitle.encode_utf16().collect();
                        self.d2d_context.DrawText(
                            &sub_w,
                            &self.subtitle_format,
                            &sub_rect,
                            &self.text_muted_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("Spotlight EndDraw failed: {err}"))?;
        }

        let _ = unsafe { self.swap_chain.Present(1, DXGI_PRESENT(0)) };
        let _ = unsafe { self._gpu.dcomp_device.Commit() };
        Ok(panel_h)
    }

    unsafe fn draw_fallback_icon(&self, kind: EntryKind, rect: D2D_RECT_F) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 7.0,
            radiusY: 7.0,
        };
        unsafe {
            self.d2d_context
                .FillRoundedRectangle(&rr, &self.row_selected_brush);
            self.d2d_context
                .DrawRoundedRectangle(&rr, &self.border_brush, 1.0, None);
        }
        let glyph = match kind {
            EntryKind::Calc => "=",
            EntryKind::Command => ">_",
            EntryKind::Folder => "[]",
            EntryKind::App => "A",
            EntryKind::File => "F",
        };
        let wide: Vec<u16> = glyph.encode_utf16().collect();
        let glyph_rect = D2D_RECT_F {
            left: rect.left + 6.0,
            top: rect.top,
            right: rect.right - 2.0,
            bottom: rect.bottom,
        };
        unsafe {
            self.d2d_context.DrawText(
                &wide,
                &self.badge_format,
                &glyph_rect,
                &self.accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

fn compute_panel_height_dip(visible_rows: usize) -> f32 {
    if visible_rows == 0 {
        SEARCH_BAR_HEIGHT_DIP + 2.0
    } else {
        SEARCH_BAR_HEIGHT_DIP + PANEL_PAD_Y_DIP * 2.0 + (visible_rows as f32) * ROW_HEIGHT_DIP
    }
}

fn create_text_format(
    factory: &IDWriteFactory,
    size_dip: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat, String> {
    let format = unsafe {
        factory.CreateTextFormat(
            w!("Segoe UI"),
            None::<&IDWriteFontCollection>,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_dip,
            w!("en-US"),
        )
    }
    .map_err(|err| format!("Spotlight CreateTextFormat failed: {err}"))?;

    unsafe {
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = format.SetTrimming(&trimming, None::<&IDWriteInlineObject>);
    }
    Ok(format)
}

fn create_brush(
    ctx: &ID2D1DeviceContext,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Result<ID2D1SolidColorBrush, String> {
    unsafe {
        ctx.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)
            .map_err(|err| format!("Spotlight CreateSolidColorBrush failed: {err}"))
    }
}

struct SpotlightWindowState {
    hwnd: HWND,
    config: SpotlightConfig,
    indexer: SpotlightIndexer,
    cached_entries: Vec<IndexEntry>,
    query: String,
    results: Vec<SearchResult>,
    selected_index: usize,
    hovered_index: Option<usize>,
    visible: bool,
    caret_visible: bool,
    context_menu_open: bool,
    hotkey_registered: bool,
    last_region_h_px: i32,
    renderer: SpotlightRenderer,
}

impl SpotlightWindowState {
    fn open(&mut self) {
        self.indexer.request_refresh_if_stale();
        if let Some(snap) = self.indexer.try_snapshot() {
            self.cached_entries = snap;
        }
        self.query.clear();
        self.results.clear();
        self.selected_index = 0;
        self.hovered_index = None;
        self.caret_visible = true;
        self.visible = true;

        self.position_on_active_monitor();
        self.redraw_and_sync_region();

        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
            let _ = SetTimer(Some(self.hwnd), CARET_TIMER_ID, CARET_BLINK_MS, None);
        }
    }

    fn close(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.hovered_index = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CARET_TIMER_ID);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn toggle(&mut self) {
        if self.visible {
            self.close();
        } else {
            self.open();
        }
    }

    fn position_on_active_monitor(&self) {
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let hmon = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };

        let win_w = (PANEL_WIDTH_DIP * self.renderer.dpi_scale).round() as i32;
        let work_w = (work.right - work.left).max(win_w);
        let work_h = (work.bottom - work.top).max(400);
        let x = work.left + (work_w - win_w) / 2;
        let y = work.top + ((work_h as f32) * 0.18).round() as i32;

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn refresh_query(&mut self) {
        if self.cached_entries.is_empty() {
            if let Some(snap) = self.indexer.try_snapshot() {
            self.cached_entries = snap;
        }
        }
        self.results = query_entries(&self.query, &self.cached_entries, self.config.max_results);
        self.selected_index = 0;
        self.hovered_index = None;
        self.caret_visible = true;
        self.redraw_and_sync_region();
    }

    fn redraw_and_sync_region(&mut self) {
        if let Ok(panel_h_dip) = self.renderer.render(
            &self.query,
            &self.results,
            self.selected_index,
            self.hovered_index,
            self.caret_visible,
        ) {
            let scale = self.renderer.dpi_scale;
            let w_px = (PANEL_WIDTH_DIP * scale).round() as i32;
            let h_px = (panel_h_dip * scale).round() as i32;
            let r_px = (PANEL_RADIUS_DIP * scale * 2.0).round() as i32;
            if h_px != self.last_region_h_px && w_px > 0 && h_px > 0 {
                let hrgn = unsafe { CreateRoundRectRgn(0, 0, w_px + 1, h_px + 1, r_px, r_px) };
                if !hrgn.is_invalid() {
                    let applied = unsafe { SetWindowRgn(self.hwnd, Some(hrgn), false) };
                    if applied == 0 {
                        unsafe {
                            let _ = DeleteObject(HGDIOBJ(hrgn.0));
                        }
                    } else {
                        self.last_region_h_px = h_px;
                    }
                }
            }
        }
    }

    fn hit_test_row(&self, client_x_px: i32, client_y_px: i32) -> Option<usize> {
        let scale = self.renderer.dpi_scale.max(0.5);
        let x_dip = (client_x_px as f32) / scale;
        let y_dip = (client_y_px as f32) / scale;
        if x_dip < 10.0 || x_dip > PANEL_WIDTH_DIP - 10.0 {
            return None;
        }
        let rows_start = SEARCH_BAR_HEIGHT_DIP + PANEL_PAD_Y_DIP;
        if y_dip < rows_start {
            return None;
        }
        let visible_rows = self.results.len().min(MAX_VISIBLE_ROWS);
        let rel = y_dip - rows_start;
        let idx = (rel / ROW_HEIGHT_DIP).floor() as isize;
        if idx >= 0 && (idx as usize) < visible_rows {
            Some(idx as usize)
        } else {
            None
        }
    }
}

/// Owned handle to the live Spotlight overlay window, hotkey, and background indexer.
pub struct SpotlightWindow {
    hwnd: HWND,
}

impl SpotlightWindow {
    pub fn create(config: SpotlightConfig, gpu: Rc<SharedGpuContext>) -> Result<Self, String> {
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("Spotlight GetModuleHandleW failed: {err}"))?
            .into();

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(spotlight_wnd_proc),
            hInstance: hinstance,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: SPOTLIGHT_CLASS_NAME,
            ..Default::default()
        };
        let _ = unsafe { RegisterClassExW(&wc) };

        let max_h_dip = compute_panel_height_dip(MAX_VISIBLE_ROWS);
        let initial_w = (PANEL_WIDTH_DIP * 1.5).ceil() as i32;
        let initial_h = (max_h_dip * 1.5).ceil() as i32;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                SPOTLIGHT_CLASS_NAME,
                w!("lyco-spotlight"),
                WS_POPUP,
                0,
                0,
                initial_w,
                initial_h,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|err| format!("Spotlight CreateWindowExW failed: {err}"))?;

        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let scale = safe_clamp((dpi as f32) / 96.0, 0.75, 4.0);
        let width_px = (PANEL_WIDTH_DIP * scale).ceil() as u32;
        let height_px = (max_h_dip * scale).ceil() as u32;
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                width_px as i32,
                height_px as i32,
                SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }

        let renderer = SpotlightRenderer::new(hwnd, gpu, width_px, height_px, dpi)?;
        let hotkey_registered = register_spotlight_hotkey(hwnd, &config.hotkey);
        let indexer = SpotlightIndexer::start(&config);

        let state = Box::new(SpotlightWindowState {
            hwnd,
            config,
            indexer,
            cached_entries: Vec::new(),
            query: String::new(),
            results: Vec::new(),
            selected_index: 0,
            hovered_index: None,
            visible: false,
            caret_visible: true,
            context_menu_open: false,
            hotkey_registered,
            last_region_h_px: 0,
            renderer,
        });

        let raw_ptr = Box::into_raw(state);
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }

        Ok(Self { hwnd })
    }

    pub fn shutdown(&mut self) {
        if !self.hwnd.is_invalid() {
            let hwnd = self.hwnd;
            self.hwnd = HWND::default();
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for SpotlightWindow {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn register_spotlight_hotkey(hwnd: HWND, spec: &str) -> bool {
    let primary = parse_hotkey_spec(spec).unwrap_or((MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32));
    if unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID_SPOTLIGHT, primary.0, primary.1) }.is_ok() {
        tracing::info!(hotkey = %spec, "Registered Spotlight global hotkey");
        return true;
    }

    // Safe fallback if primary hotkey conflicts (e.g. PowerToys Run on Alt+Space).
    let fallback_mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    let fallback_vk = VK_SPACE.0 as u32;
    if unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID_SPOTLIGHT, fallback_mods, fallback_vk) }
        .is_ok()
    {
        tracing::warn!(
            requested = %spec,
            fallback = "ctrl+alt+space",
            "Spotlight primary hotkey conflicted; registered fallback hotkey"
        );
        return true;
    }

    tracing::warn!(
        requested = %spec,
        "Failed to register Spotlight hotkey (primary and fallback both conflicted)"
    );
    false
}

/// Parses hotkey strings such as `"alt+space"`, `"ctrl+space"`, `"ctrl+alt+k"`, `"win+space"`.
pub fn parse_hotkey_spec(spec: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;

    for raw_part in spec.split('+') {
        let token = raw_part.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        match token.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" => mods |= MOD_WIN,
            "space" => vk = Some(VK_SPACE.0 as u32),
            single if single.len() == 1 => {
                let b = single.as_bytes()[0];
                if b.is_ascii_alphanumeric() {
                    vk = Some(b.to_ascii_uppercase() as u32);
                }
            }
            _ => {}
        }
    }

    let key = vk?;
    if mods == MOD_NOREPEAT {
        return None;
    }
    Some((mods, key))
}

unsafe extern "system" fn spotlight_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = catch_unwind(AssertUnwindSafe(|| {
        handle_spotlight_message(hwnd, msg, wparam, lparam)
    }));
    match res {
        Ok(lresult) => lresult,
        Err(_) => {
            tracing::error!("Panic caught inside spotlight_wnd_proc; hiding Spotlight safely");
            unsafe {
                let _ = KillTimer(Some(hwnd), CARET_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
    }
}

fn handle_spotlight_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SpotlightWindowState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_DESTROY {
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let mut boxed = Box::from_raw(ptr);
            let _ = KillTimer(Some(hwnd), CARET_TIMER_ID);
            if boxed.hotkey_registered {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_SPOTLIGHT);
                boxed.hotkey_registered = false;
            }
            boxed.indexer.shutdown();
            drop(boxed);
        }
        return LRESULT(0);
    }

    // SAFETY: `ptr` was created with `Box::into_raw` and is only freed in `WM_DESTROY` above.
    let state = unsafe { &mut *ptr };

    match msg {
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID_SPOTLIGHT {
                state.toggle();
                return LRESULT(0);
            }
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE && !state.context_menu_open {
                state.close();
                return LRESULT(0);
            }
        }
        WM_TIMER => {
            if wparam.0 == CARET_TIMER_ID && state.visible {
                state.caret_visible = !state.caret_visible;
                state.redraw_and_sync_region();
                return LRESULT(0);
            }
        }
        WM_KEYDOWN => {
            if !state.visible {
                return LRESULT(0);
            }
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                state.close();
                return LRESULT(0);
            } else if vk == VK_UP.0 {
                let count = state.results.len().min(MAX_VISIBLE_ROWS);
                if count > 0 {
                    state.selected_index = if state.selected_index == 0 {
                        count - 1
                    } else {
                        state.selected_index - 1
                    };
                    state.redraw_and_sync_region();
                }
                return LRESULT(0);
            } else if vk == VK_DOWN.0 {
                let count = state.results.len().min(MAX_VISIBLE_ROWS);
                if count > 0 {
                    state.selected_index = (state.selected_index + 1) % count;
                    state.redraw_and_sync_region();
                }
                return LRESULT(0);
            } else if vk == VK_RETURN.0 {
                if let Some(item) = state.results.get(state.selected_index).cloned() {
                    state.close();
                    let _ = execute_entry(&item.entry);
                }
                return LRESULT(0);
            } else if vk == VK_BACK.0 {
                let ctrl_down = (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;
                if ctrl_down {
                    state.query.clear();
                } else {
                    state.query.pop();
                }
                state.refresh_query();
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            if !state.visible {
                return LRESULT(0);
            }
            let code = wparam.0 as u32;
            // Ignore control characters (Backspace, Enter, Escape, Ctrl+key combos)
            if code >= 0x20 {
                if let Some(ch) = char::from_u32(code) {
                    if state.query.chars().count() < MAX_QUERY_CHARS {
                        state.query.push(ch);
                        state.refresh_query();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if !state.visible {
                return LRESULT(0);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = state.hit_test_row(x, y);
            if hit != state.hovered_index {
                state.hovered_index = hit;
                state.redraw_and_sync_region();
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if !state.visible {
                return LRESULT(0);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(idx) = state.hit_test_row(x, y) {
                if let Some(item) = state.results.get(idx).cloned() {
                    state.close();
                    let _ = execute_entry(&item.entry);
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if !state.visible {
                return LRESULT(0);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(idx) = state.hit_test_row(x, y) {
                if let Some(item) = state.results.get(idx).cloned() {
                    state.selected_index = idx;
                    state.redraw_and_sync_region();

                    let mut pt = POINT { x, y };
                    let _ = unsafe { ClientToScreen(hwnd, &mut pt) };

                    state.context_menu_open = true;
                    let outcome = show_item_context_menu(hwnd, &item.entry, pt.x, pt.y);
                    state.context_menu_open = false;

                    match outcome {
                        ContextMenuOutcome::Executed => state.close(),
                        ContextMenuOutcome::Dismissed => {
                            unsafe {
                                let _ = SetFocus(Some(hwnd));
                            }
                            state.redraw_and_sync_region();
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
