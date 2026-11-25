//! Your sidebar's groups of channels (MB-821, docs/dev/flatter-board.md): core's rows, yours alone and the same on every
//! device (ListGroups; CreateGroup, UpdateGroup, DeleteGroup, MoveChannel). A channel is in at most one of your groups,
//! a DM may be in one too; a channel you're in that's in none is listed under Channels. Groups are named by their id:
//! two may have the same name.
//!
//! Each change here is worked out on the groups as they are now, shown at once, and sent as one call: where a channel
//! goes is "after this one" (none: first), as core takes it.

use serde_json::{Value, json};

use crate::{Channel, is_dm};

/// what core takes of a group's or a channel's name
pub const LONGEST_NAME: usize = 200;
/// The list under a group shows its unread channels and those active within this long, and a "Show all" row for the rest
/// (the spec's Questions 1).
pub const ACTIVE_SECS: i64 = 7 * 24 * 3600;

/// One of your groups (pb::Group).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    /// grp_12
    pub id: String,
    pub name: String,
    /// its channels' ids (ch_12), in your order
    pub channels: Vec<String>,
    pub folded: bool,
}

/// A group as core gives it.
pub fn of(g: &crate::pb::Group) -> Group {
    Group { id: g.id.clone(), name: g.name.clone(), channels: g.channels.iter().map(|c| c.id.clone()).collect(), folded: g.folded }
}

/// Where a channel goes: a group (None: in none), after a channel there (None: first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub group: Option<String>,
    pub after: Option<String>,
}

/// The group a channel is in.
pub fn group_of<'a>(groups: &'a [Group], channel: &str) -> Option<&'a Group> {
    groups.iter().find(|g| g.channels.iter().any(|c| c == channel))
}

/// A name as typed, trimmed: refused when empty or too long.
pub fn checked(typed: &str, what: &str) -> Result<String, String> {
    let name = typed.trim();
    if name.is_empty() {
        return Err(format!("A {what} needs a name"));
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(format!("A {what}'s name is at most {LONGEST_NAME} characters"));
    }
    Ok(name.to_string())
}

/// The end of a group, for a channel that isn't there (or moves there): after its last other channel.
pub fn end_of(groups: &[Group], group: &str, channel: &str) -> Spot {
    let last = groups.iter().find(|g| g.id == group).and_then(|g| g.channels.iter().rev().find(|c| *c != channel)).cloned();
    Spot { group: Some(group.to_string()), after: last }
}

/// MoveChannel as core does it: out of the group it's in, into `spot`.
pub fn place(groups: &mut [Group], channel: &str, spot: &Spot) {
    for g in groups.iter_mut() {
        g.channels.retain(|c| c != channel);
    }
    let Some(g) = spot.group.as_deref().and_then(|id| groups.iter_mut().find(|g| g.id == id)) else { return };
    let at = spot.after.as_deref().and_then(|a| g.channels.iter().position(|c| c == a)).map_or(0, |i| i + 1);
    g.channels.insert(at, channel.to_string());
}

/// Move Up (-1) or Down (1) among the channels shown (`present`), past a group's edge into the next: up from a group's
/// first to the end of the group above, down from its last to the top of the group below, or out to the plain list from
/// the last group's; up from the plain list to the end of the last group. The plain list is newest first, so down there
/// does nothing. None: it doesn't move.
pub fn step(groups: &[Group], channel: &str, by: i32, present: &[String]) -> Option<Spot> {
    let Some(g) = groups.iter().position(|g| g.channels.iter().any(|c| c == channel)) else {
        return (by < 0).then(|| groups.last()).flatten().map(|g| end_of(groups, &g.id, channel));
    };
    let group = &groups[g];
    let shown: Vec<&String> = group.channels.iter().filter(|c| present.contains(c) || *c == channel).collect();
    let at = shown.iter().position(|c| *c == channel)? as i32;
    let to = at + by;
    if (0..shown.len() as i32).contains(&to) {
        // up: after the one before the one it passes, as the whole list has them (one not shown keeps its place)
        let after = if by > 0 {
            Some(shown[to as usize].clone())
        } else {
            let passed = group.channels.iter().position(|c| c == shown[to as usize])?;
            group.channels[..passed].iter().rev().find(|c| *c != channel).cloned()
        };
        return Some(Spot { group: Some(group.id.clone()), after });
    }
    if by < 0 {
        return (g > 0).then(|| end_of(groups, &groups[g - 1].id, channel));
    }
    Some(match groups.get(g + 1) {
        Some(below) => Spot { group: Some(below.id.clone()), after: None },
        None => Spot { group: None, after: None },
    })
}

