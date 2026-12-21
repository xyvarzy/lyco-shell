use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::{ManuallyDrop, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use windows::Win32::Foundation::{
    HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device,
    ID2D1DeviceContext, ID2D1Factory1, ID2D1Image, ID2D1SolidColorBrush, ID2D1StrokeStyle,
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
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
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
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, HTCLIENT, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, IsWindow, LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassExW,
    SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor, SetWindowPos, ShowWindow, WM_CLOSE,
    WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT,
    WM_SETCURSOR, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Interface, PCWSTR, w};

use crate::config::DockTheme;
use crate::win32::thumbnail::DwmThumbnail;

/// Exported class name so `enum_windows.rs` strictly excludes the preview popup.
pub const DOCK_PREVIEW_CLASS_NAME_STR: &str = "LycoShellDockPreviewWindow";
const DOCK_PREVIEW_CLASS_NAME: PCWSTR = w!("LycoShellDockPreviewWindow");

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

/// Outer transparent margin reserved around the popup container for soft drop shadow.
const SHADOW_PAD_PX: i32 = 6;
/// Padding inside the rounded popup container around the horizontal card strip.
const CONTAINER_PAD_PX: i32 = 8;
/// Horizontal gap between adjacent window preview cards.
const CARD_GAP_PX: i32 = 8;
/// Default width of a single window preview card (`~204 px`).
const BASE_CARD_WIDTH_PX: i32 = 204;
/// Minimum proportional card width when many windows are open simultaneously.
const MIN_CARD_WIDTH_PX: i32 = 128;
/// Header bar height inside each card (window title + `×` close button).
const CARD_HEADER_HEIGHT_PX: i32 = 28;
/// Inner padding around the live DWM thumbnail well inside a card.
const CARD_INNER_PAD_PX: i32 = 7;
/// Size of the `×` close button hit box in the top-right corner of each card.
const CLOSE_BTN_SIZE_PX: f32 = 20.0;
/// Vertical gap between the bottom of the preview container and the top of the Dock pill.
const POPUP_DOCK_GAP_PX: i32 = 8;
/// Minimum horizontal distance from the monitor's left/right edges.
const MONITOR_EDGE_MARGIN_PX: i32 = 12;

const CONTAINER_RADIUS: f32 = 12.0;
const CARD_RADIUS: f32 = 8.0;
const THUMB_WELL_RADIUS: f32 = 5.0;

static REGISTER_PREVIEW_CLASS_ONCE: Once = Once::new();

/// Snapshot of a single running window belonging to a hovered Dock application icon.
#[derive(Debug, Clone)]
pub struct PreviewWindowSpec {
    pub hwnd: HWND,
    pub title_utf16: Vec<u16>,
    pub is_foreground: bool,
}

/// Raw Win32 input/paint event queued by `dock_preview_wnd_proc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockPreviewEvent {
    Repaint,
    MouseMove { x_px: i32, y_px: i32 },
    MouseLeave,
    LeftDown { x_px: i32, y_px: i32 },
}

/// High-level user action resulting from interacting with a preview card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockPreviewOutcome {
    None,
    /// User clicked a preview card body -> focus & restore `HWND` and close popup.
    ActivateWindow(HWND),
    /// User clicked `×` on a preview card -> `WM_CLOSE` posted to `HWND`.
    ClosedWindow(HWND),
}

#[derive(Default)]
struct PreviewEventQueue {
    tracking_leave: bool,
    events: VecDeque<DockPreviewEvent>,
}

thread_local! {
    static PREVIEW_QUEUE: RefCell<PreviewEventQueue> = RefCell::new(PreviewEventQueue::default());
}

/// Pops the next queued [`DockPreviewEvent`] for the main shell loop.
pub fn pop_pending_event() -> Option<DockPreviewEvent> {
    PREVIEW_QUEUE.with(|cell| cell.borrow_mut().events.pop_front())
}

fn clear_pending_events() {
    PREVIEW_QUEUE.with(|cell| {
        let mut q = cell.borrow_mut();
        q.tracking_leave = false;
        q.events.clear();
    });
}

fn push_preview_event(event: DockPreviewEvent) {
    PREVIEW_QUEUE.with(|cell| {
        let mut q = cell.borrow_mut();
        let coalesce = matches!(
            (q.events.back(), event),
            (
                Some(DockPreviewEvent::MouseMove { .. }),
                DockPreviewEvent::MouseMove { .. }
            ) | (Some(DockPreviewEvent::Repaint), DockPreviewEvent::Repaint)
        );
        if coalesce {
            q.events.pop_back();
        }
        q.events.push_back(event);
    });
}

