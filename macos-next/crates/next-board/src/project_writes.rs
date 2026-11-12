//! A project's Archive and Restore (VEL-104; MB-537), as the Swift app does them (ProjectPane.swift's ArchiveConfirm and
//! ArchivedBanner): ArchiveProject {project} after asking ("Archive MB?"): it leaves the project lists, task search and
//! auto mode, and stays readable by its key until it's restored (RestoreProject {project}). Shown at once; one core
//! turns down is put back, its line in `take_refused`.
//!
//! Its settings (⌘I, ProjectSettingsView): Auto mode, core's `auto` (MB-526): when a task's blockers are all done, its
//! agent is told to start it. UpdateProject {project, changes: {auto}, update_mask: "auto"}, at once, back if refused.

use serde_json::{Value, json};

use crate::writes::Back;
use crate::{FixtureBoard, Project};

pub const CONFIRM: &str = "It leaves the project lists, task search and auto mode until you restore it.";

pub fn ask(key: &str) -> String {
    format!("Archive {key}?")
}

pub fn archived_line(key: &str) -> String {
    format!("Archived {key}. Restore brings it back.")
}

pub fn restored_line(key: &str) -> String {
    format!("Restored {key}")
}

pub fn refused(key: &str, archive: bool) -> String {
    if archive { format!("Couldn't archive {key}") } else { format!("Couldn't restore {key}") }
}

pub fn method(archive: bool) -> &'static str {
    if archive { "ArchiveProject" } else { "RestoreProject" }
}

pub fn request(key: &str) -> Value {
    json!({"project": {"name": key}})
}

/// What Auto mode does, under its switch (ProjectSettingsView.autoLine).
pub const AUTO_LINE: &str = "When all of a task's blockers are done, its agent is told to start it as soon as it has nothing else in progress here.";

pub fn settings_title(name: &str) -> String {
    format!("{name} Settings")
}

pub fn auto_request(key: &str, on: bool) -> Value {
    json!({"project": {"name": key}, "changes": {"auto": on}, "updateMask": "auto"})
}

pub fn auto_refused(key: &str) -> String {
    format!("Couldn't change {key}'s auto mode")
}

/// Whether a project is archived.
pub fn archived(p: &Project) -> bool {
    p.archived_at.as_option().is_some()
}

/// A project as it is once archived (now) or restored.
pub fn with_archive(p: &Project, archive: bool, now: i64) -> Project {
    let mut p = p.clone();
    p.archived_at = if archive { buffa_types::google::protobuf::Timestamp { seconds: now, ..Default::default() }.into() } else { Default::default() };
    p
}

impl FixtureBoard {
    pub(crate) fn write_archive_project(&mut self, key: &str, archive: bool) -> Result<(), String> {
        let at = self.projects.iter().position(|p| p.key == key || p.id == key).ok_or("That project isn't on this board")?;
        let was = self.projects[at].clone();
        if archived(&was) == archive {
            return Ok(());
        }
        let made = with_archive(&was, archive, crate::unix_now());
        self.projects[at] = made.clone();
        self.changes += 1;
        let line = refused(&was.key, archive);
        self.answer(format!("{} {}", method(archive), was.key), Some(Back::Project { was: Box::new(was), made: Box::new(made) }), &line);
        Ok(())
    }

    pub(crate) fn write_auto(&mut self, key: &str, on: bool) -> Result<(), String> {
        let at = self.projects.iter().position(|p| p.key == key || p.id == key).ok_or("That project isn't on this board")?;
        let was = self.projects[at].clone();
        if was.auto == on {
            return Ok(());
        }
        let mut made = was.clone();
        made.auto = on;
        self.projects[at] = made.clone();
        self.changes += 1;
        let line = auto_refused(&was.key);
        self.answer(format!("UpdateProject {} auto={on}", was.key), Some(Back::Project { was: Box::new(was), made: Box::new(made) }), &line);
        Ok(())
    }

    /// A project's change back, unless changed since.
    pub(crate) fn put_back_project(&mut self, was: Project, made: Project) -> bool {
        let Some(p) = self.projects.iter_mut().find(|p| p.id == made.id) else { return false };
        if *p != made {
            return false;
        }
        *p = was;
        self.changes += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    #[test]
    fn archive_and_restore_show_at_once_and_a_refusal_puts_it_back() {
        let mut b = FixtureBoard::new();
        b.archive_project("GTM", true).unwrap();
        assert!(b.projects().iter().any(|p| p.key == "GTM" && archived(p)));
        b.archive_project("GTM", false).unwrap();
        assert!(b.projects().iter().any(|p| p.key == "GTM" && !archived(p)));
        assert_eq!(b.acts(), ["ArchiveProject GTM", "RestoreProject GTM"]);
        b.refuse_writes(Some("no"));
        b.archive_project("MB", true).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't archive MB: no"]);
        assert!(b.projects().iter().any(|p| p.key == "MB" && !archived(p)), "open again");
        assert_eq!(request("MB"), json!({"project": {"name": "MB"}}));
    }

    #[test]
    fn auto_mode_flips_at_once() {
        let mut b = FixtureBoard::new();
        let was = b.projects().iter().find(|p| p.key == "VEL").map(|p| p.auto).unwrap();
        b.set_project_auto("VEL", !was).unwrap();
        assert_eq!(b.projects().iter().find(|p| p.key == "VEL").map(|p| p.auto), Some(!was));
        assert_eq!(b.acts(), [format!("UpdateProject VEL auto={}", !was)]);
        assert_eq!(auto_request("VEL", true)["updateMask"], "auto");
    }
}