/// Moves a group one up (-1) or down (1): the group it goes after (None: first). None: it's at that end.
pub fn step_group(groups: &[Group], id: &str, by: i32) -> Option<Option<String>> {
    let i = groups.iter().position(|g| g.id == id)?;
    let j = i as i32 + by;
    if !(0..groups.len() as i32).contains(&j) {
        return None;
    }
    let others: Vec<&Group> = groups.iter().filter(|g| g.id != id).collect();
    Some((j > 0).then(|| others[j as usize - 1].id.clone()))
}

/// UpdateGroup's `after` as core does it.
pub fn place_group(groups: &mut Vec<Group>, id: &str, after: Option<&str>) {
    let Some(i) = groups.iter().position(|g| g.id == id) else { return };
    let g = groups.remove(i);
    let at = after.and_then(|a| groups.iter().position(|g| g.id == a)).map_or(0, |i| i + 1);
    groups.insert(at, g);
}

/// Whether a channel shows in its list without "Show all": it has something new, or was active in the last 7 days.
pub fn shows(c: &Channel, now: i64) -> bool {
    c.unread > 0 || c.mentions > 0 || c.last_post_at.as_option().is_some_and(|t| now - t.seconds < ACTIVE_SECS)
}

/// The channels listed beside the groups (Channels): yours, in none of them, not DMs, not archived.
pub fn loose<'a>(channels: &'a [Channel], groups: &[Group]) -> Vec<&'a Channel> {
    channels.iter().filter(|c| !is_dm(c) && c.archived_at.as_option().is_none() && group_of(groups, &c.id).is_none()).collect()
}

/// Browse's and the pickers' second line for a channel, as the apps show it where names repeat: what it's for (a task's or
/// epic's ref, a project's key), else its topic, else None (the view says when it was last posted in).
pub fn second_line(c: &Channel) -> Option<String> {
    use crate::pb::__buffa::oneof::object_ref::Kind as K;
    let item = c.item.as_option().and_then(|o| match &o.kind {
        Some(K::Task(t)) => Some(t.name.clone()),
        Some(K::Epic(e)) => Some(e.name.clone()),
        Some(K::Project(p)) => Some(p.name.clone()),
        _ => None,
    });
    item.filter(|n| !n.is_empty()).or_else(|| {
        let topic = c.topic.as_deref().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "));
        topic.filter(|t| !t.is_empty())
    })
}

// ---- requests

pub fn channel_request(channel: &str) -> Value {
    json!({"channel": {"id": channel}})
}

/// UpdateChannel's name, as typed (names are kept as written and may repeat).
pub fn rename_request(channel: &str, name: &str) -> Value {
    json!({"channel": {"id": channel}, "name": name, "updateMask": "name"})
}

pub fn move_request(channel: &str, spot: &Spot) -> Value {
    let mut req = channel_request(channel);
    if let Some(g) = &spot.group {
        req["group"] = json!({"id": g});
        if let Some(a) = &spot.after {
            req["after"] = json!({"id": a});
        }
    }
    req
}

pub fn group_request(group: &str) -> Value {
    json!({"group": {"id": group}})
}

pub fn rename_group_request(group: &str, name: &str) -> Value {
    json!({"group": {"id": group}, "name": name, "updateMask": "name"})
}

