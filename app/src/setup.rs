use std::io::Write as _;

use bt_core::paths::AppPaths;
use bt_core::settings::Settings;

use crate::cli::Mode;
use crate::install::{Step, purge_plan, register_plan, run_all, unregister_plan};
use crate::install_win::{self, WinSystem};

fn settings(paths: &AppPaths) -> Settings {
    Settings::load(&paths.settings()).unwrap_or_default()
}

fn exit_code(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(err) => {
            let _ = writeln!(std::io::stderr().lock(), "{err}");
            1
        }
    }
}

fn register(paths: &AppPaths, start_with_windows: Option<bool>) -> Result<(), String> {
    let mut settings = settings(paths);
    let layout = install_win::layout_here(&paths.data, &settings.library.clips_dir())?;
    run_all(
        &mut WinSystem::default(),
        &register_plan(&layout, start_with_windows),
    )?;
    if start_with_windows == Some(false) && settings.general.start_with_windows {
        settings.general.start_with_windows = false;
        paths
            .ensure()
            .map_err(|err| format!("Couldn't create {}: {err}", paths.data.display()))?;
        settings.save(&paths.settings())?;
    }
    Ok(())
}

fn unregister(paths: &AppPaths, purge: bool) -> Result<(), String> {
    let settings = settings(paths);
    let layout = install_win::layout_here(&paths.data, &settings.library.clips_dir())?;
    let mut steps = unregister_plan(&layout);
    if purge {
        steps.extend(purge_plan(&layout));
    } else if !layout.clips_dir.starts_with(paths.updates()) {
        steps.push(Step::RemoveTree {
            path: paths.updates(),
        });
    }
    run_all(&mut WinSystem::default(), &steps)
}

#[must_use]
pub fn run(mode: &Mode, paths: &AppPaths) -> Option<i32> {
    let result = match mode {
        Mode::Register { start_with_windows } => register(paths, *start_with_windows),
        Mode::Unregister { purge } => unregister(paths, *purge),
        Mode::Quit => install_win::every_name(&paths.data).and_then(|all| install_win::quit(&all)),
        _ => return None,
    };
    Some(exit_code(result))
}
