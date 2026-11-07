# Pointman Next: checks against a real core

Pointman Next's live board (`macos-next/crates/next-live`) is tested against stand-in cores only
(`next_device::stand_in::core`). Each call below is one a stand-in answers the way the API's types say. Check each
against a real core, on a test board, before the move. Tick it here with the date and the core's version.

| What Next does | Calls and events | What to check | Checked |
|---|---|---|---|
| Holds the traces on screen | `traces_held` on the app stream: the last 8 threads whose trace was asked for, sent again after a stream error or gap | Next is the first app to send it (the SwiftUI app never has). Core takes it, caps nothing below 8, and sends `run.events` / `run.updated` for those threads only | |
| Pages a trace back a day at a time | `GetTrace {thread, since, until}`; past idle days 7 d, then 30 d, then all | `since`/`until` bound the spans; an empty day isn't the end | |
| Opens web links as you set, shows Today's sections, your terminal panes' settings | `GetConfig` (`config.values["app.links.open"]`, `["app.today.sections"]`, `["app.panes.terminal.on_exit"]`, `.theme`, `.opacity`), `config.updated` | the device's view of the settings; the event comes when any changes elsewhere; an unset Today is the default order; an unset terminal setting is app.toml's default (close, auto, 1), an opacity kept to 0.1–1 | |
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

## Found against core

- **Core's `INPUTS` has no `check` or `uncheck`** (src/messageboard/server/panes.py), though docs/dev/panes.md says a
  `checklist` sends them. Core's `frame` drops an app's input whose kind isn't listed, so a checklist tick from any
  app (Swift's too, and Next's) never reaches the node, and in Next it lapses after 20 s with no answer (its ticks taken back). It works
  once core adds both kinds.
