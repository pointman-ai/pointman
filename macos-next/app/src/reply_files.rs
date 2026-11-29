//! `POINTMAN_NEXT_OPEN=reply-files` (VEL-84): the Inbox's first thread with four files on its reply, one in each
//! state a chip shows while it goes up (the fixture stages them by their names: next_board::uploads), for a still of
//! the chips taken without dropping anything: 42% of the way, getting ready, didn't go up, and up.

use std::path::PathBuf;

const RENDER: &[u8] = include_bytes!("../../crates/next-board/fixtures/img/file_2610.png");
const SHOT: &[u8] = include_bytes!("../../crates/next-board/fixtures/img/file_3711.png");

/// The four files, written to a folder of their own under the temporary folder: their paths, in the chips' order.
pub fn staged() -> std::io::Result<Vec<PathBuf>> {
    let dir = std::env::temp_dir().join(format!("pointman-next-reply-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let files: [(&str, &[u8]); 4] = [
        ("render-uploading-42.png", RENDER),
        ("clip-preparing.mov", &[0u8; 2048]),
        ("notes-failed.pdf", &[0u8; 1500]),
        ("shot.png", SHOT),
    ];
    let mut out = vec![];
    for (name, bytes) in files {
        let p = dir.join(name);
        std::fs::write(&p, bytes)?;
        out.push(p);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_staged_files_are_one_in_each_state() {
        let paths = super::staged().unwrap();
        let states: Vec<_> = paths.iter().map(|p| next_board::uploads::staged_state(&p.file_name().unwrap().to_string_lossy(), 1)).collect();
        assert!(matches!(states[0], next_board::UploadState::Going { sent: 42, of: 100 }));
        assert_eq!(states[1], next_board::UploadState::Preparing);
        assert!(matches!(states[2], next_board::UploadState::Failed(_)));
        assert!(matches!(states[3], next_board::UploadState::Done { .. }));
        assert!(std::fs::metadata(&paths[0]).unwrap().len() > 1000, "a real picture, for its tile");
    }

    /// As main.rs opens it: a thread, and the four chips on its reply, each going up as staged.
    #[gpui::test]
    fn reply_files_opens_a_thread_with_a_chip_in_each_state(cx: &mut gpui::TestAppContext) {
        use crate::root::Root;
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        let action = crate::opens_at_launch(Some("reply-files")).expect("a value it knows");
        root.update_in(cx, |r, window, cx| assert!(crate::open_at_launch(r, action, window, cx)));
        assert!(root.read_with(cx, |r, _| r.current_thread()).is_some(), "a thread's open");
        let reply = root.read_with(cx, |r, _| r.reply.clone());
        let names: Vec<String> = reply.read_with(cx, |r, _| r.files().iter().map(|p| p.file.name.clone()).collect());
        assert_eq!(names, ["render-uploading-42.png", "clip-preparing.mov", "notes-failed.pdf", "shot.png"]);
        assert!(reply.read_with(cx, |r, _| r.files().iter().all(|p| p.ticket.is_some())), "each going up");
    }
}
