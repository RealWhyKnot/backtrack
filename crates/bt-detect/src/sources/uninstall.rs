use crate::knowledge::{Install, Store};
use crate::sources::{Hive, Host};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UBISOFT_INSTALLS: &str = r"SOFTWARE\Ubisoft\Launcher\Installs";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub key: String,
    pub name: String,
    pub location: String,
    pub publisher: String,
    pub uninstall: String,
}

pub(crate) fn classify(entry: &Entry) -> Option<Store> {
    let key = entry.key.to_lowercase();
    let name = entry.name.to_lowercase();
    let publisher = entry.publisher.to_lowercase();
    let uninstall = entry.uninstall.to_lowercase();
    let location = entry.location.to_lowercase();
    if key.starts_with("uplay install ") {
        return Some(Store::Ubisoft);
    }
    if key.starts_with("riot game ") && !key.contains("riot client") {
        return Some(Store::Riot);
    }
    if uninstall.contains("amazon game remover") {
        return Some(Store::Amazon);
    }
    if uninstall.contains(r"battle.net\") && key != "battle.net" && !name.starts_with("battle.net")
    {
        return Some(Store::BattleNet);
    }
    if uninstall.contains(r"\eainstaller\") {
        return Some(Store::Ea);
    }
    let ea_app = location.contains("ea desktop")
        || location.contains(r"\origin")
        || name == "ea app"
        || name == "origin";
    if publisher == "electronic arts" && !ea_app {
        return Some(Store::Ea);
    }
    let rockstar_app = name.contains("launcher") || name.contains("social club");
    if publisher == "rockstar games" && !rockstar_app {
        return Some(Store::Rockstar);
    }
    None
}

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    for hive in [Hive::LocalMachine, Hive::LocalMachine32, Hive::CurrentUser] {
        for key in host.subkeys(hive, UNINSTALL) {
            let path = format!(r"{UNINSTALL}\{key}");
            let values = host.strings(
                hive,
                &path,
                &[
                    "DisplayName",
                    "InstallLocation",
                    "Publisher",
                    "UninstallString",
                ],
            );
            let [name, location, publisher, uninstall] = values.as_slice() else {
                continue;
            };
            let Some(location) = location.clone().filter(|loc| !loc.trim().is_empty()) else {
                continue;
            };
            let entry = Entry {
                key,
                name: name.clone().unwrap_or_default(),
                location,
                publisher: publisher.clone().unwrap_or_default(),
                uninstall: uninstall.clone().unwrap_or_default(),
            };
            if let Some(store) = classify(&entry) {
                out.extend(Install::new(&entry.location, Some(&entry.name), store));
            }
        }
    }
    for id in host.subkeys(Hive::LocalMachine32, UBISOFT_INSTALLS) {
        let path = format!(r"{UBISOFT_INSTALLS}\{id}");
        if let Some(dir) = host.string(Hive::LocalMachine32, &path, "InstallDir") {
            out.extend(Install::new(&dir, None, Store::Ubisoft));
        }
    }
}
