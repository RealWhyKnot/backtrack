use serde::{Deserialize, Serialize};

const GIB: u64 = 1 << 30;
const CUDA_TURBO_VRAM: u64 = 3 * GIB;
const CUDA_SMALL_VRAM: u64 = 2 * GIB;
const CPU_SMALL_RAM: u64 = 8 * GIB;
const CPU_SMALL_CORES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Build {
    Cpu,
    Cuda,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    Base,
    Small,
    Turbo,
}

pub const MODELS: [Model; 3] = [Model::Base, Model::Small, Model::Turbo];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub is_nvidia: bool,
    pub vram: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub ram: u64,
    pub cores: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub build: Build,
    pub model: Model,
}

impl Hardware {
    #[must_use]
    pub fn nvidia_vram(&self) -> u64 {
        self.gpus
            .iter()
            .filter(|gpu| gpu.is_nvidia)
            .map(|gpu| gpu.vram)
            .max()
            .unwrap_or(0)
    }
}

#[must_use]
pub fn recommend(hardware: &Hardware) -> Pick {
    let vram = hardware.nvidia_vram();
    let (build, model) = if vram >= CUDA_TURBO_VRAM {
        (Build::Cuda, Model::Turbo)
    } else if vram >= CUDA_SMALL_VRAM {
        (Build::Cuda, Model::Small)
    } else if hardware.cores >= CPU_SMALL_CORES && hardware.ram >= CPU_SMALL_RAM {
        (Build::Cpu, Model::Small)
    } else {
        (Build::Cpu, Model::Base)
    };
    Pick { build, model }
}

#[must_use]
pub fn build_for(hardware: &Hardware) -> Build {
    if hardware.nvidia_vram() >= CUDA_SMALL_VRAM {
        Build::Cuda
    } else {
        Build::Cpu
    }
}
