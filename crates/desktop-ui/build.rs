//! Embeds the Material Symbols and gives the Windows executable its icon and
//! version information.

use std::path::PathBuf;

/// Writes two lookups: from the names of GPUI Kit, and from the names of the
/// Material Symbols that the Material kit asks for.
fn icons() {
    println!("cargo:rerun-if-changed=assets/icons");
    let folder = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icons");
    let map = std::fs::read_to_string(folder.join("map.txt")).unwrap();
    let mut code = String::from("fn material(name: &str) -> Option<&'static [u8]> {\n    Some(match name {\n");
    for line in map.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let (name, symbol) = line.split_once(' ').unwrap();
        let file = folder.join(format!("{}.svg", symbol.replace(":fill", "-fill")));
        assert!(file.is_file(), "{} is missing: run scripts/fetch-icons.ps1", file.display());
        code += &format!("        {name:?} => include_bytes!({:?}),\n", file.display().to_string());
    }
    code += "        _ => return None,\n    })\n}\n\nfn symbol(name: &str, filled: bool) -> Option<&'static [u8]> {\n    Some(match (name, filled) {\n";
    let mut files: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    for file in files.iter().filter(|file| file.extension().is_some_and(|kind| kind == "svg")) {
        let stem = file.file_stem().unwrap().to_str().unwrap();
        let (name, filled) = stem.strip_suffix("-fill").map_or((stem, false), |name| (name, true));
        code += &format!("        ({name:?}, {filled}) => include_bytes!({:?}),\n", file.display().to_string());
    }
    code += "        _ => return None,\n    })\n}\n";
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icons.rs"), code).unwrap();
}

fn main() {
    icons();
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut numbers: Vec<_> = version.split(['.', '-', '+']).take(3).map(|part| part.parse::<u16>().unwrap_or(0)).collect();
    numbers.resize(4, 0);
    let numbers = numbers.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    let icon = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icon.ico");
    // The window takes the icon with the identifier 1.
    let resource = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "ProductName", "GPhotosUnlimitedDesktop"
      VALUE "FileDescription", "GPhotosUnlimitedDesktop"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "Apache-2.0"
      VALUE "OriginalFilename", "GPhotosUnlimitedDesktop.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "/")
    );
    let file = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("GPhotosUnlimitedDesktop.rc");
    std::fs::write(&file, resource).unwrap();
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().unwrap();
}
