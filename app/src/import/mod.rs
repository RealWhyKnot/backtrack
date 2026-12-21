use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use bt_core::paths::AppPaths;
use bt_core::settings::Settings;
use bt_library::import::{
    self, Files, ImportItem, ImportMode, ImportPlan, ImportProgress, ImportReport, Outcome, Runner,
};
use bt_library::{Library, Probe};
use bt_num::{int_to_f64, saturate};

use crate::cli::ImportArgs;
use crate::text;

pub struct Tools<'ctx> {
    pub probe: &'ctx dyn Probe,
    pub files: &'ctx dyn Files,
    pub cancel: &'ctx AtomicBool,
    pub out: &'ctx (dyn Fn(&str) + Sync),
}

pub struct NoFacts;

impl Probe for NoFacts {
    fn probe(&self, _: &Path) -> Option<bt_library::MediaFacts> {
        None
    }
}

#[must_use]
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = int_to_f64(bytes) / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

pub fn settings(paths: &AppPaths) -> Result<Settings, String> {
    let path = paths.settings();
    Settings::load(&path).map_err(|err| {
        tracing::debug!("load {}: {err}", path.display());
        text::import_settings_broken(&shown(&path))
    })
}

#[must_use]
pub fn items(args: &ImportArgs) -> Vec<ImportItem> {
    args.sources
        .iter()
        .map(|source| ImportItem {
            source: source.clone(),
            game: args.game.clone(),
        })
        .collect()
}

#[must_use]
pub fn plan_text(plan: &ImportPlan, copy: bool, clips_dir: &Path) -> String {
    let mut lines = vec![text::IMPORT_DRY_RUN.to_string()];
    for entry in &plan.entries {
        let source = shown(&entry.source);
        match (&entry.destination, &entry.skip) {
            (Some(dest), _) => lines.push(text::import_planned(
                &source,
                &shown(dest),
                entry.game.as_deref(),
            )),
            (None, Some(skip)) => lines.push(text::import_skipped(&source, &skip.text())),
            (None, None) => {}
        }
    }
    for prob in &plan.problems {
        lines.push(text::import_problem(&shown(&prob.path), &prob.error));
    }
    if plan.entries.is_empty() && plan.problems.is_empty() {
        lines.push(text::IMPORT_NOTHING.to_string());
        return lines.join("\n");
    }
    lines.push(text::import_would(
        copy,
        plan.files,
        &size_text(plan.bytes),
        &shown(clips_dir),
    ));
    let skipped = saturate::<u32, _>(
        plan.entries
            .iter()
            .filter(|entry| entry.skip.is_some())
            .count(),
    );
    let counts = text::import_counts(skipped, saturate::<u32, _>(plan.problems.len()), 0);
    if !counts.is_empty() {
        lines.push(counts);
    }
    lines.join("\n")
}

#[must_use]
pub fn report_text(report: &ImportReport, clips_dir: &Path) -> String {
    let mut lines = Vec::new();
    for item in &report.results {
        let source = shown(&item.source);
        match item.outcome {
            Outcome::Skipped => {
                if let Some(skip) = &item.skip {
                    lines.push(text::import_skipped(&source, &skip.text()));
                }
            }
            Outcome::Failed => lines.push(text::import_failed(
                &source,
                item.error.as_deref().unwrap_or_default(),
            )),
            _ => {}
        }
        if let Some(note) = &item.note {
            lines.push(text::import_problem(&source, note));
        }
    }
    for prob in &report.problems {
        lines.push(text::import_problem(&shown(&prob.path), &prob.error));
    }
    if report.results.is_empty() && report.problems.is_empty() {
        return text::IMPORT_NOTHING.to_string();
    }
    lines.push(text::import_done(
        report.moved,
        report.copied,
        &size_text(report.bytes),
        &shown(clips_dir),
    ));
    let counts = text::import_counts(
        report.skipped,
        report.failed + saturate::<u32, _>(report.problems.len()),
        report.cancelled,
    );
    if !counts.is_empty() {
        lines.push(counts);
    }
    lines.join("\n")
}

pub fn run(paths: &AppPaths, args: &ImportArgs, tools: &Tools) -> Result<String, String> {
    let settings = settings(paths)?;
    let clips_dir = settings.library.clips_dir();
    let library = Library::open_without_rebuild(&paths.library_db())
        .map_err(|err| text::import_library_failed(&err.to_string()))?;
    let items = items(args);
    if args.dry_run {
        let plan = import::plan(&library, &clips_dir, &items)?;
        return Ok(plan_text(&plan, args.copy, &clips_dir));
    }
    let last: Mutex<Option<PathBuf>> = Mutex::new(None);
    let progress = |prog: &ImportProgress| {
        let mut last = last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if prog.current.is_some() && prog.current != *last {
            let name = prog
                .current
                .as_deref()
                .and_then(Path::file_name)
                .map(|file_name| file_name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (tools.out)(&text::import_working(
                prog.files_done + 1,
                prog.files_total,
                &name,
            ));
            last.clone_from(&prog.current);
        }
    };
    let mode = if args.copy {
        ImportMode::Copy
    } else {
        ImportMode::Move
    };
    let report = Runner {
        catalog: &library,
        probe: tools.probe,
        files: tools.files,
        cancel: tools.cancel,
        progress: &progress,
    }
    .run(&clips_dir, &items, mode)?;
    let summary = report_text(&report, &clips_dir);
    if report.failed > 0 || (report.moved + report.copied == 0 && !report.problems.is_empty()) {
        Err(summary)
    } else {
        Ok(summary)
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

pub fn stop_flag() -> &'static AtomicBool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;
        use windows::core::BOOL;
        unsafe extern "system" fn on_ctrl(_: u32) -> BOOL {
            STOP.store(true, Ordering::SeqCst);
            BOOL(1)
        }
        // SAFETY: `on_ctrl` is a plain extern "system" fn that stays loaded for the whole process.
        if let Err(err) = unsafe { SetConsoleCtrlHandler(Some(on_ctrl), true) } {
            tracing::warn!("couldn't catch Ctrl+C: {err}");
        }
    }
    &STOP
}
