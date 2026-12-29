# Terminals in Pointman for Mac

How the GPUI Mac app (`macos-next/`) lists, opens and shows terminals on a live board. It follows the SwiftUI app and
the protocol in [terminals.md](terminals.md) and [terminals-signing.md](terminals-signing.md); nothing here needs a
change in core or the node.

## The pieces

| Piece | Where | What it does |
|---|---|---|
| Device key | `crates/next-device` | This Mac's P-256 key in the Secure Enclave (CryptoKit, through `swift/DeviceKey.swift`), in a Keychain item of Next's own (`ai.aurelio.pointman.device-key.next`). Registered at launch with `CreateDevice {label, key, kind: KIND_DESKTOP}`. |
| Machine keys | `next-device::trust` | The machine-key fingerprints the person confirmed on this Mac, in the Keychain (`…trusted-machines.next`). |
| Open | `crates/next-live/src/open.rs` | Seals a fresh terminal key to the machine's confirmed key and signs `terminal.open`. There's no unsigned open. |
| Frames | `crates/next-live/src/terminal.rs` | Opens the node's `term` frames in turn, and seals what's typed. One `Hub` per terminal. |
| Stream | `pointman-client` `Client::stream` | Events and terminal frames on one connection; `Upstream` sends the app's frames. |
| Screen | `crates/next-terminal/src/view.rs` | The list, each row's state and what picking it does. |

## Listing and opening

- **The list** is `ListTerminals`: your terminals open now, from all your devices. A row says its machine and where
  it is: **Here** (this app holds its key) or **On James's iPhone** (the device that opened it).
- **Picking a row** (`next_board::row_action`):
  - one this app holds shows at once;
  - one opened elsewhere offers **Open here**: a new terminal like it (same machine, kind, agent and folder; never its
    command), signed by this Mac;
  - while this Mac's device is waiting, the row says **Approve this Mac in Settings › Devices** and opens nothing;
  - a device key that couldn't be made or registered says why;
  - first of all, a row whose machine is offline says **Away** and opens nothing (`next_board::machine_away`: the
    board has a node on the machine and none of them is online). A pane showing when its machine goes is hidden, and
    kept for when the machine is back.
- **Nodes** come from `ListNodes` at load, and each `node.updated` event puts the node as it is now in place (or asks
  again when it carries none), so a row goes Away and back without a reload. `open_terminal` also refuses a machine
  that's away.
- **The device's state** comes from `ListDevices` (this Mac's fingerprint: waiting, or root/joined = in). It's asked
  again on each `device.updated` event, so the row changes once someone lets this Mac in.
- **The machine's key (§6):** before the first seal to a machine key this Mac hasn't confirmed, the screen shows
  *Check mac-m4's key*: run `pointman machine fingerprint` there, and compare. Cancel is the safe answer; only
  **They match: Trust** seals, and is kept for next time. No answer in 10 minutes is a no.

## Reattach: showing a terminal again

A terminal opened here has one `Hub` for its whole life: one reader of the node's frames and one writer, whatever
views come and go. That mirrors the SwiftUI app, whose terminal outlives its views.

1. **The first view** (its pane's first `terminal_stream`) gets everything the terminal printed before it, up to
   256 KiB, then what follows.
2. **A later view** (the pane made again, or opened again after Done) doesn't open a new terminal. It **reattaches**:
   - the app sends `termCtl {reattach: {}}`, as a plain control, since core holds it while the node is away. It only
     moves the epoch on, so a forged one gives nothing away (terminals.md, "Reattaching");
   - the node moves the terminal to its next epoch and answers `resumed {epoch, screen: true}`, then draws the screen
     again as the new epoch's first frames;
   - the view resets its emulator (`ESC c`) and draws that screen: it starts where the terminal is now;
   - typing and resizes wait until the `resumed` comes. A node from before reattach never answers, so after 15 s the
     typing goes on in the epoch it had;
   - frames still in flight under the old epoch are dropped for 10 s, not treated as broken;
   - the view before hears no more: its channel closes.
3. **A view after the terminal closed** hears that it closed (the first view also gets what it printed first).

"Resumes from the last frame" here means the screen as the node has it now, not a replay of every byte the old view
missed. The node keeps a terminal's screen (a shell's vt100 model, a session's pane), not its history, so that is
what reattach can give without a node change.

## Still open

- Nothing opens for real until Next's device is let in on a test board.
- A terminal opened from another app can't be shown here: only the opener holds its key. Open here makes a new one.
