use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::version::Version;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub skipped: Option<String>,
    pub notified: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    pub from: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finished {
    Updated { version: String, notes: String },
    NotUpdated(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staging {
    root: PathBuf,
}

impl Staging {
    pub fn new(root: impl Into<PathBuf>) -> Staging {
        Staging { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn dir(&self, version: &Version) -> PathBuf {
        self.root.join(version.to_string())
    }

    #[must_use]
    pub fn file(&self, version: &Version, name: &str) -> PathBuf {
        self.dir(version).join(name)
    }

    #[must_use]
    pub fn partial(&self, version: &Version, name: &str) -> PathBuf {
        self.dir(version).join(format!("{name}.part"))
    }

    #[must_use]
    pub fn script(&self) -> PathBuf {
        self.root.join("apply.ps1")
    }

    #[must_use]
    pub fn log(&self) -> PathBuf {
        self.root.join("update.log")
    }

    fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    fn pending_file(&self) -> PathBuf {
        self.root.join("pending.json")
    }

    #[must_use]
    pub fn load_state(&self) -> State {
        std::fs::read_to_string(self.state_file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save_state(&self, state: &State) -> Result<(), String> {
        write_json(&self.state_file(), state)
    }

    pub fn mark_pending(&self, pending: &Pending) -> Result<(), String> {
        write_json(&self.pending_file(), pending)
    }

    pub fn clear_pending(&self) {
        let _ = std::fs::remove_file(self.pending_file());
    }

    #[must_use]
    pub fn take_finished(&self, running: &str) -> Option<Finished> {
        let path = self.pending_file();
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        let pending: Pending = serde_json::from_str(&text).ok()?;
        if pending.version == running {
            Some(Finished::Updated {
                version: pending.version,
                notes: pending.notes,
            })
        } else if pending.from == running {
            Some(Finished::NotUpdated(pending.version))
        } else {
            None
        }
    }

    pub fn prune(&self, keep: Option<&Version>) {
        let keep = keep.map(|ver| self.dir(ver));
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_version = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(Version::parse)
                .is_some();
            if !is_version || !path.is_dir() || keep.as_ref() == Some(&path) {
                continue;
            }
            if let Err(error) = std::fs::remove_dir_all(&path) {
                tracing::warn!(
                    "couldn't remove the old update in {}: {error}",
                    path.display()
                );
            }
        }
    }
}

fn write_json<Payload: Serialize>(path: &Path, value: &Payload) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Couldn't create {}: {error}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("Couldn't encode {}: {error}", path.display()))?;
    let tmp = path.with_extension("json.tmp");
    write_synced(&tmp, &text)
        .map_err(|error| format!("Couldn't write {}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|error| format!("Couldn't replace {}: {error}", path.display()))
}

fn write_synced(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}
