use std::path::{Path, PathBuf};

use crate::knowledge::{Install, Store};
use crate::sources::{Host, read_text};

const MAGIC: &[u8; 4] = b"RGBX";

pub(crate) fn gaming_root(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < 8 || &bytes[..4] != MAGIC {
        return Vec::new();
    }
    let units: Vec<u16> = bytes[8..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    units
        .split(|&unit| unit == 0)
        .map(String::from_utf16_lossy)
        .map(|folder| folder.trim().to_string())
        .filter(|folder| !folder.is_empty())
        .collect()
}

pub(crate) fn display_name(config: &str) -> Option<String> {
    let start = config.find("<ShellVisuals")?;
    let element = &config[start..];
    let element = &element[..element.find('>').unwrap_or(element.len())];
    let attribute = "DefaultDisplayName=\"";
    let value_start = element.find(attribute)? + attribute.len();
    let value = &element[value_start..];
    let value = &value[..value.find('"')?];
    let value = value
        .replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let value = value.trim();
    (!value.is_empty() && !value.starts_with("ms-resource:")).then(|| value.to_string())
}

pub(crate) fn package_config(exe: &str) -> Option<PathBuf> {
    let lowered = exe.to_lowercase();
    let at = lowered.find(r"\windowsapps\")? + r"\windowsapps\".len();
    let package_len = exe[at..].find(['\\', '/'])?;
    Some(Path::new(&exe[..at + package_len]).join("MicrosoftGame.config"))
}

fn roots_on(drive: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::fs::read(drive.join(".GamingRoot"))
        .map(|bytes| gaming_root(&bytes))
        .unwrap_or_default()
        .into_iter()
        .map(|folder| {
            let folder = PathBuf::from(folder.replace('/', "\\"));
            if folder.is_absolute() {
                folder
            } else {
                drive.join(folder)
            }
        })
        .collect();
    let default = drive.join("XboxGames");
    if roots.is_empty() && default.is_dir() {
        roots.push(default);
    }
    roots
}

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    for drive in host.fixed_drives() {
        for root in roots_on(&drive) {
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let folder = entry.path();
                let name = read_text(&folder.join("Content").join("MicrosoftGame.config"))
                    .as_deref()
                    .and_then(display_name)
                    .unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
                out.extend(Install::new(
                    &folder.to_string_lossy(),
                    Some(&name),
                    Store::Xbox,
                ));
            }
        }
    }
}
