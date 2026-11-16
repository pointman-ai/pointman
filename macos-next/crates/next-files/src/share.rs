//! Share to a Thread… and Delete from Board…, the open file's writes (`Board::share_file`, `Board::delete_file`).
//!
//! The share sheet is iOS's ShareToThreadSheet with its ThreadPicker (BoardViews.swift): a channel, then a new thread
//! (its title the file's name to start with) or one of the channel's threads, its 15 newest as Swift lists them, and a
//! few words if you like. Post sends it, at the version shown; Cancel sends nothing. By keys: ⇥ goes round the words, a
//! new thread's title and the list of threads; ↑↓ pick the thread in the list (in a field they move its caret, as any Mac
//! text field's); ⌥↑↓ the channel, Return posts, Esc cancels.
//!
//! Delete asks first, as the Mac's confirmationDialog does: "Delete this from the board?", what it leaves alone, and
//! Delete All Versions or Cancel (Return deletes, Esc cancels).

use next_board::{Board, ShareTo, is_dm, title};

/// Delete's question, what it says under it, and its default button (the Mac's words)
pub const DELETE_ASK: &str = "Delete this from the board?";
pub const DELETE_WHY: &str =
    "The files on the Mac aren't touched. If the file changes again it will be published again.";
pub const DELETE_YES: &str = "Delete All Versions";

/// Swift's picker lists a channel's 15 newest threads.
pub const MOST_THREADS: usize = 15;

/// What the sheet has picked so far.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareSheet {
    pub file: String,
    /// the version shown when it opened: the one the post shows
    pub version: Option<String>,
    /// the file's name: the sheet's title, and a new thread's to start with
    pub name: String,
    /// every channel, by id and as the picker names it
    pub channels: Vec<(String, String)>,
    pub channel: usize,
    /// the channel's threads, newest first: (id, title)
    pub threads: Vec<(String, String)>,
    /// 0: a new thread; else `threads[pick - 1]`
    pub pick: usize,
}

impl ShareSheet {
    /// The sheet for a file, on the channel you're in (`here`), else the first that isn't a DM (Swift's: its project's
    /// channel, else the first that isn't a DM), with a new thread picked.
    pub fn new(board: &dyn Board, file: &str, version: Option<&str>, name: &str, here: Option<&str>) -> ShareSheet {
        let all = board.channels();
        let channels: Vec<(String, String)> =
            all.iter().map(|c| (c.id.clone(), if is_dm(c) { title(c) } else { format!("#{}", title(c)) })).collect();
        let channel = here
            .and_then(|h| all.iter().position(|c| c.id == h))
            .or_else(|| all.iter().position(|c| !is_dm(c)))
            .unwrap_or(0);
        let mut s = ShareSheet {
            file: file.to_string(),
            version: version.map(str::to_string),
            name: name.to_string(),
            channels,
            channel,
            threads: vec![],
            pick: 0,
        };
        s.load_threads(board);
        s
    }

    /// The channel's threads again (a live board's come once it's read them); the pick stays if its thread's there.
    pub fn load_threads(&mut self, board: &dyn Board) {
        let picked = self.picked().map(|(id, _)| id.clone());
        self.threads = match self.channel_id() {
            Some(c) => board.threads(c).into_iter().take(MOST_THREADS).map(|t| (t.id, t.title)).collect(),
            None => vec![],
        };
        self.pick = picked.and_then(|id| self.threads.iter().position(|(t, _)| *t == id)).map_or(0, |i| i + 1);
    }

    pub fn channel_id(&self) -> Option<&str> {
        self.channels.get(self.channel).map(|(id, _)| id.as_str())
    }

    pub fn channel_name(&self) -> &str {
        self.channels.get(self.channel).map_or("", |(_, n)| n.as_str())
    }

    /// The thread picked: None for a new one.
    pub fn picked(&self) -> Option<&(String, String)> {
        self.pick.checked_sub(1).and_then(|i| self.threads.get(i))
    }

    /// ↑↓: the thread above or below, a new thread at the top; false at either end.
    pub fn step_pick(&mut self, by: i32) -> bool {
        let to = self.pick as i32 + by;
        if to < 0 || to as usize > self.threads.len() {
            return false;
        }
        self.pick = to as usize;
        true
    }

    /// ⌥↑↓: the channel above or below, its threads read, a new thread picked; false at either end.
    pub fn step_channel(&mut self, by: i32, board: &dyn Board) -> bool {
        let to = self.channel as i32 + by;
        if to < 0 || to as usize >= self.channels.len() {
            return false;
        }
        self.channel = to as usize;
        self.pick = 0;
        self.load_threads(board);
        true
    }

    /// Where Post sends it, or why it can't yet (Swift's Post is greyed out then).
    pub fn target(&self, new_title: &str) -> Result<ShareTo, &'static str> {
        let Some(channel) = self.channel_id() else { return Err("Pick a channel") };
        match self.picked() {
            Some((id, _)) => Ok(ShareTo::Thread(id.clone())),
            None if new_title.trim().is_empty() => Err("Give the new thread a title"),
            None => Ok(ShareTo::NewThread { channel: channel.to_string(), title: new_title.trim().to_string() }),
        }
    }

    /// Where it went, in words: "Planning in #pm-velocity", "a new thread, Renders, in #general".
    pub fn place(&self, new_title: &str) -> String {
        match self.picked() {
            Some((_, t)) => format!("{t} in {}", self.channel_name()),
            None => format!("a new thread, {}, in {}", new_title.trim(), self.channel_name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_on_your_channel_with_a_new_thread_picked_and_steps_through_threads_and_channels() {
        let b = next_board::FixtureBoard::new();
        let here = b.channels().into_iter().find(|c| !b.threads(&c.id).is_empty() && !is_dm(c)).unwrap();
        let mut s = ShareSheet::new(&b, "file_9001", Some("ver_9102"), "render.jpg", Some(&here.id));
        assert_eq!(s.channel_id(), Some(here.id.as_str()));
        assert_eq!((s.pick, s.picked()), (0, None), "a new thread, as Swift starts");
        assert_eq!(s.threads.len(), b.threads(&here.id).len().min(MOST_THREADS));
        assert_eq!(s.target("  "), Err("Give the new thread a title"));
        assert_eq!(s.target(" Renders "), Ok(ShareTo::NewThread { channel: here.id.clone(), title: "Renders".into() }));
        assert!(!s.step_pick(-1), "nothing above a new thread");
        assert!(s.step_pick(1));
        let first = s.threads[0].clone();
        assert_eq!(s.target(""), Ok(ShareTo::Thread(first.0.clone())), "a thread needs no title");
        assert_eq!(s.place(""), format!("{} in {}", first.1, s.channel_name()));
        while s.step_pick(1) {}
        assert_eq!(s.pick, s.threads.len(), "stops at the last");
        // another channel: its threads, a new thread picked
        let moved = s.step_channel(1, &b) || s.step_channel(-1, &b);
        assert!(moved);
        assert_ne!(s.channel_id(), Some(here.id.as_str()));
        assert_eq!(s.pick, 0);
        // nowhere you are: the first that isn't a DM
        let s = ShareSheet::new(&b, "file_9001", None, "render.jpg", None);
        assert!(!is_dm(&b.channels()[s.channel]));
    }
}
