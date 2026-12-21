use std::fs::File;
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::pack::{TEMP_PREFIX, hex};

pub(crate) type Site = (usize, u32, u32);

const STOCK_SHA256: &str = "9331c2f6a32cf77141af27c9750e79532718f51bbc2e3cea3c60f14ca4251e4e";
pub(crate) const PATCHED_SHA256: &str =
    "81b8f197af498feb7c895b201182cf4f0f1d57b09644af0f41dc61b3a63a4c26";

const SITES: [Site; 21] = [
    (0x0022_91b0, 0x0400_0000, 0x0100_0000),
    (0x0022_9321, 0x0400_0000, 0x0100_0000),
    (0x0022_b281, 0x0400_0000, 0x0100_0000),
    (0x0022_b3f2, 0x0400_0000, 0x0100_0000),
    (0x0023_a285, 0x0800_0000, 0x0200_0000),
    (0x0023_a80d, 0x0800_1000, 0x0200_1000),
    (0x0023_a81f, 0x0800_1000, 0x0200_1000),
    (0x0023_a931, 0x0800_1000, 0x0200_1000),
    (0x0023_bc4b, 0x0800_0000, 0x0200_0000),
    (0x0037_9100, 0x0800_0000, 0x0200_0000),
    (0x0044_4361, 0x0800_0000, 0x0200_0000),
    (0x0053_4eb9, 0x0800_0000, 0x0200_0000),
    (0x0064_540b, 0x0800_0000, 0x0200_0000),
    (0x0074_5b58, 0x0800_0000, 0x0200_0000),
    (0x0082_8d1b, 0x0800_0000, 0x0200_0000),
    (0x0090_cf1b, 0x0800_0000, 0x0200_0000),
    (0x009f_0b1b, 0x0800_0000, 0x0200_0000),
    (0x00ad_4762, 0x0800_0000, 0x0200_0000),
    (0x00bd_5eb2, 0x0800_0000, 0x0200_0000),
    (0x00cd_7bcd, 0x0800_0000, 0x0200_0000),
    (0x00df_497f, 0x0800_0000, 0x0200_0000),
];

pub(crate) struct Patch<'text> {
    pub sites: &'text [Site],
    pub from: &'text str,
    pub to: &'text str,
}

pub(crate) const SMALL_BUFFERS: Patch<'static> = Patch {
    sites: &SITES,
    from: STOCK_SHA256,
    to: PATCHED_SHA256,
};

#[derive(Debug)]
pub(crate) enum Refused {
    Mismatch,
    Disk(std::io::Error),
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

impl Patch<'_> {
    fn apply(&self, bytes: &mut [u8]) -> Result<(), Refused> {
        let fits = self
            .sites
            .iter()
            .all(|&(at, old, _)| bytes.get(at..at + 4) == Some(old.to_le_bytes().as_slice()));
        if !fits {
            return Err(Refused::Mismatch);
        }
        for &(at, _, new) in self.sites {
            bytes[at..at + 4].copy_from_slice(&new.to_le_bytes());
        }
        if sha256(bytes) == self.to {
            Ok(())
        } else {
            Err(Refused::Mismatch)
        }
    }

    pub(crate) fn file(&self, path: &Path) -> Result<bool, Refused> {
        let mut bytes = std::fs::read(path).map_err(Refused::Disk)?;
        let found = sha256(&bytes);
        if found == self.to {
            return Ok(false);
        }
        if found != self.from {
            tracing::warn!(
                "{} has sha256 {found}, not the expected one",
                path.display()
            );
            return Err(Refused::Mismatch);
        }
        self.apply(&mut bytes)?;
        let name = path
            .file_name()
            .map(|file_name| file_name.to_string_lossy().into_owned());
        let temp = path.with_file_name(format!(
            "{TEMP_PREFIX}{}-{}",
            std::process::id(),
            name.unwrap_or_default()
        ));
        let placed = write_all(&temp, &bytes).and_then(|()| std::fs::rename(&temp, path));
        match placed {
            Ok(()) => Ok(true),
            Err(error) => {
                let _ = std::fs::remove_file(&temp);
                match std::fs::read(path) {
                    Ok(now) if sha256(&now) == self.to => Ok(false),
                    _ => Err(Refused::Disk(error)),
                }
            }
        }
    }
}

fn write_all(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
