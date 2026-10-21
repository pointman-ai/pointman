# Call panes (VOICE-3; James, thread 17032 [17048])

A sixth pane format, `call`: sound both ways between a node and the app that opened the pane, on a direct
path only, as a [video pane](video.md)'s frames go. The voice extension (VOICE-2) runs the call on the node:
the person's mic goes up, the agents' voices come down, and core never hears either. It's generic, as video
is: any extension can hold a call in one, and the apps carry one call view for it (VOICE-10).

| Part | Where | Who |
|---|---|---|
| Core: the open, its checks, the control relay (this page) | `src/messageboard/` | shipwright (VOICE-3) |
| Node: two-way sound on the direct paths, flushed on barge-in | `node/` | boardsmith (VOICE-5) |
| Apps: the call view, mic and speaker | `macos/`, `ios/` | loupe (VOICE-10) |
| The voice extension and its engine | pointman-ai voice repo | patchbay, voicelab (VOICE-2, VOICE-7) |

## Opening one: exactly as a video pane

- **Manifest:** `format = "call"` on the pane, as on any pane.
- **The app** opens it with `POST /v1/workspaces/{ws}/panes`, the body a video pane's
  ([video.md, Opening one](video.md#opening-one)): `machine`, a fresh `sealed_key`, an `open_id`, and
  `signed` by its device key (`op: "pane.open"`, the same fields).
  - The key is sealed as a video pane's, with kind `call`: HKDF info `"pointman terminal v1"`, associated
    data `"<machine>\ncall"`. The node opens it with `unseal_terminal_key(sealed, key, machine, "call")`.
- **Core** checks it as a video pane's, with one list of formats whose frames go on direct paths only
  (`panes.DIRECT_ONLY`: `video` and `call`):
  - no `machine`, `sealed_key` or `open_id`: 422; no device signature that checks, or a token that isn't a
    paired device's: 403;
  - a `sealed_key`, `open_id` or `signed` on any other format: 422;
  - a pane the catalogue doesn't know is direct-only when its open brings a key; the node's `opened` says
    which of the two it is, and core records that.
- **No snapshot,** no `pane` frame through core either way, and never idle while a path is attached. A call
  pane is its opener's only: another device joins by opening its own.

## What the node's `opened` carries

The extension's `pane.open` answers `{format: "call", title, call: {down, up}}`. The node passes it on in
`opened`, with `direct` as a video pane's:

```json
{"t": "pane_ctl", "id": "pane_40", "op": "opened", "format": "call", "title": "Call in #board-eng",
 "call": {"down": {"codec": "opus", "rate": 48000, "channels": 1},
          "up":   {"codec": "opus", "rate": 16000, "channels": 1}},
 "direct": {"port": 7744, "addrs": ["192.168.1.20"], "iroh": "<node id>", "relay": "https://…"}}
```

- `down` is the sound the node sends (the agents' voices); `up` is what it wants from the mic.
- Each is a video pane's `audio` shape: `codec` is 1 to 16 of `[a-z0-9]`, `rate` a whole 8000 to 96000,
  `channels` 1 or 2. Both are required. Core passes only these fields, and drops an `opened` with either
  missing or not well formed.
- `codec` is `opus` in v1: one Opus packet a frame, 20 ms each. The app records at its own rate and
  resamples to `up.rate`.
- Core's checks stop at the shape. What follows is the node's and the apps', and VOICE-5 settles it.

## On the direct paths (VOICE-5 settles this)

Attaching is a video pane's handshake under its own names: `call_attach` and `call_attached`, attach key
info `"pointman-call-attach-v1"`, `ws://<addr>:<port>/call`, iroh ALPN `pointman/call/1`.

After attaching, everything is a sealed frame, both ways: a binary WebSocket message, or length-prefixed
on iroh, as video's are. The nonce is `u32 BE direction ‖ u64 BE seq`, each direction with its own seq from
0, so the one key never seals two frames under one nonce:

| Direction | Way | What |
|---|---|---|
| `2` | node → app | Sound: the agents' voices (as video's sound) |
| `3` | app → node | Sound: the mic |
| `4` | node → app | Events, as JSON: `flush`, and the call's own (joined, speaking, caption, block, floor…) |
| `5` | app → node | Controls, as JSON: `mute`, `hand` |

- **A sound frame** seals `u64 captured_ms ‖ u64 seq ‖ one Opus packet`, as video's does.
- **The app seals each mic frame once** and sends those bytes on every attached path. The node takes each
  seq once, in order, and drops one at or below the last it took. Muted, the app sends no mic and spends no
  seq.
- **Barge-in:** when the person talks over an agent, the extension tells the node. The node drops every
  path's queued sound at once, then sends `{"kind": "flush", "through": <the last down seq>}` (direction
  4). The app drops what it has buffered up to that seq, and anything older still arriving.
- **On a path:** events first, then sound in order. Each way keeps up to 500 ms of sound per path and drops
  the oldest past that. Never newest-wins: a gap in a voice is heard.
- **The app plays** with a jitter buffer of about 60 ms, and records with the device's echo cancelling on.
- **Pings** as video's: WebSocket pings, or an empty frame on iroh, both ways. No path for 60 s: the node
  closes the pane (`no_viewer`).

## Events (direction 4)

Each event is a JSON object with a `kind`, sealed as one frame. The extension sends them (`pane.event`)
and the node passes them on unchanged, except `flush`, which is the node's own. The call view draws these
five (loupe, [17576]). More kinds (a block, the floor) come later; an app ignores a kind it doesn't know.

| `kind` | Fields | The app shows |
|---|---|---|
| `joined`, `left` | `handle` | Who's in the call |
| `speaking` | `handle`, `on` (bool) | Who's talking now |
| `caption` | `handle`, `text`, `final` (bool), `id` | A live caption, replaced by each with its `id` until `final` |
| `flush` | `through` (the last down seq to drop) | Nothing: it drops buffered sound (barge-in, above) |
| `ended` | `reason` | Why the call ended, before the pane closes |

## Counts

- The node's `closed` carries `bytes_down` (what its paths wrote) and `bytes_up` (what they read), on the
  wire, nonces and tags included.
- Core records both (`panes.bytes_down`, `panes.bytes_up` and the audit), also when they come after a close
  the app or core made: core waits 60 s for them, as for video.

## Between the extension and the node (proposed: VOICE-5 settles)

| Method | From | Params |
|---|---|---|
| `pane.open` | node | as for every pane; answer `{format: "call", title, call: {down, up}}` |
| `pane.audio` | extension | `{pane, captured_ms, opus}`: one packet, base64 |
| `pane.mic` | node | `{pane, seq, captured_ms, opus}`: one packet, base64, in order |
| `pane.flush` | extension | `{pane}`: a barge-in. The node drops queued sound and sends `flush` |
| `pane.event` | extension | `{pane, event}`: a JSON object, at most 64 KiB, sealed to the app |
| `pane.input` | node | `{pane, seq, event: {kind: "mute" \| "hand", …}}`: the app's controls |
| `pane.viewers` | node | `{pane, attached}`, as video's |
| `pane.close` | node | `{pane, reason}` |