struct PreviewCard {
    hwnd: HWND,
    title_utf16: Vec<u16>,
    is_foreground: bool,
    card_rect: D2D_RECT_F,
    title_rect: D2D_RECT_F,
    close_rect: D2D_RECT_F,
    thumb_well_rect: D2D_RECT_F,
    /// RAII live DWM thumbnail handle; dropping this field immediately calls `DwmUnregisterThumbnail`.
    _thumbnail: Option<DwmThumbnail>,
}

struct PreviewHwndGuard(HWND);

impl Drop for PreviewHwndGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
}

/// Borderless topmost hover window preview popup hosting horizontal cards and live DWM thumbnails.
///
/// Field declaration order guarantees `cards` (all `HTHUMBNAIL`s) and `renderer` (DirectComposition/D2D)
/// drop cleanly BEFORE `hwnd_guard` destroys the popup `HWND`.
pub struct DockPreviewPopup {
    cards: Vec<PreviewCard>,
    renderer: PreviewRenderer,
    app_key: Option<String>,
    anchor_center_x: i32,
    anchor_pill_top_y: i32,
    mon_rect: RECT,
    screen_rect: RECT,
    container_rect: D2D_RECT_F,
    theme: DockTheme,
    visible: bool,
    pointer_inside: bool,
    hovered_card: Option<usize>,
    hovered_close: Option<usize>,
    hwnd_guard: PreviewHwndGuard,
}

impl DockPreviewPopup {
    pub fn create(initial_theme: DockTheme) -> Result<Self, String> {
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|err| format!("GetModuleHandleW(DockPreview) failed: {err}"))?;
        let hinstance = HINSTANCE::from(hmodule);

