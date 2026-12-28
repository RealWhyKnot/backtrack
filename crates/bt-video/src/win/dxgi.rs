use bt_core::win::until_nul;
use bt_num::saturate;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND, POINT};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1,
    IDXGIFactory1, IDXGIOutput6,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
};
use windows::core::Interface;

use crate::Target;
use crate::choice::{looks_integrated, luid_hex};
use crate::hdr::{HdrDisplayInfo, sdr_white_nits_from_level};

#[derive(Clone)]
pub(super) struct DxgiAdapter {
    pub adapter: IDXGIAdapter1,
    pub luid: String,
    pub name: String,
    pub vendor_id: u32,
    pub dedicated_vram: u64,
    pub integrated: bool,
    pub same_as: Option<String>,
    key: (u32, u32, u32, u32, u64),
}

pub(super) fn adapter_list() -> Vec<DxgiAdapter> {
    // SAFETY: CreateDXGIFactory1 takes no input pointers.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut list = Vec::new();
    for index in 0.. {
        // SAFETY: `factory` is live, and an index past the end returns an error.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: `adapter` is live.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & saturate::<u32, _>(DXGI_ADAPTER_FLAG_SOFTWARE.0) != 0 {
            continue;
        }
        list.push(describe(adapter, &desc));
    }
    mark_aliases(&mut list);
    list
}

fn mark_aliases(list: &mut [DxgiAdapter]) {
    for idx in 1..list.len() {
        if let Some(first) = list[..idx]
            .iter()
            .find(|adapter| adapter.same_as.is_none() && adapter.key == list[idx].key)
        {
            list[idx].same_as = Some(first.luid.clone());
        }
    }
}

fn describe(adapter: IDXGIAdapter1, desc: &DXGI_ADAPTER_DESC1) -> DxgiAdapter {
    let name = String::from_utf16_lossy(until_nul(&desc.Description));
    let dedicated_vram = saturate::<u64, _>(desc.DedicatedVideoMemory);
    DxgiAdapter {
        adapter,
        luid: luid_hex(desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart),
        name: name.trim().to_string(),
        vendor_id: desc.VendorId,
        dedicated_vram,
        integrated: looks_integrated(desc.VendorId, dedicated_vram),
        same_as: None,
        key: (
            desc.VendorId,
            desc.DeviceId,
            desc.SubSysId,
            desc.Revision,
            dedicated_vram,
        ),
    }
}

pub(super) fn monitor_of(target: Target) -> HMONITOR {
    match target {
        // SAFETY: MonitorFromWindow only reads the handle and falls back to the nearest monitor for a window that is gone.
        Target::Window(hwnd) => unsafe {
            MonitorFromWindow(
                HWND(std::ptr::without_provenance_mut(hwnd.cast_unsigned())),
                MONITOR_DEFAULTTONEAREST,
            )
        },
        Target::Monitor(handle) => {
            HMONITOR(std::ptr::without_provenance_mut(handle.cast_unsigned()))
        }
        // SAFETY: MonitorFromPoint takes the point by value and never fails with DEFAULTTOPRIMARY.
        Target::PrimaryMonitor => unsafe {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        },
    }
}

pub(super) fn adapter_showing(adapters: &[DxgiAdapter], monitor: HMONITOR) -> Option<String> {
    for entry in adapters {
        for index in 0.. {
            // SAFETY: the adapter is live, and an index past the end returns an error.
            let Ok(output) = (unsafe { entry.adapter.EnumOutputs(index) }) else {
                break;
            };
            // SAFETY: `output` is live.
            if let Ok(desc) = unsafe { output.GetDesc() }
                && desc.Monitor == monitor
            {
                return Some(entry.same_as.clone().unwrap_or_else(|| entry.luid.clone()));
            }
        }
    }
    None
}

fn monitor_device_name(monitor: HMONITOR) -> Option<Vec<u16>> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = saturate::<u32, _>(std::mem::size_of::<MONITORINFOEXW>());
    // SAFETY: `MONITORINFOEXW` starts with `MONITORINFO` and has `cbSize` set to its full size.
    let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) }.as_bool();
    if !ok {
        return None;
    }
    Some(until_nul(&info.szDevice).to_vec())
}

