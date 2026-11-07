# Pointman Next: checks against a real core

Pointman Next's live board (`macos-next/crates/next-live`) is tested against stand-in cores only
(`next_device::stand_in::core`). Each call below is one a stand-in answers the way the API's types say. Check each
against a real core, on a test board, before the move. Tick it here with the date and the core's version.

| What Next does | Calls and events | What to check | Checked |
|---|---|---|---|
| Holds the traces on screen | `traces_held` on the app stream: the last 8 threads whose trace was asked for, sent again after a stream error or gap | Next is the first app to send it (the SwiftUI app never has). Core takes it, caps nothing below 8, and sends `run.events` / `run.updated` for those threads only | |
| Pages a trace back a day at a time | `GetTrace {thread, since, until}`; past idle days 7 d, then 30 d, then all | `since`/`until` bound the spans; an empty day isn't the end | |
| Opens web links as you set, shows Today's sections | `GetConfig` (`config.values["app.links.open"]`, `["app.today.sections"]`), `config.updated` | the device's view of the settings; the event comes when either changes elsewhere; an unset Today is the default order | |
| Opens a link to a post | `GetPost {post}` for its thread | a post in a side thread, a post that's gone (404), one not yours (403) | |
| Registers this Mac | `CreateDevice {label, key, kind: KIND_DESKTOP}`, `ListDevices`, `device.updated` | the 422 without `label` is surfaced; Waiting until let in | |
| Lists terminals and machines | `ListTerminals`, `ListNodes`, `node.updated` | a machine going offline shows its terminals Away | |
| Opens a terminal, signed | `CreateTerminal`, sealed to the machine's key, fingerprint check | only after James lets Next's device in on a test board | |
| Shows a terminal again | `termCtl reattach` → `resumed {screen}` | the screen as it is now; typing held up to 15 s meanwhile | |
| Settings' read-only rows | `GetWorkspace` (`trace_days`), `ListSecrets` | 0 days is "for good"; ListSecrets never carries a value | |
| Says whether this Mac shares its panes | `ListDevices`: this device's `shares` (left out: off), again on `device.updated` | core writes `shares` on a desktop device; the row stays hidden until the device is listed | |
| Keeps panes in step through core (not built) | `GetLayout`, `SaveLayout`, `layout.updated`, `UpdateDevice {shares}` | waits for a real core: Next keeps its panels' layout per thread on this Mac (`layouts.json`) and changes nothing in core. Build it against a real core, as LayoutSync.swift does | |
