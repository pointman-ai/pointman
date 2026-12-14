//! The fixture's account, devices, machines and extensions, for Settings: made up, in the shapes core sends.

use serde_json::json;

use crate::writes::Back;
use crate::{Connection, Device, Extension, FixtureBoard, Machine, Member, Node, from, pb};

pub fn profile() -> Member {
    from(json!({"id": "mem_2", "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs",
                "description": "Builds Pointman", "role": "ROLE_OWNER", "online": true}))
}

pub fn connection() -> Connection {
    Connection { board: "https://pointman.ai".into(), live: true, core_version: Some("0.9.3".into()) }
}

pub fn devices() -> Vec<Device> {
    let d = |id: &str, label: &str, name: &str, kind: &str, state: &str, fp: &str, current: bool| -> Device {
        from(json!({"id": id, "label": label, "name": name, "kind": kind, "state": state, "fingerprint": fp,
                    "current": current, "createdAt": "2026-10-01T10:00:00Z", "key": "BAAA"}))
    };
    let mut phone = d("dev_12", "James's iPhone", "iphone", "KIND_MOBILE", "STATE_JOINED", "9F8E-7D6C-5B4A-3928", false);
    phone.approved_by = Some("1A2B-3C4D-5E6F-7A8B".into());
    vec![
        d("dev_11", "James's Mac mini", "mac-mini", "KIND_DESKTOP", "STATE_ROOT", "1A2B-3C4D-5E6F-7A8B", true),
        phone,
        d("dev_13", "James's iPad", "ipad", "KIND_MOBILE", "STATE_WAITING", "C0FF-EE12-3456-7890", false),
        d("dev_14", "nixos", "nixos", "KIND_MACHINE", "STATE_ROOT", "5A5A-0B0B-C1C1-D2D2", false),
    ]
}

pub fn apps() -> Vec<pb::App> {
    let a = |id: &str, name: &str, used: &str, current: bool, device: bool| -> pb::App {
        from(json!({"id": id, "name": name, "createdAt": "2026-10-01T10:00:00Z", "lastUsedAt": used,
                    "current": current, "device": device}))
    };
    vec![
        a("app_1", "Pointman for Mac", "2026-11-07T08:10:00Z", true, true),
        a("app_2", "Pointman for iPhone", "2026-11-07T07:40:00Z", false, true),
        a("app_3", "pointman CLI on nixos", "2026-11-05T21:00:00Z", false, false),
    ]
}

