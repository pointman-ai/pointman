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
| Apps: open, attach, draw (iPad, iPhone; the Mac app, Next, shows a pane's pictures) | `ios/`, `macos-next/` | helper vidapps |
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
    as video when its open brings a key (vidcore, [11785]), until its node's `opened` says it's a call pane
    ([call.md](call.md), which opens exactly as this does). Who may open one: anyone who may use the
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
- **The listener** is the terminals' one (same port, same `Origin` refusal, 5 s to attach), at
  `ws://<addr>:<port>/video` (`/term` stays terminals'; vidnode, [11652]). It takes `video_attach` there: at
  most 8 connections per pane (a ninth sends the oldest away), inside its 64 in all. It's up while a
  terminal or a video pane is open.
- **iroh:** ALPN `pointman/video/1`, one bidirectional stream per pane: the app writes an empty line
  first, then the same JSON lines. The node writes JSON lines up to and including `video_attached`, then
  only frames as below; the app writes JSON lines throughout (`video_ctl`, pings).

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
- **Every path attached** gets each frame, sealed once (one seq), each path with its own pending one
  ([11652]). While no path is attached the node sends nothing and spends no seq.
- **At most 4 MiB** a frame on the wire (nonce and tag included). The node drops a bigger one from the
  extension and logs it once.
- **App to node,** after attaching, JSON text: `{"t": "video_ctl", "id": "pane_31", "op": "hint",
  "max_fps": 15, "max_width": 1280}` when its view changes size or goes out of sight (`max_fps: 0`
  pauses). The node passes it to the extension as `pane.input {pane, seq, event: {kind: "hint", max_fps,
  max_width}}`.
- **Pings:** the app pings each path every 5 s (WebSocket ping; on iroh, `{"t": "ping"}`), and a path
  with nothing heard for 15 s is dropped, as for terminals, on both kinds of path. On iroh the node
  answers each ping with an empty frame (length `00 00 00 00`, nothing after it) unless a frame is
  waiting to go, so a paused pane's path still hears something; the app takes an empty frame as heard
  and nothing else (vidapps, [11658]).

**Known answer** (node/src/video.rs's test, checked against Python's `cryptography`), for the apps to check
theirs against:

| | |
|---|---|
| key | bytes `00 01 02 … 1f` |
| seq, captured_ms, width × height | `7`, `1760576400123`, 1280 × 720 |
| JPEG | `ff d8 ff d9` |
| on the wire (52 bytes, hex) | `000000010000000000000007` `ebfcddef10ccd315b795d6653f48fd5617973d7c440d760e9a89ce6b9ee3bbaa0e0f168d40124bfe` |
| attach key (hex) | `b46a5827981dd50a2d78a7106f7817700b6ed3b0404b0e33f751779ca3bb2662` |
| app's proof, node challenge `10 11 … 1f`, id `pane_31` | `9fBCl7AeN4bh4ukPztTMp8v3lzPqKrSQ8CeG4SoKk90=` |
| node's proof, app challenge `20 21 … 2f`, id `pane_31` | `YoDhlcc086VOrJmvIaqzrLJpZdoMfC1HT5Dzq/15pGA=` |

**Core and the node, while frames flow:**
- The node tells core `pane_ctl {op: "direct", id, on}` when a path attaches or its last one drops, as
  `term_ctl` does. Core doesn't close a video pane as idle while it's direct.
- **No viewer for 60 s** (no path attached, counted from the open and from each time the last one goes):
  the node closes the pane, `closed {reason: "no_viewer"}`, and tells the extension `pane.close`.
- The node's `closed` carries `bytes_down` (the frames' bytes written on its paths), for every close of a
  video pane, one core or the app asked for included ([11673]). Core records it (`panes.bytes_down` and the
  audit), also when it arrives after a close the app or core made: core waits 60 s for it.
- **After a drop** of the node's stream, straight after its `pane_ctl resume` the node says
  `pane_ctl {op: "direct", id, on: true}` for each video pane it still holds that has a path attached,
  since core forgot (vidcore, [11672]).

## Sound (James, [11837]: "add it now, ship together")

A video pane can carry sound beside its pictures, on the same key and paths. It's optional: the extension
says whether there is any, and the app can turn it off.

- **Opening:** the extension's `pane.open` answer may add `audio` to `video`:
  `{"codec": "aac", "rate": 48000, "channels": 1}`. `codec` is `aac`: AAC-LC in ADTS, so each frame says its
  own length. `rate` is 8000 to 96000, and `channels` 1 or 2. The node passes it in `opened`'s `video`, and
  core checks and passes it too. With no `audio` the pane has no sound.
- **On the wire:** an audio frame goes on the same paths as the pictures, in the same framing (a binary
  WebSocket message, or length-prefixed on iroh): `nonce (12) ‖ ciphertext ‖ tag (16)`, under the pane's
  key. Its nonce's direction is `2` (node→app, sound) instead of `1`, with its own `seq` from 0. A key never
  seals two frames under one nonce, because the two directions count apart. The app tells sound from
  pictures by that direction. It seals:

  ```
  u64 BE  captured_ms   (when the first sample in it was captured, Unix ms)
  u64 BE  seq           (the nonce's)
  ...     one or more whole ADTS frames
  ```
- **Not newest-wins:** a gap in sound is heard, so the node keeps up to 500 ms of sound frames per path, in
  order, and drops the oldest past that. Pictures stay newest-wins.
- **Playing:** the app plays sound with a jitter buffer of about 150 ms. It shows each picture when its
  `captured_ms` comes up on the same clock as the sound, so they stay in step. With no sound, pictures
  show as they come, as before.
- **Off:** the pane has a speaker button, on by default when there's sound. Off sends
  `{"t": "video_ctl", "id", "op": "hint", "audio": false}`, which the node passes on as `pane.input
  {event: {kind: "hint", audio: false}}`. When no attached path wants sound, the extension stops
  capturing it, so a microphone is never open with no one listening.
  - **In the node** (vidnode): `audio` is each path's own. A path wants sound from when it attaches until
    its app says `audio: false`, and its queued sound is dropped then. The extension hears `{kind: "hint",
    audio}` only when *any attached path wants sound* changes: off when the last path wanting it turns it off
    (or goes, while others stay), on when one wants it again (a new path does). It never hears it for the
    last path going: `pane.viewers {attached: 0}` says that. Sound is sealed only while a path wants it, so
    no seq is spent meanwhile. A hint may carry `audio` with `max_fps` and `max_width`, or alone.
  - **On a path,** text goes first (the attach's), then sound in order, then the newest picture.
- **Between the extension and the node:** a notification `pane.audio {pane, capturedMs, aac}` (`aac`
  base64, at most 64 KiB). The extension sends one about every 20 to 100 ms.
- **Known answer** (node/src/video.rs's test, checked against Python's `cryptography`): key `00 01 … 1f`,
  seq `3`, captured_ms `1760576400123`, AAC `ff f1 50 80 01 1f fc 21` → on the wire (52 bytes, hex)
  `000000020000000000000003` `ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617`.
- **cam:** a camera's own sound when it has one (a USB webcam's microphone, a capture card's HDMI audio),
  through ffmpeg (`avfoundation "<video>:<audio>"`, or `alsa` on Linux), encoded with ffmpeg's `aac` to
  ADTS. A setting `audio` takes `camera` (the default), `none`, or a microphone's number or any part of its
  name. A gphoto2 body's live view has no sound, so with `camera` it has none, unless `audio` names a
  microphone.

## Between the extension and the node

| Method | From | Params | Answer |
|---|---|---|---|
| `pane.open` | node | as for every pane | `{format: "video", title, video: {codec, width, height, fps, audio?}}` |
| `pane.frame` | extension (notification) | `{pane, capturedMs, width, height, jpeg}` (`jpeg` base64) | — |
| `pane.viewers` | node (notification) | `{pane, attached}`: how many paths are attached now | — |
| `pane.audio` | extension (notification) | `{pane, capturedMs, aac}` (`aac` base64: whole ADTS frames, at most 64 KiB) | — |
| `pane.input` | node | `{pane, seq, event: {kind: "hint", max_fps, max_width, audio}}` | `{}` |
| `pane.close` | node | `{pane, reason}` | nothing |

- The node keeps only the newest frame per pane, so a slow viewer never queues frames in the node.
- An extension should capture only while `attached` is above 0, so a camera's light is off when no one
  is watching.

## The cam extension (pointman-ai/pointman-cam)

Any camera a node can see: built-in ones, USB webcams, a camera in USB streaming mode (James's Sony a6400),
capture cards. It captures with `ffmpeg` (`avfoundation` on macOS, `v4l2` on Linux), which nodes already
need for media. Rust, `runtime = "binary"`, released like rota.

- **Commands** (`create_job`; agents and people):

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

**On the typed protocol (TYPES-9)** these are `PaneFrameRequest` and `PaneAudioRequest` (extension/v1/protocol.proto): ids
are `{"value": "pane_12"}`, `capturedMs` a string, and `jpeg`, `aac` and `opus` base64 `bytes`. The node's limits are the
same, kept in video.rs and call.rs.
