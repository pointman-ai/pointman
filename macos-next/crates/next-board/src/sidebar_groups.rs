//! Your sidebar's groups of channels (VEL-104; James, thread 649 [11146]), as the Swift app keeps them
//! (ios/MessageBoard/Support/SidebarLayout.swift): your setting `app.sidebar.groups`, each `[[sidebar.groups]]` table
//! its `name`, its `channels` (core's numbers, in your order) and whether it's `folded`. Channels in no group are
//! listed under Board after the groups, in the board's order. It's yours alone and the same on every device of yours
//! (GetConfig and UpdateConfig): each change here is the whole list again, as a new value for the setting.
//!
//! Read as Swift reads it: at most 64 groups, one with no name or a name already used left out, and a channel already
//! in a group above not put in another. Changes as Swift makes them: New Group ("New Group", "New Group 2"…), Rename
//! and Delete (its channels back to the plain list), Move to Group (or No Group), and Move Up / Down past a group's
//! edge into the next.

use serde_json::{Value, json};

/// the setting's key (SidebarLayout.groupsKey)
pub const GROUPS_KEY: &str = "app.sidebar.groups";
/// what core and the node keep of a group (settings/app.toml's `channel_groups`)
pub const MOST_GROUPS: usize = 64;
pub const MOST_CHANNELS: usize = 64;
pub const LONGEST_NAME: usize = 64;

/// One of your groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    /// its channels' ids (grp_12), in your order; one that isn't there now is kept, so it comes back to its group
    pub channels: Vec<String>,
    pub folded: bool,
}

/// core's number for a channel's id: grp_12 is 12
fn number(channel: &str) -> Option<i64> {
    channel.strip_prefix("ch_").and_then(|n| n.parse::<i64>().ok()).filter(|n| *n >= 1)
}

fn named(groups: &[Kept], name: &str) -> Option<usize> {
    let key = name.trim().to_lowercase();
    groups.iter().position(|g| g.name.to_lowercase() == key)
}

/// `app.sidebar.groups` as GetConfig gives it, read as Swift reads it.
pub fn from_config(v: Option<&Value>) -> Vec<Kept> {
    let mut out: Vec<Kept> = vec![];
    let Some(list) = v.and_then(Value::as_array) else { return out };
    let mut placed = std::collections::HashSet::new();
    for g in list.iter().take(MOST_GROUPS) {
        let Some(name) = g.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) else { continue };
        if named(&out, name).is_some() {
            continue;
        }
        let mut channels = vec![];
        for n in g.get("channels").and_then(Value::as_array).into_iter().flatten() {
            let Some(n) = n.as_f64().filter(|n| *n >= 1. && n.fract() == 0. && *n < 1e15) else { continue };
            if placed.insert(n as i64) {
                channels.push(format!("ch_{}", n as i64));
            }
        }
        out.push(Kept { name: name.to_string(), channels, folded: g.get("folded").and_then(Value::as_bool).unwrap_or(false) });
    }
    out
}

/// The setting's new value: the groups as tables (null with none: back to the default).
pub fn to_config(groups: &[Kept]) -> Value {
    if groups.is_empty() {
        return Value::Null;
    }
    Value::Array(
        groups
            .iter()
            .map(|g| json!({"name": g.name, "channels": g.channels.iter().filter_map(|c| number(c)).collect::<Vec<_>>(), "folded": g.folded}))
            .collect(),
    )
}

/// The group a channel is in, by name; None: the plain list.
pub fn group_of<'a>(groups: &'a [Kept], channel: &str) -> Option<&'a str> {
    groups.iter().find(|g| g.channels.iter().any(|c| c == channel)).map(|g| g.name.as_str())
}

/// "New Group", or "New Group 2" and on when that's taken.
pub fn free_name(groups: &[Kept]) -> String {
    if named(groups, "New Group").is_none() {
        return "New Group".into();
    }
    (2..).map(|n| format!("New Group {n}")).find(|n| named(groups, n).is_none()).unwrap_or_default()
}

/// A group's name as typed, trimmed: refused when empty, too long, or another group's.
fn checked(groups: &[Kept], typed: &str, renaming: Option<usize>) -> Result<String, String> {
    let name = typed.trim().to_string();
    if name.is_empty() {
        return Err("A group needs a name".into());
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(format!("A group's name is at most {LONGEST_NAME} characters"));
    }
    if let Some(other) = named(groups, &name).filter(|o| Some(*o) != renaming) {
        return Err(format!("There's a group called {} already", groups[other].name));
    }
    Ok(name)
}