        let mut class_err: Option<String> = None;
        REGISTER_PREVIEW_CLASS_ONCE.call_once(|| {
            let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dock_preview_wnd_proc),
                hInstance: hinstance,
                hCursor: arrow_cursor,
                lpszClassName: DOCK_PREVIEW_CLASS_NAME,
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                class_err = Some("RegisterClassExW(DockPreview) returned 0".to_owned());
            }
        });
        if let Some(err) = class_err {
            return Err(err);
        }

        let initial_w = 232;
        let initial_h = 166;
        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

        // Created hidden (without `WS_VISIBLE`) so zero composition work occurs until first hover.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                DOCK_PREVIEW_CLASS_NAME,
                w!("lyco-shell dock preview"),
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
        .map_err(|err| format!("CreateWindowExW(DockPreview) failed: {err}"))?;

        let renderer = match PreviewRenderer::new(hwnd, initial_w as u32, initial_h as u32) {
            Ok(r) => r,
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };

        Ok(Self {
            cards: Vec::new(),
            renderer,
            app_key: None,
            anchor_center_x: 0,
            anchor_pill_top_y: 0,
            mon_rect: RECT::default(),
            screen_rect: RECT::default(),
            container_rect: D2D_RECT_F::default(),
            theme: initial_theme,
            visible: false,
            pointer_inside: false,
            hovered_card: None,
            hovered_close: None,
            hwnd_guard: PreviewHwndGuard(hwnd),
        })
    }

    pub const fn hwnd(&self) -> HWND {
        self.hwnd_guard.0
    }

    pub const fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn current_app_key(&self) -> Option<&str> {
        self.app_key.as_deref()
    }

    pub const fn screen_rect(&self) -> RECT {
        self.screen_rect
    }

    /// Returns `true` if `pt` (screen physical coordinates) lies within the visible container rect.
    pub fn contains_screen_point(&self, pt: POINT) -> bool {
        if !self.visible {
            return false;
        }
        let left = self.screen_rect.left + SHADOW_PAD_PX;
        let top = self.screen_rect.top + SHADOW_PAD_PX;
        let right = self.screen_rect.right - SHADOW_PAD_PX;
        let bottom = self.screen_rect.bottom - SHADOW_PAD_PX;
        pt.x >= left && pt.x <= right && pt.y >= top && pt.y <= bottom
    }

    /// Updates the visual theme live and redraws card chrome if currently visible.
    pub fn set_theme(&mut self, theme: DockTheme) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if self.visible {
            let _ = self.render();
        }
    }

    /// Immediately unregisters all active `HTHUMBNAIL` handles and hides the popup window (`SW_HIDE`).
    pub fn hide(&mut self) {
        // Drop all `DwmThumbnail` handles first (`DwmUnregisterThumbnail`).
        self.cards.clear();
        self.app_key = None;
        self.pointer_inside = false;
        self.hovered_card = None;
        self.hovered_close = None;
        clear_pending_events();

        if self.visible {
            self.visible = false;
            unsafe {
                let _ = ShowWindow(self.hwnd(), SW_HIDE);
            }
        }
    }

    /// Displays (or live-switches) the horizontal window preview popup centered above `icon_center_x`.
    pub fn show_for_app(
        &mut self,
        app_key: &str,
        specs: &[PreviewWindowSpec],
        icon_center_x: i32,
        dock_pill_top_y: i32,
        mon_rect: RECT,
        theme: DockTheme,
    ) {
        let live_specs: Vec<PreviewWindowSpec> = specs
            .iter()
            .filter(|s| !s.hwnd.is_invalid() && unsafe { IsWindow(Some(s.hwnd)) }.as_bool())
            .cloned()
            .collect();

        if live_specs.is_empty() {
            self.hide();
            return;
        }

        // Always unregister previous thumbnails before registering the new set.
        self.cards.clear();
        self.app_key = Some(app_key.to_owned());
        self.anchor_center_x = icon_center_x;
        self.anchor_pill_top_y = dock_pill_top_y;
        self.mon_rect = mon_rect;
        self.theme = theme;
        self.hovered_card = None;
        self.hovered_close = None;

        self.rebuild_layout_and_present(&live_specs);
    }

    /// Prunes any previewed window that closed externally while the popup is visible.
    /// Returns `true` if the popup closed completely because no windows remained.
    pub fn prune_closed_windows(&mut self) -> bool {
        if !self.visible {
            return false;
        }
        let all_alive = self
            .cards
            .iter()
            .all(|c| !c.hwnd.is_invalid() && unsafe { IsWindow(Some(c.hwnd)) }.as_bool());
        if all_alive {
            return false;
        }

        let remaining: Vec<PreviewWindowSpec> = self
            .cards
            .iter()
            .filter(|c| !c.hwnd.is_invalid() && unsafe { IsWindow(Some(c.hwnd)) }.as_bool())
            .map(|c| PreviewWindowSpec {
                hwnd: c.hwnd,
                title_utf16: c.title_utf16.clone(),
                is_foreground: c.is_foreground,
            })
            .collect();

        if remaining.is_empty() {
            self.hide();
            return true;
        }

        self.cards.clear();
        self.rebuild_layout_and_present(&remaining);
        false
    }

    pub fn handle_event(&mut self, event: DockPreviewEvent) -> DockPreviewOutcome {
        if !self.visible {
            return DockPreviewOutcome::None;
        }

        match event {
            DockPreviewEvent::Repaint => {
                let _ = self.render();
                DockPreviewOutcome::None
            }
            DockPreviewEvent::MouseMove { x_px, y_px } => {
                self.pointer_inside = true;
                let (card_hit, close_hit) = self.hit_test_client(x_px as f32, y_px as f32);
                let cursor_id = if card_hit.is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                if let Ok(cur) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }

                if card_hit != self.hovered_card || close_hit != self.hovered_close {
                    self.hovered_card = card_hit;
                    self.hovered_close = close_hit;
                    let _ = self.render();
                }
                DockPreviewOutcome::None
            }
            DockPreviewEvent::MouseLeave => {
                self.pointer_inside = false;
                if self.hovered_card.is_some() || self.hovered_close.is_some() {
                    self.hovered_card = None;
                    self.hovered_close = None;
                    let _ = self.render();
                }
                DockPreviewOutcome::None
            }
            DockPreviewEvent::LeftDown { x_px, y_px } => {
                let (card_hit, close_hit) = self.hit_test_client(x_px as f32, y_px as f32);
                if let Some(close_idx) = close_hit {
                    if let Some(card) = self.cards.get(close_idx) {
                        let target_hwnd = card.hwnd;
                        if !target_hwnd.is_invalid()
                            && unsafe { IsWindow(Some(target_hwnd)) }.as_bool()
                        {
                            unsafe {
                                let _ = PostMessageW(
                                    Some(target_hwnd),
                                    WM_CLOSE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }

                        // Remove closed card immediately (dropping its `DwmThumbnail`).
                        let remaining: Vec<PreviewWindowSpec> = self
                            .cards
                            .iter()
                            .enumerate()
                            .filter(|&(i, _)| i != close_idx)
                            .map(|(_, c)| PreviewWindowSpec {
                                hwnd: c.hwnd,
                                title_utf16: c.title_utf16.clone(),
                                is_foreground: c.is_foreground,
                            })
                            .collect();

                        if remaining.is_empty() {
                            self.hide();
                        } else {
                            self.cards.clear();
                            self.rebuild_layout_and_present(&remaining);
                        }
                        return DockPreviewOutcome::ClosedWindow(target_hwnd);
                    }
                }

                if let Some(card_idx) = card_hit {
                    if let Some(card) = self.cards.get(card_idx) {
                        let target_hwnd = card.hwnd;
                        self.hide();
                        return DockPreviewOutcome::ActivateWindow(target_hwnd);
                    }
                }

                DockPreviewOutcome::None
            }
        }
    }

    fn hit_test_client(&self, x: f32, y: f32) -> (Option<usize>, Option<usize>) {
        for (idx, card) in self.cards.iter().enumerate() {
            if rect_contains_f(card.card_rect, x, y) {
                let on_close = rect_contains_f(card.close_rect, x, y);
                return (Some(idx), if on_close { Some(idx) } else { None });
            }
        }
        (None, None)
    }

    fn rebuild_layout_and_present(&mut self, specs: &[PreviewWindowSpec]) {
        let count = specs.len() as i32;
        if count <= 0 {
            self.hide();
            return;
        }

        let mon_w = (self.mon_rect.right - self.mon_rect.left).max(320);
        let max_container_w = (mon_w - MONITOR_EDGE_MARGIN_PX * 2).max(200);
        let total_gaps = CONTAINER_PAD_PX * 2 + CARD_GAP_PX * (count - 1);
        let ideal_card_w = ((max_container_w - total_gaps) / count).min(BASE_CARD_WIDTH_PX);
        let card_w = ideal_card_w.max(MIN_CARD_WIDTH_PX);

        // If extreme window counts still overflow `max_container_w` at `MIN_CARD_WIDTH_PX`,
        // cap displayed cards so they never spill off-screen.
        let max_cards = (((max_container_w - CONTAINER_PAD_PX * 2 + CARD_GAP_PX)
            / (card_w + CARD_GAP_PX))
            .max(1)) as usize;
        let visible_specs = &specs[..specs.len().min(max_cards)];
        let vis_count = visible_specs.len() as i32;

        let inner_thumb_w = (card_w - CARD_INNER_PAD_PX * 2).max(72);
        let inner_thumb_h = ((inner_thumb_w * 9) / 16).clamp(56, 108);
        let card_h = CARD_HEADER_HEIGHT_PX + inner_thumb_h + CARD_INNER_PAD_PX;

        let container_w =
            CONTAINER_PAD_PX * 2 + vis_count * card_w + (vis_count - 1) * CARD_GAP_PX;
        let container_h = CONTAINER_PAD_PX * 2 + card_h;

        let win_w = container_w + SHADOW_PAD_PX * 2;
        let win_h = container_h + SHADOW_PAD_PX * 2;

        let min_x = self.mon_rect.left + MONITOR_EDGE_MARGIN_PX - SHADOW_PAD_PX;
        let max_x = (self.mon_rect.right - MONITOR_EDGE_MARGIN_PX + SHADOW_PAD_PX - win_w).max(min_x);
        let win_x = (self.anchor_center_x - win_w / 2).clamp(min_x, max_x);
        let win_y = (self.anchor_pill_top_y - POPUP_DOCK_GAP_PX - container_h - SHADOW_PAD_PX)
            .max(self.mon_rect.top + MONITOR_EDGE_MARGIN_PX - SHADOW_PAD_PX);

        if let Err(err) = self.renderer.resize(win_w as u32, win_h as u32) {
            tracing::warn!(error = %err, "DockPreview swapchain resize failed");
            self.hide();
            return;
        }

        self.screen_rect = RECT {
            left: win_x,
            top: win_y,
            right: win_x + win_w,
            bottom: win_y + win_h,
        };
        self.container_rect = D2D_RECT_F {
            left: SHADOW_PAD_PX as f32,
            top: SHADOW_PAD_PX as f32,
            right: (SHADOW_PAD_PX + container_w) as f32,
            bottom: (SHADOW_PAD_PX + container_h) as f32,
        };

        let hwnd = self.hwnd();
        let mut cards = Vec::with_capacity(visible_specs.len());
        for (i, spec) in visible_specs.iter().enumerate() {
            let c_left = SHADOW_PAD_PX + CONTAINER_PAD_PX + (i as i32) * (card_w + CARD_GAP_PX);
            let c_top = SHADOW_PAD_PX + CONTAINER_PAD_PX;
            let c_right = c_left + card_w;
            let c_bottom = c_top + card_h;

            let card_rect = D2D_RECT_F {
                left: c_left as f32,
                top: c_top as f32,
                right: c_right as f32,
                bottom: c_bottom as f32,
            };

            let close_right = (c_right - 5) as f32;
            let close_top = c_top as f32 + ((CARD_HEADER_HEIGHT_PX as f32) - CLOSE_BTN_SIZE_PX) * 0.5;
            let close_rect = D2D_RECT_F {
                left: close_right - CLOSE_BTN_SIZE_PX,
                top: close_top,
                right: close_right,
                bottom: close_top + CLOSE_BTN_SIZE_PX,
            };

            let title_left = (c_left + 8) as f32 + if spec.is_foreground { 9.0 } else { 0.0 };
            let title_rect = D2D_RECT_F {
                left: title_left,
                top: c_top as f32 + 2.0,
                right: (close_rect.left - 4.0).max(title_left + 16.0),
                bottom: (c_top + CARD_HEADER_HEIGHT_PX) as f32 - 2.0,
            };

            let well_left = c_left + CARD_INNER_PAD_PX;
            let well_top = c_top + CARD_HEADER_HEIGHT_PX;
            let well_right = c_right - CARD_INNER_PAD_PX;
            let well_bottom = c_bottom - CARD_INNER_PAD_PX;

            let thumb_well_rect = D2D_RECT_F {
                left: well_left as f32,
                top: well_top as f32,
                right: well_right as f32,
                bottom: well_bottom as f32,
            };
            let thumb_slot_px = RECT {
                left: well_left + 2,
                top: well_top + 2,
                right: (well_right - 2).max(well_left + 4),
                bottom: (well_bottom - 2).max(well_top + 4),
            };

            let thumbnail = DwmThumbnail::register(hwnd, spec.hwnd);
            if let Some(ref thumb) = thumbnail {
                thumb.update_in_slot(thumb_slot_px, win_h, 255);
            }

            cards.push(PreviewCard {
                hwnd: spec.hwnd,
                title_utf16: spec.title_utf16.clone(),
                is_foreground: spec.is_foreground,
                card_rect,
                title_rect,
                close_rect,
                thumb_well_rect,
                _thumbnail: thumbnail,
            });
        }

        self.cards = cards;
        self.visible = true;

        // Re-evaluate hover if cursor is already inside the newly positioned popup.
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            let client_x = (cursor.x - win_x) as f32;
            let client_y = (cursor.y - win_y) as f32;
            let (ch, clh) = self.hit_test_client(client_x, client_y);
            self.hovered_card = ch;
            self.hovered_close = clh;
            self.pointer_inside = self.contains_screen_point(cursor);
        }

        let _ = self.render();

        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                win_x,
                win_y,
                win_w,
                win_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    fn render(&self) -> Result<(), String> {
        self.renderer.render_cards(
            self.theme,
            self.container_rect,
            &self.cards,
            self.hovered_card,
            self.hovered_close,
        )
    }
}

