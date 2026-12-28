use anyhow::{Context, Result};
use gpui_util::ResultExt;
use itertools::Itertools;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{
            D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
        },
        Direct3D11::{
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_DEBUG,
            D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            D3D11_FEATURE_D3D10_X_HARDWARE_OPTIONS, D3D11_FEATURE_DATA_D3D10_X_HARDWARE_OPTIONS,
            D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
        },
        Dxgi::{
            CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_DEBUG,
            DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
        },
    },
};
use windows::core::Interface;

pub(crate) fn try_to_recover_from_device_lost<T>(mut f: impl FnMut() -> Result<T>) -> Result<T> {
    (0..5)
        .map(|i| {
            if i > 0 {
                // Add a small delay before retrying
                std::thread::sleep(std::time::Duration::from_millis(100 + i * 10));
            }
            f()
        })
        .find_or_last(Result::is_ok)
        .unwrap()
        .context("Failed to recover from lost DirectX device after multiple attempts")
}

#[derive(Clone)]
pub(crate) struct DirectXDevices {
    pub(crate) adapter: IDXGIAdapter1,
    pub(crate) dxgi_factory: IDXGIFactory6,
    pub(crate) device: ID3D11Device,
    pub(crate) device_context: ID3D11DeviceContext,
}

impl DirectXDevices {
    pub(crate) fn new() -> Result<Self> {
        let debug_layer_available = check_debug_layer_available();
        let dxgi_factory =
            get_dxgi_factory(debug_layer_available).context("Creating DXGI factory")?;
        let (adapter, device, device_context, feature_level) =
            get_adapter(&dxgi_factory, debug_layer_available).context("Getting DXGI adapter")?;
        match feature_level {
            D3D_FEATURE_LEVEL_11_1 => {
                log::info!("Created device with Direct3D 11.1 feature level.")
            }
            D3D_FEATURE_LEVEL_11_0 => {
                log::info!("Created device with Direct3D 11.0 feature level.")
            }
            D3D_FEATURE_LEVEL_10_1 => {
                log::info!("Created device with Direct3D 10.1 feature level.")
            }
            _ => unreachable!(),
        }

        Ok(Self {
            adapter,
            dxgi_factory,
            device,
            device_context,
        })
    }
}

#[inline]
fn check_debug_layer_available() -> bool {
    #[cfg(debug_assertions)]
    {
        use windows::Win32::Graphics::Dxgi::{DXGIGetDebugInterface1, IDXGIInfoQueue};

        unsafe { DXGIGetDebugInterface1::<IDXGIInfoQueue>(0) }
            .log_err()
            .is_some()
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[inline]
fn get_dxgi_factory(debug_layer_available: bool) -> Result<IDXGIFactory6> {
    let factory_flag = if debug_layer_available {
        DXGI_CREATE_FACTORY_DEBUG
    } else {
        #[cfg(debug_assertions)]
        log::warn!(
            "Failed to get DXGI debug interface. DirectX debugging features will be disabled."
        );
        DXGI_CREATE_FACTORY_FLAGS::default()
    };
    unsafe { Ok(CreateDXGIFactory2(factory_flag)?) }
}

/// Noxmera: who draws, from `NOXMERA_RENDERER` (set by the launcher from its
/// settings before the first window): `gpu`, `cpu` (WARP, the Direct3D rasterizer
/// that ships with Windows) or `auto`, the default. Auto keeps the first adapter
/// unless it is an integrated GPU: those take their memory from system RAM, and the
/// launcher measured ~205 MiB private on an Intel Arc against ~22 with WARP.
fn renderer_choice() -> &'static str {
    match std::env::var("NOXMERA_RENDERER").as_deref() {
        Ok("gpu") => "gpu",
        Ok("cpu") => "cpu",
        _ => "auto",
    }
}
/// Below this, the adapter's memory is system RAM (integrated GPUs report 128–512 MiB).
const DEDICATED_MEMORY: usize = 1 << 30;

fn warp_device(
    dxgi_factory: &IDXGIFactory6,
    debug_layer_available: bool,
    reason: &str,
) -> Result<(
    IDXGIAdapter1,
    ID3D11Device,
    ID3D11DeviceContext,
    D3D_FEATURE_LEVEL,
)> {
    let adapter: IDXGIAdapter1 = unsafe { dxgi_factory.EnumWarpAdapter()? };
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut feature_level = D3D_FEATURE_LEVEL::default();
    let device = get_device(
        &adapter,
        Some(&mut context),
        Some(&mut feature_level),
        debug_layer_available,
    )?;
    log::info!("Selected GPU: WARP (CPU); {reason}");
    Ok((adapter, device, context.unwrap(), feature_level))
}

#[inline]
fn get_adapter(
    dxgi_factory: &IDXGIFactory6,
    debug_layer_available: bool,
) -> Result<(
    IDXGIAdapter1,
    ID3D11Device,
    ID3D11DeviceContext,
    D3D_FEATURE_LEVEL,
)> {
    let choice = renderer_choice();
    if choice == "cpu" {
        // Back to the GPU if WARP cannot be created.
        if let Some(found) =
            warp_device(dxgi_factory, debug_layer_available, "chosen in Settings").log_err()
        {
            return Ok(found);
        }
    }
    for adapter_index in 0.. {
        let adapter: IDXGIAdapter1 = unsafe { dxgi_factory.EnumAdapters(adapter_index)?.cast()? };
        if choice == "auto"
            && let Ok(desc) = unsafe { adapter.GetDesc1() }
            && desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
            && desc.DedicatedVideoMemory < DEDICATED_MEMORY
            && let Some(found) = warp_device(
                dxgi_factory,
                debug_layer_available,
                &format!(
                    "automatic, integrated vendor_id=0x{:04x} with {} MiB of its own",
                    desc.VendorId,
                    desc.DedicatedVideoMemory >> 20
                ),
            )
            .log_err()
        {
            return Ok(found);
        }
        // Check to see whether the adapter supports Direct3D 11 and create
        // the device if it does.
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut feature_level = D3D_FEATURE_LEVEL::default();
        if let Some(device) = get_device(
            &adapter,
            Some(&mut context),
            Some(&mut feature_level),
            debug_layer_available,
        )
        .log_err()
        {
            if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                let name = String::from_utf16_lossy(&desc.Description);
                log::info!(
                    "Selected GPU: {}; vendor_id=0x{:04x}; device_id=0x{:04x}",
                    name.trim_matches(char::from(0)),
                    desc.VendorId,
                    desc.DeviceId
                );
            }
            return Ok((adapter, device, context.unwrap(), feature_level));
        }
    }

    unreachable!()
}

