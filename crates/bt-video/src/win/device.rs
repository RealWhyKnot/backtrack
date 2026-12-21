use std::sync::Once;

use parking_lot::Mutex;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS_REALTIME, D3DKMTSetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11VideoContext1,
    ID3D11VideoDevice,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIAdapter1, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::Interface;

const GPU_THREAD_PRIORITY: i32 = 7;

fn raise_priority(dxgi_device: &IDXGIDevice) {
    static PROCESS: Once = Once::new();
    PROCESS.call_once(|| {
        // SAFETY: GetCurrentProcess returns a pseudo-handle that never needs closing.
        let status = unsafe {
            D3DKMTSetProcessSchedulingPriorityClass(
                GetCurrentProcess(),
                D3DKMT_SCHEDULINGPRIORITYCLASS_REALTIME,
            )
        };
        if status.is_ok() {
            tracing::info!("graphics card scheduling priority set to realtime");
        } else {
            tracing::warn!(
                "couldn't raise the graphics card scheduling priority: {:#x}",
                status.0
            );
        }
    });
    // SAFETY: `dxgi_device` is live and the priority is passed by value.
    if let Err(error) = unsafe { dxgi_device.SetGPUThreadPriority(GPU_THREAD_PRIORITY) } {
        tracing::warn!("couldn't raise the GPU thread priority: {error}");
    }
}

pub(super) struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub video_device: ID3D11VideoDevice,
    pub video_context: ID3D11VideoContext1,
    pub winrt_device: IDirect3DDevice,
    pub manager: IMFDXGIDeviceManager,
    adapter: Option<LUID>,
}

// SAFETY: the device is multithread protected, and the context is only used by the thread that owns the Gpu.
unsafe impl Send for Gpu {}

static SPARE: Mutex<Option<Gpu>> = Mutex::new(None);

fn adapter_luid(adapter: Option<&IDXGIAdapter1>) -> windows::core::Result<Option<LUID>> {
    adapter
        // SAFETY: `item` is a live adapter.
        .map(|item| unsafe { item.GetDesc1() }.map(|desc| desc.AdapterLuid))
        .transpose()
}

impl Gpu {
    pub(super) fn reuse_or_create(adapter: Option<&IDXGIAdapter1>) -> windows::core::Result<Gpu> {
        let wanted = adapter_luid(adapter)?;
        let spare = SPARE.lock().take();
        if let Some(gpu) = spare
            && gpu.adapter == wanted
            && gpu.removed_reason().is_none()
        {
            return Ok(gpu);
        }
        Gpu::create(adapter)
    }

    pub(super) fn keep(self) {
        if self.removed_reason().is_none() {
            let previous = SPARE.lock().replace(self);
            drop(previous);
        }
    }

    pub(super) fn create(adapter: Option<&IDXGIAdapter1>) -> windows::core::Result<Gpu> {
        let levels: [D3D_FEATURE_LEVEL; 4] = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let base: Option<IDXGIAdapter> = adapter.map(windows_core::Interface::cast).transpose()?;
        let driver = if base.is_some() {
            D3D_DRIVER_TYPE_UNKNOWN
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        // SAFETY: `levels` outlives the call, and `device` and `context` are writable locals.
        unsafe {
            D3D11CreateDevice(
                base.as_ref(),
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )?;
        }
        let device = device.ok_or_else(windows::core::Error::empty)?;
        let context = context.ok_or_else(windows::core::Error::empty)?;
        let multithread: ID3D11Multithread = context.cast()?;
        // SAFETY: `multithread` is a live interface on this device.
        let _ = unsafe { multithread.SetMultithreadProtected(true) };
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext1 = context.cast()?;
        let dxgi_device: IDXGIDevice = device.cast()?;
        raise_priority(&dxgi_device);
        let winrt_device: IDirect3DDevice =
            // SAFETY: `dxgi_device` is live.
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }?.cast()?;
        let mut token = 0u32;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        // SAFETY: `token` and `manager` are writable locals.
        unsafe { MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager) }?;
        let manager = manager.ok_or_else(windows::core::Error::empty)?;
        // SAFETY: `device` is live, and `token` is the one the manager just returned.
        unsafe { manager.ResetDevice(&device, token) }?;
        Ok(Gpu {
            device,
            context,
            video_device,
            video_context,
            winrt_device,
            manager,
            adapter: adapter_luid(adapter)?,
        })
    }

    pub(super) fn removed_reason(&self) -> Option<windows::core::HRESULT> {
        // SAFETY: `self.device` is live.
        let hr = unsafe { self.device.GetDeviceRemovedReason() };
        hr.err().map(|error| error.code())
    }
}