/// New Group at the end (named `name`, or a free "New Group"), with `channel` moved into it: its name.
pub fn add(groups: &mut Vec<Kept>, name: Option<&str>, channel: Option<&str>) -> Result<String, String> {
    if groups.len() >= MOST_GROUPS {
        return Err(format!("At most {MOST_GROUPS} groups"));
    }
    let name = checked(groups, &name.map(str::to_string).unwrap_or_else(|| free_name(groups)), None)?;
    groups.push(Kept { name: name.clone(), ..Default::default() });
    if let Some(c) = channel {
        move_to(groups, c, Some(&name), None)?;
    }
    Ok(name)
}

pub fn rename(groups: &mut [Kept], old: &str, new: &str) -> Result<(), String> {
    let Some(i) = named(groups, old) else { return Ok(()) };
    groups[i].name = checked(groups, new, Some(i))?;
    Ok(())
}

/// Takes the group away: its channels go back to the plain list. The group, for Undo.
pub fn delete(groups: &mut Vec<Kept>, name: &str) -> Option<(usize, Kept)> {
    let i = named(groups, name)?;
    Some((i, groups.remove(i)))
}

pub fn toggle(groups: &mut [Kept], name: &str) {
    if let Some(i) = named(groups, name) {
        groups[i].folded = !groups[i].folded;
    }
}

/// Moves `channel` into the group `name` (None: out of every group, to the plain list), before `before` there or
/// else at its end.
pub fn move_to(groups: &mut [Kept], channel: &str, name: Option<&str>, before: Option<&str>) -> Result<(), String> {
    let Some(name) = name else {
        for g in groups.iter_mut() {
            g.channels.retain(|c| c != channel);
        }
        return Ok(());
    };
    let Some(to) = named(groups, name) else { return Ok(()) };
    let mut list: Vec<String> = groups[to].channels.iter().filter(|c| *c != channel).cloned().collect();
    if list.len() >= MOST_CHANNELS {
        return Err(format!("At most {MOST_CHANNELS} channels in a group"));
    }
    for g in groups.iter_mut() {
        g.channels.retain(|c| c != channel);
    }
    let at = before.and_then(|b| list.iter().position(|c| c == b)).unwrap_or(list.len());
    list.insert(at, channel.to_string());
    groups[to].channels = list;
    Ok(())
}

/// Move Up (-1) or Down (1) among the channels there are (`present`), past a group's edge into the next: up from a
/// group's first to the end of the group above, down from its last to the top of the group below, or out to the plain
/// list from the last group's; up from the plain list to the end of the last group. The plain list keeps the board's
/// order, so down there does nothing. False: it didn't move.
pub fn step(groups: &mut [Kept], channel: &str, by: i32, present: &[String]) -> Result<bool, String> {
    let Some(g) = groups.iter().position(|g| g.channels.iter().any(|c| c == channel)) else {
        if by >= 0 || groups.is_empty() {
            return Ok(false);
        }
        let last = groups[groups.len() - 1].name.clone();
        move_to(groups, channel, Some(&last), None)?;
        return Ok(true);
    };
    let shown: Vec<String> = groups[g].channels.iter().filter(|c| present.contains(c) || *c == channel).cloned().collect();
    let at = shown.iter().position(|c| c == channel).unwrap_or(0) as i32;
    let to = at + by;
    if (0..shown.len() as i32).contains(&to) {
        let list = &mut groups[g].channels;
        let (i, j) = (list.iter().position(|c| c == channel), list.iter().position(|c| *c == shown[to as usize]));
        if let (Some(i), Some(j)) = (i, j) {
            list.swap(i, j);
        }
        return Ok(true);
    }
    if by < 0 {
        if g == 0 {
            return Ok(false);
        }
        let above = groups[g - 1].name.clone();
        move_to(groups, channel, Some(&above), None)?;
    } else if g + 1 < groups.len() {
        let below = groups[g + 1].name.clone();
        let first = groups[g + 1].channels.iter().find(|c| present.contains(c)).cloned();
        move_to(groups, channel, Some(&below), first.as_deref())?;
    } else {
        move_to(groups, channel, None, None)?;
    }
    Ok(true)
}

