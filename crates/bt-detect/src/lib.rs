mod detector;
mod gpu;
mod knowledge;
mod lists;
mod names;
mod score;
mod sources;
mod system;
#[cfg(not(windows))]
mod unsupported;
mod vdf;
#[cfg(windows)]
mod win;

use std::path::PathBuf;
use std::sync::Arc;

pub use bt_core::game::Candidate;
use bt_core::settings::Detection;

pub use detector::Detector;
pub use knowledge::Store;
pub use sources::discord::DiscordList;
#[cfg(windows)]
use sources::{HttpFetch, Sources};
pub use system::{Process, ProcessList, System, WindowList};
#[cfg(windows)]
use win::RegistryHost;
#[cfg(windows)]
pub use win::{ForegroundWatch, WindowsSystem};

#[derive(Clone, Debug)]
pub struct Config {
    pub settings: Detection,
    pub cache_dir: PathBuf,
    pub own_exe: PathBuf,
}

impl Detector {
    #[cfg(windows)]
    #[must_use]
    pub fn new(config: Config) -> Detector {
        Detector::with_system(
            config,
            Box::new(WindowsSystem::new()),
            Arc::new(Sources::new(RegistryHost, HttpFetch)),
        )
    }

    #[cfg(not(windows))]
    pub fn new(config: Config) -> Detector {
        Detector::with_system(
            config,
            Box::new(unsupported::Platform),
            Arc::new(unsupported::Platform),
        )
    }
}

#[cfg(not(windows))]
pub struct ForegroundWatch {
    _private: (),
}

#[cfg(not(windows))]
impl ForegroundWatch {
    pub fn install(on_change: Box<dyn Fn() + Send + 'static>) -> Result<ForegroundWatch, String> {
        let _ = on_change;
        Err("Window focus changes can only be watched on Windows".into())
    }
}

fn background_thread() {
    #[cfg(windows)]
    {
        win::background_priority();
        win::warm_up_gpu_counters();
    }
}
