//! Builds in every built-in theme (the repo's themes/<id>.toml; docs/dev/themes.md, MB-382) for
//! `pointman themes` and the node's checks: `BUILTIN`, (id, file) by id, in themes.rs. And the Python
//! extensions' SDK (src/messageboard/extensions/sdk/*.py; MB-379): `SDK`, (file name, text) by name, which
//! the node writes out for them (extensions/sdk.rs).

use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../themes");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(str::to_string))
                .filter(|id| id != "schema")
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    let mut out =
        String::from("/// Every built-in theme: (id, its file), by id.\npub const BUILTIN: &[(&str, &str)] = &[\n");
    for id in &ids {
        let file = dir.join(format!("{id}.toml")).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", file.display());
        out.push_str(&format!("    ({id:?}, include_str!({:?})),\n", file.display().to_string()));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("builtin_themes.rs");
    std::fs::write(dest, out).unwrap();
    sdk();
}

fn sdk() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../src/messageboard/extensions/sdk");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("the extensions' SDK (src/messageboard/extensions/sdk) is built in")
        .flatten()
        .filter_map(|e| e.file_name().to_str().filter(|n| n.ends_with(".py")).map(str::to_string))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no SDK modules in {}", dir.display());
    let mut out = String::from(
        "/// The Python extensions' SDK: (file name, its text), by name.\npub const SDK: &[(&str, &str)] = &[\n",
    );
    for name in &names {
        let file = dir.join(name).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", file.display());
        out.push_str(&format!("    ({name:?}, include_str!({:?})),\n", file.display().to_string()));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("extension_sdk.rs");
    std::fs::write(dest, out).unwrap();
}
