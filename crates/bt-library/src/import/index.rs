use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use bt_num::saturate;
use sha2::{Digest, Sha256};

use super::{HASH_SPAN, KnownClip, walk};
use crate::files::path_key;

pub(super) type Fingerprint = [u8; 32];

fn fingerprint(path: &Path, size: u64) -> io::Result<Fingerprint> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    hasher.update(size.to_le_bytes());
    let mut buf = vec![0u8; saturate::<usize, _>(HASH_SPAN.min(size))];
    file.read_exact(&mut buf)?;
    hasher.update(&buf);
    if size > HASH_SPAN {
        file.seek(SeekFrom::Start(size - HASH_SPAN))?;
        file.read_exact(&mut buf)?;
        hasher.update(&buf);
    }
    Ok(hasher.finalize().into())
}

pub(super) struct Index {
    by_size: HashMap<u64, Vec<PathBuf>>,
    prints: HashMap<String, Option<Fingerprint>>,
}

impl Index {
    pub(super) fn new(known: &[KnownClip], clips_dir: &Path) -> Index {
        let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        let mut seen = HashSet::new();
        for clip in known.iter().filter(|clip| !clip.missing) {
            if seen.insert(path_key(&clip.path)) {
                by_size
                    .entry(clip.size)
                    .or_default()
                    .push(clip.path.clone());
            }
        }
        let mut found = Vec::new();
        walk(clips_dir, "", 0, &mut found);
        for path in found {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if seen.insert(path_key(&path)) {
                by_size.entry(meta.len()).or_default().push(path);
            }
        }
        Index {
            by_size,
            prints: HashMap::new(),
        }
    }

    fn print(&mut self, path: &Path, size: u64) -> Option<Fingerprint> {
        *self
            .prints
            .entry(path_key(path))
            .or_insert_with(|| fingerprint(path, size).ok())
    }

    pub(super) fn duplicate_of(&mut self, source: &Path) -> Option<PathBuf> {
        let size = std::fs::metadata(source).ok()?.len();
        let key = path_key(source);
        let others: Vec<PathBuf> = self
            .by_size
            .get(&size)?
            .iter()
            .filter(|path| path_key(path) != key)
            .cloned()
            .collect();
        if others.is_empty() {
            return None;
        }
        let mine = self.print(source, size)?;
        others.into_iter().find(|path| {
            let same_size = std::fs::metadata(path).is_ok_and(|meta| meta.len() == size);
            same_size && self.print(path, size) == Some(mine)
        })
    }

    pub(super) fn add(&mut self, path: &Path) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        self.by_size
            .entry(meta.len())
            .or_default()
            .push(path.to_path_buf());
    }
}
