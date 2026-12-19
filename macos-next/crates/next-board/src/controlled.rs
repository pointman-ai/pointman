//! This Mac controlled from another device (EXT-60): the grants the banner shows, as the Mac app's `ControlledHere`
//! keeps them (ios/MessageBoard/Panes/PaneControl.swift). Core sends `pane.controlled {pane, machine, extension, by,
//! device, until}` to every app of the person. The Mac it names shows a banner while a grant holds; another Mac, or a
//! device with no node (no machine here), shows nothing. A grant ends when `until` passes or a `pane.controlled` with
//! none comes. Core names the machine by its name only (src/messageboard/typed/events.py), so that's what's matched,
//! with its id as well should one come. Stop ends a grant on core (`Board::stop_control`, writes.rs).

use crate::pb;

/// One grant on a machine: who controls which of its panes, from which device, until when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub pane: String,
    /// the machine it names: its name (`mac-m4`), and its id when core sent one
    pub machine: String,
    pub machine_id: String,
    /// the extension whose pane it is (`screen`)
    pub ext: String,
    /// who has it: their handle when the ref names them, and their member id
    pub person: Option<String>,
    pub person_id: Option<String>,
    /// the device they control it from, by its name ("James's iPad")
    pub device: Option<String>,
    /// when it ends (unix seconds)
    pub until: i64,
}

/// The grants heard so far, on any machine; `here` picks this Mac's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Controlled {
    grants: Vec<Grant>,
}

fn some(s: &str) -> Option<String> {
    Some(s.trim()).filter(|s| !s.is_empty()).map(str::to_string)
}

impl Controlled {
    /// One `pane.controlled`: the pane's grant now. It replaces the pane's last one, and with no `until`, or one
    /// that's past, the pane has none.
    pub fn take(&mut self, e: &pb::event::PaneControlled, now: i64) {
        let Some(pane) = e.pane.as_option().and_then(|p| some(&p.id)) else { return };
        self.end(&pane);
        let Some(until) = e.until.as_option().map(|t| t.seconds).filter(|u| *u > now) else { return };
        let machine = e.machine.as_option();
        let by = e.by.as_option();
        self.grants.push(Grant {
            pane,
            machine: machine.and_then(|m| some(&m.name)).unwrap_or_default(),
            machine_id: machine.and_then(|m| some(&m.id)).unwrap_or_default(),
            ext: e.extension.as_option().and_then(|x| some(&x.id)).unwrap_or_else(|| "screen".into()),
            person: by.and_then(|m| some(&m.name)),
            person_id: by.and_then(|m| some(&m.id)),
            device: e.device.as_option().and_then(|d| some(&d.name)),
            until,
        });
    }

    /// No grant heard on any machine (most of the time): nothing to look at.
    pub fn is_empty(&self) -> bool {
        self.grants.is_empty()
    }

    /// The pane's grant is over (Stop, or ended).
    pub fn end(&mut self, pane: &str) {
        self.grants.retain(|g| g.pane != pane);
    }

    /// The pane's grant, if one holds (for Stop to put back should core turn it down).
    pub fn grant(&self, pane: &str) -> Option<Grant> {
        self.grants.iter().find(|g| g.pane == pane).cloned()
    }

    /// A grant back as it was: Stop turned down.
    pub fn put(&mut self, g: Grant) {
        self.end(&g.pane);
        self.grants.push(g);
    }

    /// This Mac's grants that still hold at `now`, the first heard first. `name` is this Mac's machine as its node
    /// names it (agent.toml's `name`); `id`, its id among the workspace's machines, if known. No name: no node here,
    /// never a banner.
    pub fn here(&self, name: Option<&str>, id: Option<&str>, now: i64) -> Vec<&Grant> {
        let Some(name) = name.filter(|n| !n.is_empty()) else { return vec![] };
        let id = id.filter(|i| !i.is_empty());
        self.grants
            .iter()
            .filter(|g| g.until > now && (g.machine == name || id.is_some_and(|i| g.machine_id == i)))
            .collect()
    }

    /// When the first of this Mac's grants ends, for the banner to look again then.
    pub fn next_end(&self, name: Option<&str>, id: Option<&str>, now: i64) -> Option<i64> {
        self.here(name, id, now).iter().map(|g| g.until).min()
    }
}

/// What a grant controls, as the banner names it: the screen's pane controls this Mac; any other pane only its own
/// extension's (EXT-219: the browser's sign-in pane is Pointman's browser, not the Mac).
pub fn what(g: &Grant) -> String {
    match g.ext.as_str() {
        "" | "screen" => "this Mac".into(),
        "browser" => "Pointman's browser".into(),
        ext => format!("Pointman's {ext} pane"),
    }
}

