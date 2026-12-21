use std::collections::HashSet;
use std::sync::Arc;

use crate::names::{depth, is_inside, normalize};
use crate::sources::discord::DiscordList;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Store {
    Steam,
    Epic,
    Gog,
    Xbox,
    Ea,
    Ubisoft,
    BattleNet,
    Riot,
    Itch,
    Rockstar,
    Amazon,
}

impl Store {
    pub const ALL: [Store; 11] = [
        Store::Steam,
        Store::Epic,
        Store::Gog,
        Store::Xbox,
        Store::Ea,
        Store::Ubisoft,
        Store::BattleNet,
        Store::Riot,
        Store::Itch,
        Store::Rockstar,
        Store::Amazon,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Store::Steam => "Steam",
            Store::Epic => "Epic Games",
            Store::Gog => "GOG",
            Store::Xbox => "Xbox",
            Store::Ea => "EA app",
            Store::Ubisoft => "Ubisoft Connect",
            Store::BattleNet => "Battle.net",
            Store::Riot => "Riot",
            Store::Itch => "itch.io",
            Store::Rockstar => "Rockstar",
            Store::Amazon => "Amazon Games",
        }
    }

    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Store::Steam => "In your Steam library",
            Store::Epic => "In your Epic Games library",
            Store::Gog => "In your GOG library",
            Store::Xbox => "In your Xbox library",
            Store::Ea => "In your EA app library",
            Store::Ubisoft => "In your Ubisoft Connect library",
            Store::BattleNet => "In your Battle.net library",
            Store::Riot => "Installed by the Riot Client",
            Store::Itch => "In your itch.io library",
            Store::Rockstar => "In your Rockstar library",
            Store::Amazon => "In your Amazon Games library",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub folder: String,
    pub name: Option<String>,
    pub store: Store,
}

impl Install {
    pub fn new(folder: &str, name: Option<&str>, store: Store) -> Option<Install> {
        let folder = normalize(folder);
        if !plausible_install_folder(&folder) {
            return None;
        }
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        Some(Install {
            folder,
            name,
            store,
        })
    }
}

const TOO_BROAD: &[&str] = &[
    "program files",
    "program files (x86)",
    "windows",
    "users",
    "programdata",
    "games",
];

fn plausible_install_folder(folder: &str) -> bool {
    let bytes = folder.as_bytes();
    let rooted =
        (bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'\\') || folder.starts_with(r"\\");
    if !rooted || depth(folder) < 2 {
        return false;
    }
    let last = folder.rsplit('\\').next().unwrap_or("");
    !(depth(folder) == 2 && TOO_BROAD.contains(&last))
}

#[derive(Clone, Debug, Default)]
pub struct Knowledge {
    installs: Vec<Install>,
    game_bar: HashSet<String>,
    discord: Option<Arc<DiscordList>>,
}

impl Knowledge {
    pub fn new(
        mut installs: Vec<Install>,
        game_bar: impl IntoIterator<Item = String>,
        discord: Option<Arc<DiscordList>>,
    ) -> Knowledge {
        installs.sort_by(|left, right| {
            right
                .folder
                .len()
                .cmp(&left.folder.len())
                .then_with(|| left.folder.cmp(&right.folder))
                .then_with(|| right.name.is_some().cmp(&left.name.is_some()))
        });
        installs.dedup_by(|later, earlier| later.folder == earlier.folder);
        Knowledge {
            installs,
            game_bar: game_bar
                .into_iter()
                .map(|path| normalize(&path))
                .filter(|path| !path.is_empty())
                .collect(),
            discord,
        }
    }

    pub fn install(&self, path: &str) -> Option<&Install> {
        self.installs
            .iter()
            .find(|install| is_inside(path, &install.folder))
    }

    pub fn known_to_game_bar(&self, path: &str) -> bool {
        self.game_bar.contains(path)
    }

    pub fn discord(&self, path: &str) -> Option<(&str, bool)> {
        self.discord.as_ref()?.lookup(path)
    }

    pub fn installs(&self) -> &[Install] {
        &self.installs
    }

    pub fn game_bar_count(&self) -> usize {
        self.game_bar.len()
    }

    pub fn discord_count(&self) -> usize {
        self.discord.as_ref().map_or(0, |list| list.len())
    }

    pub fn discord_list(&self) -> Option<&DiscordList> {
        self.discord.as_deref()
    }

    pub fn count(&self, store: Store) -> usize {
        self.installs
            .iter()
            .filter(|install| install.store == store && install.name.is_some())
            .count()
    }
}
