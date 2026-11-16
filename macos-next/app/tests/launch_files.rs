//! The app's launch names your files (`pointman_next::name_your_files`, first thing in main.rs; VEL-150). In a process of
//! its own, with HOME a scratch folder standing in for yours: a draft typed before a quit is there after it, read back
//! from `drafts.json` by the next launch's box, and every file lands in that home, where the app keeps yours.

use gpui::TestAppContext;

#[gpui::test]
fn a_draft_typed_before_a_quit_is_there_after_it(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("next-launch-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the one test in this process, before anything reads the environment
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("POINTMAN_NEXT_SETTINGS");
    }
    pointman_next::name_your_files();
    let folder = home.join("Library/Application Support/Pointman Next");
    assert_eq!(next_theme::settings::path(), folder.join("settings.toml"));
    assert_eq!((next_live::places::folder(), next_live::places::caches()), (folder.clone(), home.join("Library/Caches/Pointman Next")));
    assert_eq!(next_reply::drafts::Drafts::default_path(), folder.join("drafts.json"));

    let board = next_board::fixture();
    let thread = {
        let b = board.borrow();
        let channel = b.channels().first().map(|c| c.id.clone()).expect("the fixture has a channel");
        b.threads(&channel).first().map(|t| t.id.clone()).expect("and a thread")
    };
    cx.update(|cx| next_theme::install(cx, "night"));
    // typed into the thread's box, as a key typed there does (the box keeps its draft on each change)
    let reply = cx.update(|cx| {
        let reply = next_reply::view(board.clone(), cx);
        reply.update(cx, |r, cx| r.open(next_reply::Target::thread(&thread), cx));
        let input = reply.read(cx).input().clone();
        input.update(cx, |t, cx| t.replace_range(0..0, "kept across a quit", cx));
        reply
    });
    cx.run_until_parked();
    let on_disk = std::fs::read_to_string(folder.join("drafts.json")).expect("drafts.json in the app's folder");
    assert!(on_disk.contains("kept across a quit"), "{on_disk}");
    // the quit: the box goes
    drop(reply);
    cx.run_until_parked();

    // the next launch: a box made now reads the file afresh
    let again = cx.update(|cx| {
        let reply = next_reply::view(board.clone(), cx);
        reply.update(cx, |r, cx| r.open(next_reply::Target::thread(&thread), cx));
        reply.read(cx).text(cx)
    });
    assert_eq!(again, "kept across a quit");
    let _ = std::fs::remove_dir_all(&home);
}
