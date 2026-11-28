# Keep awake on nodes (PRD, MB-761)

James, #pm-wake thread 28894 ([28897]): keep-awake settings in nodes on macOS, nodes in the Mac menu bar, set there,
in the configs or in the app, with the configs as the source of truth and every config defined in protobuf. This is
the builders' copy of the PRD page, https://spacesheep.dev/@james/keep-awake-on-pointman-nodes-prd; keep the two in
step. The research behind it, with a source for every claim, is wakeresearch's notes
(`~/Documents/wake-research.noindex/external.md` on mac-m4).

**In short:** a node keeps its machine awake only as much as its work needs. That's set once, in the machine's
`node.toml`, defined as a proto message; the menu bar, the apps, `pointman config` and agents all write that file.

## Today

| Piece | What it does | Where |
|---|---|---|
| `node.keep_awake` | On: an IOKit `PreventUserIdleSystemSleep` assertion (as `caffeinate -i`) while the node runs. The display still sleeps; closing the lid still does. Off by default | `node/src/awake.rs` (MB-577) |
| Where it's set | `~/.config/pointman/node.toml`, or `pointman config set node.keep_awake true` on that machine; reread every 2 s | `nodetoml.rs` |
| Status | Node health part `node/awake` | health |
| Linux, Windows | Nothing, and says so | |
| Agents mid-turn | Claude Code starts its own `caffeinate -i -t 300` (parent `claude`, under `pointman-node`), so a Mac stays up while a Claude agent is in a turn; other harnesses, extension jobs and waits between wakes get nothing | measured on mac-m4 |
| Menu bar | None; the Mac app runs the node as an SMAppService launch agent | `ThisMacNode.swift` |
| Remote change | None: core never sees `node.toml` | |

mac-m4 sets nothing in `node.toml`; it stays up because its AC power profile says `sleep 0` (battery: `sleep 1`).

## Configs aren't all in proto yet

| Config | Defined in today | In proto? |
|---|---|---|
| `node.toml` | Rust (`nodetoml.rs`, 3 keys), docs in `node/settings.toml` | No |
| `agent.toml`, `node-allow.toml`, `wake.toml` | Rust structs, documented in `node/settings.toml` (97 options, 6 groups) | No |
| App settings `app.*` | `settings/app.toml` (16) | Built, not merged: TYPES-21 (`pmcli/types-21`), in review since 25 Oct |
| Key bindings `app.keys.*` | `keys/keys.toml` | TYPES-21's Binding message |
| The config API | `config.proto`: `Config.values` is a free-form Struct | Envelope only |
| Extension settings | each manifest's `[settings]` (JSON Schema) | Its own schema; stays |

Keep-awake's settings are the first `node.toml` keys defined as proto fields, with TYPES-21's `SettingOptions`
(default, docs, kind) and protovalidate for ranges. The rest of `node.toml` moves in the same step; `agent.toml` and the
app settings follow as their own tasks.

## Reference: what other apps do

| App | Keeps awake by | Battery | Closed lid | What we take |
|---|---|---|---|---|
| Amphetamine (free, last update Nov 2023) | Sessions: indefinite, a duration, until a time, while an app runs, while a file downloads; triggers: display, power, battery, Wi-Fi, app, schedule, idle, CPU | Ends below a level (default 10%) | Yes: a separate root helper (Power Protect, a sudoers drop-in) and Enhancer's 10 s fail-safe | Sessions, a few triggers, the fail-safe |
| KeepingYouAwake (MIT) | Menu bar wrapper around `caffeinate`; URL scheme | Off below a level and in Low Power Mode | Refuses | The battery rule |
| Lungo ($4) | Durations; Shortcuts action, URL scheme, CLI | Off when switching to battery | Refuses | Shortcuts, URL scheme, pause while locked |
| Caffeine | One click toggles a full or empty cup | | | An icon whose shape is the state |
| Belay (new) | Awake only while local coding agents run | | | "While agents work", which the node knows first-hand |
| PowerToys Awake (Windows) | Modes passive, indefinite, timed, until a time | | Can't | Its `settings.json` is the source of truth, as `node.toml` is ours |

Copy: sessions with an end, a battery cut-off that also stops in Low Power Mode, an icon whose shape says the state,
a right-click that toggles at once, `pointman://awake?minutes=30` and a Shortcuts action. Skip: the mouse mover, Drive
Alive, download and DNS triggers.

