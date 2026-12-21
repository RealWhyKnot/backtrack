use std::ffi::OsString;
use std::path::PathBuf;

use bt_core::ipc::Page;

use crate::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Recorder { file: Option<PathBuf> },
    Editor { page: Page, file: Option<PathBuf> },
    Server { page: Page },
    Install,
    Uninstall { purge: bool },
    Import(ImportArgs),
    Register { start_with_windows: Option<bool> },
    Unregister { purge: bool },
    Quit,
    Listen,
    Version,
    Help,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportArgs {
    pub sources: Vec<PathBuf>,
    pub copy: bool,
    pub game: Option<String>,
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub mode: Mode,
    pub data: Option<PathBuf>,
}

pub fn parse_page(value: &str) -> Result<Page, String> {
    match value.to_ascii_lowercase().as_str() {
        "library" => Ok(Page::Library),
        "editor" => Ok(Page::Editor),
        "settings" => Ok(Page::Settings),
        _ => Err(text::bad_page(value)),
    }
}

#[must_use]
pub fn page_arg(page: Page) -> &'static str {
    match page {
        Page::Library => "library",
        Page::Editor => "editor",
        Page::Settings => "settings",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Run,
    Editor,
    Server,
    Install,
    Uninstall,
    Import,
    Register,
    Unregister,
    Quit,
    Listen,
    Version,
    Help,
}

fn action_flag(action: Action) -> &'static str {
    match action {
        Action::Run => "no options",
        Action::Editor => "--editor",
        Action::Server => "--server",
        Action::Install => "--install",
        Action::Uninstall => "--uninstall",
        Action::Import => "--import",
        Action::Register => "--register",
        Action::Unregister => "--unregister",
        Action::Quit => "--quit",
        Action::Listen => crate::listener::LISTEN_FLAG,
        Action::Version => "--version",
        Action::Help => "--help",
    }
}

pub fn parse<Iter>(args: Iter) -> Result<Args, String>
where
    Iter: IntoIterator<Item = OsString>,
{
    let mut action = Action::Run;
    let mut page = None;
    let mut purge = false;
    let mut import = ImportArgs::default();
    let mut autostart = None;
    let mut data = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut options_done = false;
    let mut iter = args.into_iter();
    let mut set_action = |next: Action, flag: &str| -> Result<(), String> {
        if action != Action::Run && action != next {
            return Err(text::option_not_here(flag, action_flag(action)));
        }
        action = next;
        Ok(())
    };
    while let Some(arg) = iter.next() {
        let Some(flag) = arg
            .to_str()
            .filter(|text| !options_done && text.starts_with("--"))
        else {
            files.push(PathBuf::from(arg));
            continue;
        };
        match flag {
            "--" => options_done = true,
            "--editor" => set_action(Action::Editor, flag)?,
            "--server" => set_action(Action::Server, flag)?,
            "--install" => set_action(Action::Install, flag)?,
            "--uninstall" => set_action(Action::Uninstall, flag)?,
            "--register" => set_action(Action::Register, flag)?,
            "--unregister" => set_action(Action::Unregister, flag)?,
            "--quit" => set_action(Action::Quit, flag)?,
            crate::listener::LISTEN_FLAG => set_action(Action::Listen, flag)?,
            "--no-autostart" => autostart = Some("--no-autostart"),
            "--keep-autostart" => autostart = Some("--keep-autostart"),
            "--version" => set_action(Action::Version, flag)?,
            "--help" => set_action(Action::Help, flag)?,
            "--import" => set_action(Action::Import, flag)?,
            "--purge" => purge = true,
            "--copy" => import.copy = true,
            "--dry-run" => import.dry_run = true,
            "--game" => {
                let value = iter.next().ok_or_else(|| text::option_needs_value(flag))?;
                import.game = Some(value.to_string_lossy().into_owned());
            }
            "--page" => {
                let value = iter.next().ok_or_else(|| text::option_needs_value(flag))?;
                page = Some(parse_page(&value.to_string_lossy())?);
            }
            "--data" => {
                let value = iter.next().ok_or_else(|| text::option_needs_value(flag))?;
                data = Some(PathBuf::from(value));
            }
            other => return Err(text::unknown_option(other)),
        }
    }
    if let Some(flag) = autostart.filter(|_| action != Action::Register) {
        return Err(text::option_not_here(flag, action_flag(action)));
    }
    if purge && !matches!(action, Action::Uninstall | Action::Unregister) {
        return Err(text::option_not_here("--purge", action_flag(action)));
    }
    if page.is_some() && !matches!(action, Action::Editor | Action::Server) {
        return Err(text::option_not_here("--page", action_flag(action)));
    }
    if action == Action::Import {
        if files.is_empty() {
            return Err(text::IMPORT_NEEDS_PATH.to_string());
        }
        import.sources = files;
        return Ok(Args {
            mode: Mode::Import(import),
            data,
        });
    }
    for (used, flag) in [
        (import.copy, "--copy"),
        (import.dry_run, "--dry-run"),
        (import.game.is_some(), "--game"),
    ] {
        if used {
            return Err(text::option_not_here(flag, action_flag(action)));
        }
    }
    if files.len() > 1 {
        return Err(text::TOO_MANY_FILES.to_string());
    }
    let file = files.pop();
    if file.is_some() && !matches!(action, Action::Run | Action::Editor) {
        return Err(text::option_not_here("a file", action_flag(action)));
    }
    let mode = mode_for(action, page, file, import, autostart, purge);
    Ok(Args { mode, data })
}

fn mode_for(
    action: Action,
    page: Option<Page>,
    file: Option<PathBuf>,
    import: ImportArgs,
    autostart: Option<&str>,
    purge: bool,
) -> Mode {
    match action {
        Action::Run => Mode::Recorder { file },
        Action::Editor => Mode::Editor {
            page: page.unwrap_or(if file.is_some() {
                Page::Editor
            } else {
                Page::Library
            }),
            file,
        },
        Action::Server => Mode::Server {
            page: page.unwrap_or_default(),
        },
        Action::Install => Mode::Install,
        Action::Uninstall => Mode::Uninstall { purge },
        Action::Import => Mode::Import(import),
        Action::Register => Mode::Register {
            start_with_windows: match autostart {
                None => Some(true),
                Some("--no-autostart") => Some(false),
                Some(_) => None,
            },
        },
        Action::Unregister => Mode::Unregister { purge },
        Action::Quit => Mode::Quit,
        Action::Listen => Mode::Listen,
        Action::Version => Mode::Version,
        Action::Help => Mode::Help,
    }
}

#[must_use]
pub fn editor_args(page: Page, file: Option<&str>, data: Option<&PathBuf>) -> Vec<OsString> {
    let mut out: Vec<OsString> = vec!["--editor".into(), "--page".into(), page_arg(page).into()];
    if let Some(dir) = data {
        out.push("--data".into());
        out.push(dir.into());
    }
    if let Some(file) = file {
        out.push("--".into());
        out.push(file.into());
    }
    out
}
