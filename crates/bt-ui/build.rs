use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

const PAGE: (&str, &str) = ("index.html", "text/html; charset=utf-8");
const ENTRIES: [&str; 2] = ["app.ts", "app.css"];
const BUILT: [(&str, &str); 2] = [
    ("js", "text/javascript; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
];

fn files(dir: &Path, ext: &str, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("couldn't read {}: {error}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| panic!("couldn't read {}: {error}", dir.display()))
            .path();
        if path.is_dir() {
            files(&path, ext, found);
        } else if path.extension().is_some_and(|extension| extension == ext) {
            found.push(path);
        }
    }
}

fn hide(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn bundle(root: &Path, web: &Path, out: &Path) {
    let esbuild = root
        .join("node_modules")
        .join("esbuild")
        .join("bin")
        .join("esbuild");
    assert!(
        esbuild.exists(),
        "esbuild isn't installed. Run `npm ci` in {} first.",
        root.display()
    );
    match std::fs::remove_dir_all(out) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("couldn't clear {}: {error}", out.display()),
    }
    let mut command = Command::new("node");
    command
        .arg(&esbuild)
        .args(ENTRIES.map(|entry| web.join(entry)))
        .args([
            "--bundle",
            "--splitting",
            "--format=esm",
            "--target=esnext",
            "--minify",
            "--charset=utf8",
            "--log-level=warning",
        ])
        .arg(format!("--outbase={}", web.display()))
        .arg(format!("--outdir={}", out.display()));
    let status = hide(&mut command)
        .status()
        .unwrap_or_else(|error| panic!("couldn't run node, which building the UI needs: {error}"));
    assert!(status.success(), "esbuild failed ({status})");
}

fn relative(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or_else(|error| {
            panic!("{} isn't under {}: {error}", path.display(), base.display())
        })
        .to_string_lossy()
        .replace('\\', "/")
}

fn list(web: &Path, out: &Path) -> String {
    let mut rows = String::new();
    let (page, page_kind) = PAGE;
    let page_path = web.join(page);
    asset(&mut rows, page, page_kind, &page_path);
    for (ext, kind) in BUILT {
        let mut built = Vec::new();
        files(out, ext, &mut built);
        built.sort();
        for path in &built {
            let name = relative(path, out);
            asset(&mut rows, &name, kind, path);
        }
    }
    format!("const ASSETS: &[(&str, &str, &str, &str)] = &[\n{rows}];\n")
}

fn asset(rows: &mut String, name: &str, kind: &str, path: &Path) {
    let content = std::fs::read(path)
        .unwrap_or_else(|error| panic!("couldn't read {}: {error}", path.display()));
    let mut hash = DefaultHasher::new();
    content.hash(&mut hash);
    let etag = format!("\"{:016x}\"", hash.finish());
    let _ = writeln!(
        rows,
        "    ({name:?}, {kind:?}, include_str!({:?}), {etag:?}),",
        path.display().to_string()
    );
}

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let root = manifest.join("..").join("..");
    let web = manifest.join("web");
    let out = out_dir.join("web");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=web");
    println!("cargo::rerun-if-changed=../../package-lock.json");
    println!("cargo::rerun-if-changed=../../tsconfig.json");
    bundle(&root, &web, &out);
    let assets = out_dir.join("assets.rs");
    std::fs::write(&assets, list(&web, &out))
        .unwrap_or_else(|error| panic!("couldn't write {}: {error}", assets.display()));
}
