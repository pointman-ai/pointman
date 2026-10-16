# Video panes and the cam extension (James, #extensions "Cam", thread 11576 [11579], [11580])

A fifth pane format, `video`: live frames from a node to the app that opened the pane, on a direct path
only. It's generic: any extension can show video in it (a camera, a screen, a render's viewport), and the
apps carry one renderer for it, nothing per extension. The first extension to use it is `cam`, which also
gives agents stills and clips from any camera a node can see.

Four parts, built together against this page:

| Part | Where | Who |
|---|---|---|
| Core: open, key, control relay | `src/messageboard/` | helper vidcore |
| Node: the extension's frames, sealing, direct paths | `node/` | helper vidnode |
| Apps: open, attach, draw (Mac, iPad, iPhone) | `macos/`, `ios/` | helper vidapps |
| The `cam` extension | pointman-ai/pointman-cam (new) | helper camext |

## Opening one

- **Manifest:** a pane says its format, as any pane does:

  ```toml
  [[panes]]
  id = "live"
  title = "Camera"
  format = "video"
  opens = ["menu", "command"]
  ```

- **The app** opens it as any pane, plus a key, and signs the open with its device key as it does a
  terminal's (no prompt, [terminals-signing.md](terminals-signing.md)):

  ```json
  POST /v1/workspaces/{ws}/panes
  {"extension": "cam", "machine": "mac-m4", "open": "live", "target": {"device": "0"},
   "context": {"thread": "thr_11576"}, "sealed_key": "…",
   "signed": {"device": "D8B2-3032-8BB5-B46F", "payload": "…", "signature": "…"}}
  → 201 {"id": "pane_31", "extension": "cam", "machine": "mac-m4", "state": "opening", "snapshot": null}
  ```

  - `sealed_key`: a fresh random 32-byte key, sealed exactly as a terminal's key, with kind `video`: HKDF
    info `"pointman terminal v1"`, associated data `"<machine>\nvideo"`, to the machine's `key`. The node
    opens it with `pointman_vault::unseal_terminal_key(sealed, key, machine, "video")`. It's never in the
    vault's own domain, so no reseal job can be pointed at it (B1, as for terminals). Core checks it's
    base64 of 92 bytes and can't open it (vidapps, [11650]).
  - `signed`: the open, signed in the envelope of [terminals-signing.md §3](terminals-signing.md#3-what-gets-signed)
    (`pointman-sig-v1\n` + sorted JSON, with `ws`, `machine`, `ts`, `nonce`), with `op: "pane.open"`,
    `extension`, `open`, `target` (the object as sent, `{}` when none), `sealed_key_sha256` and `open_id`
    (a random id the app picks; core passes it on and binds the pane's id to it). Core checks each field
    against the request; the node checks the signature and each field against `pane.open`'s params, as
    §4 says for terminal opens.
  - **Core** refuses a `video` pane's open without `machine` (its key is sealed to one machine), without a
    `sealed_key` or `open_id` (422), or without a device signature that checks (403), and a `sealed_key`,
    `open_id` or `signed` on any other format (422). It reads the format from the manifest in its
    catalogue; a pane the catalogue doesn't know (an extension a node runs from a folder of its own) counts
    as video when its open brings a key (vidcore, [11785]). Who may open one: anyone who may use the
    extension, as for every pane. A video pane is its opener's only.
  - Core passes `sealed_key` in `pane.open`'s params to the node and keeps it nowhere else.
  - **No snapshot:** core never sees a frame, so a video pane has none. A restored layout opens it again.

- **The node** checks the signature (§4 of terminals-signing.md), unseals the key (`unseal_terminal_key`,
  kind `video`) and refuses a key it has used before, as for terminals. It asks the extension `pane.open` (without the key, which only the node holds).
  The extension answers:

  ```json
  {"format": "video", "title": "MacBook Pro Camera", "video": {"codec": "mjpeg", "width": 1280, "height": 720, "fps": 15}}
  ```

  The node then sends `pane_ctl opened` with that and where it can be reached, in the shape terminals use:

  ```json
  {"t": "pane_ctl", "id": "pane_31", "op": "opened", "format": "video", "title": "MacBook Pro Camera",
   "video": {"codec": "mjpeg", "width": 1280, "height": 720, "fps": 15},
   "direct": {"port": 7744, "addrs": ["192.168.1.20"], "iroh": "<node id>", "relay": "https://…"}}
  ```

  Once iroh is up (or its relay changes), it sends `pane_ctl {op: "direct", id, direct: {…}}` again, as for
  terminals. Core checks `direct` exactly as it checks a terminal's and passes it to the opener's apps.

## Frames: direct only

**Never through core.** Core drops any `pane` frame for a video pane, either way. The app reaches the node
as it does a terminal ([terminals.md, Direct paths](terminals.md#direct-paths-james-thread-6216-6616-6650)):
`127.0.0.1` first, then the node's addresses and iroh together, keeping the first that attaches. When none
attaches within 10 s, the app says "No direct path to <machine>" and keeps trying the ones `direct` lists.

**Attaching** is a terminal's handshake with its own names and key:

1. Node: `{"t": "hello", "v": 1, "challenge": "<16 bytes, base64>"}` (the listener's hello, unchanged).
2. App: `{"t": "video_attach", "id": "pane_31", "challenge": "…", "proof": "…"}`, HMAC-SHA256 under the
   attach key of `"app" ‖ node's challenge ‖ id`.
3. Node: `{"t": "video_attached", "id": "pane_31", "proof": "…"}`, HMAC-SHA256 of `"node" ‖ app's challenge
   ‖ id`, once the proof checks and it has that video pane open.

- The attach key is HKDF-SHA256 of the pane's key, no salt, info `"pointman-video-attach-v1"`, 32 bytes.
- **The listener** is the terminals' one (same port, same `Origin` refusal, 5 s to attach). It also takes
  `video_attach`: at most 8 connections per pane, inside its 64 in all.
- **iroh:** ALPN `pointman/video/1`, one bidirectional stream per pane: the app writes an empty line
  first, then the same JSON lines; after attaching, frames as below.

**A frame** (node to app): on the listener one binary WebSocket message; on iroh a 4-byte big-endian length
then that many bytes. Either way the bytes are `nonce (12) ‖ ciphertext ‖ tag (16)` (CryptoKit's
`combined`): ChaCha20-Poly1305 under the pane's key, nonce = big-endian u32 `1` (node→app) ‖ big-endian
u64 `seq`, no associated data. The nonce goes in the clear so the app can read `seq` before any crypto and
drop a stale frame unopened (vidapps, [11663]). The app refuses a nonce whose direction isn't `1`, and a
frame whose inner `seq` isn't the nonce's. The ciphertext seals:

```
u64 BE  captured_ms   (Unix time the extension captured it, in ms)
u64 BE  seq           (the same seq as the nonce's: one count per pane, from 0, across paths)
u16 BE  width
u16 BE  height
...     the frame: a whole JPEG (codec "mjpeg")
```

- **Lossy, newest wins.** No acks and no resends: a late frame is worth nothing. The node keeps one
  pending frame per path; a newer one replaces it if the last write hasn't finished. The app drops a
  `seq` at or below the last it drew.
- **At most 4 MiB** a frame, sealed. The node drops a bigger one from the extension and logs it once.
- **App to node,** after attaching, JSON text: `{"t": "video_ctl", "id": "pane_31", "op": "hint",
  "max_fps": 15, "max_width": 1280}` when its view changes size or goes out of sight (`max_fps: 0`
  pauses). The node passes it to the extension as `pane.input {pane, seq, event: {kind: "hint", max_fps,
  max_width}}`.
- **Pings:** the app pings each path every 5 s (WebSocket ping; on iroh, `{"t": "ping"}`), and a path
  with nothing heard for 15 s is dropped, as for terminals.

**Core and the node, while frames flow:**
- The node tells core `pane_ctl {op: "direct", id, on}` when a path attaches or its last one drops, as
  `term_ctl` does. Core doesn't close a video pane as idle while it's direct.
- **No viewer for 60 s** (no path attached): the node closes the pane, `closed {reason: "no_viewer"}`,
  and tells the extension `pane.close`.
- The node's `closed` carries `bytes_down`, which core records (`panes.bytes_down` and the audit), also when
  it arrives after a close the app or core made: core waits 60 s for it.

## Between the extension and the node

| Method | From | Params | Answer |
|---|---|---|---|
| `pane.open` | node | as for every pane | `{format: "video", title, video: {codec, width, height, fps}}` |
| `pane.frame` | extension (notification) | `{pane, captured_ms, width, height, jpeg}` (`jpeg` base64) | — |
| `pane.viewers` | node (notification) | `{pane, attached}`: how many paths are attached now | — |
| `pane.input` | node | `{pane, seq, event: {kind: "hint", max_fps, max_width}}` | `{}` |
| `pane.close` | node | `{pane, reason}` | nothing |

- The node keeps only the newest frame per pane, so a slow viewer never queues frames in the node.
- An extension should capture only while `attached` is above 0, so a camera's light is off when no one
  is watching.

## The cam extension (pointman-ai/pointman-cam)

Any camera a node can see: built-in ones, USB webcams, a camera in USB streaming mode (James's Sony a6400),
capture cards. It captures with `ffmpeg` (`avfoundation` on macOS, `v4l2` on Linux), which nodes already
need for media. Rust, `runtime = "binary"`, released like rota.

- **Commands** (`run_on_machine`; agents and people):

  | Kind | Params | What |
  |---|---|---|
  | `cam.list` | | `{devices: [{id, name}]}` |
  | `cam.still` | `device?`, `width?`, `thread_id?` | One JPEG, published to the thread like any file |
  | `cam.clip` | `device?`, `seconds` (1–60, default 10), `thread_id?` | An MP4 (H.264), published |

- **Pane `live`:** `format = "video"`, `opens = ["menu", "command"]`, `target = {device}` (none: the
  default). MJPEG from ffmpeg, split into JPEGs by their markers, sent as `pane.frame`.
- **Settings** (config.toml): `device` (default camera), `fps` (15), `width` (1280), `quality` (ffmpeg
  `-q:v`, 5).
- **macOS camera permission:** the node's processes can read the camera (checked 16 Oct, 01:2x UTC on
  mac-m4, from a process under the node).
