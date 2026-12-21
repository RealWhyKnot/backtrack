use std::path::{Path, PathBuf};

fn valid(stamp: &str) -> bool {
    let (numbers, suffix) = match stamp.split_once('-') {
        Some((numbers, suffix)) => (numbers, Some(suffix)),
        None => (stamp, None),
    };
    let parts: Vec<&str> = numbers.split('.').collect();
    suffix.is_none_or(|label| {
        label == "beta"
            || label == "dev"
            || (label.len() == 4 && label.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }) && parts.len() == 4
        && parts[0].len() == 4
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 9 && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn version_path() -> Option<PathBuf> {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?);
    Some(manifest.join("../../version.txt"))
}

fn from_file(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let stamp = text.trim();
    if stamp.is_empty() {
        return None;
    }
    if valid(stamp) {
        return Some(stamp.to_string());
    }
    println!(
        "cargo::warning=version.txt holds {stamp:?}, which isn't a build version, so this build is 0.0.0-dev"
    );
    None
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=BACKTRACK_VERSION");
    let stamp = std::env::var("BACKTRACK_VERSION").unwrap_or_default();
    let stamp = stamp.trim();
    let version = if stamp.is_empty() {
        version_path()
            .and_then(|version_path| {
                println!("cargo::rerun-if-changed=../../version.txt");
                from_file(&version_path)
            })
            .unwrap_or_else(|| "0.0.0-dev".to_string())
    } else if valid(stamp) {
        stamp.to_string()
    } else {
        panic!(
            "BACKTRACK_VERSION must look like 2026.10.18.1, 2026.10.18.1-beta, 2026.10.18.1-dev or 2026.10.18.1-A1B2, not {stamp}"
        );
    };
    println!("cargo::rustc-env=BACKTRACK_BUILD_VERSION={version}");
    println!("cargo::metadata=version={version}");
}