pub fn nodes() -> Vec<Node> {
    // VEL-105: POINTMAN_NEXT_SCHEDULE=1 (stills): the Air keeps awake on a schedule, weekdays 08:00 to 23:00, so Settings ›
    // Machines shows its Times; off otherwise, as every test has it
    let air_awake = match std::env::var("POINTMAN_NEXT_SCHEDULE").as_deref() {
        Ok("1") => json!({"mode": "MODE_SCHEDULE", "windows": [{"days": ["WEEKDAY_MON", "WEEKDAY_TUE", "WEEKDAY_WED", "WEEKDAY_THU", "WEEKDAY_FRI"], "from": "08:00", "to": "23:00"}]}),
        _ => json!({"mode": "MODE_OFF"}),
    };
    vec![
        from(json!({"id": "node_1", "name": "mac-m4", "machine": {"id": "machine_1", "name": "mac-m4"},
            "platform": "macos-arm64", "version": "0.4.12", "online": true, "lastSeenAt": "2026-11-07T08:10:00Z",
            "diskFreeGb": 19.4, "via": "VIA_STREAM", "kinds": ["node_ping", "spawn", "wake", "terminal.open", "resolve_render", "node.settings.update"],
            "settings": {"keepAwake": {"mode": "MODE_WORKING"}}, "settingsVersion": "v3",
            "usage": [
                {"who": "vel29-term2", "agent": true, "ramMb": 2140.0, "procs": 14, "top": [{"name": "rustc", "mb": 1210.0}, {"name": "claude", "mb": 520.0}], "scratchMb": 4300.0},
                {"who": "vel29-term2-machines", "agent": true, "ramMb": 1820.0, "procs": 9, "top": [{"name": "rustc", "mb": 990.0}], "scratchMb": 0.0},
                {"who": "vel29-term2-pinned", "agent": true, "ramMb": 1610.0, "procs": 8, "top": [{"name": "cargo", "mb": 700.0}]},
                {"who": "velocity", "agent": true, "ramMb": 640.0, "procs": 3, "top": [{"name": "claude", "mb": 480.0}], "scratchMb": 12000.0, "scratchPartial": true},
                {"who": "airlane", "agent": true, "ramMb": 410.0, "procs": 2},
                {"who": "james-zsh", "agent": false, "ramMb": 96.0, "procs": 1}],
            "extensions": [{"id": "desktop", "version": "0.9.1", "state": "running"},
                           {"id": "browser", "version": "0.6.0", "state": "running"},
                           {"id": "resolve", "version": "0.12.0", "state": "failed"}],
            "sessions": [{"agent": {"id": "mem_21030", "name": "vel29-settings"}, "state": "STATE_WORKING"},
                         {"agent": {"id": "mem_21029", "name": "vel29-term"}, "state": "STATE_WORKING"}],
            "awake": {"holding": true, "mode": "MODE_WORKING", "why": "2 agent runs"}})),
        from(json!({"id": "node_2", "name": "jamess-macbook-air",
            "machine": {"id": "machine_16530", "name": "jamess-macbook-air"},
            "platform": "macos-arm64", "version": "0.4.12", "online": true, "lastSeenAt": "2026-11-07T08:09:00Z",
            "diskFreeGb": 41.0, "via": "VIA_STREAM", "kinds": ["node_ping", "terminal.open", "node.settings.update"],
            "settings": {"keepAwake": air_awake}, "settingsVersion": "v1",
            "extensions": [{"id": "desktop", "version": "0.9.1", "state": "running"}],
            "awake": {"holding": false, "mode": "MODE_OFF", "why": "Off: the Mac decides",
                      "hint": "A closed lid on battery sleeps whatever this says."}})),
        from(json!({"id": "node_3", "name": "nixos", "machine": {"id": "machine_3", "name": "nixos"},
            "platform": "linux-x86_64", "version": "0.4.11", "online": false, "lastSeenAt": "2026-11-06T22:10:00Z",
            "diskFreeGb": 220.0, "via": "VIA_STREAM", "kinds": ["node_ping", "terminal.open"],
            "extensions": [{"id": "browser", "version": "0.6.0", "state": "off"}]})),
    ]
}

pub fn machine_keys() -> Vec<Machine> {
    let m = |id: &str, name: &str, state: &str, fp: &str| -> Machine {
        let mut k = json!({"id": id, "name": name, "state": state, "fingerprint": fp});
        // you approved the two Macs' keys: their settings are yours to change (Keep awake)
        if state == "STATE_APPROVED" {
            k["approvedBy"] = json!({"id": "mem_1", "name": "james"});
        }
        from(k)
    };
    let mut nixos = m("machine_3", "nixos", "STATE_CHANGED", "77AA-1234-BEEF-0042");
    nixos.approved_fingerprint = Some("5A5A-0B0B-C1C1-D2D2".into());
    vec![
        m("machine_1", "mac-m4", "STATE_APPROVED", "AB12-CD34-EF56-7890"),
        m("machine_16530", "jamess-macbook-air", "STATE_APPROVED", "1122-3344-5566-7788"),
        nixos,
        m("machine_9", "studio", "STATE_PENDING", "DEAD-BEEF-0000-1111"),
    ]
}

/// The workspace's Traces kept for: a new workspace's.
pub const TRACE_DAYS: i32 = 90;

/// What a change to Traces kept for that core turned down says first, then core's words (Swift shows core's alone,
/// under the row).
pub const TRACES_REFUSED: &str = "Couldn't change Traces kept for";
/// Why one who isn't the workspace's owner or an admin can't change it (Swift's footer for them).
pub const TRACES_NOT_YOURS: &str = "The workspace's owners and admins change it";

