mod capture;
mod convert;
mod cpu;
mod device;
mod dxgi;
mod hardware;
mod mft;
mod pool;
mod session;
mod sys;
mod tonemap;
mod transform;

use crate::choice::GpuInventory;
use crate::{Adapter, Target};

pub(crate) use dxgi::MemoryWatch;
pub(crate) use session::Session;

pub(crate) struct WinGpus {
    list: Vec<dxgi::DxgiAdapter>,
}

impl WinGpus {
    pub(crate) fn new() -> WinGpus {
        WinGpus {
            list: dxgi::adapter_list(),
        }
    }

    pub(super) fn hdr_info(&self, target: Target) -> crate::hdr::HdrDisplayInfo {
        dxgi::monitor_hdr_info(&self.list, dxgi::monitor_of(target))
    }
}

impl GpuInventory for WinGpus {
    fn adapters(&self) -> Vec<Adapter> {
        self.list
            .iter()
            .filter(|adapter| adapter.same_as.is_none())
            .map(mft::describe_adapter)
            .collect()
    }

    fn adapter_showing(&self, target: Target) -> Option<String> {
        dxgi::adapter_showing(&self.list, dxgi::monitor_of(target))
    }
}

pub(crate) fn adapters() -> Vec<Adapter> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _apartment = sys::Apartment::mta();
                let _mf = sys::MediaFoundation::start().ok();
                WinGpus::new().adapters()
            })
            .join()
            .unwrap_or_default()
    })
}

pub(crate) fn capture_supported() -> bool {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _apartment = sys::Apartment::mta();
                capture::supported()
            })
            .join()
            .unwrap_or(false)
    })
}