/// Moves the group one up (-1) or down (1) among the groups. False: it's at that end.
pub fn step_group(groups: &mut [Kept], name: &str, by: i32) -> bool {
    let Some(i) = named(groups, name) else { return false };
    let j = i as i32 + by;
    if !(0..groups.len() as i32).contains(&j) {
        return false;
    }
    groups.swap(i, j as usize);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(name: &str, channels: &[&str]) -> Kept {
        Kept { name: name.into(), channels: channels.iter().map(|c| c.to_string()).collect(), folded: false }
    }

    #[test]
    fn it_reads_as_swift_reads_it() {
        let v = json!([{"name": " Work ", "channels": [2, 3, 2.5, -1], "folded": true}, {"name": "work", "channels": [4]},
                       {"name": "", "channels": [5]}, {"name": "Team", "channels": [3, 1]}]);
        assert_eq!(from_config(Some(&v)), [Kept { name: "Work".into(), channels: vec!["grp_2".into(), "grp_3".into()], folded: true }, g("Team", &["grp_1"])]);
        assert_eq!(from_config(None), []);
        assert_eq!(to_config(&[g("Team", &["grp_1"])]), json!([{"name": "Team", "channels": [1], "folded": false}]));
        assert_eq!(to_config(&[]), Value::Null);
    }

    #[test]
    fn new_rename_and_delete_keep_names_their_own() {
        let mut gs = vec![g("Work", &["grp_2"])];
        assert_eq!(add(&mut gs, None, Some("grp_2")).unwrap(), "New Group");
        assert_eq!(group_of(&gs, "grp_2"), Some("New Group"), "moved into it");
        assert_eq!(free_name(&gs), "New Group 2");
        assert_eq!(rename(&mut gs, "New Group", " work "), Err("There's a group called Work already".into()));
        rename(&mut gs, "New Group", "Ops").unwrap();
        assert_eq!(delete(&mut gs, "ops").map(|(i, k)| (i, k.name)), Some((1, "Ops".into())));
        assert_eq!(group_of(&gs, "grp_2"), None, "back to the plain list");
        assert_eq!(add(&mut gs, Some("  "), None), Err("A group needs a name".into()));
    }

    #[test]
    fn move_up_and_down_go_past_a_groups_edge() {
        let present: Vec<String> = ["grp_1", "grp_2", "grp_3", "grp_4", "grp_5"].iter().map(|s| s.to_string()).collect();
        let mut gs = vec![g("A", &["grp_1", "grp_2"]), g("B", &["grp_3"])];
        assert!(step(&mut gs, "grp_2", -1, &present).unwrap());
        assert_eq!(gs[0].channels, ["grp_2", "grp_1"], "swapped with its neighbour");
        assert!(step(&mut gs, "grp_1", 1, &present).unwrap());
        assert_eq!((gs[0].channels.clone(), gs[1].channels.clone()), (vec!["grp_2".to_string()], vec!["grp_1".to_string(), "grp_3".to_string()]), "to the top of the group below");
        assert!(step(&mut gs, "grp_3", 1, &present).unwrap());
        assert_eq!(group_of(&gs, "grp_3"), None, "out of the last group to the plain list");
        assert!(!step(&mut gs, "grp_4", 1, &present).unwrap(), "down in the plain list: nothing");
        assert!(step(&mut gs, "grp_4", -1, &present).unwrap());
        assert_eq!(gs[1].channels.last().map(String::as_str), Some("grp_4"), "up from the plain list: the last group's end");
        assert!(step_group(&mut gs, "B", -1) && gs[0].name == "B");
        assert!(!step_group(&mut gs, "B", -1));
    }
}

/// What the fixture keeps of the sidebar's arranging: each group's fold, and the channels deleted here.
#[derive(Debug, Default)]
pub struct SidebarFixture {
    /// the groups folded
    pub folded: Vec<String>,
    /// channels deleted, with where they were, for Restore
    pub deleted: Vec<(usize, crate::Channel)>,
}

/// UpdateChannel's request: its new name as typed (core makes it lower case, with dashes for spaces).
pub fn rename_request(channel: &str, name: &str) -> Value {
    json!({"channel": {"id": channel}, "name": name})
}

/// A channel's name as core keeps it: lower case, dashes for spaces, no #; letters, numbers, - and _, up to 64.
pub fn channel_name(typed: &str) -> String {
    let lower = typed.trim().trim_start_matches('#').to_lowercase().replace(char::is_whitespace, "-");
    lower.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').take(64).collect()
}

pub fn channel_request(channel: &str) -> Value {
    json!({"channel": {"id": channel}})
}

pub const RENAME_REFUSED: &str = "Couldn't rename the channel";
pub const DELETE_REFUSED: &str = "Couldn't delete the channel";
pub const RESTORE_REFUSED: &str = "Couldn't bring the channel back";
pub const READ_REFUSED: &str = "Couldn't mark it read";

/// "Delete #pm-velocity?" and what goes with it (MainWindow.swift's alert).
pub fn delete_ask(name: &str) -> String {
    format!("Delete #{name}?")
}

pub const DELETE_DETAIL: &str = "It and its threads go for everyone, until an owner or an admin brings it back.";

impl crate::FixtureBoard {
    /// The fixture's groups, as your setting would have them.
    pub(crate) fn fixture_kept_groups(&self) -> Vec<Kept> {
        self.groups.iter().map(|g| Kept { name: g.name.clone(), channels: g.channels.clone(), folded: self.sidebar.folded.contains(&g.name) }).collect()
    }