## What macOS allows

| Power assertion | Keeps awake | Still sleeps for |
|---|---|---|
| `PreventUserIdleSystemSleep` (`caffeinate -i`, the node's) | The system, against idle sleep | Lid close, Apple-menu sleep, low battery, heat |
| `PreventUserIdleDisplaySleep` (`caffeinate -d`) | The display, and so the system | The same |
| `PreventSystemSleep` (`caffeinate -s`) | IOPMLib.h: "not supported in any OS X releases … Do not use it" | |
| `NetworkClientActive` | Awake for remote clients, on power | "May not [be honored] under battery, thermal, or user circumstances" |

- No root is needed to stop idle sleep or to read who holds the Mac awake (`pmset -g assertions`).
- A closed lid on battery needs root: `sudo pmset -a disablesleep 1`, undocumented and sticky (it stays set after its
  setter dies), which is why Amphetamine pairs it with a watchdog. Apple's clamshell mode needs power and an external
  display. Risk: heat in a bag, a flat battery.
- A server Mac's `pmset` settings (never idle-sleep on power, wake for network, restart after a power cut on desktops)
  need root; the node can read them and say what to change.
- The node is a LaunchAgent in the user's session: logging out ends it and its assertion. A locked screen doesn't.

## Design

`node.toml` is the truth. Writers, each checked against the proto:

- **CLI:** `pointman config set node.keep_awake.mode working`.
- **Menu bar:** this Mac through the node's local API (MB-730, a new `node.settings.update` op), no core.
- **Apps:** any machine: `NodeService.UpdateNodeSettings` (update mask, the version it read) → core sends the node a
  `node.settings.update` job → the node checks, writes `node.toml` and answers with what it holds. A sleeping machine
  gets the job when it wakes. Who may: the person who approved the machine's key, and the workspace's owners.
- **Agents:** the tool `keep_awake_session {machine?, hours, why}`, 4 hours at most; never the mode.

The node rereads the file within 2 s, holds or lets go of its assertion (IOKit on a Mac, a logind inhibitor on Linux),
and reports `KeepAwakeStatus` in node health, `node.state`, and to core (`Node.settings`, `Node.awake`, event
`node.updated`). Core keeps a copy, not the truth.

### Modes

| Mode | Holds |
|---|---|
| `off` | Never: macOS decides. The default |
| `working` | While a run, job, call or terminal goes here, and `linger` (10 min) after; every harness, not just Claude |
| `always` | While the node runs (today's `keep_awake = true`) |
| `schedule` | In `windows`, else off |

- **Session:** "keep awake for 2 hours", "until 09:00", "until I turn it off", or "let it sleep for an hour". Written
  to `[keep_awake.session]` with who and why; the node removes it when it ends.
- **Battery:** off unless `on_battery = true`; even then it stops below `stop_below_percent` (20) and in Low Power
  Mode, unless a session was started below that level on purpose.
- **Display:** sleeps unless `display = true`.
- **Closed lid:** macOS sleeps unless it's in clamshell mode; step 4 looks further.

```toml
[keep_awake]
mode = "working"            # off, working, always, schedule
linger = "10m"
on_battery = false
stop_below_percent = 20
display = false

[[keep_awake.windows]]
days = ["mon", "tue", "wed", "thu", "fri"]
from = "08:00"
to = "23:00"

[keep_awake.session]        # removed when it ends
awake = true
until = 2026-10-31T09:00:00Z
by = "james"
why = "rendering the shorts"
```

```proto
// node.toml: one machine's own settings, kept on it.
message NodeSettings {
  optional KeepAwake keep_awake = 1;
  optional double disk_warn_gb = 2 [(setting).default = "50", (buf.validate.field).double = {gte: 0}];
  optional double disk_fail_gb = 3 [(setting).default = "20", (buf.validate.field).double = {gte: 0}];
}

message KeepAwake {
  enum Mode { MODE_UNSPECIFIED = 0; MODE_OFF = 1; MODE_WORKING = 2; MODE_ALWAYS = 3; MODE_SCHEDULE = 4; }
  optional Mode mode = 1 [(setting).default = "off"];
  optional google.protobuf.Duration linger = 2 [(setting).default = "10m"];
  repeated Window windows = 3;
  optional bool on_battery = 4 [(setting).default = "false"];
  optional uint32 stop_below_percent = 5 [(setting).default = "20", (buf.validate.field).uint32.lte = 100];
  optional bool display = 6 [(setting).default = "false"];
  optional Session session = 7;

  enum Weekday { WEEKDAY_UNSPECIFIED = 0; WEEKDAY_MON = 1; WEEKDAY_TUE = 2; WEEKDAY_WED = 3;
                 WEEKDAY_THU = 4; WEEKDAY_FRI = 5; WEEKDAY_SAT = 6; WEEKDAY_SUN = 7; }
  message Window { repeated Weekday days = 1; string from = 2; string to = 3; }   // "08:00", local time
  message Session {
    bool awake = 1;                                  // false: let it sleep until `until`
    optional google.protobuf.Timestamp until = 2;    // unset: until it's turned off
    optional MemberRef by = 3;
    optional string why = 4 [(buf.validate.field).string.max_len = 200];
  }
}

// What the node does about it now: in node health, node.state, and Node.awake.
message KeepAwakeStatus {
  bool holding = 1;
  KeepAwake.Mode mode = 2;                        // in effect: the session's or node.toml's
  string why = 3;                                 // "2 agent runs", "until 09:00 (@james: rendering)"
  optional string blocked = 4;                    // "on battery", "battery at 18%", "lid closed"
  optional google.protobuf.Timestamp until = 5;
  repeated string assertions = 6;                 // PreventUserIdleSystemSleep, …
  repeated string others = 7;                     // who else holds it awake: "Claude Code", "Resolve audio"
  optional string hint = 8;                       // what only root can change
}
```

`keep_awake = true` moved once, at the node's first start after step 1, to `[keep_awake] mode = "always"`. Once
mac-m4, the Air and nixos had all run it, the move itself went (MB-790): a bare bool is now refused with the words of
its new form, and no alias is kept.

### Menu bar

- An AppKit `NSStatusItem` in the Pointman Mac app (SwiftUI's `MenuBarExtra` can't tell a right-click from a click).
  Closing the last window leaves the app in the menu bar; a setting opens it at login with no window.
- The icon: filled while this Mac is held awake, an outline when not, a dot when blocked; a count of agent runs here.
  Right-click starts or ends a session at once.
- This Mac: its status and the four modes, "Keep awake for…" (1 h, 3 h, until a time, until off), "Let it sleep for an
  hour". Your machines: up to eight rows with state, then "All machines…" opens the app's machines list.
- A global shortcut (not ⌥HJKL, which skhd takes), `pointman://awake?minutes=30`, a Shortcuts action.

### The apps

Settings › Machines › *machine* › Keep awake on Mac, iPad and iPhone, built from the proto's `SettingOptions`; each
machine's state in the machines list.

### Linux and Windows

- Linux: the same modes through a logind inhibitor lock (`idle:sleep`, D-Bus `Inhibit`), released when its fd closes.
  A user session needs no root; a node run as a system service needs a polkit rule, which the node names. The lid
  ignores inhibitors by default and stays NixOS config (`services.logind.settings.Login.HandleLidSwitch`).
- Windows: `PowerCreateRequest` + `PowerSetRequest(SystemRequired)`, when there's a Windows node.
- Every OS shows who else holds the machine awake (`pmset -g assertions`, `systemd-inhibit --list`,
  `powercfg /requests`), none needing root.

### Step 2 as built (MB-782)

- **The call:** `NodeService.UpdateNodeSettings {machine, settings, update_mask, version}` → `{job, node, linked}`
  (`PATCH /v1/workspaces/{workspace}/node-settings/{machine}`); its twins are `/node-settings update` and
  `pointman node-settings update`. People only: whoever approved the machine's key, and the workspace's owners.
- **The mask:** paths into node.toml's tables (`keep_awake.mode`, `keep_awake.session.why`), never into a list or a
  single value (a Duration, a Timestamp, a MemberRef). A path named but not given comes off the file. With no mask
  (the twins have no mask flag), the settings given are the mask, key by key inside a table whose keys all have
  presence (AIP-134's implied mask). Nothing named and nothing given is a 400.
- **The version:** required, the first 16 hex characters of the SHA-256 of the file's bytes (`Node.settings_version`).
  While an earlier change to the machine hasn't finished (queued for an offline machine, or running on a node slower
  than core's wait), core sends the next one without it: the earlier one writes the file first, so the version read
  before it would make the next a conflict. The mask keeps it to its own fields, and only the first is checked, so a
  hand edit to those fields meanwhile is overwritten. Core gives a machine's node one settings change at a time, in
  order: the node runs each job as its own task, so two out at once could write the file either way round. One that
  never answers fails at its timeout, so the next waits that long at most.
- **The job:** `node.settings.update` (`NodeSettingsUpdateParams {update_mask, settings, version}` →
  `NodeSettingsUpdateResult {settings, version, awake, conflict}`). The node checks the version, sets the named
  fields, checks the result as a read of the file would, and writes it whole. Core waits up to 10 s for an online
  node:

  | The node | The answer |
  |---|---|
  | wrote it | 200, its Node as written |
  | file changed since `version` | 409; core's copy takes the file as the node gave it |
  | file there but doesn't read | 422 with why; nothing written (the apps and agents can't see what a rewrite would lose) |
  | refused it for another reason | 422, with why |
  | online, too old for the job | 422, nothing sent |
  | offline, or slower than 10 s | 200 with the job queued; the node takes it when it's back |

- **A session written is its writer's:** `keep_awake.session.by` is always the caller.
- **Agents:** `NodeService.KeepAwakeSession {machine?, hours (0, 4], why}` (`POST …/awake-sessions:keep`, MCP
  `keep_awake_session`) writes only `[keep_awake.session]`, on the agent's own machine unless it names one.
- **The node's report:** NodeOffer's `settings`, `settings_version` and `awake`, in its hello and in an update when the
  file's version changes (a hand edit too: it looks every 2 s) or when `awake` changes (`until` by 60 s or more), at
  most one every 2 s. Core keeps the last per workspace and machine (table `node_settings`), so an offline machine's
  Node still has them, and a change fires `node.updated` with them. Both changes are audited (`node.settings.update`).

## Steps

0. **`node.toml` in proto:** `NodeSettings` with TYPES-21's `SettingOptions`; Rust and Swift generated; `nodetoml.rs`
   and `node/settings.toml`'s node.toml group generated; `pointman config list node.*` from the proto. About a day.
1. **The node's engine:** the modes and sessions; power source, battery and Low Power Mode; the display assertion;
   `KeepAwakeStatus` (with who else holds it) in health and `node.state`; the move from `keep_awake = true`; Linux's
   logind lock; a test that a killed node lets go. About two days.
2. **Core and the apps:** `Node.settings` and `Node.awake`; `UpdateNodeSettings` and the `node.settings.update` job;
   the agents' session tool; the Keep awake page and machines-list state. About two days.
3. **The menu bar:** the status item; this Mac through the local API, others through core; right-click, stays when
   windows close, login without a window; shortcut, URL scheme, Shortcuts action. About two days.
4. **Later, opt-in:** closed-lid mode through an `SMAppService` daemon (notarised, admin-approved) on a lease a watchdog
   undoes within 10 s; server-Mac health advice; waking a Mac before a scheduled workflow step.

## Decisions

- **Decided (James, 28894 [28971]):** a new Mac node's default mode stays `off`, as today; keep-awake is turned on per machine.
- Picks unless James says otherwise: the menu bar is the Pointman app's `NSStatusItem`; a session is kept in
  `node.toml`; the apps change a machine through a core job, with the file the truth; agents get a session of 4 h at
  most; closed lid is step 4, opt-in; step 0 takes TYPES-21's `SettingOptions`.

## Risks

| Risk | Answer |
|---|---|
| Battery drained overnight | Off on battery unless asked; stops at 20% and in Low Power Mode |
| A sleeping Mac misses new wakes | `working` lets an idle Mac sleep and core queues its wakes; a lane Mac uses `always` |
| The node crashes holding it | macOS drops a dead process's assertion (step 1 tests it) |
| A typo in `node.toml` | The file stops reading, the node lets go, health and the menu bar say why |
| Two writers at once | Each change carries the version it read; the second gets a conflict, unless the first hasn't finished (then it goes over it, its fields alone) |
| Logout | The node stops with the session; the status says so |
| A closed-lid override outlives the node | Step 4 only, on a lease a watchdog undoes within 10 s |
