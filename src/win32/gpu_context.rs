use std::rc::Rc;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Device, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGIDevice3, IDXGIFactory2};
use windows::core::Interface;

/// Single-threaded UI shared GPU device/factory stack across Overlay, Floating Dock, and Dock Preview.
///
/// Field declaration order enforces safe RAII COM teardown (`d3d_device` dropped last).
pub struct SharedGpuContext {
    pub dcomp_device: IDCompositionDevice,
    pub d2d_device: ID2D1Device,
    pub d2d_factory: ID2D1Factory1,
    pub dxgi_factory: IDXGIFactory2,
    pub dxgi_device: IDXGIDevice,
    pub d3d_context: ID3D11DeviceContext,
    pub d3d_device: ID3D11Device,
}

impl SharedGpuContext {
    pub fn new() -> Result<Rc<Self>, String> {
        let (d3d_device, d3d_context) = create_d3d11_device()?;
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|err| format!("ID3D11Device -> IDXGIDevice cast failed: {err}"))?;

        // SAFETY: Queries the parent DXGI adapter and factory that created `d3d_device`.
        let dxgi_adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|err| format!("IDXGIDevice::GetAdapter failed: {err}"))?;
        let dxgi_factory: IDXGIFactory2 = unsafe { dxgi_adapter.GetParent() }
            .map_err(|err| format!("IDXGIAdapter::GetParent::<IDXGIFactory2> failed: {err}"))?;

        // SAFETY: Initializes single-threaded Direct2D factory and shared device.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|err| format!("D2D1CreateFactory failed: {err}"))?;
        let d2d_device: ID2D1Device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .map_err(|err| format!("ID2D1Factory1::CreateDevice failed: {err}"))?;

        // SAFETY: Initializes shared DirectComposition device bound to `dxgi_device`.
        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .map_err(|err| format!("DCompositionCreateDevice failed: {err}"))?;

        Ok(Rc::new(Self {
            dcomp_device,
            d2d_device,
            d2d_factory,
            dxgi_factory,
            dxgi_device,
            d3d_context,
            d3d_device,
        }))
    }

    /// Hints DXGI/D3D11 (`IDXGIDevice3::Trim`) to immediately release cached driver staging
    /// buffers and recently freed GPU surfaces back to Windows.
    pub fn trim(&self) {
        if let Ok(dxgi3) = self.dxgi_device.cast::<IDXGIDevice3>() {
            // SAFETY: Single-threaded UI DXGI device; `Trim()` is always safe to call.
            unsafe { dxgi3.Trim() };
        }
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
    tracing::debug!(?driver_type, ?actual_level, "Created shared D3D11 device");
    Ok((device, context))
}
