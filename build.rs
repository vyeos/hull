// Puts Hull's icon (assets/hull.ico) and its version into hull.exe, so Explorer, the dock and Alt+Tab show them.
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=assets/hull.ico");
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    let (version, about) = (var("CARGO_PKG_VERSION"), var("CARGO_PKG_DESCRIPTION"));
    let numbers = format!("{},0", version.split(['-', '+']).next().unwrap_or("0.0.0").replace('.', ","));
    let icon = Path::new(&var("CARGO_MANIFEST_DIR")).join("assets/hull.ico").display().to_string().replace('\\', "/");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Hull"
      VALUE "ProductName", "Hull"
      VALUE "Comments", "{about}"
      VALUE "CompanyName", "vyeos"
      VALUE "LegalCopyright", "MIT License"
      VALUE "FileVersion", "{version}"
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
    let file = Path::new(&var("OUT_DIR")).join("hull.rc");
    std::fs::write(&file, rc).expect("the resource file");
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().unwrap();
}
