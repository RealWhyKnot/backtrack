use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use bt_num::saturate;
use serde::{Deserialize, Serialize};

use crate::names::{ends_with_part, file_name, normalize};

pub(crate) const URL: &str = "https://discord.com/api/applications/detectable";
pub(crate) const CACHE_FILE: &str = "discord.json";
pub(crate) const MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;
const CACHE_VERSION: u32 = 1;

#[derive(Deserialize)]
struct App {
    name: String,
    #[serde(default)]
    executables: Option<Vec<Executable>>,
}

#[derive(Deserialize)]
struct Executable {
    name: String,
    #[serde(default)]
    os: String,
    #[serde(default)]
    is_launcher: bool,
}

#[derive(Serialize, Deserialize)]
struct Cache {
    version: u32,
    fetched: u64,
    games: Vec<(String, String, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: u32,
    end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    suffix: Span,
    game: u32,
    launcher: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordList {
    fetched: u64,
    text: String,
    entries: Vec<Entry>,
    names: Vec<Span>,
}

pub(crate) fn exe_key(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    while text.contains("&amp;") {
        text = text.replace("&amp;", "&");
    }
    let text = text.replace("&gt;", ">");
    let text = text.trim_start_matches('>');
    normalize(text).trim_start_matches('\\').to_string()
}

impl DiscordList {
    pub fn build(
        fetched: u64,
        games: impl IntoIterator<Item = (String, String, bool)>,
    ) -> DiscordList {
        let mut by_key: HashMap<String, Option<(String, bool)>> = HashMap::new();
        for (exe, game, launcher) in games {
            let key = exe_key(&exe);
            let game = game.trim().to_string();
            if key.is_empty()
                || game.is_empty()
                || !std::path::Path::new(&key)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            match by_key.get_mut(&key) {
                None => {
                    by_key.insert(key, Some((game, launcher)));
                }
                Some(Some((known, known_launcher))) if *known == game => {
                    *known_launcher &= launcher;
                }
                Some(slot) => *slot = None,
            }
        }
        let mut kept: Vec<(String, (String, bool))> = by_key
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
            .collect();
        kept.sort_by(|left, right| {
            file_name(&left.0)
                .cmp(file_name(&right.0))
                .then_with(|| left.0.cmp(&right.0))
        });
        let mut text = String::new();
        let push = |text: &mut String, part: &str| {
            let start = saturate::<u32, _>(text.len());
            text.push_str(part);
            Span {
                start,
                end: saturate::<u32, _>(text.len()),
            }
        };
        let mut names: Vec<Span> = Vec::new();
        let mut name_ids: HashMap<String, u32> = HashMap::new();
        let mut entries = Vec::with_capacity(kept.len());
        for (suffix, (game, launcher)) in kept {
            let span = push(&mut text, &suffix);
            let id = if let Some(&id) = name_ids.get(&game) {
                id
            } else {
                names.push(push(&mut text, &game));
                let id = saturate::<u32, _>(names.len()) - 1;
                name_ids.insert(game, id);
                id
            };
            entries.push(Entry {
                suffix: span,
                game: id,
                launcher,
            });
        }
        text.shrink_to_fit();
        names.shrink_to_fit();
        DiscordList {
            fetched,
            text,
            entries,
            names,
        }
    }

    fn get(&self, span: Span) -> &str {
        &self.text[saturate::<usize, _>(span.start)..saturate::<usize, _>(span.end)]
    }

    fn suffix(&self, entry: &Entry) -> &str {
        self.get(entry.suffix)
    }

    fn name(&self, entry: &Entry) -> &str {
        self.get(self.names[saturate::<usize, _>(entry.game)])
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn fetched(&self) -> u64 {
        self.fetched
    }

    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.text.capacity()
            + self.entries.capacity() * size_of::<Entry>()
            + self.names.capacity() * size_of::<Span>()
    }

    #[must_use]
    pub fn lookup(&self, path: &str) -> Option<(&str, bool)> {
        let name = file_name(path);
        let start = self
            .entries
            .partition_point(|entry| file_name(self.suffix(entry)) < name);
        self.entries[start..]
            .iter()
            .take_while(|entry| file_name(self.suffix(entry)) == name)
            .filter(|entry| ends_with_part(path, self.suffix(entry)))
            .max_by_key(|entry| entry.suffix.end - entry.suffix.start)
            .map(|entry| (self.name(entry), entry.launcher))
    }

    pub fn from_detectable(fetched: u64, reader: impl Read) -> Result<DiscordList, String> {
        let apps: Vec<App> =
            serde_json::from_reader(std::io::BufReader::with_capacity(64 * 1024, reader))
                .map_err(|err| format!("The Discord game list could not be read: {err}"))?;
        let games = apps.into_iter().flat_map(|app| {
            let name = app.name;
            app.executables
                .unwrap_or_default()
                .into_iter()
                .filter(|exe| exe.os == "win32")
                .map(move |exe| (exe.name, name.clone(), exe.is_launcher))
        });
        Ok(DiscordList::build(fetched, games))
    }

    #[must_use]
    pub fn to_cache(&self) -> String {
        let mut games: Vec<(String, String, bool)> = self
            .entries
            .iter()
            .map(|entry| {
                (
                    self.suffix(entry).to_string(),
                    self.name(entry).to_string(),
                    entry.launcher,
                )
            })
            .collect();
        games.sort();
        serde_json::to_string(&Cache {
            version: CACHE_VERSION,
            fetched: self.fetched,
            games,
        })
        .unwrap_or_default()
    }

    #[must_use]
    pub fn from_cache(text: &str) -> Option<DiscordList> {
        let cache: Cache = serde_json::from_str(text).ok()?;
        (cache.version == CACHE_VERSION).then(|| DiscordList::build(cache.fetched, cache.games))
    }

    #[must_use]
    pub fn load(dir: &Path) -> Option<DiscordList> {
        DiscordList::from_cache(&std::fs::read_to_string(dir.join(CACHE_FILE)).ok()?)
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let temp = dir.join(format!("{CACHE_FILE}.tmp"));
        std::fs::write(&temp, self.to_cache())?;
        std::fs::rename(&temp, dir.join(CACHE_FILE))
    }
}
