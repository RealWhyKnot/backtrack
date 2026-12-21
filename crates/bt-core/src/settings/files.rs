use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::Settings;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub settings: Settings,
    pub reset: Vec<String>,
}

impl Loaded {
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        match self.reset.as_slice() {
            [] => None,
            [one] => Some(format!(
                "The value for {one} in settings.json isn't valid, so Backtrack is using the default. Check it in Settings."
            )),
            [first @ .., last] => Some(format!(
                "Some values in settings.json aren't valid, so Backtrack is using the defaults for {} and {last}. Check them in Settings.",
                first.join(", ")
            )),
        }
    }
}

fn slot<'json>(
    value: &'json mut serde_json::Value,
    at: &[String],
) -> Option<&'json mut serde_json::Map<String, serde_json::Value>> {
    at.iter()
        .try_fold(value, |current, key| current.get_mut(key))?
        .as_object_mut()
}

pub(super) fn keep_good(
    kept: &mut serde_json::Value,
    at: &mut Vec<String>,
    user: &serde_json::Map<String, serde_json::Value>,
    reset: &mut Vec<String>,
) {
    for (key, value) in user {
        let Some(here) = slot(kept, at) else { return };
        if let (Some(inner), Some(serde_json::Value::Object(_))) =
            (value.as_object(), here.get(key))
        {
            at.push(key.clone());
            keep_good(kept, at, inner, reset);
            at.pop();
            continue;
        }
        let before = here.insert(key.clone(), value.clone());
        if Settings::deserialize(&*kept).is_ok() {
            continue;
        }
        let Some(here) = slot(kept, at) else { return };
        match before {
            Some(old) => here.insert(key.clone(), old),
            None => here.remove(key),
        };
        reset.push(
            at.iter()
                .chain([key])
                .cloned()
                .collect::<Vec<_>>()
                .join("."),
        );
    }
}

impl Settings {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("Couldn't create {}: {error}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| format!("Couldn't encode the settings: {error}"))?;
        keep_unreadable(path);
        let tmp = path.with_extension("json.tmp");
        write_synced(&tmp, &text)
            .map_err(|error| format!("Couldn't write {}: {error}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .map_err(|error| format!("Couldn't replace {}: {error}", path.display()))
    }
}

fn write_synced(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

pub const BAD_COPIES: usize = 3;

#[must_use]
pub fn bad_copies(path: &Path) -> Vec<PathBuf> {
    (0..BAD_COPIES)
        .map(|index| match index {
            0 => path.with_extension("json.bad"),
            num => path.with_extension(format!("json.bad.{num}")),
        })
        .collect()
}

fn keep_unreadable(path: &Path) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return;
    }
    if std::str::from_utf8(&bytes).is_ok_and(|text| Settings::parse(text).is_ok()) {
        return;
    }
    let copies = bad_copies(path);
    if std::fs::read(&copies[0]).is_ok_and(|old| old == bytes) {
        return;
    }
    for pair in copies.windows(2).rev() {
        let _ = std::fs::rename(&pair[0], &pair[1]);
    }
    match std::fs::write(&copies[0], &bytes) {
        Ok(()) => tracing::warn!(
            "{} isn't valid settings, so it was copied to {} before being saved over",
            path.display(),
            copies[0].display()
        ),
        Err(error) => tracing::warn!(
            "{} isn't valid settings and couldn't be copied to {}: {error}",
            path.display(),
            copies[0].display()
        ),
    }
}
