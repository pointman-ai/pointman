//! The folder each machine's shell last opened in, for Open a terminal's "Shell on …" rows (Terminals.swift's
//! `OpenTerminalRow.savedFolder`, kept in the Mac app's defaults as `terminalFolders`): `{"<machine>": "<folder>"}` in
//! `~/Library/Application Support/Pointman Next/terminal-folders.json`, "" (or none) for home. Tests keep theirs in
//! memory.

use std::collections::BTreeMap;
use std::path::PathBuf;

#[cfg(not(test))]
fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Pointman Next/terminal-folders.json"))
}

#[cfg(test)]
fn path() -> Option<PathBuf> {
    None
}

#[cfg(test)]
thread_local! {
    static KEPT: std::cell::RefCell<BTreeMap<String, String>> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn all() -> BTreeMap<String, String> {
    #[cfg(test)]
    {
        KEPT.with(|k| k.borrow().clone())
    }
    #[cfg(not(test))]
    {
        path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
}

/// The folder `machine`'s shell last opened in; "" for home.
pub fn saved(machine: &str) -> String {
    all().get(machine).cloned().unwrap_or_default()
}

/// Keeps the folder a machine's shell opened in, as the Mac app's typed folder does.
pub fn save(folder: &str, machine: &str) {
    let mut kept = all();
    kept.insert(machine.to_string(), folder.to_string());
    #[cfg(test)]
    KEPT.with(|k| *k.borrow_mut() = kept.clone());
    if let Some(p) = path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec(&kept) {
            let _ = std::fs::write(p, bytes);
        }
    }
}
