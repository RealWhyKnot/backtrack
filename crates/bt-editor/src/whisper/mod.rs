mod pack;
mod pick;
mod srt;
mod transcribe;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde::Serialize;

pub use pack::{CANCELED, Whisper};
pub use pick::{Build, Gpu, Hardware, MODELS, Model, Pick, build_for, recommend};
pub use srt::to_srt;
pub use transcribe::{Line, Request};

use crate::Ffmpeg;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModelState {
    pub model: Model,
    pub bytes: u64,
    pub is_installed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub recommended: Pick,
    pub build: Build,
    pub has_build: bool,
    pub build_bytes: u64,
    pub models: Vec<ModelState>,
}

#[must_use]
pub fn status(dir: &Path, hardware: &Hardware) -> Status {
    let build = build_for(hardware);
    Status {
        recommended: recommend(hardware),
        build,
        has_build: pack::has_build(dir, build),
        build_bytes: pack::build_part(build).bytes,
        models: MODELS
            .iter()
            .map(|&model| ModelState {
                model,
                bytes: pack::model_part(model).bytes,
                is_installed: pack::has_model(dir, model),
            })
            .collect(),
    }
}

#[must_use]
pub fn locate(dir: &Path, pick: Pick) -> Option<Whisper> {
    pack::locate(dir, pick)
}

pub fn download(
    dir: &Path,
    pick: Pick,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Whisper, String> {
    pack::download(dir, pick, progress, cancel)
}

pub fn clean_leftovers(dir: &Path) {
    pack::clean_leftovers(dir);
}

pub fn transcribe(
    ff: &Ffmpeg,
    whisper: &Whisper,
    req: &Request<'_>,
    work_dir: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Vec<Line>, String> {
    transcribe::transcribe(ff, whisper, req, work_dir, progress, cancel)
}