pub fn fold_request(group: &str, folded: bool) -> Value {
    json!({"group": {"id": group}, "folded": folded, "updateMask": "folded"})
}

/// `after` named in the mask and not given: first.
pub fn move_group_request(group: &str, after: Option<&str>) -> Value {
    let mut req = json!({"group": {"id": group}, "updateMask": "after"});
    if let Some(a) = after {
        req["after"] = json!({"id": a});
    }
    req
}

pub fn browse_request(query: &str, after: Option<&str>) -> Value {
    let mut req = json!({"page": {"limit": 50}});
    if !query.trim().is_empty() {
        req["query"] = json!(query.trim());
    }
    if let Some(a) = after {
        req["page"]["after"] = json!(a);
    }
    req
}

pub const GROUP_REFUSED: &str = "Couldn't make the group";
pub const GROUP_RENAME_REFUSED: &str = "Couldn't rename the group";
pub const GROUP_DELETE_REFUSED: &str = "Couldn't delete the group";
pub const GROUP_MOVE_REFUSED: &str = "Couldn't move the group";
pub const FOLD_REFUSED: &str = "Couldn't fold the group";
pub const MOVE_REFUSED: &str = "Couldn't move the channel";
pub const RENAME_REFUSED: &str = "Couldn't rename the channel";
pub const ARCHIVE_REFUSED: &str = "Couldn't archive the channel";
pub const RESTORE_REFUSED: &str = "Couldn't restore the channel";
pub const JOIN_REFUSED: &str = "Couldn't join the channel";
pub const LEAVE_REFUSED: &str = "Couldn't leave the channel";
pub const READ_REFUSED: &str = "Couldn't mark it read";

/// "Archive Planning?" and what it does.
pub fn archive_ask(name: &str) -> String {
    format!("Archive {name}?")
}

pub const ARCHIVE_DETAIL: &str = "Everyone can still read it, but nobody can post in it until someone restores it.";

// ---- the fixture

/// What the fixture keeps beside its channels and groups: channels left or archived here, and the ones Browse lists.
#[derive(Debug, Default)]
pub struct SidebarFixture {
    /// channels you're not in, for Browse
    pub browse: Vec<Channel>,
    /// archived here, with where they were
    pub archived: Vec<(usize, Channel)>,
    /// the next group's number
    pub made: usize,
}

impl crate::FixtureBoard {
    fn group_change(&mut self, act: String, line: &str, f: impl FnOnce(&mut Vec<Group>)) -> Result<(), String> {
        f(&mut self.groups);
        self.changes += 1;
        self.answer(act, None, line);
        Ok(())
    }

    pub(crate) fn fixture_create_group(&mut self, name: &str, channel: Option<&str>) -> Result<(), String> {
        let name = checked(name, "group")?;
        self.sidebar.made += 1;
        let id = format!("grp_{}", 900 + self.sidebar.made);
        let channel = channel.map(str::to_string);
        self.group_change(format!("CreateGroup {name}"), GROUP_REFUSED, move |groups| {
            groups.push(Group { id: id.clone(), name, ..Default::default() });
            if let Some(c) = channel {
                place(groups, &c, &Spot { group: Some(id), after: None });
            }
        })
    }

    pub(crate) fn fixture_rename_group(&mut self, group: &str, name: &str) -> Result<(), String> {
        let name = checked(name, "group")?;
        self.group_change(format!("UpdateGroup {group} name={name}"), GROUP_RENAME_REFUSED, |groups| {
            if let Some(g) = groups.iter_mut().find(|g| g.id == group) {
                g.name = name;
            }
        })
    }

    pub(crate) fn fixture_fold_group(&mut self, group: &str, folded: bool) -> Result<(), String> {
        self.group_change(format!("UpdateGroup {group} folded={folded}"), FOLD_REFUSED, |groups| {
            if let Some(g) = groups.iter_mut().find(|g| g.id == group) {
                g.folded = folded;
            }
        })
    }