/// The banner window's title for VoiceOver: "This Mac is being controlled", "Pointman's browser is being controlled".
pub fn title(g: &Grant) -> String {
    let what = what(g);
    let mut c = what.chars();
    let first = c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default();
    format!("{first} is being controlled")
}

/// "James is controlling this Mac from James's iPad": their name if it's known, else @handle, else Someone; what's
/// controlled as [`what`] names it.
pub fn words(g: &Grant, name: Option<&str>) -> String {
    let who = name
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .or_else(|| g.person.as_ref().map(|h| format!("@{h}")))
        .unwrap_or_else(|| "Someone".into());
    let what = what(g);
    match g.device.as_deref().filter(|d| !d.is_empty()) {
        Some(device) => format!("{who} is controlling {what} from {device}"),
        None => format!("{who} is controlling {what}"),
    }
}

/// The banner's line: the first grant's words, and how many more there are besides (two panes controlling it).
pub fn line(first: &Grant, name: Option<&str>, others: usize) -> String {
    let w = words(first, name);
    if others > 0 { format!("{w} (and {others} more)") } else { w }
}

/// A `pane.controlled` as core sends it, for the fixture and tests: James controlling `machine`'s `pane` from his iPad
/// until `until` (unix seconds).
pub fn fixture_grant(machine: &str, pane: &str, until: i64) -> pb::event::PaneControlled {
    crate::from(serde_json::json!({"pane": {"id": pane}, "machine": {"name": machine}, "extension": {"id": "screen"},
        "by": {"id": "mem_9", "name": "james"}, "device": {"id": "dev_4", "name": "James's iPad"}, "until": rfc3339(until)}))
}

