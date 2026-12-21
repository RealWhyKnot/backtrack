use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileStamp {
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
    pub created: Option<SystemTime>,
}

impl FileStamp {
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let metadata = path.metadata()?;
        if !metadata.is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        Ok(Self {
            path: path.to_path_buf(),
            size: metadata.len(),
            modified: metadata.modified()?,
            created: metadata.created().ok(),
        })
    }

    pub fn verify(&self) -> Result<(), &'static str> {
        if Self::read(&self.path).is_ok_and(|current| *self == current) {
            Ok(())
        } else {
            Err("The video changed while Backtrack was reading it. Try again.")
        }
    }
}

type Entry<Value> = Arc<OnceLock<Result<Value, String>>>;

pub struct WorkCache<Key, Value> {
    entries: Mutex<HashMap<Key, Entry<Value>>>,
    capacity: usize,
}

impl<Key: Eq + Hash + Clone, Value: Clone> WorkCache<Key, Value> {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Mutex::default(),
            capacity,
        }
    }

    pub fn get_or_run(
        &self,
        key: &Key,
        work: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, String> {
        let entry = {
            let mut entries = self
                .entries
                .lock()
                .expect("entries lock is never held across a panic");
            if let Some(entry) = entries.get(key) {
                Arc::clone(entry)
            } else {
                Arc::clone(entries.entry(key.clone()).or_default())
            }
        };
        if let Some(result) = entry.get() {
            return result.clone();
        }
        let result = entry.get_or_init(work);
        let mut entries = self
            .entries
            .lock()
            .expect("entries lock is never held across a panic");
        if result.is_err() || self.capacity == 0 {
            if entries
                .get(key)
                .is_some_and(|current| Arc::ptr_eq(current, &entry))
            {
                entries.remove(key);
            }
        } else if entries.len() > self.capacity {
            entries.retain(|_, current| {
                Arc::ptr_eq(current, &entry)
                    || (current.get().is_none() && Arc::strong_count(current) > 1)
            });
        }
        drop(entries);
        result.clone()
    }
}