    pub(crate) fn fixture_delete_group(&mut self, group: &str) -> Result<(), String> {
        self.group_change(format!("DeleteGroup {group}"), GROUP_DELETE_REFUSED, |groups| groups.retain(|g| g.id != group))
    }

    pub(crate) fn fixture_move_group(&mut self, group: &str, after: Option<&str>) -> Result<(), String> {
        self.group_change(format!("UpdateGroup {group} after={}", after.unwrap_or("")), GROUP_MOVE_REFUSED, |groups| place_group(groups, group, after))
    }

    pub(crate) fn fixture_move_channel(&mut self, channel: &str, spot: &Spot) -> Result<(), String> {
        let act = format!("MoveChannel {channel} group={} after={}", spot.group.as_deref().unwrap_or(""), spot.after.as_deref().unwrap_or(""));
        self.group_change(act, MOVE_REFUSED, |groups| place(groups, channel, spot))
    }

    pub(crate) fn fixture_rename_channel(&mut self, channel: &str, name: &str) -> Result<(), String> {
        let name = checked(name, "channel")?;
        let c = self.channels.iter_mut().find(|c| c.id == channel).ok_or("That channel isn't on this board")?;
        c.name = Some(name.clone());
        self.changes += 1;
        self.answer(format!("UpdateChannel {channel} name={name}"), None, RENAME_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_archive_channel(&mut self, channel: &str) -> Result<(), String> {
        let at = self.channels.iter().position(|c| c.id == channel).ok_or("That channel isn't on this board")?;
        let gone = self.channels.remove(at);
        self.sidebar.archived.push((at, gone));
        self.changes += 1;
        self.answer(format!("ArchiveChannel {channel}"), None, ARCHIVE_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_restore_channel(&mut self, channel: &str) -> Result<(), String> {
        let i = self.sidebar.archived.iter().position(|(_, c)| c.id == channel).ok_or("It isn't archived")?;
        let (at, c) = self.sidebar.archived.remove(i);
        self.channels.insert(at.min(self.channels.len()), c);
        self.changes += 1;
        self.answer(format!("RestoreChannel {channel}"), None, RESTORE_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_leave_channel(&mut self, channel: &str) -> Result<(), String> {
        let at = self.channels.iter().position(|c| c.id == channel).ok_or("You aren't in it")?;
        let mut c = self.channels.remove(at);
        c.joined = false;
        self.sidebar.browse.insert(0, c);
        for g in self.groups.iter_mut() {
            g.channels.retain(|x| x != channel);
        }
        self.changes += 1;
        self.answer(format!("LeaveChannel {channel}"), None, LEAVE_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_join_channel(&mut self, channel: &str) -> Result<(), String> {
        let at = self.sidebar.browse.iter().position(|c| c.id == channel).ok_or("That channel isn't on this board")?;
        let mut c = self.sidebar.browse.remove(at);
        c.joined = true;
        self.channels.insert(0, c);
        self.changes += 1;
        self.answer(format!("JoinChannel {channel}"), None, JOIN_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_read_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
            c.unread = 0;
            c.mentions = 0;
        }
        self.changes += 1;
        self.answer(format!("UpdateChannelReadState {channel}"), None, READ_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_browse(&self, query: &str) -> Vec<Channel> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let has = |c: &Channel, w: &String| {
            c.name.as_deref().unwrap_or("").to_lowercase().contains(w) || c.topic.as_deref().unwrap_or("").to_lowercase().contains(w)
        };
        self.sidebar.browse.iter().filter(|c| words.iter().all(|w| has(c, w))).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(id: &str, channels: &[&str]) -> Group {
        Group { id: id.into(), name: id.into(), channels: channels.iter().map(|c| c.to_string()).collect(), folded: false }
    }

    fn spot(group: Option<&str>, after: Option<&str>) -> Option<Spot> {
        Some(Spot { group: group.map(str::to_string), after: after.map(str::to_string) })
    }

    #[test]
    fn move_up_and_down_go_past_a_groups_edge() {
        let present: Vec<String> = ["ch_1", "ch_2", "ch_3", "ch_4"].iter().map(|s| s.to_string()).collect();
        let gs = vec![g("a", &["ch_1", "ch_2"]), g("b", &["ch_3"])];
        assert_eq!(step(&gs, "ch_2", -1, &present), spot(Some("a"), None), "up past its neighbour: first");
        assert_eq!(step(&gs, "ch_1", 1, &present), spot(Some("a"), Some("ch_2")));
        assert_eq!(step(&gs, "ch_2", 1, &present), spot(Some("b"), None), "to the top of the group below");
        assert_eq!(step(&gs, "ch_3", -1, &present), spot(Some("a"), Some("ch_2")), "to the end of the group above");
        assert_eq!(step(&gs, "ch_3", 1, &present), spot(None, None), "out of the last group to the plain list");
        assert_eq!(step(&gs, "ch_1", -1, &present), None, "the first group's first");
        assert_eq!(step(&gs, "ch_4", 1, &present), None, "down in the plain list: nothing");
        assert_eq!(step(&gs, "ch_4", -1, &present), spot(Some("b"), Some("ch_3")), "up from the plain list: the last group's end");
    }

    /// A channel in a group that isn't shown (not one you're in now) keeps its place as others pass it.
    #[test]
    fn a_channel_that_isnt_shown_keeps_its_place() {
        let present: Vec<String> = ["ch_1", "ch_3"].iter().map(|s| s.to_string()).collect();
        let mut gs = vec![g("a", &["ch_1", "ch_2", "ch_3"])];
        let up = step(&gs, "ch_3", -1, &present).unwrap();
        assert_eq!(Some(up.clone()), spot(Some("a"), None));
        place(&mut gs, "ch_3", &up);
        assert_eq!(gs[0].channels, ["ch_3", "ch_1", "ch_2"]);
        let down = step(&gs, "ch_3", 1, &present).unwrap();
        place(&mut gs, "ch_3", &down);
        assert_eq!(gs[0].channels, ["ch_1", "ch_3", "ch_2"]);
    }

    #[test]
    fn groups_move_and_channels_are_in_one_at_most() {
        let mut gs = vec![g("a", &["ch_1"]), g("b", &[]), g("c", &[])];
        assert_eq!(step_group(&gs, "a", -1), None);
        assert_eq!(step_group(&gs, "a", 1), Some(Some("b".into())));
        assert_eq!(step_group(&gs, "b", -1), Some(None), "first");
        assert_eq!(step_group(&gs, "c", -1), Some(Some("a".into())));
        place_group(&mut gs, "a", Some("b"));
        assert_eq!(gs.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);
        place(&mut gs, "ch_1", &end_of(&gs, "c", "ch_1"));
        assert_eq!(group_of(&gs, "ch_1").map(|g| g.id.as_str()), Some("c"));
        assert!(gs[1].channels.is_empty());
        place(&mut gs, "ch_1", &Spot { group: None, after: None });
        assert!(group_of(&gs, "ch_1").is_none());
    }

    #[test]
    fn requests_are_cores() {
        assert_eq!(move_request("ch_1", &spot(Some("grp_2"), None).unwrap()), json!({"channel": {"id": "ch_1"}, "group": {"id": "grp_2"}}));
        assert_eq!(move_request("ch_1", &spot(None, None).unwrap()), json!({"channel": {"id": "ch_1"}}));
        assert_eq!(move_group_request("grp_2", None), json!({"group": {"id": "grp_2"}, "updateMask": "after"}), "first");
        assert_eq!(browse_request("  ", None), json!({"page": {"limit": 50}}));
        assert_eq!(checked("  ", "group"), Err("A group needs a name".into()));
    }
}
