use std::path::Path;

use crate::knowledge::Knowledge;
use crate::sources::{LoadRequest, Loader};
use crate::system::{ProcessList, System, Watch, WindowList};

pub(super) struct Platform;

impl System for Platform {
    fn own_pid(&self) -> u32 {
        std::process::id()
    }

    fn processes(&mut self, out: &mut ProcessList) {
        out.clear();
    }

    fn windows(&mut self, out: &mut WindowList) {
        out.clear();
    }

    fn foreground(&mut self) -> isize {
        0
    }

    fn d3d_fullscreen(&mut self) -> bool {
        false
    }

    fn exe_path(&mut self, _pid: u32) -> Option<String> {
        None
    }

    fn graphics_api(&mut self, _pid: u32) -> Option<bool> {
        None
    }

    fn gpu_3d(&mut self, _pid: u32) -> Option<f64> {
        None
    }

    fn release_gpu(&mut self, _pid: u32) {}

    fn product_name(&mut self, _exe: &str) -> Option<String> {
        None
    }

    fn read_file(&mut self, _path: &Path, _limit: usize) -> Option<Vec<u8>> {
        None
    }

    fn watch(&mut self, _pid: u32) -> Option<Box<dyn Watch>> {
        None
    }
}

impl Loader for Platform {
    fn load(&self, _request: &LoadRequest) -> Knowledge {
        Knowledge::default()
    }
}
