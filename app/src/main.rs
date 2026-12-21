#![windows_subsystem = "windows"]

use backtrack::cli::{self, Mode};
use backtrack::install::{self, Layout};
use backtrack::install_win::{self, WinSystem};
use backtrack::instance::{Names, is_running};
use backtrack::recorder::{self, Options};
use backtrack::{editor, import, listener, setup, text, win};
use bt_core::ipc::Page;
use bt_core::paths::AppPaths;

use bt_core::version::VERSION;

fn layout(paths: &AppPaths) -> Result<(Layout, bool), String> {
    let (settings, _) = recorder::load_settings(paths);
    let layout = install_win::layout(&paths.data, &settings.library.clips_dir())?;
    Ok((layout, settings.general.start_with_windows))
}

fn run_import(paths: &AppPaths, args: &cli::ImportArgs) -> Result<String, String> {
    let settings = import::settings(paths)?;
    let probe: Box<dyn bt_library::Probe> = if args.dry_run {
        Box::new(import::NoFacts)
    } else {
        bt_ui::media_probe(paths, &settings)
    };
    let out = |line: &str| {
        let _ = win::print(line);
    };
    let tools = import::Tools {
        probe: probe.as_ref(),
        files: &bt_library::import::RealFiles,
        cancel: import::stop_flag(),
        out: &out,
    };
    import::run(paths, args, &tools)
}

fn run(args: cli::Args) -> i32 {
    let mode = match args.mode {
        Mode::Version => return win::report(&Ok(format!("{} {VERSION}", bt_core::APP_NAME))),
        Mode::Help => return win::report(&Ok(text::help(VERSION))),
        mode => mode,
    };
    let paths = AppPaths::resolve(args.data.as_deref());
    if let Some(code) = setup::run(&mode, &paths) {
        return code;
    }
    if let Err(err) = paths.ensure() {
        return win::report(&Err(format!("{}: {err}", paths.data.display())));
    }
    bt_core::logging::init(&paths.log(), matches!(mode, Mode::Server { .. }));
    tracing::info!("{} {VERSION} {mode:?}", bt_core::APP_NAME);
    if let Mode::Listen = mode {
        let code = listener::run_child(&paths);
        bt_core::logging::flush();
        return code;
    }
    if let Mode::Import(import_args) = &mode {
        let code = win::report(&run_import(&paths, import_args));
        bt_core::logging::flush();
        return code;
    }
    let names = match Names::for_login() {
        Ok(names) => names,
        Err(err) => return win::report(&Err(text::no_login_names(&err))),
    };
    let result = match mode {
        Mode::Install => layout(&paths)
            .and_then(|(layout, autostart)| {
                let all = install_win::every_name(&paths.data)?;
                install::install(&mut WinSystem::new(all), &layout, autostart)
            })
            .map(Some),
        Mode::Uninstall { purge } => layout(&paths)
            .and_then(|(layout, _)| {
                let all = install_win::every_name(&paths.data)?;
                install::uninstall(&mut WinSystem::new(all), &layout, purge)
            })
            .map(Some),
        Mode::Editor { page, file } => editor::run_editor(paths, &names, page, file).map(|()| None),
        Mode::Server { page } => editor::run_server(paths, &names, page).map(|_| None),
        Mode::Recorder { file: Some(file) } if !is_running(&names.recorder_mutex) => {
            editor::run_editor(paths, &names, Page::Editor, Some(file)).map(|()| None)
        }
        Mode::Recorder { file } => {
            let exe = match std::env::current_exe() {
                Ok(exe) => exe,
                Err(err) => return win::report(&Err(err.to_string())),
            };
            let options = Options {
                paths,
                data_override: args.data,
                names,
                exe,
                watch_foreground: true,
            };
            recorder::run_recorder(&options, file, recorder::real_engine()).map(|()| None)
        }
        Mode::Listen
        | Mode::Import(_)
        | Mode::Version
        | Mode::Help
        | Mode::Register { .. }
        | Mode::Unregister { .. }
        | Mode::Quit => Ok(None),
    };
    let code = match result {
        Ok(Some(done)) => win::report(&Ok(done)),
        Ok(None) => 0,
        Err(err) => win::report(&Err(err)),
    };
    bt_core::logging::flush();
    code
}

fn main() {
    let code = match cli::parse(std::env::args_os().skip(1)) {
        Ok(args) => run(args),
        Err(err) => win::report(&Err(err)),
    };
    std::process::exit(code);
}
