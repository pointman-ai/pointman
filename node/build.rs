//! Builds in every built-in theme (the repo's themes/<id>.toml; docs/dev/themes.md, MB-382) for
//! `pointman themes` and the node's checks: `BUILTIN`, (id, file) by id, in themes.rs. And the Python
//! extensions' SDK (src/messageboard/extensions/sdk/*.py; MB-379): `SDK`, (file name, text) by name, which
//! the node writes out for them (extensions/sdk.rs). And the calls' engine (node/engine; VOICE-16): `ENGINE`, which
//! the node writes out and runs (extensions/engine.rs).
//! And core's API as Rust types (TYPES-4, docs/dev/types.md): buffa's code for proto/pointman/v1, which types.rs
//! includes, and the descriptors cli/typed.rs builds commands from.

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
    engine();
    types();
}

/// The calls' engine (node/engine, VOICE-16; voicelab's): its uv project and package, which the node writes out and
/// runs for the calls it hosts (extensions/engine.rs), so it's installed and updated with the node. Its tests stay.
fn engine() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("engine");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = ["pyproject.toml", "uv.lock"].map(String::from).to_vec();
    let package = dir.join("pointman_voice_engine");
    println!("cargo:rerun-if-changed={}", package.display());
    let mut modules: Vec<String> = std::fs::read_dir(&package)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str().filter(|n| n.ends_with(".py")).map(str::to_string))
                .map(|n| format!("pointman_voice_engine/{n}"))
                .collect()
        })
        .unwrap_or_default();
    modules.sort();
    names.extend(modules);
    let mut out = String::from(
        "/// The calls' engine: (path in its folder, its text), its project files first. Empty in a build without it.\n\
         pub const ENGINE: &[(&str, &str)] = &[\n",
    );
    for name in names.iter().filter(|n| dir.join(n).is_file()) {
        let file = dir.join(name).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", file.display());
        out.push_str(&format!("    ({name:?}, include_str!({:?})),\n", file.display().to_string()));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("call_engine.rs");
    std::fs::write(dest, out).unwrap();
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

/// buffa's code for proto/pointman/v1 (and google.type's Date, which they hold), from the compiled descriptors core
/// keeps beside its own generated types (src/pointman/descriptors.pb, which proto/tools/gen.sh makes and core's tests
/// keep current), so no build needs protoc: `types.rs`, the module tree, with standard JSON and reflection. And
/// `descriptors.pb`, the same set keeping only our own files' comments (the commands' help, cli/typed.rs).
fn types() {
    use buffa::Message;
    use buffa_descriptor::generated::descriptor::FileDescriptorSet;

    let set = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../src/pointman/descriptors.pb");
    println!("cargo:rerun-if-changed={}", set.display());
    let bytes = std::fs::read(&set).expect("the API's descriptors (src/pointman/descriptors.pb) are built in");
    let mut fds =
        FileDescriptorSet::decode_from_slice(&bytes).expect("src/pointman/descriptors.pb is a FileDescriptorSet");
    let ours = |f: &buffa_descriptor::generated::descriptor::FileDescriptorProto| {
        f.name.as_deref().is_some_and(|n| n.starts_with("pointman/"))
    };
    let mut files: Vec<String> = fds.file.iter().filter(|f| ours(f)).filter_map(|f| f.name.clone()).collect();
    assert!(!files.is_empty(), "no pointman/ files in {}", set.display());
    files.push("google/type/date.proto".into());
    for f in fds.file.iter_mut().filter(|f| !ours(f)) {
        f.source_code_info = Default::default();
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("descriptors.pb"), fds.encode_to_vec()).unwrap();
    buffa_build::Config::new()
        .descriptor_set(&set)
        .files(&files)
        .generate_views(false)
        .generate_json(true)
        .generate_reflection(true)
        .include_file("types.rs")
        .compile()
        .expect("buffa's code for proto/pointman/v1");
}
