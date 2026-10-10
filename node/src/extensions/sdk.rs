//! The Python extensions' SDK (`pointman_extension`, `pointman_mcp_remote`, their `_testing` stand-ins and
//! the `mb_*` names), built into this binary from src/messageboard/extensions/sdk (build.rs; MB-379,
//! patchbay in thread 5827 [6687]): the node writes it out for its Python extensions to import, so they
//! get the SDK of the node they run on, with no Python package installed beside it.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/extension_sdk.rs"));

/// What the built-in SDK's folder is called: the start of its content's SHA-256, so a build with another
/// SDK writes another folder.
pub fn name() -> String {
    let mut h = Sha256::new();
    for (file, text) in SDK {
        h.update(file.as_bytes());
        h.update([0]);
        h.update(text.as_bytes());
        h.update([0]);
    }
    format!("{:x}", h.finalize())[..16].to_string()
}

/// The built-in SDK in `<state_dir>/sdk/<name>`, whole: written into a folder of its own and renamed into
/// place, so an extension never imports half of it, and written again if a file there isn't the built-in
/// one. Other builds' folders (and half-written ones) go. Its path.
pub fn write(state_dir: &Path) -> std::io::Result<PathBuf> {
    let root = state_dir.join("sdk");
    let name = name();
    let dest = root.join(&name);
    let whole = SDK.iter().all(|(file, text)| std::fs::read_to_string(dest.join(file)).is_ok_and(|t| t == *text));
    if !whole {
        std::fs::create_dir_all(&root)?;
        let tmp = root.join(format!(".{name}.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir(&tmp)?;
        for (file, text) in SDK {
            std::fs::write(tmp.join(file), text)?;
        }
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmp, &dest)?;
    }
    for e in std::fs::read_dir(&root)?.flatten() {
        if e.file_name().to_str() != Some(name.as_str()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sdk_is_written_whole_once_and_kept_whole() {
        let state = std::env::temp_dir().join(format!("mbn-sdk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        // every module an extension imports, the old names too (resolve 0.2.0 imports mb_extension)
        let files: Vec<&str> = SDK.iter().map(|(f, _)| *f).collect();
        for want in
            ["pointman_extension.py", "pointman_mcp_remote.py", "pointman_extension_testing.py", "mb_extension.py"]
        {
            assert!(files.contains(&want), "{files:?}");
        }
        // an older build's folder and a write that died half way
        std::fs::create_dir_all(state.join("sdk/0123456789abcdef")).unwrap();
        std::fs::create_dir_all(state.join(format!("sdk/.{}.1", name()))).unwrap();

        let dir = write(&state).unwrap();
        assert_eq!(dir, state.join("sdk").join(name()));
        for (file, text) in SDK {
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), *text);
        }
        let left: Vec<String> = std::fs::read_dir(state.join("sdk"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into())
            .collect();
        assert_eq!(left, [name()], "only this build's");

        // a file changed by hand is put back; one that's there and whole is left as it is
        std::fs::write(dir.join("pointman_extension.py"), "broken").unwrap();
        assert_eq!(write(&state).unwrap(), dir);
        assert_eq!(
            std::fs::read_to_string(dir.join("pointman_extension.py")).unwrap(),
            SDK.iter().find(|(f, _)| *f == "pointman_extension.py").unwrap().1
        );
        let before = std::fs::metadata(dir.join("mb_extension.py")).unwrap().modified().unwrap();
        write(&state).unwrap();
        assert_eq!(std::fs::metadata(dir.join("mb_extension.py")).unwrap().modified().unwrap(), before);
        std::fs::remove_dir_all(&state).unwrap();
    }
}
