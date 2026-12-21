use std::path::{Path, PathBuf};

use crate::knowledge::{Install, Store};
use crate::names::normalize;
use crate::sources::{Hive, Host, read_text};
use crate::vdf;

pub(crate) fn library_folders(text: &str) -> Vec<String> {
    let doc = vdf::parse(text);
    let Some(root) = doc.get("libraryfolders") else {
        return Vec::new();
    };
    root.entries()
        .iter()
        .filter(|(key, _)| key.parse::<u32>().is_ok())
        .filter_map(|(_, value)| match value.text() {
            Some(path) => Some(path),
            None => value.get("path").and_then(|path| path.text()),
        })
        .map(str::to_string)
        .filter(|path| !path.trim().is_empty())
        .collect()
}

pub(crate) fn app_manifest(text: &str) -> Option<(String, String)> {
    let doc = vdf::parse(text);
    let state = doc.get("AppState")?;
    let name = state
        .get("name")
        .and_then(|value| value.text())
        .unwrap_or("")
        .trim();
    let dir = state
        .get("installdir")
        .and_then(|value| value.text())?
        .trim();
    (!dir.is_empty()).then(|| (name.to_string(), dir.to_string()))
}

pub(crate) fn steam_roots(host: &dyn Host) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let found = [
        host.string(Hive::CurrentUser, r"Software\Valve\Steam", "SteamPath"),
        host.string(Hive::LocalMachine32, r"SOFTWARE\Valve\Steam", "InstallPath"),
    ];
    for path in found.into_iter().flatten() {
        let path = PathBuf::from(path.replace('/', "\\"));
        if !roots
            .iter()
            .any(|known| normalize(&known.to_string_lossy()) == normalize(&path.to_string_lossy()))
        {
            roots.push(path);
        }
    }
    roots
}

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    let mut libraries: Vec<PathBuf> = Vec::new();
    let add = |path: PathBuf, libraries: &mut Vec<PathBuf>| {
        let key = normalize(&path.to_string_lossy());
        if !libraries
            .iter()
            .any(|known| normalize(&known.to_string_lossy()) == key)
        {
            libraries.push(path);
        }
    };
    for root in steam_roots(host) {
        add(root.clone(), &mut libraries);
        for file in [
            root.join("steamapps").join("libraryfolders.vdf"),
            root.join("config").join("libraryfolders.vdf"),
        ] {
            if let Some(text) = read_text(&file) {
                for folder in library_folders(&text) {
                    add(PathBuf::from(folder), &mut libraries);
                }
            }
        }
    }
    for library in libraries {
        scan_library(&library, out);
    }
}

fn scan_library(library: &Path, out: &mut Vec<Install>) {
    let apps = library.join("steamapps");
    let common = apps.join("common");
    out.extend(Install::new(&common.to_string_lossy(), None, Store::Steam));
    let Ok(entries) = std::fs::read_dir(&apps) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let file = file.to_string_lossy().to_lowercase();
        if !(file.starts_with("appmanifest_")
            && std::path::Path::new(&file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("acf")))
        {
            continue;
        }
        let Some((name, dir)) = read_text(&entry.path()).as_deref().and_then(app_manifest) else {
            continue;
        };
        out.extend(Install::new(
            &common.join(&dir).to_string_lossy(),
            Some(&name),
            Store::Steam,
        ));
    }
}
