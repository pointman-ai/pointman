//! The doors each .proto service gets: derived in the pointman-client crate (doors.rs), which the Mac app's client
//! shares; tests/cli_typed.rs holds them equal to core's.

pub use pointman_client::doors::*;

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use buffa_descriptor::DescriptorPool;
    use serde_json::Value;

    use super::*;

    /// Core's doors: its own derivation (src/messageboard/typed/doors.py) over the same descriptors, as
    /// proto/tools/surfaces.py prints them, run through uv in core's environment.
    pub(crate) fn surfaces() -> Value {
        surfaces_of(None)
    }

    /// The same over another descriptor set (a fixture's), from its file.
    fn surfaces_of(set: Option<&std::path::Path>) -> Value {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut args = vec!["run", "--frozen", "python", "proto/tools/surfaces.py"];
        let set = set.map(|p| p.to_string_lossy().to_string());
        args.extend(set.as_deref());
        let out = std::process::Command::new("uv")
            .args(&args)
            .current_dir(&repo)
            .output()
            .expect("this test runs core's derivation (proto/tools/surfaces.py) through uv, which isn't here");
        assert!(out.status.success(), "surfaces.py: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).expect("surfaces.py prints JSON")
    }

    /// Every service's doors, as core derives them: routes, tools, commands, inputs, help; and the node's own tools.
    #[test]
    fn the_same_doors_as_cores() {
        let all = surfaces();
        let ours = serde_json::to_value(doors(crate::types::pool())).unwrap();
        let theirs = all["services"].clone();
        let names = |v: &Value| -> Vec<String> {
            v.as_array().unwrap().iter().map(|s| s["service"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names(&ours), names(&theirs));
        for (o, t) in ours.as_array().unwrap().iter().zip(theirs.as_array().unwrap()) {
            for (om, tm) in o["methods"].as_array().unwrap().iter().zip(t["methods"].as_array().unwrap()) {
                assert_eq!(om, tm, "{}.{}", o["service"], om["method"]);
            }
            assert_eq!(o, t);
        }
        // and the node's own tools (TYPES-14)
        let ours = serde_json::to_value(node_tools(crate::types::pool())).unwrap();
        assert_eq!(ours, all["node_tools"]);
        assert!(!ours.as_array().unwrap().is_empty(), "NodeToolService has a tool for agents: look");
    }

    /// A method on the caller's own machine (`from_machine`, TYPES-14) says so on both sides, and has no command. The
    /// secrets a machine seals, saves or reads have it, and a fixture marks one more: PostService.CreatePost.
    #[test]
    fn a_method_on_the_callers_machine_says_so_and_has_no_command() {
        use buffa::{ExtensionSet, Message};
        use buffa_descriptor::generated::descriptor::FileDescriptorSet;
        let mut fds = FileDescriptorSet::decode_from_slice(crate::types::DESCRIPTORS).unwrap();
        let m = fds
            .file
            .iter_mut()
            .flat_map(|f| f.service.iter_mut())
            .filter(|s| s.name.as_deref() == Some("PostService"))
            .flat_map(|s| s.method.iter_mut())
            .find(|m| m.name.as_deref() == Some("CreatePost"))
            .unwrap();
        m.options.get_or_insert_default().set_extension(&crate::types::pointman::v1::__buffa::ext::FROM_MACHINE, true);
        let bytes = fds.encode_to_vec();
        let pool = Arc::new(DescriptorPool::decode(&bytes).unwrap());
        let ours = doors(&pool);
        let marked: Vec<&Door> = ours.iter().flat_map(|s| &s.methods).filter(|d| d.from_machine).collect();
        let secrets = ["ShareSecret", "StoreSecret", "SaveSecret", "UseSecret"];
        assert_eq!(marked.iter().map(|d| d.method.as_str()).collect::<Vec<_>>(), [&["CreatePost"][..], &secrets].concat());
        assert!(marked.iter().all(|d| !crate::cli::typed::commanded(d)), "MCP tools only");
        let real = crate::cli::typed::services().iter().flat_map(|s| &s.methods).filter(|d| d.from_machine);
        assert_eq!(real.map(|d| d.method.as_str()).collect::<Vec<_>>(), secrets);
        // core's derivation over the same fixture says the same
        let file = std::env::temp_dir().join(format!("pointman-doors-from-machine-{}.pb", std::process::id()));
        std::fs::write(&file, &bytes).unwrap();
        let theirs = surfaces_of(Some(&file));
        std::fs::remove_file(&file).ok();
        let theirs: Vec<Value> = theirs["services"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["methods"].as_array().unwrap().clone())
            .filter(|m| m["from_machine"] == true)
            .collect();
        assert_eq!(theirs, marked.iter().map(|d| serde_json::to_value(d).unwrap()).collect::<Vec<_>>());
    }
}
