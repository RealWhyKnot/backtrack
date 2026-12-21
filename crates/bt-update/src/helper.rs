use std::path::{Path, PathBuf};

use crate::package::Package;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub pid: u32,
    pub package: Package,
    pub file: PathBuf,
    pub work_dir: PathBuf,
    pub install_dir: PathBuf,
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub log: PathBuf,
}

pub const WAIT_SECONDS: u32 = 120;

fn ps_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if matches!(ch, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(ch);
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

fn ps_path(value: &Path) -> String {
    ps_text(&value.display().to_string())
}

#[must_use]
pub fn command_line_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for ch in arg.chars() {
        match ch {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(ch);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

fn install_steps(plan: &Plan) -> Vec<String> {
    match plan.package {
        Package::Setup => vec![
            format!(
                "    $setup = Start-Process -FilePath {} -ArgumentList {} -WindowStyle Hidden -Wait -PassThru",
                ps_path(&plan.file),
                ps_text(&format!("/S /D={}", plan.install_dir.display()))
            ),
            "    if ($setup.ExitCode -ne 0) { throw \"setup exited with code $($setup.ExitCode)\" }".into(),
        ],
        Package::Portable => {
            let extracted = ps_path(&plan.work_dir.join("extracted"));
            let backup = ps_path(&plan.work_dir.join("backup"));
            let install = ps_path(&plan.install_dir);
            vec![
                format!(
                    "    Expand-Archive -LiteralPath {} -DestinationPath {extracted} -Force",
                    ps_path(&plan.file)
                ),
                format!(
                    "    if (Test-Path -LiteralPath {backup}) {{ Remove-Item -LiteralPath {backup} -Recurse -Force }}"
                ),
                format!("    New-Item -ItemType Directory -Path {backup} | Out-Null"),
                format!("    foreach ($item in Get-ChildItem -LiteralPath {extracted} -Force) {{"),
                format!("        $old = Join-Path {install} $item.Name"),
                format!(
                    "        if (Test-Path -LiteralPath $old) {{ Copy-Item -LiteralPath $old -Destination {backup} -Recurse -Force }}"
                ),
                "    }".into(),
                "    $attempt = 0".into(),
                "    while ($true) {".into(),
                "        try {".into(),
                format!(
                    "            Copy-Item -Path (Join-Path {extracted} '*') -Destination {install} -Recurse -Force"
                ),
                "            break".into(),
                "        } catch {".into(),
                "            $attempt++".into(),
                "            if ($attempt -ge 10) {".into(),
                "                $failure = $_".into(),
                format!(
                    "                foreach ($item in Get-ChildItem -LiteralPath {extracted} -Force) {{"
                ),
                format!("                    $target = Join-Path {install} $item.Name"),
                format!("                    $saved = Join-Path {backup} $item.Name"),
                "                    if ((Test-Path -LiteralPath $target) -and ($item.PSIsContainer -or -not (Test-Path -LiteralPath $saved))) {".into(),
                "                        Remove-Item -LiteralPath $target -Recurse -Force -ErrorAction Continue".into(),
                "                    }".into(),
                "                }".into(),
                format!(
                    "                Copy-Item -Path (Join-Path {backup} '*') -Destination {install} -Recurse -Force -ErrorAction Continue"
                ),
                "                throw $failure".into(),
                "            }".into(),
                "            Start-Sleep -Seconds 1".into(),
                "        }".into(),
                "    }".into(),
            ]
        }
    }
}

#[must_use]
pub fn script(plan: &Plan) -> String {
    let log = ps_path(&plan.log);
    let mut lines = vec![
        "$ErrorActionPreference = 'Stop'".to_string(),
        "$applied = $false".into(),
        "$closed = $false".into(),
        "try {".into(),
        format!(
            "    Wait-Process -Id {} -Timeout {WAIT_SECONDS} -ErrorAction SilentlyContinue",
            plan.pid
        ),
        format!(
            "    if (Get-Process -Id {} -ErrorAction SilentlyContinue) {{ throw 'Backtrack did not close' }}",
            plan.pid
        ),
        "    $closed = $true".into(),
    ];
    lines.extend(install_steps(plan));
    lines.extend([
        "    $applied = $true".to_string(),
        "} catch {".into(),
        format!("    'update failed' | Add-Content -LiteralPath {log}"),
        format!("    $_ | Out-String | Add-Content -LiteralPath {log}"),
        "}".into(),
        "if ($closed) {".into(),
        "    try {".into(),
    ]);
    let start = format!(
        "        Start-Process -FilePath {} -WorkingDirectory {}",
        ps_path(&plan.exe),
        ps_path(&plan.install_dir)
    );
    if plan.args.is_empty() {
        lines.push(start);
    } else {
        let args: Vec<String> = plan.args.iter().map(|arg| command_line_arg(arg)).collect();
        lines.push(format!(
            "{start} -ArgumentList {}",
            ps_text(&args.join(" "))
        ));
    }
    lines.extend([
        "    } catch {".to_string(),
        format!("        $_ | Out-String | Add-Content -LiteralPath {log}"),
        "    }".into(),
        "}".into(),
        "if ($applied) {".into(),
        format!(
            "    Remove-Item -LiteralPath {} -Recurse -Force -ErrorAction SilentlyContinue",
            ps_path(&plan.work_dir)
        ),
        "} else {".into(),
        "    exit 1".into(),
        "}".into(),
    ]);
    lines.join("\r\n") + "\r\n"
}
