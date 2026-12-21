use bt_core::win::until_nul;
use bt_num::saturate;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1,
    IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{
    HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint,
    MonitorFromWindow,
};

use crate::Target;
use crate::choice::{looks_integrated, luid_hex};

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