    pub(crate) fn fixture_set_groups(&mut self, groups: Vec<Kept>) -> Result<(), String> {
        self.groups = groups.iter().map(|g| crate::Group { name: g.name.clone(), channels: g.channels.clone() }).collect();
        self.sidebar.folded = groups.iter().filter(|g| g.folded).map(|g| g.name.clone()).collect();
        self.changes += 1;
        self.writes.acts.push(format!("UpdateConfig {GROUPS_KEY}={}", to_config(&groups)));
        Ok(())
    }

    pub(crate) fn fixture_rename_channel(&mut self, channel: &str, name: &str) -> Result<(), String> {
        let name = channel_name(name);
        if name.is_empty() {
            return Err("A channel needs a name".into());
        }
        if self.channels.iter().any(|c| c.id != channel && c.name.as_deref() == Some(name.as_str())) {
            return Err(format!("#{name} is taken"));
        }
        let c = self.channels.iter_mut().find(|c| c.id == channel).ok_or("That channel isn't on this board")?;
        c.name = Some(name.clone());
        self.changes += 1;
        self.answer(format!("UpdateChannel {channel} name={name}"), None, RENAME_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_delete_channel(&mut self, channel: &str) -> Result<(), String> {
        let at = self.channels.iter().position(|c| c.id == channel).ok_or("That channel isn't on this board")?;
        let gone = self.channels.remove(at);
        self.sidebar.deleted.push((at, gone));
        self.changes += 1;
        self.answer(format!("DeleteChannel {channel}"), None, DELETE_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_restore_channel(&mut self, channel: &str) -> Result<(), String> {
        let i = self.sidebar.deleted.iter().position(|(_, c)| c.id == channel).ok_or("It isn't deleted")?;
        let (at, c) = self.sidebar.deleted.remove(i);
        let at = at.min(self.channels.len());
        self.channels.insert(at, c);
        self.changes += 1;
        self.answer(format!("RestoreChannel {channel}"), None, RESTORE_REFUSED);
        Ok(())
    }

    pub(crate) fn fixture_read_channel(&mut self, channel: &str) -> Result<(), String> {
        for (_, t) in self.threads.iter_mut().filter(|(c, _)| c == channel) {
            t.unread = 0;
            t.mentions = 0;
        }
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
            c.unread = 0;
            c.mentions = 0;
        }
        self.changes += 1;
        self.answer(format!("UpdateChannelReadState {channel}"), None, READ_REFUSED);
        Ok(())
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;
    use crate::{Board, FixtureBoard};

    #[test]
    fn the_fixtures_groups_change_as_your_setting_would() {
        let mut b = FixtureBoard::new();
        let mut gs = b.kept_groups();
        assert!(!gs.is_empty(), "the fixture's Work and Team");
        let ch = gs[0].channels[0].clone();
        add(&mut gs, Some("Ops"), Some(&ch)).unwrap();
        toggle(&mut gs, "Ops");
        b.set_groups(gs).unwrap();
        let now = b.kept_groups();
        assert_eq!(now.last().map(|g| (g.name.clone(), g.channels.clone(), g.folded)), Some(("Ops".into(), vec![ch.clone()], true)));
        assert_eq!(b.groups().last().map(|g| g.name.clone()).as_deref(), Some("Ops"));
        assert!(b.acts().last().is_some_and(|a| a.starts_with("UpdateConfig app.sidebar.groups=")));
    }

    #[test]
    fn a_channel_renames_deletes_and_comes_back() {
        let mut b = FixtureBoard::new();
        let c = b.channels().into_iter().find(|c| !crate::is_dm(c)).unwrap();
        b.rename_channel(&c.id, "Look Dev").unwrap();
        assert_eq!(b.channels().iter().find(|x| x.id == c.id).and_then(|x| x.name.clone()).as_deref(), Some("look-dev"));
        let n = b.channels().len();
        b.delete_channel(&c.id).unwrap();
        assert_eq!(b.channels().len(), n - 1);
        b.restore_channel(&c.id).unwrap();
        assert!(b.channels().iter().any(|x| x.id == c.id), "back");
        assert_eq!(channel_name(" #Look Dev! "), "look-dev");
    }

    #[test]
    fn mark_channel_read_reads_every_thread_in_it() {
        let mut b = FixtureBoard::new();
        let c = b.channels().into_iter().find(|c| b.threads(&c.id).iter().any(|t| t.unread > 0)).expect("a channel with something new");
        b.read_channel(&c.id).unwrap();
        assert!(b.threads(&c.id).iter().all(|t| t.unread == 0 && t.mentions == 0));
    }
}
