use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=ramview.rc");
    println!("cargo:rerun-if-changed=../../assets/ramview.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    // Single source of truth for the executable's VERSIONINFO: Cargo.toml.
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let numeric: Vec<u16> = version
        .split('.')
        .map(|part| part.parse::<u16>().unwrap_or(0))
        .chain(std::iter::repeat(0))
        .take(4)
        .collect();
    let (a, b, c, d) = (numeric[0], numeric[1], numeric[2], numeric[3]);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let version_rc = out_dir.join("ramview_version.rc");
    let contents = format!(
        r#"1 VERSIONINFO
FILEVERSION {a},{b},{c},{d}
PRODUCTVERSION {a},{b},{c},{d}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "s13mjl"
      VALUE "FileDescription", "RAMView - Real-Time Treemap RAM Visualizer"
      VALUE "FileVersion", "{version}"
      VALUE "LegalCopyright", "MIT License"
      VALUE "OriginalFilename", "RAMView.exe"
      VALUE "ProductName", "RAMView"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    fs::write(&version_rc, contents).expect("write generated version resource");

    #[cfg(windows)]
    {
        embed_resource::compile("ramview.rc", embed_resource::NONE);
        embed_resource::compile(&version_rc, embed_resource::NONE);
    }
}
