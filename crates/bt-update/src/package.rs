use std::path::Path;

use crate::version::Version;

pub const UNINSTALLER: &str = "Uninstall.exe";
pub const PORTABLE_MARKER: &str = "backtrack.portable";
pub const EXE_NAME: &str = "backtrack.exe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    Setup,
    Portable,
}

impl Package {
    #[must_use]
    pub fn for_folder(dir: &Path) -> Option<Package> {
        if dir.join(UNINSTALLER).is_file() {
            Some(Package::Setup)
        } else if dir.join(PORTABLE_MARKER).is_file() {
            Some(Package::Portable)
        } else {
            None
        }
    }

    #[must_use]
    pub fn asset(self, version: &Version) -> String {
        match self {
            Package::Setup => format!("Backtrack-Setup-{version}.exe"),
            Package::Portable => format!("Backtrack-{version}-portable.zip"),
        }
    }

    #[must_use]
    pub fn manifest(self, version: &Version) -> String {
        match self {
            Package::Setup => format!("Backtrack-Setup-{version}.integrity.tsv"),
            Package::Portable => format!("Backtrack-{version}-portable.integrity.tsv"),
        }
    }
}
