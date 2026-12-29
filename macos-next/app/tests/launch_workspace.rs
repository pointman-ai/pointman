//! A second workspace's launch (MB-1226), in a process of its own with HOME a scratch folder: its drafts, layouts, panels,
//! offline copies and caches are in its own folders, and the first's stay as they were.

use pointman_next::kept::Store;

#[test]
fn a_second_workspace_keeps_its_own_drafts_panels_and_folders() {
    let home = std::env::temp_dir().join(format!("next-launch-workspace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let folder = home.join("Library/Application Support/Pointman Next");
    std::fs::create_dir_all(&folder).unwrap();
    let one = "[board]\nurl = \"https://delta.pointman.network\"\n";
    let lan = "https://192.168.1.20:8443";
    let two = next_live::workspaces::opened(&next_live::workspaces::added(one, lan).unwrap(), lan).unwrap();
    std::fs::write(folder.join("settings.toml"), &two).unwrap();
    std::fs::write(folder.join("drafts.json"), "the first's").unwrap();
    // SAFETY: the one test in this process, before anything reads the environment
    unsafe {
        std::env::set_var("HOME", &home);
        for v in ["POINTMAN_NEXT_SETTINGS", "POINTMAN_NEXT_PANELS", "POINTMAN_NEXT_LAYOUTS"] {
            std::env::remove_var(v);
        }
    }
    pointman_next::name_your_files();

    let own = folder.join("boards/192.168.1.20");
    assert_eq!(next_theme::settings::path(), folder.join("settings.toml"), "one settings file");
    assert_eq!(next_reply::drafts::Drafts::default_path(), own.join("drafts.json"));
    assert_eq!(pointman_next::layout::path(), own.join("layouts.json"));
    assert_eq!(next_live::places::folder(), own);
    assert_eq!(next_live::places::caches(), home.join("Library/Caches/Pointman Next/boards/192.168.1.20"));
    assert_eq!(Store::for_launch(), Store::File(own.join("panels.json")), "never the first's UserDefaults");
    Store::for_launch().write(b"{}");
    assert!(own.join("panels.json").exists(), "its folder is there to write in");
    assert_eq!(std::fs::read_to_string(folder.join("drafts.json")).unwrap(), "the first's");
    let _ = std::fs::remove_dir_all(&home);
}
