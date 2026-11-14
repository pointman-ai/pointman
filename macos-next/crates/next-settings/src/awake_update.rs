//! VEL-105 step 7 (dd-machines): Settings › Machines' "Update <machine>'s node", for a machine whose node is too old to
//! change keep awake from here (KeepAwakeViews.swift's updateRow): Machines' fix for its node (next_board::health_fix),
//! shown only to whoever may do it (Swift's canFix: the workspace's owners and admins), with its words under it while
//! it runs ("Updating…", then "Done" or what went wrong). Anyone else sees the version it runs, as Swift.

use gpui::Context;
use next_board::Board;
use next_board::health_fix::{self, Fix};

use crate::SettingsView;

/// The row's id
pub const UPDATE: &str = "machines.update";

/// Each machine's node update you may do: its fix, and its line ("0.4.11 → 0.4.12, then a restart").
pub fn of(board: &dyn Board) -> Vec<(Fix, String)> {
    let Some(health) = board.health() else { return vec![] };
    let (me, owns) = (board.me(), board.owns_workspace() == Some(true));
    next_board::awake::machines(&board.nodes()).iter().filter_map(|m| health_fix::node_update(&health, m, &me, owns)).collect()
}

impl SettingsView {
    /// Return (or a click) on "Update <machine>'s node": its fix starts, unless it's under way. False: not that row.
    pub(crate) fn update_node(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if id != UPDATE {
            return false;
        }
        let Some(machine) = crate::awake::shown(&self.data) else { return false };
        let Some((fix, _)) = self.data.node_updates.iter().find(|(f, _)| f.machine == machine).cloned() else { return false };
        // a write that's held says so in the window's status line (the board's refused lines)
        let _ = self.board.borrow_mut().fix_health(vec![fix]);
        self.read_board();
        self.rebuild(false);
        self.reveal();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use next_board::{Board, FixtureBoard, pb};

    use super::*;
    use crate::rows::{Data, Kind, Row};

    fn page(b: &FixtureBoard, machine: &str) -> Vec<Row> {
        let data = Data::of(b);
        let mut out = vec![];
        crate::awake::page(&data, machine, true, &mut out);
        out
    }

    fn action(rows: &[Row]) -> Option<(String, Option<String>)> {
        rows.iter().find(|r| r.id.as_deref() == Some(UPDATE)).and_then(|r| match &r.kind {
            Kind::Action { title, detail, .. } => Some((title.clone(), detail.clone())),
            _ => None,
        })
    }

    fn lines(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .flat_map(|r| match &r.kind {
                Kind::Info { lines, .. } => lines.clone(),
                _ => vec![],
            })
            .collect()
    }

    /// nixos's node is too old to change keep awake (the fixture's has no settings), and needs an update: its owner
    /// can do it from here, and sees its words while it runs; a member sees the version it runs.
    #[test]
    fn a_node_too_old_for_keep_awake_offers_its_update_to_whoever_may_do_it() {
        let mut b = FixtureBoard::new();
        b.fixes.takes = Duration::from_secs(3600);
        let rows = page(&b, "nixos");
        assert_eq!(action(&rows), Some(("Update nixos's node".to_string(), Some("0.4.11 → 0.4.12, then a restart".to_string()))));
        assert!(lines(&rows).iter().all(|l| !l.contains("not in Pointman Next yet") && !l.starts_with("It runs")), "{:?}", lines(&rows));
        // its fix: as Machines', on the fixture
        b.fix_health(vec![Data::of(&b).node_updates[0].0.clone()]).unwrap();
        assert_eq!(b.fixes.asked.len(), 2, "its update and its restart");
        assert_eq!(action(&page(&b, "nixos")).and_then(|a| a.1).as_deref(), Some("Updating…"));
        b.fixes.takes = Duration::ZERO;
        assert_eq!(action(&page(&b, "nixos")).and_then(|a| a.1).as_deref(), Some("It didn't work"), "nixos is offline: the fixture's fail");
        // a member: the version it runs, no update
        b.workspace.role = pb::member::Role::ROLE_MEMBER;
        let rows = page(&b, "nixos");
        assert_eq!(action(&rows), None);
        assert!(lines(&rows).contains(&"It runs v0.4.11.".to_string()), "{:?}", lines(&rows));
        // a machine whose node can change it has no such row
        b.workspace.role = pb::member::Role::ROLE_OWNER;
        assert_eq!(action(&page(&b, "mac-m4")), None);
    }
}
