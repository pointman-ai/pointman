//! Your sidebar's writes against a real test core (MB-821): groups, moving a channel in and between them, Browse, join
//! and leave. Each write goes through the live board; whether core kept it is read on another board, opened fresh.
//!
//!     cargo run -p next-live --example sidebar_check -- --board http://127.0.0.1:8899
//!
//! `--board` must pass `next_live::test_board::allowed` (never James's real board); its token comes from
//! `POINTMAN_TEST_TOKEN` and must be a person's (groups are people's own). It makes two channels and two groups, and
//! at the end deletes the groups and archives the channels. Every row runs; it exits 1 if any failed.

use std::time::{Duration, Instant};

use next_board::Board;
use next_board::sidebar_groups::{group_of, ids};
use next_live::LiveBoard;

fn until(mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct Run {
    url: String,
    token: String,
    /// the group kept through the run: a fresh board that lists it has its groups
    keep: String,
    failed: u32,
}

impl Run {
    /// Whether core has it: a board opened now, once its channels and groups are in, until `ok` (a write may still be on
    /// its way: opened again for up to 20 s).
    fn core(&self, ok: impl Fn(&LiveBoard) -> bool) -> bool {
        until(|| {
            let b = LiveBoard::open(&self.url, &self.token);
            until(|| b.loaded() && b.groups().iter().any(|g| g.id == self.keep)) && ok(&b)
        })
    }

    fn row(&mut self, b: &mut LiveBoard, what: &str, ok: bool) {
        let refused = b.take_refused();
        let ok = ok && refused.is_empty();
        self.failed += u32::from(!ok);
        println!("{} {what}{}", if ok { "✓" } else { "✗" }, if refused.is_empty() { String::new() } else { format!(" ({})", refused.join("; ")) });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(url) = args.iter().position(|a| a == "--board").and_then(|i| args.get(i + 1)).cloned() else {
        eprintln!("--board http://127.0.0.1:… (a test core)");
        std::process::exit(2);
    };
    if let Err(why) = next_live::test_board::allowed(&url) {
        eprintln!("Refused: {why}");
        std::process::exit(2);
    }
    let Ok(token) = std::env::var("POINTMAN_TEST_TOKEN") else {
        eprintln!("POINTMAN_TEST_TOKEN: a person's token on the test core");
        std::process::exit(2);
    };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut b = LiveBoard::open(&url, &token);
    if !until(|| b.loaded()) {
        eprintln!("the first load didn't finish in 20 s: {}", b.error().unwrap_or_default());
        std::process::exit(1);
    }
    let name = |what: &str| format!("sidebar check {secs} {what}");
    let made = (|| {
        let keep = b.create_group(&name("keep"))?.id;
        let group = b.create_group(&name("group"))?.id;
        let one = b.create_channel(&name("one"), None)?.id;
        let two = b.create_channel(&name("two"), None)?.id;
        Ok::<_, String>((keep, group, one, two))
    })();
    let (keep, group, one, two) = match made {
        Ok(m) => m,
        Err(e) => {
            eprintln!("couldn't make the groups and channels: {e}");
            std::process::exit(1);
        }
    };
    let mut r = Run { url, token, keep: keep.clone(), failed: 0 };
    println!("Sidebar check against {}: groups {keep} {group}, channels {one} {two}", r.url);

    let in_group = |b: &LiveBoard, want: &[&str]| b.groups().iter().find(|g| g.id == group).is_some_and(|g| ids(g).collect::<Vec<_>>() == want);

    let sent = b.move_channel(&one, Some(&group), None);
    let ok = sent.is_ok() && in_group(&b, &[&one]) && r.core(|f| in_group(f, &[&one]));
    r.row(&mut b, "MoveChannel: into a group", ok);

    let sent = b.move_channel(&two, Some(&group), Some(&one));
    let ok = sent.is_ok() && in_group(&b, &[&one, &two]) && r.core(|f| in_group(f, &[&one, &two]));
    r.row(&mut b, "MoveChannel: after another", ok);

    let sent = b.move_channel(&two, Some(&group), None);
    let ok = sent.is_ok() && in_group(&b, &[&two, &one]) && r.core(|f| in_group(f, &[&two, &one]));
    r.row(&mut b, "MoveChannel: to the top of its group", ok);

    let sent = b.move_channel(&two, None, None);
    let ok = sent.is_ok() && group_of(&b.groups(), &two).is_none() && r.core(|f| in_group(f, &[&one]));
    r.row(&mut b, "MoveChannel: out of every group", ok);

    let new = name("renamed");
    let sent = b.rename_group(&group, &new);
    let ok = sent.is_ok() && r.core(|f| f.groups().iter().any(|g| g.id == group && g.name == new));
    r.row(&mut b, "UpdateGroup: its name", ok);

    let sent = b.fold_group(&group, true);
    let ok = sent.is_ok() && r.core(|f| f.groups().iter().any(|g| g.id == group && g.folded));
    r.row(&mut b, "UpdateGroup: folded", ok);

    let sent = b.move_group(&group, None);
    let first = |f: &LiveBoard| {
        let at = |id: &str| f.groups().iter().position(|g| g.id == id);
        at(&group) < at(&keep)
    };
    let ok = sent.is_ok() && r.core(first);
    r.row(&mut b, "UpdateGroup: above another", ok);

    let sent = b.leave_channel(&one);
    let ok = sent.is_ok() && r.core(|f| f.channels().iter().all(|c| c.id != one));
    r.row(&mut b, "LeaveChannel: off your list", ok);

    let query = name("one");
    let has = |f: &mut LiveBoard, id: &str| {
        f.browse(&query);
        until(|| f.browsed(&query).is_some()) && f.browsed(&query).is_some_and(|l| l.iter().any(|c| c.id == id))
    };
    let ok = has(&mut b, &one);
    r.row(&mut b, "BrowseChannels: one you left, by its name", ok);

    let sent = b.join_channel(&one);
    let here = until(|| b.channels().iter().any(|c| c.id == one));
    let ok = sent.is_ok() && here && r.core(|f| f.channels().iter().any(|c| c.id == one));
    r.row(&mut b, "JoinChannel: on your list again", ok);

    let sent = b.delete_group(&group);
    let ok = sent.is_ok() && r.core(|f| f.groups().iter().all(|g| g.id != group));
    r.row(&mut b, "DeleteGroup", ok);

    for c in [&one, &two] {
        let sent = b.archive_channel(c);
        let ok = sent.is_ok() && r.core(|f| f.channels().iter().all(|x| x.id != *c));
        r.row(&mut b, "ArchiveChannel (the check's own)", ok);
    }
    let sent = b.delete_group(&keep);
    until(|| b.groups().iter().all(|g| g.id != keep));
    // (the writer's last call: nothing reads it back, as `core` waits for this group)
    std::thread::sleep(Duration::from_secs(2));
    r.row(&mut b, "DeleteGroup (the check's own)", sent.is_ok());

    println!("{}", if r.failed == 0 { "all passed".to_string() } else { format!("{} failed", r.failed) });
    std::process::exit(i32::from(r.failed > 0));
}
