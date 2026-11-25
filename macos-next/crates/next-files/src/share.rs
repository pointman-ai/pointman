//! Share to a Channel… and Delete from Board…, the open file's writes (`Board::share_file`, `Board::delete_file`).
//!
//! The share sheet is iOS's ShareToChannelSheet with its ChannelPicker (BoardViews.swift): one of your channels, newest
//! first, and a few words if you like. Post sends it, at the version shown; Cancel sends nothing. By keys: ↑↓ the
//! channel, Return posts, Esc cancels; what's typed goes in the words.
//!
//! Delete asks first, as the Mac's confirmationDialog does: "Delete this from the board?", what it leaves alone, and
//! Delete All Versions or Cancel (Return deletes, Esc cancels).

use next_board::{Board, is_dm, title};

/// Delete's question, what it says under it, and its default button (the Mac's words)
pub const DELETE_ASK: &str = "Delete this from the board?";
pub const DELETE_WHY: &str =
    "The files on the Mac aren't touched. If the file changes again it will be published again.";
pub const DELETE_YES: &str = "Delete All Versions";

/// What the sheet has picked so far.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareSheet {
    pub file: String,
    /// the version shown when it opened: the one the post shows
    pub version: Option<String>,
    /// the file's name: the sheet's title
    pub name: String,
    /// your channels and DMs, newest first: by id, and as the picker names them
    pub channels: Vec<(String, String)>,
    /// the one picked
    pub channel: usize,
}

impl ShareSheet {
    /// The sheet for a file, on the channel you're in (`here`), else the newest that isn't a DM (Swift's).
    pub fn new(board: &dyn Board, file: &str, version: Option<&str>, name: &str, here: Option<&str>) -> ShareSheet {
        let all = board.channels();
        let channel = here
            .and_then(|h| all.iter().position(|c| c.id == h))
            .or_else(|| all.iter().position(|c| !is_dm(c)))
            .unwrap_or(0);
        ShareSheet {
            file: file.to_string(),
            version: version.map(str::to_string),
            name: name.to_string(),
            channels: all.iter().map(|c| (c.id.clone(), title(c))).collect(),
            channel,
        }
    }

    /// Where Post sends it. None: you're in no channel (Swift's Post is greyed out then).
    pub fn channel_id(&self) -> Option<&str> {
        self.channels.get(self.channel).map(|(id, _)| id.as_str())
    }

    pub fn channel_name(&self) -> &str {
        self.channels.get(self.channel).map_or("", |(_, n)| n.as_str())
    }

    /// A channel picked by its place; false when there's none there.
    pub fn pick(&mut self, ix: usize) -> bool {
        let there = ix < self.channels.len();
        if there {
            self.channel = ix;
        }
        there
    }

    /// ↑↓: the channel above or below; false at either end.
    pub fn step(&mut self, by: i32) -> bool {
        self.channel.checked_add_signed(by as isize).is_some_and(|to| self.pick(to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_on_your_channel_and_steps_through_your_channels() {
        let b = next_board::FixtureBoard::new();
        let all = b.channels();
        let here = all.iter().rposition(|c| !is_dm(c)).unwrap();
        assert!(here > 0, "the fixture's channels: more than one");
        let mut s = ShareSheet::new(&b, "file_9001", Some("ver_9102"), "render.jpg", Some(&all[here].id));
        assert_eq!(s.channel_id(), Some(all[here].id.as_str()), "the channel you're in");
        assert_eq!(s.channel_name(), title(&all[here]), "as it's named, with no # before it");
        assert_eq!(s.channels.len(), all.len(), "all of yours");
        assert!(s.step(-1));
        assert_eq!(s.channel_id(), Some(all[here - 1].id.as_str()));
        while s.step(-1) {}
        assert_eq!(s.channel, 0, "stops at the first");
        while s.step(1) {}
        assert_eq!(s.channel, all.len() - 1, "and at the last");
        assert!(!s.pick(all.len()), "nothing past it");
        assert_eq!(s.channel, all.len() - 1);
        // nowhere you are: the newest that isn't a DM
        for here in [None, Some("ch_999999")] {
            let s = ShareSheet::new(&b, "file_9001", None, "render.jpg", here);
            assert_eq!(Some(s.channel), all.iter().position(|c| !is_dm(c)));
        }
    }
}
