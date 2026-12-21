mod scan;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bt_core::game::{Candidate, DetectEvent, Game};

use crate::Config;
use crate::gpu::GpuWindow;
use crate::knowledge::{Knowledge, Store};
use crate::names::{UserList, file_name, normalize, stem};
use crate::score::{self, Known, START_SCORE, SignalSet};
use crate::sources::{LoadRequest, Loader, xbox};
use crate::system::{ProcessList, System, Watch, Window, WindowList};

pub(crate) const START_AFTER: Duration = Duration::from_secs(3);
pub(crate) const END_AFTER_EXIT: Duration = Duration::from_secs(5);
pub(crate) const END_AFTER_LOW: Duration = Duration::from_secs(10);
pub(crate) const FAST_TICK: Duration = Duration::from_secs(1);
pub(crate) const SLOW_TICK: Duration = Duration::from_secs(10);
pub(crate) const PROBE_FOR: Duration = Duration::from_secs(5);
pub(crate) const RESCAN_AFTER: Duration = Duration::from_secs(60);
pub(crate) const REFRESH_PROCESSES: Duration = Duration::from_secs(60);
pub(crate) const REFRESH_UNWATCHED: Duration = Duration::from_secs(10);
const MIN_WINDOW_SIDE: i32 = 64;
const MAX_ANCESTORS: usize = 16;
const PACKAGE_CONFIG_LIMIT: usize = 512 * 1024;
const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

struct Tracked {
    name: String,
    watch: Option<Box<dyn Watch>>,
    exe: String,
    norm: String,
    path_read: bool,
    package: Option<Lookup>,
    known: Known,
    generation: u64,
    graphics: GraphicsProbe,
    gpu: GpuWindow,
    seen: SignalSet,
    covers_now: bool,
    visible: bool,
    window: isize,
    window_area: i64,
    score: i32,
    reasons: Vec<&'static str>,
    above_since: Option<Duration>,
    product: Option<Lookup>,
}

enum GraphicsProbe {
    Unread,
    Read(Option<bool>),
}

struct Lookup {
    name: Option<String>,
}

impl Tracked {
    fn new(name: &str) -> Tracked {
        Tracked {
            name: name.to_string(),
            watch: None,
            exe: name.to_string(),
            norm: normalize(name),
            path_read: false,
            package: None,
            known: Known::default(),
            generation: u64::MAX,
            graphics: GraphicsProbe::Unread,
            gpu: GpuWindow::default(),
            seen: SignalSet::default(),
            covers_now: false,
            visible: false,
            window: 0,
            window_area: 0,
            score: 0,
            reasons: Vec::new(),
            above_since: None,
            product: None,
        }
    }

    fn read_path(&mut self, pid: u32, system: &mut dyn System) {
        self.path_read = true;
        if let Some(path) = system.exe_path(pid) {
            self.norm = normalize(&path);
            self.exe = path;
        }
        if self.norm.contains(r"\windowsapps\") {
            self.package = xbox::package_config(&self.exe)
                .and_then(|config| system.read_file(&config, PACKAGE_CONFIG_LIMIT))
                .map(|bytes| Lookup {
                    name: xbox::display_name(&String::from_utf8_lossy(&bytes)),
                });
        }
    }

    fn apply_package(&mut self) {
        if self.known.library.is_none()
            && let Some(package) = &self.package
        {
            self.known.library = Some(Store::Xbox);
            self.known.library_name.clone_from(&package.name);
        }
    }

    fn display_name(&self) -> String {
        self.known
            .library_name
            .clone()
            .or_else(|| self.known.discord_name.clone())
            .or_else(|| {
                self.product
                    .as_ref()
                    .and_then(|product| product.name.clone())
            })
            .unwrap_or_else(|| stem(file_name(&self.exe)).to_string())
    }
}

struct Running {
    game: Game,
    name: String,
    watch: Option<Box<dyn Watch>>,
    exited_at: Option<Duration>,
    low_since: Option<Duration>,
}

pub struct Detector {
    config: Config,
    always: UserList,
    never: UserList,
    own_exe: String,
    system: Box<dyn System>,
    loader: Arc<dyn Loader>,
    knowledge: Knowledge,
    generation: u64,
    loading: Option<Receiver<Knowledge>>,
    reload: bool,
    loaded_at: Option<Duration>,
    processes: ProcessList,
    windows: WindowList,
    index: HashMap<u32, usize>,
    snapshot_at: Option<Duration>,
    tracked: HashMap<u32, Tracked>,
    running: Vec<Running>,
    foreground_pid: u32,
    probe_until: Option<Duration>,
    scratch: Vec<u32>,
    starts: Vec<(Duration, u32)>,
    now: Duration,
}

impl Detector {
    pub fn with_system(
        config: Config,
        system: Box<dyn System>,
        loader: Arc<dyn Loader>,
    ) -> Detector {
        let mut detector = Detector {
            always: UserList::new(&config.settings.always),
            never: UserList::new(&config.settings.never),
            own_exe: normalize(file_name(&config.own_exe.to_string_lossy())),
            config,
            system,
            loader,
            knowledge: Knowledge::default(),
            generation: 0,
            loading: None,
            reload: false,
            loaded_at: None,
            processes: ProcessList::default(),
            windows: WindowList::default(),
            index: HashMap::new(),
            snapshot_at: None,
            tracked: HashMap::new(),
            running: Vec::new(),
            foreground_pid: 0,
            probe_until: None,
            scratch: Vec::new(),
            starts: Vec::new(),
            now: Duration::ZERO,
        };
        detector.start_load();
        detector
    }

