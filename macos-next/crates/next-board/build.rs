use std::path::PathBuf;

fn main() {
    types();
}

fn types() {
    use buffa::Message;
    use buffa_descriptor::generated::descriptor::FileDescriptorSet;

    let set = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../../src/pointman/descriptors.pb");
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
                .include_file("types.rs")
        .compile()
        .expect("buffa's code for proto/pointman/v1");
}
