//! A file's notes as writes on core (VEL-84), as the Mac app sends them (AssetDetailView's `addNote`, the note row's
//! resolve): CreateNote {file, text, version, timecode, x, y} for a note at a moment or a pin on an image, UpdateNote
//! {note, resolved} to resolve one or open it again. Each waits for core's answer (one round trip, as the Files view
//! asks), then the note as core has it is in the file's notes here, and its open count moves; the file is read again
//! behind it (a note that mentions someone makes a post).
//!
//! Held as the board is (VEL-44): with writes only in one thread, a note goes only on a file whose every post is in
//! that thread (asked of core by the client's guard). Refused, nothing changes here and the line says why.

use next_board::pb;
use pointman_client::For;
use serde_json::Value;

use crate::{LiveBoard, State, Want};

/// The thread every post a file is on is in, from what's read here; None when it's on none, or on more than one.
fn only_thread(st: &State, file: &str) -> Option<String> {
    let posts = &st.files.get(file)?.posts;
    let thread = |p: &pb::FilePost| {
        p.thread.as_option().map(|t| t.id.clone()).or_else(|| p.post.as_option().and_then(|p| p.thread.as_option().map(|t| t.id.clone())))
    };
    let first = thread(posts.first()?)?;
    posts.iter().all(|p| thread(p).as_deref() == Some(first.as_str())).then_some(first)
}