/// The fixture's workspace, as GetWorkspace has it: its Traces kept for and your role in it. You're its owner (as the
/// fixture's profile always was: Machines' Open terminal is an owner's) unless a test makes you a member (`role`).
#[derive(Debug)]
pub struct FixtureWorkspace {
    pub trace_days: i32,
    pub role: pb::member::Role,
}

impl Default for FixtureWorkspace {
    fn default() -> Self {
        FixtureWorkspace { trace_days: TRACE_DAYS, role: pb::member::Role::ROLE_OWNER }
    }
}

impl FixtureWorkspace {
    /// The workspace's owners and admins change it (Swift's `TraceKeep.canChange`).
    pub fn owns(&self) -> bool {
        matches!(self.role, pb::member::Role::ROLE_OWNER | pb::member::Role::ROLE_ADMIN)
    }

    /// You, with your role in it.
    pub(crate) fn me(&self, mut me: Member) -> Member {
        me.role = self.role.into();
        me
    }
}

impl FixtureBoard {
    /// Traces kept for changed (`Board::set_trace_days`): at once, then core (`acts`); one core turns down goes back
    /// at the app's next look, unless it's been changed since.
    pub(crate) fn write_trace_days(&mut self, days: i32) -> Result<(), String> {
        if !self.workspace.owns() {
            return Err(TRACES_NOT_YOURS.into());
        }
        if days < 0 {
            return Err("Traces are kept a number of days, or for good (0)".into());
        }
        let was = self.workspace.trace_days;
        if was == days {
            return Ok(());
        }
        self.workspace.trace_days = days;
        self.changes += 1;
        self.answer(format!("UpdateWorkspace traceDays={days}"), Some(Back::TraceDays { was, now: days }), TRACES_REFUSED);
        Ok(())
    }

    /// VEL-105 step 5: Share panes with my other devices, as core's UpdateDevice: shown at once, put back at the app's
    /// next look if core turns it down (unless it's been changed since). No device listed: nothing to change.
    pub(crate) fn write_share_panes(&mut self, on: bool) -> Result<(), String> {
        let Some(was) = self.shares_panes else { return Err("Core doesn't list this Mac's device yet.".into()) };
        if was == on {
            return Ok(());
        }
        self.shares_panes = Some(on);
        self.changes += 1;
        self.answer(format!("UpdateDevice shares={on}"), Some(Back::Shares { now: on }), crate::SHARE_PANES_REFUSED);
        Ok(())
    }
}

/// The vault, as ListSecrets has it: every field core sends filled (who may use each, its machines, versions and
/// uses), so Settings is seen to show only names, kinds, who may use each, its last use and expiry. Never a value: core
/// has none.
pub fn secrets() -> Vec<pb::Secret> {
    let by = |name: &str| json!({"id": format!("mem_{}", name.len()), "name": name});
    let on = |name: &str| json!({"id": format!("machine_{}", name.len()), "name": name});
    vec![
        from(json!({"name": "GRAFANA_API_KEY", "id": "secret_41", "note": "Grafana Cloud, read only", "kind": "KIND_VALUE",
            "createdBy": by("james"), "createdAt": "2026-10-02T09:00:00Z", "version": 3, "expired": false,
            "access": [by("velocity"), by("vel29-trace")], "machines": [on("mac-m4"), on("nixos")],
            "versions": [{"id": "sec_903", "secret": {"name": "GRAFANA_API_KEY"}, "version": 3, "storedBy": by("james"),
                          "machine": on("mac-m4"), "at": "2026-11-01T10:00:00Z", "status": "STATUS_READY"}],
            "log": [{"action": "ACTION_RUN", "version": 3, "by": by("velocity"), "machine": on("mac-m4"),
                     "detail": "curl -H @grafana.hdr https://grafana.example/api", "at": "2026-11-07T07:55:00Z"}]})),
        from(json!({"name": "rota.work", "id": "secret_52", "note": "The rota's sign-in, for the rota extension", "kind": "KIND_ENV",
            "keys": ["ROTA_USER", "ROTA_PASSWORD"], "createdBy": by("airlane"), "createdAt": "2026-10-20T12:00:00Z",
            "version": 1, "expiresAt": "2026-12-31T23:59:00Z", "expired": false, "access": [by("airlane")],
            "machines": [on("jamess-macbook-air")],
            "log": [{"action": "ACTION_SAVED", "version": 1, "by": by("airlane"), "machine": on("jamess-macbook-air"),
                     "detail": "~/rota/.env", "at": "2026-10-20T12:00:00Z"}]})),
        from(json!({"name": "YOUTUBE_OAUTH", "id": "secret_60", "kind": "KIND_FILE", "createdBy": by("james"),
            "createdAt": "2026-09-01T08:00:00Z", "version": 2, "expiresAt": "2026-11-01T00:00:00Z", "expired": true,
            "access": [by("james")], "machines": [on("mac-m4")]})),
        from(json!({"name": "NEW_TOKEN", "id": "secret_61", "kind": "KIND_UNSPECIFIED", "createdBy": by("james"),
            "createdAt": "2026-11-07T08:00:00Z", "access": [by("james")],
            "versions": [{"id": "sec_990", "secret": {"name": "NEW_TOKEN"}, "version": 1, "status": "STATUS_READING"}]})),
    ]
}

