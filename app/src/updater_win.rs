use std::path::{Path, PathBuf};
use std::time::Duration;

use bt_core::paths::AppPaths;
use bt_update::helper::Plan;
use bt_update::win::{Sha256, UreqTransport, launch};
use bt_update::{Finished, Outcome, Package, Pending, Request, Staging, State, Version};

use crate::shell::Input;
use crate::tray::Inbox;
use crate::updater::{Ask, Checked, Ready, UpdateInput, UpdateIo};

const UPDATE_TIMER: usize = 1;

pub struct WinUpdates {
    inbox: Inbox,
    staging: Staging,
    package: Option<Package>,
    exe: PathBuf,
    relaunch: Vec<String>,
    feed: String,
}

#[must_use]
pub fn package_for(exe: &Path) -> Option<Package> {
    let dir = exe.parent()?;
    Package::for_folder(dir).or_else(|| {
        let legacy = bt_core::paths::local_app_data()?
            .join("Programs")
            .join(bt_core::APP_NAME);
        same_dir(&legacy, dir).then_some(Package::Setup)
    })
}

fn same_dir(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left_canon), Ok(right_canon)) => left_canon == right_canon,
        _ => false,
    }
}

fn user_agent() -> String {
    format!("{}/{}", bt_core::APP_NAME, bt_core::version::VERSION)
}

impl WinUpdates {
    #[must_use]
    pub fn new(
        inbox: Inbox,
        paths: &AppPaths,
        exe: PathBuf,
        data_override: Option<&Path>,
    ) -> WinUpdates {
        let relaunch = data_override
            .map(|dir| vec!["--data".to_string(), dir.display().to_string()])
            .unwrap_or_default();
        WinUpdates {
            inbox,
            staging: Staging::new(paths.updates()),
            package: package_for(&exe),
            exe,
            relaunch,
            feed: bt_update::feed_url(),
        }
    }
}

fn run_check(request: &Request, staging: &Staging, inbox: &Inbox) -> Checked {
    let net = UreqTransport::new(&user_agent());
    match bt_update::find(&net, request) {
        Outcome::NotUpdatable => Checked::NotUpdatable,
        Outcome::UpToDate => {
            staging.prune(None);
            Checked::UpToDate
        }
        Outcome::Unreachable(err) => Checked::Unreachable(err),
        Outcome::Failed(err) => Checked::Failed(err),
        Outcome::Available(offer) => {
            let version = offer.version.to_string();
            tracing::info!("update {version} found, downloading {}", offer.asset.name);
            inbox.post(Input::Update(UpdateInput::Downloading(version.clone())));
            match bt_update::fetch(&net, &Sha256::boxed, &offer, staging) {
                Ok(staged) => {
                    staging.prune(Some(&offer.version));
                    Checked::Ready(Ready {
                        version,
                        notes: offer.notes,
                        file: staged.file,
                        expected: staged.expected,
                        package: offer.package,
                    })
                }
                Err(err) => Checked::Failed(err),
            }
        }
    }
}

impl UpdateIo for WinUpdates {
    fn can_update(&self) -> bool {
        bt_core::version::is_release() && self.package.is_some()
    }

    fn schedule(&mut self, after: Duration) {
        self.inbox.set_timer(UPDATE_TIMER, after);
    }

    fn check(&mut self, ask: Ask) {
        let request = Request {
            feed: self.feed.clone(),
            current: bt_core::version::VERSION.to_string(),
            channel: ask.channel,
            skipped: ask.skipped,
            package: self.package,
        };
        let staging = self.staging.clone();
        let inbox = self.inbox.clone();
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                bt_core::win::thread_background();
                let result = bt_core::win::guard_callback(
                    "update check",
                    Checked::Failed("the update check stopped".into()),
                    || run_check(&request, &staging, &inbox),
                );
                inbox.post(Input::Update(UpdateInput::Checked(result)));
            });
        if let Err(err) = spawned {
            self.inbox
                .post(Input::Update(UpdateInput::Checked(Checked::Failed(
                    err.to_string(),
                ))));
        }
    }

    fn apply(&mut self, ready: &Ready) -> Result<(), String> {
        let install_dir = self.exe.parent().ok_or("no install folder")?.to_path_buf();
        let work_dir = ready.file.parent().ok_or("no update folder")?.to_path_buf();
        if let Err(err) = bt_update::verify(&ready.file, &ready.expected, &Sha256::boxed) {
            tracing::warn!("not running {}: {err}", ready.file.display());
            let _ = std::fs::remove_file(&ready.file);
            return Err(err);
        }
        self.staging.mark_pending(&Pending {
            version: ready.version.clone(),
            from: bt_core::version::VERSION.to_string(),
            notes: ready.notes.clone(),
        })?;
        let plan = Plan {
            pid: std::process::id(),
            package: ready.package,
            file: ready.file.clone(),
            work_dir,
            install_dir,
            exe: self.exe.clone(),
            args: self.relaunch.clone(),
            log: self.staging.log(),
        };
        match launch(&plan, &self.staging.script()) {
            Ok(child) => {
                tracing::info!("update helper {} started for {}", child.id(), ready.version);
                Ok(())
            }
            Err(err) => {
                self.staging.clear_pending();
                Err(err)
            }
        }
    }

    fn load_state(&mut self) -> State {
        self.staging.load_state()
    }

    fn save_state(&mut self, state: &State) {
        if let Err(err) = self.staging.save_state(state) {
            tracing::warn!("couldn't save the update state: {err}");
        }
    }

    fn take_finished(&mut self) -> Option<Finished> {
        let finished = self.staging.take_finished(bt_core::version::VERSION);
        if let Some(Finished::Updated { version, .. }) = &finished
            && let Some(parsed) = Version::parse(version)
        {
            self.staging.prune(Some(&parsed));
            self.staging.prune(None);
        }
        finished
    }

    fn log_path(&self) -> String {
        self.staging.log().display().to_string()
    }
}
