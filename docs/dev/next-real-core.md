# Pointman Next: checks against a real core

Pointman Next's live board (`macos-next/crates/next-live`) is tested against stand-in cores only
(`next_device::stand_in::core`). Each call below is one a stand-in answers the way the API's types say. Check each
against a real core, on a test board, before the move. Tick it here with the date and the core's version.

| What Next does | Calls and events | What to check | Checked |
|---|---|---|---|
| Holds the traces on screen | `traces_held` on the app stream: the last 8 threads whose trace was asked for, sent again after a stream error or gap | Next is the first app to send it (the SwiftUI app never has). Core takes it, caps nothing below 8, and sends `run.events` / `run.updated` for those threads only | |
| Pages a trace back a day at a time | `GetTrace {thread, since, until}`; past idle days 7 d, then 30 d, then all | `since`/`until` bound the spans; an empty day isn't the end | |
| Opens web links as you set, shows Today's sections, your terminal panes' settings, checks for updates by itself | `GetConfig` (`config.values["app.links.open"]`, `["app.today.sections"]`, `["app.panes.terminal.on_exit"]`, `.theme`, `.opacity`, `["app.mac.updates"]`), `config.updated` | the device's view of the settings; the event comes when any changes elsewhere; an unset Today is the default order; an unset terminal setting is app.toml's default (close, auto, 1), an opacity kept to 0.1–1; `app.mac.updates` a bool, else on (docs/dev/next-updates.md) | |
| Lists your pins | `ListPostPins {page: {limit: 200, after}}`, every page up to 800 as Swift's `API.pins`; `pin.added`, `pin.removed` read the list again | the newest pin first across pages; a deleted post's pin stays `missing` with its excerpt empty; an author who's gone isn't in `linked`; a core before MB-624 refuses it (pins stay not known, the board works on) | |
| Pins and unpins (⇧P, ⌥⇧P, ⌫ in Pinned, Undo) | `PinPost {post, side}`, `UnpinPost {post}`, in order on one writer; the row is core's pin from `PinPostResponse.linked` after | shown at once and put back with "Couldn't pin it: …" in core's words when refused; an unpin core answers 404 for is unpinned all the same (the client's error text must carry `not_found` or 404); our own `pin.added`/`pin.removed` read the list again without a flicker | |
| Follows a side thread (F, the header's Follow) | `ListFollows` with everything, `CreateFollow {post}`, `DeleteFollow {post}`, `follow.updated` | a reply in a side thread follows it on core: Next doesn't add it itself, it waits for `follow.updated`; a root that isn't in its thread's main stream is refused, and goes back saying why | |
| Moves a task on its board (a drop, ⌘→, the task's columns) and Undo | `TransitionTask {task, to}` with the column's category (`active`), as Swift's ProjectColumn sends it; Undo is `UndoMove {move}` with `TransitionTaskResponse.move.id` | shown at once and put back with "Couldn't move VEL-40: …" in core's words when refused, in the board's toast where Undo was; Undo pressed before core's answer waits for it on the writer, then takes that move back. Check a kind whose states are named its own way moves by category, and what core says to an Undo after someone else moved it | |
| Moves a bar's end on the Timeline (drag, or its node's Increment/Decrement) and Undo | `UpdateTask {task, changes: {work: {start or target}}, updateMask: "work.start" or "work.target", revision}`; the revision is the cache's as it's sent, so a second drag before the first's answer goes at the answer's revision | a 409 says "Someone changed it just now. Try again." (Swift's words) and the end goes back; clearing sends the field in the mask and leaves it out. Epics: ListEpics with `closed: true` per project, and an epic's end goes as `UpdateEpic {epic, …}` the same way | |
| Changes a machine's Keep awake (Settings › Machines: 1–4, Z, S, its rows) | `UpdateNodeSettings {machine: {id}, settings: {keepAwake: {…}}, updateMask: "keepAwake.mode" (one path), version}`, the version the node last reported, read as each change is sent (a second made before the first's answer goes at the version that answer brings); `GetWorkspace`'s `role` for owner; `ListMachines`' `approvedBy` | a session's end is sent as the path in the mask with no `session`; core's answer with `job.state` not done (an offline node) shows "Waits for …" and keeps the change shown until a nodes read brings another `settingsVersion` (Next doesn't read the job itself, as Swift's `GetJob` does); 409 reads the nodes again; 422 "node.toml doesn't read…" and "too old" in the page's words | |
| Changes your settings kept in core (Open web links in, Today's sections, terminal panes, Updates' checks) | `UpdateConfig {version, values, on}`, one call per layer, every device's first; a 409 reads `GetConfig` and sends again on top, up to 3 times | each key on the layer its value comes from (`GetConfig`'s `sources`); `app.mac.updates` on this Mac's own layer, so it needs core to say this Mac's name | |
| Saves and removes an MCP server (Settings › Extensions' form) | `CreateMcpServer {name, mcpServer}`, `UpdateMcpServer {mcpServer: {id}, changes, updateMask}` with every field, `DeleteMcpServer {mcpServer: {id}}`; `ListExtensions` (every page) and `extension.updated` | a 404 on a removal is gone all the same; agents' grants, a new secret, Sign In and the GitHub App's install aren't in Next | |
| Switches a workflow on or off, tests it, deletes it (Workflows: Space, T, D D, each asked first) | `ListWorkflows`; on or off is `GetWorkflow {workflow}` for its file and revision, then `SaveWorkflow {workflow, text, revision}` with the file's `on` line set as Swift's `WorkflowFile.setting`; a test is `TestWorkflow {workflow}`, or `{workflow, text}` with the file as switching would save it; `DeleteWorkflow {workflow}` | shown at once and put back with "Couldn't switch canary off: …" or "Couldn't delete canary: …" in core's words; the file and revision are read as the save goes, so a 409 is a change between the two, and it goes back too. Core deletes only an archived workflow, and only for an owner: Next's Delete on one that isn't archived gets core's 409 and goes back. Core sends no event when a workflow changes, so the list is as last read with the writes' answers in it | |
| Shares a file to a thread and deletes one from the board (Files: Share…, Delete…) | a share is `CreatePost {thread, blocks, requestId}`, or `CreateThread {channel, title, blocks, requestId}` for a new thread: the words, then the file at the version that was open; `DeleteFile {file}` after "Delete this from the board?" | shown at once and put back with "Couldn't share it: …" or "Couldn't delete it: …" in core's words. Swift posts the file by id (its newest version): check core takes a pinned version. A deletion leaves the thread's files and the open file at once, and the posts it takes the file out of; refused, they're read again; a 404 on a deletion is put back too (Swift's isn't). Sharing a Mac file not on the board yet (Swift's `publish`) isn't in Next | |
| Edits a workflow (Workflows: ↩ or N opens its editor; ⌃⌘↩, ⌃⌘O, ⌘↩, ⌃⌘⌫) | `GetWorkflow {workflow}` for its file and revision, and `{workflow, revision}` for the one that runs beside an agent's draft; a dry run is `TestWorkflow {workflow, text}` ("new" for one not saved); a save is `SaveWorkflow {workflow, text, revision}` (0 for a new one) and a draft turned down `RejectWorkflow {workflow, revision}`, each waited for, its answer's `workflow` the list's row after | nothing shows as saved before core answers; a 409 says "It's changed since you opened it (revision N)…" with the `revision` core sends in its error; a 422 lists `error.problems` one by one (where, then what), under Make and Test, as Swift's WorkflowProblems. Make shows a file the fields can read as Swift's parts: `GetWorkflowSchema` (read once) gives each trigger's and step's fields, the board's events and what each step gives the `{{ }}` and Only if… pickers; a graph file (`[[node]]`s) opens as text, as Swift's does. Check the schema's field order and `gives` against core's, a draft's `liveRevision`/`rejectedRevision` as core sends them, and that a person's save of an agent's draft (Accept) makes it run as them. The graph's editing isn't in Next | |
| Files' More menu (Copy Link, Copy Path, Save As…, Open in Browser, Republish from the Mac, Render a Fresh Preview) | Republish and Render are `CreateJob {job: {kind: "publish" or "resolve_render", params}, requestId}` on the writer; Open in Browser puts core's path on the board's address | put back with "Couldn't ask the Mac: …" when refused; "(when it's back online)" when this Mac's node is offline. Save As… copies the file's bytes once they're on this Mac (the row below); a failed fetch says why at once ("Couldn't save it: download failed"), else after 60 s it says they didn't come | |
| Lists a thread's files and opens one (Files) | `ListThreadFiles {thread}`; `GetFile {file}` with `ListNotes {file, page: {limit: 500, after}}` and `ListFilePosts {file, page: {limit: 200, after}}`, every page, as Swift's `asset` and `assetMessages`; read again when a post is created, edited or deleted in a thread whose files were read; a reload reads the threads' files again and each file when it's next opened | the list is the thread's files in its posts' order with their summaries in `linked.files`; notes come in time order, those without a timecode last; authors by id alone are named from `linked.members`; a file not yours or gone answers 403 or 404 (shown as not on the board) | |
| Fetches a file's bytes (Save As…, the list's pictures) | a plain GET with no token of `stream_url`, else `url` on the board's address, as Swift's `MediaCache.download(file, from: api.media(file))`; kept as `<sha256>.<ext>` in `~/Library/Application Support/Pointman Next/offline` | the signed `url` and `stream_url` answer 200 with the file's bytes without a token; a file still held on a machine answers 404 ("download failed") | |
| Opens a link to a post | `GetPost {post}` for its thread | a post in a side thread, a post that's gone (404), one not yours (403) | |
| Registers this Mac | `CreateDevice {label, key, kind: KIND_DESKTOP}`, `ListDevices`, `device.updated` | the 422 without `label` is surfaced; Waiting until let in | |
| Lists terminals and machines | `ListTerminals`, `ListNodes`, `node.updated` | a machine going offline shows its terminals Away | |
| Opens a terminal, signed | `CreateTerminal`, sealed to the machine's key, fingerprint check | only after James lets Next's device in on a test board | |
| Shows a terminal again | `termCtl reattach` → `resumed {screen}` | the screen as it is now; typing held up to 15 s meanwhile | |
| Settings' read-only rows | `GetWorkspace` (`trace_days`), `ListSecrets` | 0 days is "for good"; ListSecrets never carries a value | |
| Says whether this Mac shares its panes | `ListDevices`: this device's `shares` (left out: off), again on `device.updated` | core writes `shares` on a desktop device; the row stays hidden until the device is listed | |
| Sends what's done in a pane | `pane {input: {kind, fields}, pane: {id}, seq}` up the app stream, as PaneSession.swift sends it: `tap`, `check`, `uncheck`, `submit`; `seq` a string, counted per pane from 0. Only for a pane ListPanes has `STATE_OPEN`, and not once core has turned the stream down | core renumbers it and the node gets it; `check`/`uncheck` are dropped by core today (below) | |
| Hears what came of it | one input waits per pane and block: a second to the same block is refused at once ("Still waiting for the answer to the last one."), nothing sent. An input is taken once its own block (found by `name`, inside stacks and tabs too) differs from what it was when the input went, after a `set` or an applied `edit`; a `set` or `edit` the node sends on its own that leaves that block as it was settles nothing, and a resend's `set` follows the same rule. `refused {input, reason}` refuses the pane's oldest waiting input (core renumbers seq, so it's matched by order); `paneCtl closed` refuses every waiting one in Swift's words (PaneSession.reason, then TermFrame.reason: `gone` is "It closed while this app was away."); nothing in 20 s: lapsed, not refused | a real node answers each input in order; an input that worked but left its block as it was gets no answer it can see, so it lapses after 20 s (an action or a form quietly stops waiting, a checklist takes its ticks back). So a form the node takes without changing its block shows Sending… for those 20 s: accepted as it is | |
| Keeps a pane's content from the stream | `set` replaces its snapshot's blocks (or board); an `edit` applies to them as PaneEdits.swift applies it (the node's own pane_edits.rs, every case in proto/fixtures/panes/edits.json), all or none; one that can't apply shows nothing and sends `paneCtl {pane, resend: {}}`, once until the next `set`. `paneCtl closed` keeps its code as the pane's `close_reason` | the node answers `resend` with the whole content; core's snapshot (ListPanes) is the content the node's edits apply to | |
| Keeps panes in step through core (not built) | `GetLayout`, `SaveLayout`, `layout.updated`, `UpdateDevice {shares}` | waits for a real core: Next keeps the main window's panels on this Mac only, in the Mac app's shape and place (Panels.swift's `Saved` under `panels.window.v1` in UserDefaults: the tree, panel ids, saved layouts ⌃1–9), and the terminal's share beside a thread in `layouts.json`; it changes nothing in core. Build it against a real core, as LayoutSync.swift does, from that `Saved`. Next's own trace panels are `pane` panels with spec kinds `next.traces` and `next.trace` (+ `thread`): map them to what core's layout takes, or leave them out of it | |
| Shows Today (not built live) | `GetToday {tz}`, `GetLaunch`'s `today`, `today.updated {sections, version}` → `GetToday {tz, sections}` | waits for a real core: the live board has no `today()` yet, so Today is the fixture's (core's shapes, from tests/test_typed_today.py). Build it as TodayStore.swift does: the launch's Today first, then the sections an event names; a version at or below the page's is old | |
| Sends what's done on Today (not built live) | `InputTodaySection {today_section, tz, block, input}`, one at a time in order; its answer's section takes the input's place, a 422's `refused.reason` puts it back | `Board::today_input` and `today_answer` are the fixture's; the view (next-today) already shows each input at once and puts it back with the reason. `needs_you`'s Done and `todos`' check, uncheck, add, edit, move, delete | |
| Todo history (not built live) | `ListTodoDays {tz, page}`, `ListTodos {tz, day}` | paging past 30 days: the fixture has 4 days, so the sheet reads one page | |
| Jump To's tasks and threads (not built live) | the board's search (`SearchPosts`, as JumpSheet.swift's `api.search`: tasks and threads) | Next matches the board's loaded threads and tasks by title and ref instead; with search, a ref typed whole still comes first | |
| Machines: what's wrong, and each machine (live in part) | `ListNodes`, `node.updated` (the live board has these); `ListMachines`, `GetWorkspaceStatus` (`time`), `ListRuns {page: {limit: 30}}` and `run.updated` (not built live) | the live board has nodes only, so its Machines shows each machine with its nodes and which are offline, and nothing about keys waiting or runs that failed. Build the rest as AppModel.refreshStatus does (every 20 s, 5 s without live updates), with `run.updated` keeping the 30 runs (newest first). Next's "now" is `WorkspaceStatus.time` when it's set (the fixture's 7 Nov), else this Mac's clock: refresh it with the status, or the "ago"s go stale | |
| This Mac's row follows its own node (no core in the path) | the node's `/local` WebSocket on 127.0.0.1:7744: `hello`, `local_attach` signed with Next's device key over `pointman-local-attach-v1\n…`, `req node.watch`, `event node.state`; a ping every 5 s (next-live local.rs) | the node trusts Next's device only once it's pinned or joined, and Next's key is its own (the Keychain's `…device-key.next`), not the Mac app's: until then the node answers `local_refused untrusted`, and This Mac's row is core's. Once attached, the row is online while the node's stream to core is up and shows its version. The Mac app's socket never pings, so the node closes its session every 15 s and it attaches again; Next's stays | |
| This Mac controlled from another device: the banner | `pane.controlled` on the app's stream (`{pane, machine: {name}, extension, by, device, until}`), kept per pane; Next matches the machine by its name (agent.toml's), or by id should core send one | a strip under the menu bar on the main screen, its own window that doesn't take the keys, gone when `until` passes or a `pane.controlled` with none comes. Stop ends it at once and sends `ControlPane {pane}` with no grant (core: only from an app paired as a device, so it needs Next's device key let in); refused, the banner comes back with "Couldn't stop it: …" under its words. Check on a real board that a grant from the iPad reaches Next's stream and shows; the name isn't a link (no profiles yet) | |
| Machines' parts, rules and new agents (not built live) | `ListHealth {all: true}` (every 30 s), `ListPermissionRules {machine}` (when Permissions opens; 404 and 409: not shared, 504: timed out), `ListTelemetryEvents {events: "agents", from_day, to_day, tz}` for 3 days | `Board::health`, `permission_rules` and `telemetry_events` are the fixture's: on the live board What it runs, Updates and sign-ins and Permissions say Loading…, and New agents is hidden. Fixes, Check now and approvals are writes (VEL-46) | |

## Running the checks (VEL-44)

`macos-next/crates/next-live/examples/core_check.rs` runs the rows a script can, in order: reads first, then each
write, and stops at the first failure, naming its row. Each write cleans up after itself where Next can (a pin
unpinned, a follow taken back, the MCP server removed, the check's workflow archived and deleted); the thread it
writes in stays.

```
POINTMAN_TEST_TOKEN=… cargo run -p next-live --example core_check -- --board https://<test board> [--channel general]
    [--task TST-1] [--file file_…] [--machine <name>] [--all]
cargo run -p next-live --example core_check -- --stand-in --all     # the dry run, against a stand-in on this Mac
```

- `--board` goes through `next_live::test_board::allowed`: never James's real board (james.pointman.network, or a name
  under it), and http only to this Mac. The token is `POINTMAN_TEST_TOKEN`, never `POINTMAN_TOKEN`.
- `--all` reports every row instead of stopping. `--task`, `--file` and `--machine` name things on the test board a
  row may change; without them those rows are skipped.
- The app itself reaches a test board through settings.toml's `[test_board] url`, with its own Keychain items
  (`test_board::DEVICE_SERVICE`, `TRUST_SERVICE`, `TOKEN_SERVICE`), never the app's or the SwiftUI app's.

| # | Row | Kind | On the stand-in (8 Nov) |
|---|---|---|---|
| 1 | Reads the board (GetMe, ListChannels, ListThreads) | read | passes |
| 2 | Settings' read-only rows | read | passes |
| 3 | Opens web links as you set, Today's sections, terminal panes' settings | read | passes |
| 4 | Lists your pins | read | passes |
| 5 | Opens a link to a post | read | passes |
| 6 | Lists terminals and machines | read | passes |
| 7 | Says whether this Mac shares its panes | read | passes (not listed until James lets the device in) |
| 8 | Edits a workflow: ListWorkflows, GetWorkflow, GetWorkflowSchema | read | passes |
| 9 | Starts a thread (the check's own) | write | passes |
| 10 | Pins and unpins | write | passes |
| 11 | Follows a side thread | write | passes |
| 12 | Changes your settings kept in core (written as they were) | write | passes |
| 13 | Saves and removes an MCP server | write | passes |
| 14 | Edits a workflow: dry run, save at 0, save again, a stale save's 409, Delete refused until archived, then deleted | write | passes |
| 15 | Moves a task and Undo (`--task`) | write | passes |
| 16 | Shares a file into the check's thread (`--file`; Delete left out: it can't be undone) | write | skipped |
| 17 | Keep awake (`--machine`): by hand, from Settings › Machines | write | skipped |
| 18 | Registers this Mac | write | James first |
| 19 | Opens a terminal, signed | write | James first |

The rest of the table above is checked by hand in the app on the test board: the trace's paging, the panes' input and
content, the banner, This Mac's node, Today and the rows marked not built live.

## What only James does

1. Name the test board: its address, which can never be james.pointman.network.
2. Make an agent's login on it, and save its token in the vault, so agents pass it to the checks as `POINTMAN_TEST_TOKEN`
   without seeing it.
3. Point Next at it: in `~/Library/Application Support/Pointman Next/settings.toml`, `[test_board] url = "https://<host>"`.
4. Give Next its token: `security add-generic-password -s ai.aurelio.pointman.next.test-board -a <host> -w` (it asks
   for the token), or launch with `POINTMAN_TEST_TOKEN` set.
5. Launch Next and click Always Allow when macOS asks about the Keychain item. The status line says "Test board: <host>".
6. Let Next's new device in, from another device on the test board (post 41218). Agents never do this.
7. Confirm a machine's key fingerprint the first time Next opens a terminal there.
8. Optionally, name a task, a file and a machine on the test board that the checks may change.

To go back, delete `[test_board]` and launch again: the setting is read only at launch. A test board doesn't attach to
this Mac's node, which belongs to the real board, so This Mac's row is core's word there.

## Found against core

- **Core's `INPUTS` has no `check` or `uncheck`** (src/messageboard/server/panes.py), though docs/dev/panes.md says a
  `checklist` sends them. Core's `frame` drops an app's input whose kind isn't listed, so a checklist tick from any
  app (Swift's too, and Next's) never reaches the node, and in Next it lapses after 20 s with no answer (its ticks taken back). It works
  once core adds both kinds.