impl Drop for DockPreviewPopup {
    fn drop(&mut self) {
        self.hide();
    }
}

#[inline]
fn rect_contains_f(rc: D2D_RECT_F, x: f32, y: f32) -> bool {
    rc.right > rc.left
        && rc.bottom > rc.top
        && x >= rc.left
        && x <= rc.right
        && y >= rc.top
        && y <= rc.bottom
}

const fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

/// DirectComposition + Direct2D + DirectWrite renderer dedicated to the Dock hover preview popup.
struct PreviewRenderer {
    brush: ID2D1SolidColorBrush,
    title_format: IDWriteTextFormat,
    close_format: IDWriteTextFormat,
    _dwrite_factory: IDWriteFactory,
    target_bitmap: Option<ID2D1Bitmap1>,
    d2d_context: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    _d2d_factory: ID2D1Factory1,
    _dcomp_visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    dcomp_device: IDCompositionDevice,
    swap_chain: IDXGISwapChain1,
    _d3d_context: ID3D11DeviceContext,
    _d3d_device: ID3D11Device,
    width_px: u32,
    height_px: u32,
}

impl PreviewRenderer {
    fn new(hwnd: HWND, width_px: u32, height_px: u32) -> Result<Self, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);

        let (d3d_device, d3d_context) = create_d3d11_device()?;
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|err| format!("DockPreview ID3D11Device -> IDXGIDevice failed: {err}"))?;
        let dxgi_adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|err| format!("DockPreview GetAdapter failed: {err}"))?;
        let dxgi_factory: IDXGIFactory2 = unsafe { dxgi_adapter.GetParent() }
            .map_err(|err| format!("DockPreview GetParent::<IDXGIFactory2> failed: {err}"))?;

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
            dxgi_factory.CreateSwapChainForComposition(&d3d_device, &swap_desc, None)
        }
        .map_err(|err| format!("DockPreview CreateSwapChainForComposition failed: {err}"))?;

        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .map_err(|err| format!("DockPreview DCompositionCreateDevice failed: {err}"))?;
        let dcomp_target: IDCompositionTarget =
            unsafe { dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|err| format!("DockPreview CreateTargetForHwnd failed: {err}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { dcomp_device.CreateVisual() }
            .map_err(|err| format!("DockPreview CreateVisual failed: {err}"))?;
        unsafe { dcomp_visual.SetContent(&swap_chain) }
            .map_err(|err| format!("DockPreview SetContent failed: {err}"))?;
        unsafe { dcomp_target.SetRoot(&dcomp_visual) }
            .map_err(|err| format!("DockPreview SetRoot failed: {err}"))?;
        unsafe { dcomp_device.Commit() }
            .map_err(|err| format!("DockPreview Commit failed: {err}"))?;

        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|err| format!("DockPreview D2D1CreateFactory failed: {err}"))?;
        let d2d_device: ID2D1Device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .map_err(|err| format!("DockPreview CreateDevice failed: {err}"))?;
        let d2d_context: ID2D1DeviceContext =
            unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|err| format!("DockPreview CreateDeviceContext failed: {err}"))?;

        unsafe {
            d2d_context.SetDpi(96.0, 96.0);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let target_bitmap = create_target_bitmap(&d2d_context, &swap_chain)?;
        unsafe { d2d_context.SetTarget(&target_bitmap) };

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|err| format!("DockPreview DWriteCreateFactory failed: {err}"))?;

        let title_format = unsafe {
            dwrite_factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.5,
                w!("en-us"),
            )
        }
        .map_err(|err| format!("DockPreview CreateTextFormat failed: {err}"))?;

        unsafe {
            let _ = title_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = title_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = title_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let ellipsis = dwrite_factory
                .CreateEllipsisTrimmingSign(&title_format)
                .ok();
            let _ = title_format.SetTrimming(&trimming, ellipsis.as_ref());
        }

        let close_format = unsafe {
            dwrite_factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                14.0,
                w!("en-us"),
            )
        }
        .map_err(|err| format!("DockPreview CreateTextFormat(close) failed: {err}"))?;

        unsafe {
            let _ = close_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = close_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = close_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }

        let brush = unsafe {
            d2d_context.CreateSolidColorBrush(&rgba_u8(0xFF, 0xFF, 0xFF, 1.0), None)
        }
        .map_err(|err| format!("DockPreview CreateSolidColorBrush failed: {err}"))?;

        Ok(Self {
            brush,
            title_format,
            close_format,
            _dwrite_factory: dwrite_factory,
            target_bitmap: Some(target_bitmap),
            d2d_context,
            _d2d_device: d2d_device,
            _d2d_factory: d2d_factory,
            _dcomp_visual: dcomp_visual,
            _dcomp_target: dcomp_target,
            dcomp_device,
            swap_chain,
            _d3d_context: d3d_context,
            _d3d_device: d3d_device,
            width_px,
            height_px,
        })
    }

    fn resize(&mut self, width_px: u32, height_px: u32) -> Result<(), String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        if self.width_px == width_px && self.height_px == height_px {
            return Ok(());
        }

        unsafe { self.d2d_context.SetTarget(None::<&ID2D1Image>) };
        self.target_bitmap = None;

        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width_px,
                height_px,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(|err| format!("DockPreview ResizeBuffers failed: {err}"))?;

        let target = create_target_bitmap(&self.d2d_context, &self.swap_chain)?;
        unsafe { self.d2d_context.SetTarget(&target) };
        self.target_bitmap = Some(target);
        self.width_px = width_px;
        self.height_px = height_px;
        unsafe { self.dcomp_device.Commit() }
            .map_err(|err| format!("DockPreview Commit after resize failed: {err}"))?;
        Ok(())
    }

    fn render_cards(
        &self,
        theme: DockTheme,
        container_rc: D2D_RECT_F,
        cards: &[PreviewCard],
        hovered_card: Option<usize>,
        hovered_close: Option<usize>,
    ) -> Result<(), String> {
        let clear_transparent = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        unsafe {
            self.d2d_context.BeginDraw();
            self.d2d_context.Clear(Some(&clear_transparent));

            // 1. Container surface & shadow following the active DockTheme.
            if theme != DockTheme::Translucent {
                self.brush.SetColor(&rgba_u8(0, 0, 0, 0.16));
                let shadow_outer = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: container_rc.left - 3.0,
                        top: container_rc.top + 3.0,
                        right: container_rc.right + 3.0,
                        bottom: container_rc.bottom + 5.0,
                    },
                    radiusX: CONTAINER_RADIUS + 3.0,
                    radiusY: CONTAINER_RADIUS + 3.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&shadow_outer, &self.brush);

                self.brush.SetColor(&rgba_u8(0, 0, 0, 0.24));
                let shadow_inner = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: container_rc.left - 1.0,
                        top: container_rc.top + 1.5,
                        right: container_rc.right + 1.0,
                        bottom: container_rc.bottom + 3.0,
                    },
                    radiusX: CONTAINER_RADIUS + 1.0,
                    radiusY: CONTAINER_RADIUS + 1.0,
                };
                self.d2d_context
                    .FillRoundedRectangle(&shadow_inner, &self.brush);

                let container_rr = D2D1_ROUNDED_RECT {
                    rect: container_rc,
                    radiusX: CONTAINER_RADIUS,
                    radiusY: CONTAINER_RADIUS,
                };
                let border_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: container_rc.left + 0.5,
                        top: container_rc.top + 0.5,
                        right: container_rc.right - 0.5,
                        bottom: container_rc.bottom - 0.5,
                    },
                    radiusX: CONTAINER_RADIUS - 0.5,
                    radiusY: CONTAINER_RADIUS - 0.5,
                };

                match theme {
                    DockTheme::Dark => {
                        self.brush.SetColor(&rgba_u8(0x14, 0x14, 0x16, 0.88));
                        self.d2d_context
                            .FillRoundedRectangle(&container_rr, &self.brush);
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.13));
                        self.d2d_context.DrawRoundedRectangle(
                            &border_rr,
                            &self.brush,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                    }
                    DockTheme::Light => {
                        self.brush.SetColor(&rgba_u8(0xF2, 0xF2, 0xF5, 0.90));
                        self.d2d_context
                            .FillRoundedRectangle(&container_rr, &self.brush);
                        self.brush.SetColor(&rgba_u8(0x18, 0x18, 0x1E, 0.15));
                        self.d2d_context.DrawRoundedRectangle(
                            &border_rr,
                            &self.brush,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                    }
                    DockTheme::Acrylic => {
                        self.brush.SetColor(&rgba_u8(0x1C, 0x1E, 0x26, 0.64));
                        self.d2d_context
                            .FillRoundedRectangle(&container_rr, &self.brush);

                        let mid_y =
                            container_rc.top + (container_rc.bottom - container_rc.top) * 0.45;
                        let sheen_clip = D2D_RECT_F {
                            left: container_rc.left,
                            top: container_rc.top,
                            right: container_rc.right,
                            bottom: mid_y,
                        };
                        self.d2d_context
                            .PushAxisAlignedClip(&sheen_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.08));
                        self.d2d_context
                            .FillRoundedRectangle(&container_rr, &self.brush);
                        self.d2d_context.PopAxisAlignedClip();

                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.22));
                        self.d2d_context.DrawRoundedRectangle(
                            &border_rr,
                            &self.brush,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                    }
                    DockTheme::Translucent => {}
                }
            }

            // 2. Per-card chrome (hover surface, title + foreground dot, `×` close button, thumbnail well).
            let is_light = theme == DockTheme::Light;
            for (idx, card) in cards.iter().enumerate() {
                let card_hovered = hovered_card == Some(idx);
                let close_hovered = hovered_close == Some(idx);

                let card_rr = D2D1_ROUNDED_RECT {
                    rect: card.card_rect,
                    radiusX: CARD_RADIUS,
                    radiusY: CARD_RADIUS,
                };

                if theme == DockTheme::Translucent {
                    // Floating translucent tile per card so header text & close button remain legible.
                    let bg_alpha = if card_hovered { 0.62 } else { 0.44 };
                    self.brush.SetColor(&rgba_u8(0x14, 0x14, 0x18, bg_alpha));
                    self.d2d_context.FillRoundedRectangle(&card_rr, &self.brush);
                    self.brush.SetColor(&rgba_u8(
                        0xFF,
                        0xFF,
                        0xFF,
                        if card_hovered { 0.20 } else { 0.11 },
                    ));
                    self.d2d_context.DrawRoundedRectangle(
                        &card_rr,
                        &self.brush,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                } else if card_hovered {
                    if is_light {
                        self.brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.07));
                    } else {
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.08));
                    }
                    self.d2d_context.FillRoundedRectangle(&card_rr, &self.brush);

                    if is_light {
                        self.brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.12));
                    } else {
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.14));
                    }
                    self.d2d_context.DrawRoundedRectangle(
                        &card_rr,
                        &self.brush,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                } else if card.is_foreground {
                    if is_light {
                        self.brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.035));
                    } else {
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.04));
                    }
                    self.d2d_context.FillRoundedRectangle(&card_rr, &self.brush);
                }

                // Subtle thumbnail well behind the live DWM thumbnail.
                let well_rr = D2D1_ROUNDED_RECT {
                    rect: card.thumb_well_rect,
                    radiusX: THUMB_WELL_RADIUS,
                    radiusY: THUMB_WELL_RADIUS,
                };
                if is_light {
                    self.brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.05));
                } else {
                    self.brush.SetColor(&rgba_u8(0x00, 0x00, 0x00, 0.24));
                }
                self.d2d_context.FillRoundedRectangle(&well_rr, &self.brush);

                // Active foreground indicator dot next to window title.
                if card.is_foreground {
                    let dot_cx = card.card_rect.left + 10.0;
                    let dot_cy = (card.title_rect.top + card.title_rect.bottom) * 0.5;
                    let dot_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: dot_cx - 2.2,
                            top: dot_cy - 2.2,
                            right: dot_cx + 2.2,
                            bottom: dot_cy + 2.2,
                        },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    };
                    if is_light {
                        self.brush.SetColor(&rgba_u8(0x16, 0x18, 0x20, 0.92));
                    } else {
                        self.brush.SetColor(&rgba_u8(0xF4, 0xF6, 0xFA, 0.95));
                    }
                    self.d2d_context.FillRoundedRectangle(&dot_rr, &self.brush);
                }

                // Truncated window title (`...` via DirectWrite ellipsis trimming).
                if !card.title_utf16.is_empty() {
                    if is_light {
                        self.brush.SetColor(&rgba_u8(
                            0x14,
                            0x16,
                            0x1E,
                            if card_hovered || card.is_foreground {
                                0.95
                            } else {
                                0.82
                            },
                        ));
                    } else {
                        self.brush.SetColor(&rgba_u8(
                            0xF2,
                            0xF4,
                            0xF8,
                            if card_hovered || card.is_foreground {
                                0.96
                            } else {
                                0.84
                            },
                        ));
                    }
                    self.d2d_context.DrawText(
                        &card.title_utf16,
                        &self.title_format,
                        &card.title_rect,
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }

                // Top-right `×` close button (appears when the card is hovered, highlights red on hover).
                if card_hovered {
                    let close_rr = D2D1_ROUNDED_RECT {
                        rect: card.close_rect,
                        radiusX: 4.5,
                        radiusY: 4.5,
                    };
                    if close_hovered {
                        self.brush.SetColor(&rgba_u8(0xC4, 0x2B, 0x1C, 0.95));
                        self.d2d_context.FillRoundedRectangle(&close_rr, &self.brush);
                    } else if is_light {
                        self.brush.SetColor(&rgba_u8(0x14, 0x16, 0x1E, 0.08));
                        self.d2d_context.FillRoundedRectangle(&close_rr, &self.brush);
                    } else {
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.08));
                        self.d2d_context.FillRoundedRectangle(&close_rr, &self.brush);
                    }

                    // Crisp `×` glyph centered in `close_rect`.
                    if close_hovered {
                        self.brush.SetColor(&rgba_u8(0xFF, 0xFF, 0xFF, 0.98));
                    } else if is_light {
                        self.brush.SetColor(&rgba_u8(0x18, 0x1A, 0x22, 0.85));
                    } else {
                        self.brush.SetColor(&rgba_u8(0xEB, 0xEE, 0xF5, 0.88));
                    }
                    let glyph_rect = D2D_RECT_F {
                        left: card.close_rect.left,
                        top: card.close_rect.top - 1.0,
                        right: card.close_rect.right,
                        bottom: card.close_rect.bottom - 1.0,
                    };
                    let close_glyph: [u16; 1] = [0x00D7]; // '×'
                    self.d2d_context.DrawText(
                        &close_glyph,
                        &self.close_format,
                        &glyph_rect,
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }
            }

            self.d2d_context
                .EndDraw(None, None)
                .map_err(|err| format!("DockPreview EndDraw failed: {err}"))?;
            self.swap_chain
                .Present(0, DXGI_PRESENT(0))
                .ok()
                .map_err(|err| format!("DockPreview Present failed: {err}"))?;
            self.dcomp_device
                .Commit()
                .map_err(|err| format!("DockPreview Commit failed: {err}"))?;
        }

        Ok(())
    }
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
        Err(_) => try_create_d3d11_device(D3D_DRIVER_TYPE_WARP, &feature_levels),
    }
}