fn active_display_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    for _ in 0..3 {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        // SAFETY: `path_count` and `mode_count` are writable locals.
        let sizes = unsafe {
            GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                &raw mut mode_count,
            )
        };
        if sizes != ERROR_SUCCESS || path_count == 0 {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); saturate::<usize, _>(path_count)];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); saturate::<usize, _>(mode_count)];
        // SAFETY: `paths` and `modes` hold at least `path_count` and `mode_count` writable elements.
        let query = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                paths.as_mut_ptr(),
                &raw mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if query == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if query != ERROR_SUCCESS {
            return None;
        }
        paths.truncate(saturate::<usize, _>(path_count));
        return Some(paths);
    }
    None
}

fn sdr_white_nits_for_monitor(monitor: HMONITOR) -> Option<f32> {
    let device_name = monitor_device_name(monitor)?;
    let paths = active_display_paths()?;
    for path in &paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: saturate::<u32, _>(std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>()),
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: `source` starts with a properly sized `DISPLAYCONFIG_DEVICE_INFO_HEADER`.
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut source.header) } != 0 {
            continue;
        }
        if until_nul(&source.viewGdiDeviceName) != device_name.as_slice() {
            continue;
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: saturate::<u32, _>(std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>()),
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: `white` starts with a properly sized `DISPLAYCONFIG_DEVICE_INFO_HEADER`.
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut white.header) } == 0 {
            return sdr_white_nits_from_level(white.SDRWhiteLevel);
        }
    }
    None
}

pub(super) fn monitor_hdr_info(adapters: &[DxgiAdapter], monitor: HMONITOR) -> HdrDisplayInfo {
    if monitor.is_invalid() {
        return HdrDisplayInfo::default();
    }
    for entry in adapters {
        for index in 0.. {
            // SAFETY: the adapter is live, and an index past the end returns an error.
            let Ok(output) = (unsafe { entry.adapter.EnumOutputs(index) }) else {
                break;
            };
            let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                continue;
            };
            // SAFETY: `output6` is a live DXGI output interface.
            if let Ok(desc) = unsafe { output6.GetDesc1() }
                && desc.Monitor == monitor
            {
                if matches!(
                    desc.ColorSpace,
                    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                        | DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
                ) {
                    let sdr_white = sdr_white_nits_for_monitor(monitor).unwrap_or(200.0);
                    return HdrDisplayInfo::hdr(desc.MaxLuminance, sdr_white);
                }
                return HdrDisplayInfo::default();
            }
        }
    }
    HdrDisplayInfo::default()
}

pub(crate) struct MemoryWatch {
    list: Vec<(
        windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
        bt_core::perf::AdapterMemory,
    )>,
}

impl MemoryWatch {
    pub(crate) fn new() -> MemoryWatch {
        use windows::core::Interface;
        let list = adapter_list()
            .into_iter()
            .filter(|adapter| adapter.same_as.is_none())
            .filter_map(|adapter| {
                let adapter3 = adapter.adapter.cast().ok()?;
                Some((
                    adapter3,
                    bt_core::perf::AdapterMemory {
                        luid: adapter.luid,
                        name: adapter.name,
                        integrated: adapter.integrated,
                        ..Default::default()
                    },
                ))
            })
            .collect();
        MemoryWatch { list }
    }

    pub(crate) fn read(&self) -> Vec<bt_core::perf::AdapterMemory> {
        use windows::Win32::Graphics::Dxgi::{
            DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
        };
        let query = |adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
                     group: DXGI_MEMORY_SEGMENT_GROUP| {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: `adapter` is live, and `info` is a writable local.
            unsafe { adapter.QueryVideoMemoryInfo(0, group, &raw mut info) }
                .ok()
                .map(|()| info)
        };
        self.list
            .iter()
            .map(|(adapter, base)| {
                let mut out = base.clone();
                if let Some(local) = query(adapter, DXGI_MEMORY_SEGMENT_GROUP_LOCAL) {
                    out.local_usage = local.CurrentUsage;
                    out.local_budget = local.Budget;
                }
                if let Some(shared) = query(adapter, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL) {
                    out.nonlocal_usage = shared.CurrentUsage;
                    out.nonlocal_budget = shared.Budget;
                }
                out
            })
            .collect()
    }
}