/// Notes in core's order: by their moment, those without one last, then as they were made.
fn in_order(notes: &mut [pb::Note]) {
    let at = |n: &pb::Note| n.timecode.as_option().map(|d| d.seconds as f64 + d.nanos as f64 / 1e9);
    notes.sort_by(|a, b| match (at(a), at(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

fn refused(board: &LiveBoard, what: &str, e: &pointman_client::Error) {
    let line = match e {
        pointman_client::Error::Withheld(w) => w.clone(),
        e => format!("Couldn't {what}: {}", crate::writes::words(&e.to_string())),
    };
    board.shared.state.lock().unwrap().refused.push(line);
    board.shared.changed();
}

pub(crate) fn add(board: &mut LiveBoard, req: pb::CreateNoteRequest) -> Option<pb::Note> {
    let file = req.file.as_option()?.id.clone();
    if req.text.trim().is_empty() {
        return None;
    }
    let thread = only_thread(&board.shared.state.lock().unwrap(), &file);
    if board.withheld("your note", thread.as_deref()).is_some() {
        return None;
    }
    let body = serde_json::to_value(&req).ok()?;
    let got = futures::executor::block_on(board.client.call_for::<Value, pb::CreateNoteResponse>("CreateNote", &body, For::File(file.clone())));
    let mut note = match got {
        Ok(r) => r.note.into_option()?,
        Err(e) => {
            refused(board, "add the note", &e);
            return None;
        }
    };
    {
        let mut st = board.shared.state.lock().unwrap();
        if let Some(a) = note.author.as_option_mut()
            && a.name.is_empty()
        {
            a.name = st.me.clone();
        }
        if let Some(read) = st.files.get_mut(&file) {
            read.notes.retain(|n| n.id != note.id);
            read.notes.push(note.clone());
            in_order(&mut read.notes);
            if let Some(f) = read.file.as_mut() {
                f.open_notes += 1;
            }
        }
    }
    board.shared.want(Want::File(file));
    board.shared.changed();
    Some(note)
}

pub(crate) fn resolve(board: &mut LiveBoard, note: &str, resolved: bool) -> Option<pb::Note> {
    let (file, thread) = {
        let st = board.shared.state.lock().unwrap();
        let file = st.files.iter().find(|(_, r)| r.notes.iter().any(|n| n.id == note)).map(|(f, _)| f.clone())?;
        let thread = only_thread(&st, &file);
        (file, thread)
    };
    if board.withheld("your note", thread.as_deref()).is_some() {
        return None;
    }
    let body = serde_json::json!({"note": {"id": note}, "resolved": resolved});
    let got = futures::executor::block_on(board.client.call_for::<Value, pb::UpdateNoteResponse>("UpdateNote", &body, For::File(file.clone())));
    let mut made = match got {
        Ok(r) => r.note.into_option()?,
        Err(e) => {
            refused(board, if resolved { "resolve the note" } else { "open the note again" }, &e);
            return None;
        }
    };
    {
        let mut st = board.shared.state.lock().unwrap();
        if let Some(read) = st.files.get_mut(&file)
            && let Some(n) = read.notes.iter_mut().find(|n| n.id == note)
        {
            let was = n.resolved;
            // core's answer may name its author by id alone: the name read before stays
            if made.author.as_option().is_some_and(|a| a.name.is_empty())
                && let Some(a) = n.author.as_option()
            {
                made.author = a.clone().into();
            }
            *n = made.clone();
            if let Some(f) = read.file.as_mut()
                && was != made.resolved
            {
                f.open_notes = if made.resolved { (f.open_notes - 1).max(0) } else { f.open_notes + 1 };
            }
        }
    }
    board.shared.changed();
    Some(made)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::{Board, pb};
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A stand-in core with file_7 (an image, posted in thr_43983) and file_8 (posted in thr_43983 and thr_28818), each
    /// with one open note.
    fn core() -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, req| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let ws = "/v1/workspaces/ws_1";
            let file = |id: &str| json!({"file": {"id": id, "name": "render.jpg", "kind": "FILE_KIND_IMAGE", "openNotes": 1,
                "latest": {"id": "ver_71"}, "versions": [{"id": "ver_71", "number": 1, "renditions": [{"role": "image", "sha256": "ab", "url": "/media/v1", "name": "render.jpg"}]}]}});
            let of = |q: &str| if q.contains("file_8") { "file_8" } else { "file_7" };
            match (method, route.strip_prefix(ws).unwrap_or(route)) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "name": "James", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/files/file_7") => (200, file("file_7")),
                ("GET", "/files/file_8") => (200, file("file_8")),
                ("GET", "/notes") => {
                    let f = of(query);
                    (200, json!({"notes": [{"id": format!("note_{}1", &f[5..]), "file": {"id": f}, "version": {"id": "ver_71"}, "text": "halo",
                        "x": 0.2, "y": 0.3, "author": {"id": "mem_5", "name": "velocity"}}]}))
                }
                ("GET", "/files/file_7/posts") => (200, json!({"filePosts": [{"post": {"id": "post_2"}, "thread": {"id": "thr_43983"}}]})),
                ("GET", "/files/file_8/posts") => (200, json!({"filePosts": [{"post": {"id": "post_2"}, "thread": {"id": "thr_43983"}},
                    {"post": {"id": "post_3"}, "thread": {"id": "thr_28818"}}]})),
                ("POST", "/notes") => (201, json!({"note": {"id": "note_99", "file": req["file"], "version": req["version"], "text": req["text"],
                    "x": req["x"], "y": req["y"], "author": {"id": "mem_1"}, "resolved": false}})),
                ("PATCH", r) if r.starts_with("/notes/") => {
                    let id = r.trim_start_matches("/notes/");
                    (200, json!({"note": {"id": id, "file": {"id": "file_7"}, "text": "halo", "x": 0.2, "y": 0.3,
                        "author": {"id": "mem_5"}, "resolved": req["resolved"]}}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn board(writes: Writes) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok").with_writes(writes);
        until("the first load", || b.loaded());
        for f in ["file_7", "file_8"] {
            b.file(f);
            until("the file", || b.file(f).is_some() && !b.notes(f).is_empty() && !b.file_posts(f).is_empty());
        }
        (b, seen)
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    fn pin(file: &str, text: &str) -> pb::CreateNoteRequest {
        serde_json::from_value(json!({"file": {"id": file}, "version": {"id": "ver_71"}, "text": text, "x": 0.25, "y": 0.75})).unwrap()
    }

    /// A pin dropped on an image: CreateNote with its spot and version, then it's among the file's notes, by you.
    #[test]
    fn a_pin_goes_as_createnote_and_shows_among_the_files_notes() {
        let (mut b, seen) = board(Writes::All);
        let n = b.add_note(pin("file_7", "Brighter here")).expect("core took it");
        assert_eq!((n.id.as_str(), n.x, n.y), ("note_99", Some(0.25), Some(0.75)));
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("POST", "/v1/workspaces/ws_1/notes"));
        assert_eq!(w[0].2["file"], json!({"id": "file_7"}));
        assert_eq!(w[0].2["version"], json!({"id": "ver_71"}));
        assert_eq!((w[0].2["x"].as_f64(), w[0].2["y"].as_f64(), w[0].2["text"].as_str()), (Some(0.25), Some(0.75), Some("Brighter here")));
        let notes = b.notes("file_7");
        assert_eq!(notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["note_71", "note_99"]);
        assert_eq!(notes[1].author.as_option().map(|a| a.name.as_str()), Some("james"), "yours, by your handle, as files.rs names authors");
        assert_eq!(b.file("file_7").unwrap().open_notes, 2);
    }

    /// Resolve, then open again: UpdateNote {note, resolved} each way, the note and the open count here moving with it.
    #[test]
    fn a_note_resolves_and_opens_again_as_updatenote() {
        let (mut b, seen) = board(Writes::All);
        let n = b.resolve_note("note_71", true).expect("resolved");
        assert!(n.resolved);
        assert!(b.notes("file_7")[0].resolved);
        assert_eq!(b.notes("file_7")[0].author.as_option().map(|a| a.name.as_str()), Some("velocity"), "its author's name stays");
        assert_eq!(b.file("file_7").unwrap().open_notes, 0);
        b.resolve_note("note_71", false).unwrap();
        assert!(!b.notes("file_7")[0].resolved);
        assert_eq!(b.file("file_7").unwrap().open_notes, 1);
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("PATCH", "/v1/workspaces/ws_1/notes/note_71"));
        assert_eq!((w[0].2["resolved"].as_bool(), w[1].2["resolved"].as_bool()), (Some(true), Some(false)));
        assert!(b.resolve_note("note_404", true).is_none(), "a note not read here");
    }

    /// Writes only in the scratch thread (VEL-44): a note on a file posted only there goes; on one posted elsewhere too,
    /// it's refused before anything's sent, saying so.
    #[test]
    fn a_scratch_only_board_notes_only_files_in_the_scratch_thread() {
        let (mut b, seen) = board(Writes::Thread("thr_43983".into()));
        assert!(b.add_note(pin("file_8", "here")).is_none());
        assert!(b.resolve_note("note_81", true).is_none());
        assert!(writes(&seen).is_empty(), "nothing left the machine: {:?}", writes(&seen));
        let said = b.take_refused();
        assert_eq!(said, ["Not sent: Next writes only in thr_43983 (your note)"; 2]);
        assert!(!b.notes("file_8")[0].resolved && b.notes("file_8").len() == 1, "nothing changed here");
        assert!(b.add_note(pin("file_7", "here")).is_some(), "its only post is in thr_43983");
        assert!(b.resolve_note("note_71", true).is_some());
        let w = writes(&seen);
        assert_eq!(w.len(), 2, "{w:?}");
    }
}
