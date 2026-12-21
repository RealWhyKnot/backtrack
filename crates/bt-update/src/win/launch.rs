use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use crate::helper::{Plan, script};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

fn powershell() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|root| {
            PathBuf::from(root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("powershell.exe"))
}

fn powershell_command() -> Command {
    let mut command = Command::new(powershell());
    command.env_remove("PSModulePath");
    command
}

pub fn launch(plan: &Plan, script_path: &Path) -> Result<Child, String> {
    if let Some(dir) = script_path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| format!("Couldn't create {}: {err}", dir.display()))?;
    }
    let text = format!("\u{feff}{}", script(plan));
    std::fs::write(script_path, text)
        .map_err(|err| format!("Couldn't write {}: {err}", script_path.display()))?;
    powershell_command()
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(script_path)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|err| format!("Couldn't start the updater: {err}"))
}