fn try_create_d3d11_device(
    driver_type: D3D_DRIVER_TYPE,
    feature_levels: &[D3D_FEATURE_LEVEL],
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut actual_level = D3D_FEATURE_LEVEL_11_0;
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
    .map_err(|err| format!("DockPreview D3D11CreateDevice failed: {err}"))?;
    let device =
        device.ok_or_else(|| "DockPreview D3D11CreateDevice returned null device".to_owned())?;
    let context =
        context.ok_or_else(|| "DockPreview D3D11CreateDevice returned null context".to_owned())?;
    Ok((device, context))
}

fn create_target_bitmap(
    d2d_context: &ID2D1DeviceContext,
    swap_chain: &IDXGISwapChain1,
) -> Result<ID2D1Bitmap1, String> {
    let dxgi_surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
        .map_err(|err| format!("DockPreview GetBuffer(0) failed: {err}"))?;
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };
    unsafe { d2d_context.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props)) }
        .map_err(|err| format!("DockPreview CreateBitmapFromDxgiSurface failed: {err}"))
}

#[inline]
fn unpack_signed_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as u32;
    let x = (raw & 0xFFFF) as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn dock_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            push_preview_event(DockPreviewEvent::Repaint);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                LRESULT(1)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_MOUSEMOVE => {
            PREVIEW_QUEUE.with(|cell| {
                let mut q = cell.borrow_mut();
                if !q.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                        q.tracking_leave = true;
                    }
                }
            });
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_preview_event(DockPreviewEvent::MouseMove { x_px, y_px });
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            PREVIEW_QUEUE.with(|cell| {
                cell.borrow_mut().tracking_leave = false;
            });
            push_preview_event(DockPreviewEvent::MouseLeave);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x_px, y_px) = unpack_signed_lparam_xy(lparam);
            push_preview_event(DockPreviewEvent::LeftDown { x_px, y_px });
            LRESULT(0)
        }
        WM_DESTROY => {
            clear_pending_events();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }));

    result.unwrap_or(LRESULT(0))
}
