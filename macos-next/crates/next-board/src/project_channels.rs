//! A project's channels (MB-825, docs/dev/flatter-board.md): core's ListChannels with the project as its `item` gives
//! those linked to it or to an item under it, and those with a post about one. The Projects screen lists the open ones,
//! without DMs, newest activity first.

use serde_json::{Value, json};

use crate::{Channel, FixtureBoard, is_dm};

/// ListChannels for a project, by its id (`project_1`) or key (`VEL`): its open channels, a page of them.
pub fn request(project: &str, after: Option<&str>) -> Value {
    let item = if project.starts_with("project_") { json!({"id": project}) } else { json!({"name": project}) };
    let mut req = json!({"item": item, "kind": "KIND_CHANNEL", "archived": false, "page": {"limit": 200}});
    if let Some(a) = after {
        req["page"]["after"] = json!(a);
    }
    req
}

/// Open ones, each once, newest activity first.
pub fn listed(mut channels: Vec<Channel>) -> Vec<Channel> {
    channels.retain(|c| !is_dm(c) && c.archived_at.as_option().is_none());
    channels.sort_by_key(|c| std::cmp::Reverse(c.last_post_at.as_option().map_or(0, |t| t.seconds)));
    let mut seen = std::collections::HashSet::new();
    channels.retain(|c| seen.insert(c.id.clone()));
    channels
}

impl FixtureBoard {
    /// The fixture's stand-in for what core links: a project's are its group's (pm-velocity's for VEL, pm-pointman's
    /// for MB).
    pub(crate) fn fixture_project_channels(&self, key: &str) -> Vec<Channel> {
        let group = match key {
            "VEL" => "pm-velocity",
            "MB" => "pm-pointman",
            _ => return vec![],
        };
        let ids: Vec<&str> = self.groups.iter().filter(|g| g.name == group).flat_map(crate::sidebar_groups::ids).collect();
        listed(self.channels.iter().filter(|c| ids.contains(&c.id.as_str())).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, from};

    #[test]
    fn a_projects_channels_are_asked_by_its_id_or_its_key() {
        assert_eq!(request("VEL", None), json!({"item": {"name": "VEL"}, "kind": "KIND_CHANNEL", "archived": false, "page": {"limit": 200}}));
        assert_eq!(request("project_9", Some("x"))["item"], json!({"id": "project_9"}));
        assert_eq!(request("project_9", Some("x"))["page"], json!({"limit": 200, "after": "x"}));
    }

    #[test]
    fn they_are_listed_open_each_once_the_newest_first() {
        let c = |id: &str, at: &str| -> Channel { from(json!({"id": id, "kind": "KIND_CHANNEL", "name": id, "lastPostAt": at})) };
        let dm: Channel = from(json!({"id": "ch_4", "kind": "KIND_DM"}));
        let archived: Channel = from(json!({"id": "ch_5", "kind": "KIND_CHANNEL", "archivedAt": "2026-11-02T00:00:00Z"}));
        let old = c("ch_1", "2026-11-01T00:00:00Z");
        let got = listed(vec![old.clone(), c("ch_2", "2026-11-03T00:00:00Z"), dm, archived, old]);
        assert_eq!(got.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ch_2", "ch_1"]);
    }

    #[test]
    fn the_fixture_has_a_projects_by_its_key_and_none_for_the_rest() {
        let b = FixtureBoard::new();
        let got = b.project_channels("VEL").expect("the fixture answers at once");
        assert!(got.iter().any(|c| c.id == "ch_28818"), "Planning is VEL's");
        assert!(got.iter().all(|c| !is_dm(c)));
        assert_eq!(b.project_channels("NONE"), Some(vec![]));
    }
}
