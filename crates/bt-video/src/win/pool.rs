use bt_num::saturate;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BIND_VIDEO_ENCODER};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFVideoSampleAllocatorEx,
    MF_SA_D3D11_BINDFLAGS, MF_SA_D3D11_SHARED_WITHOUT_MUTEX, MFCreateAttributes,
    MFCreateVideoSampleAllocatorEx, MFVideoFormat_NV12,
};
use windows::core::Interface;

use crate::win::mft::{TypeSpec, video_type};

pub(super) struct SamplePool {
    allocator: IMFVideoSampleAllocatorEx,
}

fn nv12_type(size: (u32, u32), fps: u32) -> windows::core::Result<IMFMediaType> {
    video_type(&TypeSpec {
        subtype: MFVideoFormat_NV12,
        width: size.0,
        height: size.1,
        fps,
        bitrate: None,
        profile: None,
    })
}

fn create(
    manager: Option<&IMFDXGIDeviceManager>,
    size: (u32, u32),
    fps: u32,
    count: (u32, u32),
    bind: Option<u32>,
    shared: bool,
) -> windows::core::Result<SamplePool> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` is a writable local, and the IID matches the type it is turned into below.
    unsafe { MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &raw mut raw) }?;
    // SAFETY: MFCreateVideoSampleAllocatorEx just returned an owned allocator pointer in `raw`.
    let allocator = unsafe { IMFVideoSampleAllocatorEx::from_raw(raw) };
    if let Some(manager) = manager {
        // SAFETY: `allocator` and `manager` are both live.
        unsafe { allocator.SetDirectXManager(manager) }?;
    }
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: `attributes` is a writable local.
    unsafe { MFCreateAttributes(&raw mut attributes, 2) }?;
    let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
    if let Some(bind) = bind {
        // SAFETY: `attributes` is live, and the GUID is a static.
        unsafe { attributes.SetUINT32(&MF_SA_D3D11_BINDFLAGS, bind) }?;
    }
    if shared {
        // SAFETY: `attributes` is live, and the GUID is a static.
        unsafe { attributes.SetUINT32(&MF_SA_D3D11_SHARED_WITHOUT_MUTEX, 1) }?;
    }
    let media_type = nv12_type(size, fps)?;
    // SAFETY: `attributes` and `media_type` outlive the call.
    unsafe {
        allocator.InitializeSampleAllocatorEx(
            count.0,
            count.1.max(count.0),
            &attributes,
            &media_type,
        )
    }?;
    Ok(SamplePool { allocator })
}

impl SamplePool {
    pub(super) fn gpu(
        manager: &IMFDXGIDeviceManager,
        size: (u32, u32),
        fps: u32,
        count: (u32, u32),
    ) -> windows::core::Result<SamplePool> {
        let with_encoder =
            saturate::<u32, _>(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0);
        let target = saturate::<u32, _>(D3D11_BIND_RENDER_TARGET.0);
        create(Some(manager), size, fps, count, Some(with_encoder), true)
            .or_else(|_| create(Some(manager), size, fps, count, Some(with_encoder), false))
            .or_else(|_| create(Some(manager), size, fps, count, Some(target), false))
    }

    pub(super) fn memory(
        size: (u32, u32),
        fps: u32,
        count: u32,
    ) -> windows::core::Result<SamplePool> {
        create(None, size, fps, (count, count), None, false)
    }

    pub(super) fn take(&self) -> Option<IMFSample> {
        // SAFETY: the allocator was initialised in `new`.
        unsafe { self.allocator.AllocateSample() }.ok()
    }
}

impl Drop for SamplePool {
    fn drop(&mut self) {
        // SAFETY: the allocator is owned by this pool and uninitialised only here.
        let _ = unsafe { self.allocator.UninitializeSampleAllocator() };
    }
}