/// Noxmera: whether the processor draws (WARP) instead of a GPU.
pub(crate) fn is_software(adapter: &IDXGIAdapter1) -> bool {
    unsafe { adapter.GetDesc1() }
        .is_ok_and(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0)
}

/// Noxmera: [`is_software`] for the adapter `device` was created on.
pub(crate) fn is_software_device(device: &ID3D11Device) -> bool {
    device
        .cast::<IDXGIDevice>()
        .and_then(|device| unsafe { device.GetAdapter() })
        .and_then(|adapter| adapter.cast())
        .is_ok_and(|adapter| is_software(&adapter))
}

#[inline]
fn get_device(
    adapter: &IDXGIAdapter1,
    context: Option<*mut Option<ID3D11DeviceContext>>,
    feature_level: Option<*mut D3D_FEATURE_LEVEL>,
    debug_layer_available: bool,
) -> Result<ID3D11Device> {
    let mut device: Option<ID3D11Device> = None;
    let mut device_flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    if debug_layer_available {
        device_flags |= D3D11_CREATE_DEVICE_DEBUG;
    }
    // Noxmera: without its worker threads (16 on NVIDIA) the driver takes ~2.4 MiB less,
    // and frames cost the same. WARP draws with those threads: one would be 2–5× slower.
    if !is_software(adapter) {
        device_flags |= D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
    }
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            device_flags,
            // 4x MSAA is required for Direct3D Feature Level 10.1 or better
            Some(&[
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
            ]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            feature_level,
            context,
        )?;
    }
    let device = device.unwrap();
    let mut data = D3D11_FEATURE_DATA_D3D10_X_HARDWARE_OPTIONS::default();
    unsafe {
        device
            .CheckFeatureSupport(
                D3D11_FEATURE_D3D10_X_HARDWARE_OPTIONS,
                &mut data as *mut _ as _,
                std::mem::size_of::<D3D11_FEATURE_DATA_D3D10_X_HARDWARE_OPTIONS>() as u32,
            )
            .context("Checking GPU device feature support")?;
    }
    if data
        .ComputeShaders_Plus_RawAndStructuredBuffers_Via_Shader_4_x
        .as_bool()
    {
        Ok(device)
    } else {
        Err(anyhow::anyhow!(
            "Required feature StructuredBuffer is not supported by GPU/driver"
        ))
    }
}
