use std::path::PathBuf;

fn main() {
    themes();
}

/// themes/*.toml, built in: one `(file stem, text)` each (the file is the theme's id; themes/schema.toml isn't one)
fn themes() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../../themes");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("themes/")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml") && p.file_stem().is_some_and(|s| s != "schema"))
        .collect();
    files.sort();
    let mut out = String::from("pub const THEMES: &[(&str, &str)] = &[\n");
    for f in files {
        let stem = f.file_stem().unwrap().to_string_lossy().to_string();
        out.push_str(&format!("    ({:?}, include_str!({:?})),\n", stem, f.display().to_string()));
    }
    out.push_str("];\n");
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("themes.rs"), out).unwrap();
}