    pub fn set_config(&mut self, config: Config) {
        let old = &self.config.settings;
        let new = &config.settings;
        let reload = old.lists != new.lists
            || self.config.cache_dir != config.cache_dir
            || (!old.enabled && new.enabled);
        self.always = UserList::new(&config.settings.always);
        self.never = UserList::new(&config.settings.never);
        self.own_exe = normalize(file_name(&config.own_exe.to_string_lossy()));
        self.config = config;
        self.generation = self.generation.wrapping_add(1);
        if reload {
            self.start_load();
        }
    }

    #[must_use]
    pub fn knowledge(&self) -> &Knowledge {
        &self.knowledge
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn wait_for_knowledge(&mut self, timeout: Duration) -> bool {
        let Some(receiver) = &self.loading else {
            return true;
        };
        match receiver.recv_timeout(timeout) {
            Ok(knowledge) => {
                self.loading = None;
                self.accept(knowledge);
                true
            }
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.loading = None;
                true
            }
        }
    }

    fn accept(&mut self, knowledge: Knowledge) {
        self.knowledge = knowledge;
        self.generation = self.generation.wrapping_add(1);
        self.loaded_at = Some(self.now);
    }

    fn start_load(&mut self) {
        if self.loading.is_some() {
            self.reload = true;
            return;
        }
        let settings = &self.config.settings;
        let request = LoadRequest {
            launchers: settings.lists.use_launcher_libraries,
            game_bar: settings.lists.use_game_bar_list,
            discord: settings.lists.use_discord_list,
            cache_dir: self.config.cache_dir.clone(),
            now_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
        };
        let (sender, receiver) = mpsc::channel();
        let loader = Arc::clone(&self.loader);
        let spawned = std::thread::Builder::new()
            .name("bt-detect-scan".into())
            .spawn(move || {
                crate::background_thread();
                let _ = sender.send(loader.load(&request));
            });
        match spawned {
            Ok(_) => {
                self.loading = Some(receiver);
                self.loaded_at = Some(self.now);
            }
            Err(err) => tracing::warn!("could not start the game list scan: {err}"),
        }
    }

    fn receive_knowledge(&mut self) {
        if let Some(receiver) = &self.loading {
            match receiver.try_recv() {
                Ok(knowledge) => {
                    self.loading = None;
                    self.accept(knowledge);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.loading = None,
            }
        }
        if self.loading.is_none() && self.reload {
            self.reload = false;
            self.start_load();
        }
    }

    pub fn tick(&mut self, now: Duration) -> Vec<DetectEvent> {
        self.now = now;
        let mut events = Vec::new();
        self.receive_knowledge();
        if !self.config.settings.enabled {
            for running in self.running.drain(..) {
                events.push(DetectEvent::Ended { game: running.game });
            }
            for (&pid, tracked) in &self.tracked {
                if tracked.gpu.is_sampling() {
                    self.system.release_gpu(pid);
                }
            }
            self.tracked.clear();
            self.probe_until = None;
            return events;
        }
        self.snapshot();
        self.evaluate(now);
        self.update_running(now, &mut events);
        self.start_games(now, &mut events);
        events
    }

    #[must_use]
    pub fn next_tick_in(&self) -> Duration {
        let building = self
            .tracked
            .iter()
            .any(|(&pid, tracked)| tracked.above_since.is_some() && !self.is_running(pid));
        let ending = self
            .running
            .iter()
            .any(|running| running.exited_at.is_some() || running.low_since.is_some());
        let probing = self.probe_until.is_some_and(|until| self.now < until);
        if building || ending || probing || self.loading.is_some() {
            FAST_TICK
        } else {
            SLOW_TICK
        }
    }

    #[must_use]
    pub fn current(&self) -> Vec<Game> {
        self.running
            .iter()
            .map(|running| running.game.clone())
            .collect()
    }

    #[must_use]
    pub fn candidates(&self) -> Vec<Candidate> {
        let mut out: Vec<Candidate> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.visible)
            .map(|(&pid, tracked)| Candidate {
                pid,
                exe: tracked.exe.clone(),
                name: tracked.display_name(),
                score: tracked.score,
                reasons: tracked
                    .reasons
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect(),
                is_game: tracked.score >= START_SCORE || self.is_running(pid),
            })
            .collect();
        out.sort_by(|left, right| right.score.cmp(&left.score).then(left.pid.cmp(&right.pid)));
        out
    }

    #[must_use]
    pub fn exit_handle(&self) -> Option<isize> {
        self.exit_handles().next()
    }

    pub fn exit_handles(&self) -> impl Iterator<Item = isize> + '_ {
        self.running
            .iter()
            .filter(|running| running.exited_at.is_none())
            .filter_map(|running| running.watch.as_ref().map(|watch| watch.raw()))
    }

    #[must_use]
    pub fn score_of(&self, pid: u32) -> Option<score::Score> {
        self.tracked.get(&pid).map(|tracked| score::Score {
            total: tracked.score,
            reasons: tracked.reasons.clone(),
        })
    }
}

fn qualifies(window: &Window, class: &str) -> bool {
    window.visible
        && !window.cloaked
        && window.owner == 0
        && !window.style.tool
        && window.rect.width() >= MIN_WINDOW_SIDE
        && window.rect.height() >= MIN_WINDOW_SIDE
        && !IGNORED_CLASSES.contains(&class)
}
