pub(crate) mod discord;
pub(crate) mod epic;
pub(crate) mod game_bar;
pub(crate) mod gog;
pub(crate) mod itch;
pub(crate) mod steam;
pub(crate) mod uninstall;
pub(crate) mod xbox;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::knowledge::{Install, Knowledge};
use discord::DiscordList;

const RETRY_DOWNLOAD_SECS: u64 = 60 * 60;
const MAX_TEXT_FILE: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Hive {
    CurrentUser,
    LocalMachine,
    LocalMachine32,
}

pub(crate) trait Host: Send + Sync {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String>;
    fn strings(&self, hive: Hive, path: &str, names: &[&str]) -> Vec<Option<String>>;
    fn program_data(&self) -> Option<PathBuf>;
    fn roaming_app_data(&self) -> Option<PathBuf>;
    fn fixed_drives(&self) -> Vec<PathBuf>;

    fn string(&self, hive: Hive, path: &str, name: &str) -> Option<String> {
        self.strings(hive, path, &[name]).pop().flatten()
    }
}

pub(crate) trait Fetch: Send + Sync {
    fn detectable(&self) -> Result<Box<dyn Read + Send>, String>;
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXT_FILE).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadRequest {
    pub launchers: bool,
    pub game_bar: bool,
    pub discord: bool,
    pub cache_dir: PathBuf,
    pub now_unix: u64,
}

pub trait Loader: Send + Sync {
    fn load(&self, request: &LoadRequest) -> Knowledge;
}

#[derive(Default)]
struct DiscordState {
    list: Option<Arc<DiscordList>>,
    loaded_from: Option<PathBuf>,
    last_try: Option<u64>,
}

pub(crate) struct Sources<HostImpl, FetchImpl> {
    host: HostImpl,
    fetch: FetchImpl,
    discord: Mutex<DiscordState>,
}

impl<HostImpl: Host, FetchImpl: Fetch> Sources<HostImpl, FetchImpl> {
    pub(crate) fn new(host: HostImpl, fetch: FetchImpl) -> Sources<HostImpl, FetchImpl> {
        Sources {
            host,
            fetch,
            discord: Mutex::new(DiscordState::default()),
        }
    }

    pub(crate) fn installs(&self) -> Vec<Install> {
        let mut out = Vec::new();
        steam::scan(&self.host, &mut out);
        epic::scan(&self.host, &mut out);
        gog::scan(&self.host, &mut out);
        xbox::scan(&self.host, &mut out);
        uninstall::scan(&self.host, &mut out);
        itch::scan(&self.host, &mut out);
        out
    }

    fn discord_list(&self, request: &LoadRequest) -> Option<Arc<DiscordList>> {
        let mut state = self
            .discord
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.loaded_from.as_deref() != Some(request.cache_dir.as_path()) {
            state.list = DiscordList::load(&request.cache_dir).map(Arc::new);
            state.loaded_from = Some(request.cache_dir.clone());
        }
        let outdated = state.list.as_ref().is_none_or(|list| {
            request.now_unix.saturating_sub(list.fetched()) >= discord::MAX_AGE_SECS
        });
        let may_try = state
            .last_try
            .is_none_or(|at| request.now_unix.saturating_sub(at) >= RETRY_DOWNLOAD_SECS);
        if outdated && may_try {
            state.last_try = Some(request.now_unix);
            match self
                .fetch
                .detectable()
                .and_then(|reader| DiscordList::from_detectable(request.now_unix, reader))
            {
                Ok(list) if !list.is_empty() => {
                    if let Err(error) = list.save(&request.cache_dir) {
                        tracing::warn!("could not save the Discord game list: {error}");
                    }
                    tracing::info!(
                        "downloaded the Discord game list: {} executables",
                        list.len()
                    );
                    state.list = Some(Arc::new(list));
                }
                Ok(_) => tracing::warn!("the Discord game list was empty"),
                Err(error) => tracing::warn!("{error}"),
            }
        }
        state.list.clone()
    }
}

impl<HostImpl: Host, FetchImpl: Fetch> Loader for Sources<HostImpl, FetchImpl> {
    fn load(&self, request: &LoadRequest) -> Knowledge {
        let installs = if request.launchers {
            self.installs()
        } else {
            Vec::new()
        };
        let game_bar = if request.game_bar {
            game_bar::scan(&self.host)
        } else {
            Vec::new()
        };
        let discord = if request.discord {
            self.discord_list(request)
        } else {
            None
        };
        Knowledge::new(installs, game_bar, discord)
    }
}

pub(crate) struct HttpFetch;

impl Fetch for HttpFetch {
    fn detectable(&self) -> Result<Box<dyn Read + Send>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(60)))
            .user_agent(format!(
                "{}/{}",
                bt_core::APP_NAME,
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .into();
        let response = agent
            .get(discord::URL)
            .call()
            .map_err(|err| format!("The Discord game list could not be downloaded: {err}"))?;
        Ok(Box::new(
            response
                .into_body()
                .into_with_config()
                .limit(64 * 1024 * 1024)
                .reader(),
        ))
    }
}
