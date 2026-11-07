//! The fixture's account, devices, machines and extensions, for Settings: made up, in the shapes core sends.

use serde_json::json;

use crate::{Connection, Device, Extension, Machine, Member, Node, from, pb};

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
    vec![
        from(json!({"id": "node_1", "name": "mac-m4", "machine": {"id": "machine_1", "name": "mac-m4"},
            "platform": "macos-arm64", "version": "0.4.12", "online": true, "lastSeenAt": "2026-11-07T08:10:00Z",
            "diskFreeGb": 19.4, "via": "VIA_STREAM", "kinds": ["node_ping", "spawn", "wake", "terminal.open", "resolve_render"],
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
            "diskFreeGb": 41.0, "via": "VIA_STREAM", "kinds": ["node_ping", "terminal.open"],
            "extensions": [{"id": "desktop", "version": "0.9.1", "state": "running"}],
            "awake": {"holding": false, "mode": "MODE_OFF", "why": "Off: the Mac decides",
                      "hint": "A closed lid on battery sleeps whatever this says"}})),
        from(json!({"id": "node_3", "name": "nixos", "machine": {"id": "machine_3", "name": "nixos"},
            "platform": "linux-x86_64", "version": "0.4.11", "online": false, "lastSeenAt": "2026-11-06T22:10:00Z",
            "diskFreeGb": 220.0, "via": "VIA_STREAM", "kinds": ["node_ping", "terminal.open"],
            "extensions": [{"id": "browser", "version": "0.6.0", "state": "off"}]})),
    ]
}

pub fn machine_keys() -> Vec<Machine> {
    let m = |id: &str, name: &str, state: &str, fp: &str| -> Machine {
        from(json!({"id": id, "name": name, "state": state, "fingerprint": fp}))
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

/// The vault, as ListSecrets has it: every field core sends filled (who may use each, its machines, versions and
/// uses), so Settings is seen to show only names, kinds and expiry. Never a value: core has none.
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

pub fn extensions() -> Vec<Extension> {
    let on = |node: &str, machine: &str, state: &str, version: &str| {
        let id = match machine {
            "mac-m4" => "machine_1",
            "jamess-macbook-air" => "machine_16530",
            _ => "machine_3",
        };
        json!({"node": {"id": node}, "machine": {"id": id, "name": machine}, "state": state, "version": version})
    };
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
        from(json!({"id": "claude", "name": "Claude Code", "version": "", "summary": "The coding client agents run on",
            "kind": "KIND_CLIENT", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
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
