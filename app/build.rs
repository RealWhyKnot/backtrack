use std::path::Path;

use bt_art as art;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Backtrack" version="ASSEMBLY_VERSION"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn rc_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn stamped_version() -> String {
    std::env::var("DEP_BACKTRACK_VERSION_VERSION")
        .unwrap_or_else(|_| format!("{}-dev", env!("CARGO_PKG_VERSION")))
}

fn version_numbers(version: &str) -> [u16; 4] {
    let numeric = version.split(['-', '+']).next().unwrap_or_default();
    let mut parts = [0u16; 4];
    for (slot, part) in parts.iter_mut().zip(numeric.split('.')) {
        *slot = part
            .parse::<u32>()
            .map_or(0, |value| u16::try_from(value).unwrap_or(u16::MAX));
    }
    parts
}

fn joined(parts: [u16; 4], separator: &str) -> String {
    parts
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../crates/bt-art/src/lib.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(
        std::env::var("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"),
    );
    println!("cargo:rerun-if-env-changed=DEP_BACKTRACK_VERSION_VERSION");
    let version = stamped_version();
    let parts = version_numbers(&version);
    let numbers = joined(parts, ",");
    let manifest = out.join("backtrack.manifest");
    let icon = out.join("backtrack.ico");
    let assembly_version = if version == "0.0.0-dev" {
        "1.0.0.0".to_string()
    } else {
        joined(parts, ".")
    };
    let stamped = MANIFEST.replace("ASSEMBLY_VERSION", &assembly_version);
    std::fs::write(&manifest, stamped).expect("the manifest goes into the writable OUT_DIR");
    let ico = art::ico(art::Mark::App, &art::ICO_SIZES);
    std::fs::write(&icon, &ico).expect("the icon goes into the writable OUT_DIR");
    if let Some(profile) = out.ancestors().nth(3) {
        std::fs::write(profile.join("backtrack.ico"), &ico).expect("write icon beside the exe");
    }
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Backtrack"
      VALUE "ProductName", "Backtrack"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "backtrack.exe"
      VALUE "InternalName", "backtrack"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = rc_path(&icon),
        manifest = rc_path(&manifest),
    );
    let rc_file = out.join("backtrack.rc");
    std::fs::write(&rc_file, rc).expect("the rc file goes into the writable OUT_DIR");
    embed_resource::compile_for(&rc_file, ["backtrack"], embed_resource::NONE)
        .manifest_required()
        .expect("the Windows SDK resource compiler is installed");
}