/// VEL-130: `n` secrets for `/secrets list`'s rows: the four above, then made-up ones used by up to five people at
/// times before now (a few never), an .env, a file, and one no machine can open yet. Never a value.
pub fn vault(n: usize) -> Vec<pb::Secret> {
    const NAMES: [&str; 36] = ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GITHUB_TOKEN", "LINEAR_API_KEY", "SLACK_WEBHOOK_URL",
        "STRIPE_TEST_KEY", "AWS_ACCESS_KEY_ID", "CLOUDFLARE_API_TOKEN", "SENTRY_DSN", "POSTHOG_KEY", "ELEVENLABS_API_KEY",
        "YOUTUBE_API_KEY", "FIGMA_TOKEN", "NOTION_TOKEN", "VERCEL_TOKEN", "FLY_API_TOKEN", "DOCKERHUB_TOKEN", "NPM_TOKEN",
        "PYPI_TOKEN", "APPLE_APP_PASSWORD", "TESTFLIGHT_KEY", "GOOGLE_OAUTH_CLIENT", "GMAIL_APP_PASSWORD", "TWILIO_AUTH_TOKEN",
        "RESEND_API_KEY", "SUPABASE_SERVICE_KEY", "DATABASE_URL", "REDIS_URL", "S3_BACKUP_KEY", "HETZNER_TOKEN",
        "TAILSCALE_AUTHKEY", "SPACESHEEP_KEY", "TIKTOK_CLIENT_SECRET", "DEEPGRAM_KEY", "REPLICATE_TOKEN", "mac-m4.ssh"];
    const WHO: [&[&str]; 5] = [&["james"], &["james", "velocity"], &["velocity", "airlane"], &["james", "loupe", "airlane", "dd-files", "shipwright"], &["loupe"]];
    let now = crate::unix_now();
    let mut out = secrets();
    out.extend(NAMES.iter().enumerate().map(|(i, name)| {
        let who: Vec<_> = WHO[i % WHO.len()].iter().map(|h| json!({"id": format!("mem_{}", h.len()), "name": h})).collect();
        let (kind, machines) = match i {
            35 => ("KIND_FILE", json!([{"id": "machine_1", "name": "mac-m4"}])),
            i if i % 13 == 6 => ("KIND_UNSPECIFIED", json!([])),
            i if i % 9 == 4 => ("KIND_ENV", json!([{"id": "machine_1", "name": "mac-m4"}])),
            _ => ("KIND_VALUE", json!([{"id": "machine_1", "name": "mac-m4"}, {"id": "machine_3", "name": "nixos"}])),
        };
        let at = crate::iso(now - 600 - i as i64 * 5_400);
        let log = if i % 4 == 3 { json!([]) } else { json!([{"action": "ACTION_RUN", "by": who[i % who.len()], "at": at}]) };
        from(json!({"name": name, "id": format!("secret_{}", 100 + i), "kind": kind, "access": who, "machines": machines, "log": log}))
    }));
    out.truncate(n);
    out
}