/// Unix seconds as RFC 3339 in UTC (`2026-11-07T18:00:00Z`), as the API's JSON writes a time.
pub fn rfc3339(t: i64) -> String {
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // days since 1970-01-01 to a civil date (Howard Hinnant's civil_from_days)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// Who has a grant, as a member: by their id, else their handle.
pub fn member<'a>(g: &Grant, members: &'a [pb::Member]) -> Option<&'a pb::Member> {
    members
        .iter()
        .find(|m| g.person_id.as_deref().is_some_and(|id| m.id == id))
        .or_else(|| members.iter().find(|m| g.person.as_deref().is_some_and(|h| m.handle == h)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-11-07T18:00:00Z
    const NOW: i64 = 1_794_074_400;

    /// `pane.controlled` as the API's JSON has it (the Mac app's keys-smoke sends the same)
    fn event(machine: serde_json::Value, pane: &str, until: Option<i64>) -> pb::event::PaneControlled {
        let mut e = json!({"pane": {"id": pane}, "machine": machine, "extension": {"id": "screen"},
            "by": {"id": "mem_9", "name": "james"}, "device": {"id": "dev_4", "name": "James's iPad"}});
        if let Some(u) = until {
            e["until"] = json!(rfc3339(u));
        }
        crate::from(e)
    }

    /// The Mac app's testTheBannerShowsOnlyThisMacsGrants, as its words are.
    #[test]
    fn the_banner_shows_only_this_macs_grants() {
        let mut c = Controlled::default();
        let until = NOW + 3600;
        c.take(&event(json!({"name": "mac-m4"}), "pane_1", Some(until)), NOW);
        assert!(c.here(Some("air"), None, NOW).is_empty(), "another Mac's");
        c.take(&event(json!({"name": "air"}), "pane_31", Some(until)), NOW);
        let here: Vec<&str> = c.here(Some("air"), None, NOW).iter().map(|g| g.pane.as_str()).collect();
        assert_eq!(here, ["pane_31"]);
        let g = c.here(Some("air"), None, NOW)[0].clone();
        assert_eq!(words(&g, Some("James")), "James is controlling this Mac from James's iPad");
        assert_eq!(words(&g, None), "@james is controlling this Mac from James's iPad");
        c.take(&event(json!({"name": "air"}), "pane_31", None), NOW);
        assert!(c.here(Some("air"), None, NOW).is_empty(), "ended: no until");
        c.take(&event(json!({"name": "air"}), "pane_31", Some(until)), NOW);
        assert!(c.here(None, None, NOW).is_empty(), "no node here: never");
    }

    /// EXT-219: the banner names what's controlled: the Mac for the screen's pane, Pointman's browser for its sign-in
    /// pane, else the extension's own pane.
    #[test]
    fn the_banner_names_what_is_controlled() {
        let mut g = Grant { pane: "pane_1058".into(), machine: "mac-m4".into(), machine_id: String::new(), ext: "screen".into(),
            person: Some("james".into()), person_id: None, device: Some("James's MacBook Pro (3)".into()), until: NOW + 60 };
        assert_eq!(words(&g, Some("James")), "James is controlling this Mac from James's MacBook Pro (3)");
        assert_eq!(title(&g), "This Mac is being controlled");
        g.ext = "browser".into();
        assert_eq!(words(&g, Some("James")), "James is controlling Pointman's browser from James's MacBook Pro (3)");
        assert_eq!(title(&g), "Pointman's browser is being controlled");
        g.ext = "cam".into();
        assert_eq!(title(&g), "Pointman's cam pane is being controlled");
    }

    /// Core names the machine by its name; should an id come too (or alone), it's matched against this Mac's id.
    #[test]
    fn this_mac_is_matched_by_its_name_or_its_id() {
        let mut c = Controlled::default();
        c.take(&event(json!({"id": "machine_1", "name": "mac-m4"}), "pane_1", Some(NOW + 60)), NOW);
        c.take(&event(json!({"id": "machine_1"}), "pane_2", Some(NOW + 60)), NOW);
        assert_eq!(c.here(Some("mac-m4"), None, NOW).len(), 1, "by name");
        assert_eq!(c.here(Some("mac-m4"), Some("machine_1"), NOW).len(), 2, "by id too");
        assert!(c.here(Some("air"), Some("machine_16530"), NOW).is_empty());
        assert!(c.here(Some(""), Some("machine_1"), NOW).is_empty(), "no name here: no node, never");
    }

    /// A grant ends when its time is up, without a word from core; one already past isn't kept.
    #[test]
    fn a_grant_ends_on_its_own() {
        let mut c = Controlled::default();
        c.take(&event(json!({"name": "air"}), "pane_31", Some(NOW + 90)), NOW);
        c.take(&event(json!({"name": "air"}), "pane_32", Some(NOW + 30)), NOW);
        c.take(&event(json!({"name": "air"}), "pane_33", Some(NOW - 1)), NOW);
        assert_eq!(c.here(Some("air"), None, NOW).len(), 2, "the past one isn't kept");
        assert_eq!(c.next_end(Some("air"), None, NOW), Some(NOW + 30));
        assert_eq!(c.here(Some("air"), None, NOW + 30).len(), 1);
        assert_eq!(c.next_end(Some("air"), None, NOW + 30), Some(NOW + 90));
        assert!(c.here(Some("air"), None, NOW + 90).is_empty());
        assert_eq!(c.next_end(Some("air"), None, NOW + 90), None);
    }

    /// A pane's new grant replaces its last; the line counts the others.
    #[test]
    fn one_grant_a_pane_and_the_others_counted() {
        let mut c = Controlled::default();
        c.take(&event(json!({"name": "air"}), "pane_31", Some(NOW + 60)), NOW);
        c.take(&event(json!({"name": "air"}), "pane_31", Some(NOW + 600)), NOW);
        c.take(&event(json!({"name": "air"}), "pane_40", Some(NOW + 60)), NOW);
        let here = c.here(Some("air"), None, NOW);
        assert_eq!(here.iter().map(|g| (g.pane.as_str(), g.until)).collect::<Vec<_>>(), [("pane_31", NOW + 600), ("pane_40", NOW + 60)]);
        assert_eq!(line(here[0], Some("James"), here.len() - 1), "James is controlling this Mac from James's iPad (and 1 more)");
        let mut nobody = here[0].clone();
        nobody.person = None;
        nobody.device = None;
        assert_eq!(line(&nobody, None, 0), "Someone is controlling this Mac");
    }

    #[test]
    fn times_are_written_as_the_api_writes_them() {
        assert_eq!(rfc3339(NOW), "2026-11-07T18:00:00Z");
        assert_eq!(rfc3339(NOW + 3599), "2026-11-07T18:59:59Z");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        let g = fixture_grant("air", "pane_31", NOW + 60);
        assert_eq!(g.until.as_option().map(|t| t.seconds), Some(NOW + 60), "and read back");
    }

    /// Who has it: their name from the members, by id, else by handle.
    #[test]
    fn who_has_it_is_found_among_the_members() {
        let members: Vec<pb::Member> = vec![
            crate::from(json!({"id": "mem_9", "handle": "james", "name": "James Briggs"})),
            crate::from(json!({"id": "mem_2", "handle": "loupe", "name": "Loupe"})),
        ];
        let mut c = Controlled::default();
        c.take(&event(json!({"name": "air"}), "pane_31", Some(NOW + 60)), NOW);
        let g = c.here(Some("air"), None, NOW)[0].clone();
        assert_eq!(member(&g, &members).map(|m| m.name.as_str()), Some("James Briggs"));
        let by_handle = Grant { person_id: None, ..g.clone() };
        assert_eq!(member(&by_handle, &members).map(|m| m.name.as_str()), Some("James Briggs"));
        let gone = Grant { person_id: Some("mem_77".into()), person: Some("gone".into()), ..g };
        assert!(member(&gone, &members).is_none());
    }
}
