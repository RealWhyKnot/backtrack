use serde::Deserialize;

use crate::knowledge::{Install, Store};
use crate::sources::{Host, read_text};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    install_location: String,
    #[serde(default)]
    app_categories: Option<Vec<String>>,
    #[serde(default, rename = "bIsIncompleteInstall")]
    b_is_incomplete_install: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Installed {
    #[serde(default)]
    installation_list: Vec<InstalledApp>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InstalledApp {
    #[serde(default)]
    install_location: String,
    #[serde(default)]
    app_name: String,
}

pub(crate) fn manifest(text: &str) -> Option<Install> {
    let item: Item = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let is_game = item.app_categories.as_ref().is_none_or(|categories| {
        categories
            .iter()
            .any(|cat| cat.eq_ignore_ascii_case("games"))
    });
    if !is_game || item.b_is_incomplete_install {
        return None;
    }
    Install::new(
        &item.install_location,
        Some(&item.display_name),
        Store::Epic,
    )
}

pub(crate) fn launcher_installed(text: &str) -> Vec<Install> {
    let Ok(installed) = serde_json::from_str::<Installed>(text.trim_start_matches('\u{feff}'))
    else {
        return Vec::new();
    };
    installed
        .installation_list
        .iter()
        .filter(|app| !app.app_name.starts_with("UE_"))
        .filter_map(|app| Install::new(&app.install_location, None, Store::Epic))
        .collect()
}

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    let Some(data) = host.program_data() else {
        return;
    };
    let manifests = data.join(r"Epic\EpicGamesLauncher\Data\Manifests");
    if let Ok(entries) = std::fs::read_dir(&manifests) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_item = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("item"));
            if let Some(install) = is_item
                .then(|| read_text(&path))
                .flatten()
                .as_deref()
                .and_then(manifest)
            {
                out.push(install);
            }
        }
    }
    if let Some(text) = read_text(&data.join(r"Epic\UnrealEngineLauncher\LauncherInstalled.dat")) {
        out.extend(launcher_installed(&text));
    }
}
