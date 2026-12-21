use std::path::{Path, PathBuf};

use crate::text;

pub const APP_USER_MODEL_ID: &str = "Backtrack";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "Backtrack";
pub const CLASSES: &str = r"Software\Classes";
pub const PROG_ID: &str = "Backtrack.Video";
pub const EXE_NAME: &str = "backtrack.exe";
pub const SHORTCUT_NAME: &str = "Backtrack.lnk";
pub const VIDEO_TYPES: [&str; 6] = [".mp4", ".mkv", ".mov", ".webm", ".avi", ".m4v"];
pub const PROG_ID_DESCRIPTION: &str = "Video";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub source_exe: PathBuf,
    pub install_dir: PathBuf,
    pub start_menu_dir: PathBuf,
    pub data_dir: PathBuf,
    pub clips_dir: PathBuf,
}

impl Layout {
    #[must_use]
    pub fn installed_exe(&self) -> PathBuf {
        self.install_dir.join(EXE_NAME)
    }

    #[must_use]
    pub fn shortcut(&self) -> PathBuf {
        self.start_menu_dir.join(SHORTCUT_NAME)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    StopRunning,
    CopyExe {
        from: PathBuf,
        to: PathBuf,
    },
    Shortcut {
        path: PathBuf,
        target: PathBuf,
        app_id: String,
    },
    SetValue {
        key: String,
        name: String,
        value: String,
    },
    DeleteValue {
        key: String,
        name: String,
    },
    DeleteTree {
        key: String,
    },
    RemoveFile {
        path: PathBuf,
    },
    RemoveExe {
        path: PathBuf,
    },
    RemoveEmptyDir {
        path: PathBuf,
    },
    RemoveTree {
        path: PathBuf,
    },
    NotifyAssociations,
    Start {
        exe: PathBuf,
    },
}

pub trait System {
    fn run(&mut self, step: &Step) -> Result<(), String>;
}

#[must_use]
pub fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

#[must_use]
pub fn run_command(exe: &Path) -> String {
    quoted(exe)
}

fn open_command(exe: &Path) -> String {
    format!("{} \"%1\"", quoted(exe))
}

fn applications_key() -> String {
    format!(r"{CLASSES}\Applications\{EXE_NAME}")
}

fn prog_id_key() -> String {
    format!(r"{CLASSES}\{PROG_ID}")
}

fn open_with_key(extension: &str) -> String {
    format!(r"{CLASSES}\{extension}\OpenWithProgids")
}

fn set(key: impl Into<String>, name: &str, value: impl Into<String>) -> Step {
    Step::SetValue {
        key: key.into(),
        name: name.into(),
        value: value.into(),
    }
}

#[must_use]
pub fn autostart_step(enabled: bool, exe: &Path) -> Step {
    if enabled {
        set(RUN_KEY, RUN_VALUE, run_command(exe))
    } else {
        Step::DeleteValue {
            key: RUN_KEY.into(),
            name: RUN_VALUE.into(),
        }
    }
}

pub const DATA_FILES: [&str; 13] = [
    "settings.json",
    "library.db",
    "library.db-wal",
    "library.db-shm",
    "backtrack.log",
    "backtrack.log.1",
    "backtrack.log.2",
    "backtrack.log.3",
    "window.json",
    "settings.json.tmp",
    "settings.json.bad",
    "settings.json.bad.1",
    "settings.json.bad.2",
];
pub const DATA_DIRS: [&str; 7] = [
    "buffer",
    "ffmpeg",
    "webview",
    "games",
    "proxies",
    "export-tmp",
    "updates",
];

#[must_use]
pub fn register_plan(layout: &Layout, start_with_windows: Option<bool>) -> Vec<Step> {
    let exe = layout.installed_exe();
    let mut steps = vec![Step::Shortcut {
        path: layout.shortcut(),
        target: exe.clone(),
        app_id: APP_USER_MODEL_ID.into(),
    }];
    if let Some(enabled) = start_with_windows {
        steps.push(autostart_step(enabled, &exe));
    }
    let apps = applications_key();
    steps.push(set(&apps, "FriendlyAppName", bt_core::APP_NAME));
    steps.push(set(
        format!(r"{apps}\shell\open\command"),
        "",
        open_command(&exe),
    ));
    for extension in VIDEO_TYPES {
        steps.push(set(format!(r"{apps}\SupportedTypes"), extension, ""));
    }
    let prog = prog_id_key();
    steps.push(set(&prog, "", PROG_ID_DESCRIPTION));
    steps.push(set(&prog, "FriendlyAppName", bt_core::APP_NAME));
    steps.push(set(
        format!(r"{prog}\DefaultIcon"),
        "",
        format!("{},0", quoted(&exe)),
    ));
    steps.push(set(
        format!(r"{prog}\shell\open\command"),
        "",
        open_command(&exe),
    ));
    for extension in VIDEO_TYPES {
        steps.push(set(open_with_key(extension), PROG_ID, ""));
    }
    steps.push(Step::NotifyAssociations);
    steps
}

#[must_use]
pub fn install_plan(layout: &Layout, start_with_windows: bool) -> Vec<Step> {
    let exe = layout.installed_exe();
    let mut steps = vec![Step::StopRunning];
    if layout.source_exe != exe {
        steps.push(Step::CopyExe {
            from: layout.source_exe.clone(),
            to: exe.clone(),
        });
    }
    steps.extend(register_plan(layout, Some(start_with_windows)));
    steps.push(Step::Start { exe });
    steps
}

#[must_use]
pub fn unregister_plan(layout: &Layout) -> Vec<Step> {
    let mut steps = vec![
        Step::DeleteValue {
            key: RUN_KEY.into(),
            name: RUN_VALUE.into(),
        },
        Step::DeleteTree {
            key: applications_key(),
        },
        Step::DeleteTree { key: prog_id_key() },
    ];
    for extension in VIDEO_TYPES {
        steps.push(Step::DeleteValue {
            key: open_with_key(extension),
            name: PROG_ID.into(),
        });
    }
    steps.push(Step::RemoveFile {
        path: layout.shortcut(),
    });
    steps.push(Step::NotifyAssociations);
    steps
}

#[must_use]
pub fn purge_plan(layout: &Layout) -> Vec<Step> {
    let holds_clips = |path: &Path| layout.clips_dir.starts_with(path);
    let mut steps = Vec::new();
    for name in DATA_FILES {
        let path = layout.data_dir.join(name);
        if !holds_clips(&path) {
            steps.push(Step::RemoveFile { path });
        }
    }
    for name in DATA_DIRS {
        let path = layout.data_dir.join(name);
        if !holds_clips(&path) {
            steps.push(Step::RemoveTree { path });
        }
    }
    steps.push(Step::RemoveEmptyDir {
        path: layout.data_dir.clone(),
    });
    steps
}

#[must_use]
pub fn uninstall_plan(layout: &Layout, purge: bool) -> Vec<Step> {
    let mut steps = vec![Step::StopRunning];
    steps.extend(unregister_plan(layout));
    steps.push(Step::RemoveExe {
        path: layout.installed_exe(),
    });
    steps.push(Step::RemoveEmptyDir {
        path: layout.install_dir.clone(),
    });
    if purge {
        steps.extend(purge_plan(layout));
    }
    steps
}

pub fn run_all(system: &mut dyn System, steps: &[Step]) -> Result<(), String> {
    let problems: Vec<String> = steps
        .iter()
        .filter_map(|step| system.run(step).err())
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}
pub fn install(
    system: &mut dyn System,
    layout: &Layout,
    start_with_windows: bool,
) -> Result<String, String> {
    let dir = layout.install_dir.display().to_string();
    for step in install_plan(layout, start_with_windows) {
        if let Err(err) = system.run(&step) {
            tracing::error!("install step {step:?} failed: {err}");
            if matches!(step, Step::Start { .. }) {
                return Err(text::installed_not_started(&dir, &err));
            }
            return Err(err);
        }
    }
    tracing::info!("installed to {dir}");
    Ok(text::installed(&dir))
}

pub fn uninstall(system: &mut dyn System, layout: &Layout, purge: bool) -> Result<String, String> {
    let mut problems = Vec::new();
    for step in uninstall_plan(layout, purge) {
        if let Err(err) = system.run(&step) {
            if matches!(step, Step::StopRunning) {
                return Err(err);
            }
            problems.push(err);
        }
    }
    let clips = layout.clips_dir.display().to_string();
    let done = if purge {
        text::uninstalled_purged(&clips)
    } else {
        text::uninstalled(&clips, &layout.data_dir.display().to_string())
    };
    if problems.is_empty() {
        Ok(done)
    } else {
        Err(format!("{done}\n\n{}", problems.join("\n")))
    }
}