pub fn extensions() -> Vec<Extension> {
    let on = |node: &str, machine: &str, state: &str, version: &str| {
        let id = match machine {
            "mac-m4" => "machine_1",
            "jamess-macbook-air" => "machine_16530",
            _ => "machine_3",
        };
        json!({"node": {"id": node}, "machine": {"id": id, "name": machine}, "state": state, "version": version})
    };
    // EXT-213: POINTMAN_NEXT_PANE_MACHINES=1 (stills): triage runs on the m4 and the Air too, so its pane asks which machine
    let mut triage_on = vec![on("node_3", "nixos", "running", "0.2.0")];
    if std::env::var("POINTMAN_NEXT_PANE_MACHINES").as_deref() == Ok("1") {
        triage_on.splice(0..0, [on("node_1", "mac-m4", "running", "0.2.0"), on("node_2", "jamess-macbook-air", "running", "0.2.0")]);
    }
    vec![
        from(json!({"id": "github", "name": "GitHub", "version": "1", "summary": "Pull requests, issues and checks in threads",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_CORE", "state": "STATE_READY",
            "adds": ["ADDS_COMMANDS", "ADDS_LINKS", "ADDS_EVENTS"],
            "signIn": {"per": "PER_WORKSPACE", "signedIn": true}})),
        from(json!({"id": "desktop", "name": "Desktop", "version": "0.9.1", "summary": "Drive a machine's apps",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "adds": ["ADDS_COMMANDS", "ADDS_TOOLS"],
            "nodes": [on("node_1", "mac-m4", "running", "0.9.1"), on("node_2", "jamess-macbook-air", "running", "0.9.1")]})),
        from(json!({"id": "resolve", "name": "DaVinci Resolve", "version": "0.12.0", "summary": "Edit timelines from a thread",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "adds": ["ADDS_COMMANDS", "ADDS_TOOLS"], "nodes": [on("node_1", "mac-m4", "failed", "0.12.0")]})),
        from(json!({"id": "linear", "name": "Linear", "version": "", "summary": "Issues and projects",
            "kind": "KIND_MCP", "runsIn": "RUNS_IN_NODE", "state": "STATE_NEEDS_SIGN_IN", "adds": ["ADDS_MCP"],
            "signIn": {"per": "PER_PERSON", "signedIn": false}})),
        from(json!({"id": "spacesheep", "name": "Spacesheep", "version": "0.9.4", "summary": "Publish pages",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "adds": ["ADDS_COMMANDS", "ADDS_ACCOUNTS"], "nodes": [on("node_1", "mac-m4", "running", "0.9.4")]})),
        // VEL-203: panes picked by hand (What goes here?'s rows): release's (open as pane_6), triage's on nixos; release's notes
        // open only for a release, and no node runs clock now
        from(json!({"id": "release", "name": "Release", "version": "0.4.0", "summary": "Releases and their checks",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_COMMANDS"],
            "nodes": [on("node_1", "mac-m4", "running", "0.4.0")],
            "panes": [{"id": "release", "title": "Release", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU", "OPENS_COMMAND"]},
                      {"id": "notes", "title": "Release notes", "format": "FORMAT_BLOCKS", "opens": ["OPENS_COMMAND"]}]})),
        from(json!({"id": "triage", "name": "Triage", "version": "0.2.0", "summary": "The issue queue",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_COMMANDS"],
            "nodes": triage_on,
            "panes": [{"id": "triage", "title": "Issue queue", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}]})),
        from(json!({"id": "clock", "name": "Clock", "version": "0.1.0", "summary": "The time where each machine is",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_COMMANDS"],
            "nodes": [on("node_1", "mac-m4", "off", "0.1.0")],
            "panes": [{"id": "clock", "title": "Clock", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}]})),
        from(json!({"id": "claude", "name": "Claude Code", "version": "", "summary": "The harness agents run on",
            "kind": "KIND_HARNESS", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "nodes": [on("node_1", "mac-m4", "installed", "2.4.1"), on("node_3", "nixos", "installed", "2.4.0")]})),
        from(json!({"id": "cve", "name": "CVE findings", "version": "0.14.1", "summary": "How agents handle the CVE tracker",
            "kind": "KIND_BEHAVIOUR", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_GUIDANCE"],
            "agents": [{"id": "mem_20805", "name": "velocity"}]})),
        from(json!({"id": "elevenlabs", "name": "ElevenLabs", "version": "0.3.0", "summary": "Voices, transcripts, clean audio",
            "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "adds": ["ADDS_COMMANDS"]})),
        from(json!({"id": "reviewer", "name": "Reviewer", "version": "1.2.0", "summary": "An agent that reviews pull requests",
            "kind": "KIND_PROFILE", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_AGENT"],
            "nodes": [on("node_1", "mac-m4", "running", "1.2.0")], "agents": [{"id": "mem_30", "name": "shipwright"}]})),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn owner() -> FixtureBoard {
        let mut b = FixtureBoard::new();
        b.workspace.role = pb::member::Role::ROLE_OWNER;
        b
    }

    #[test]
    fn a_member_reads_traces_kept_for_and_cant_change_it() {
        let mut b = FixtureBoard::new();
        assert_eq!(b.owns_workspace(), Some(true), "its owner by default (James's workspace)");
        b.workspace.role = pb::member::Role::ROLE_MEMBER;
        assert_eq!((b.trace_days(), b.owns_workspace()), (Some(TRACE_DAYS), Some(false)), "a member");
        assert_eq!(b.profile().unwrap().role, pb::member::Role::ROLE_MEMBER, "and the account says so");
        assert_eq!(b.set_trace_days(365), Err(TRACES_NOT_YOURS.into()));
        assert_eq!((b.trace_days(), b.acts().len()), (Some(TRACE_DAYS), 0), "nothing changed, nothing asked");
        b.workspace.role = pb::member::Role::ROLE_ADMIN;
        assert_eq!(b.owns_workspace(), Some(true), "an admin changes it too, as Swift's canChange");
    }

    #[test]
    fn an_owners_change_shows_at_once_and_core_hears_it() {
        let mut b = owner();
        assert_eq!(b.profile().unwrap().role, pb::member::Role::ROLE_OWNER);
        let before = b.version();
        b.set_trace_days(365).unwrap();
        assert_eq!(b.trace_days(), Some(365), "at once");
        assert!(b.version() > before, "the screens draw it again");
        b.set_trace_days(0).unwrap();
        assert_eq!(b.trace_days(), Some(0), "0: for good, as itself");
        b.set_trace_days(0).unwrap();
        assert_eq!(b.acts(), ["UpdateWorkspace traceDays=365", "UpdateWorkspace traceDays=0"], "again as it is: nothing asked");
        assert!(b.set_trace_days(-1).is_err());
        assert_eq!(b.acts().len(), 2);
        assert!(b.take_refused().is_empty(), "core took them");
        assert_eq!(b.trace_days(), Some(0));
    }

    #[test]
    fn a_change_core_turns_down_goes_back_at_the_next_look_saying_why() {
        let mut b = owner();
        b.refuse_writes(Some("not yours to change"));
        b.set_trace_days(30).unwrap();
        assert_eq!(b.trace_days(), Some(30), "shown at once, before core's answer");
        let before = b.version();
        assert_eq!(b.take_refused(), ["Couldn't change Traces kept for: not yours to change"]);
        assert_eq!(b.trace_days(), Some(TRACE_DAYS), "put back");
        assert!(b.version() > before, "drawn again");
        assert!(b.take_refused().is_empty(), "said once");
    }

    #[test]
    fn a_turned_down_change_changed_again_since_is_left_as_it_is_now() {
        let mut b = owner();
        b.refuse_writes(Some("offline"));
        b.set_trace_days(365).unwrap();
        b.refuse_writes(None);
        b.set_trace_days(0).unwrap();
        assert!(b.take_refused().is_empty(), "nothing put back, so nothing said");
        assert_eq!(b.trace_days(), Some(0), "the later change stands");
        assert_eq!(b.acts(), ["UpdateWorkspace traceDays=365", "UpdateWorkspace traceDays=0"]);
    }
}
