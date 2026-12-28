# Video in calls (VOICE-30; James, #pm-voice "Voice and Video", thread 22556 [22557])

James: "while in calls … show camera feeds or screen shares with agents and have the agents able to coherently
discuss what is being displayed on screen in real time."

This page is the interface every part builds against (VOICE-31). It adds to [call.md](call.md) (the call pane
and its paths), [calls.md](calls.md) (the typed Call) and [video.md](video.md) (video panes). Nothing in those
changes except where this page says so.

| Part | Task | Who |
|---|---|---|
| Core: shares in the Call, the RPCs, the events, the card | VOICE-32 | shipwright |
| Node: frames up and down a call's paths, frames into agents' turns, `look` | VOICE-33 | shipwright |
| The engine's turn times; the agents' prompt; measurements | VOICE-34 | voicelab |
| Mac: share a screen, a window or the camera; show a video pane; the stage | VOICE-35 | loupe |
| iPhone and iPad: share the camera; the stage; the screen next | VOICE-36 | loupe |

## How it fits

```
sharer's app ──(6: share frames)──▶ call's node ──(7)──▶ every other app in the call
                                        │
                                        ├─ keeps the last 10 s of each share, in memory only
                                        │
                                        └─ each turn it passes to an agent (say) carries the frame
                                           showing as the person spoke, if that agent hasn't seen it
```

- **Core never sees a frame,** as for video panes and call sound. It knows who shares what, and when.
- **One way in:** every share, a camera, a screen or a node's video pane, comes up the sharer's own call pane.
  "Show in call" for a video pane is the app forwarding the frames it already gets: it works for a camera on
  any machine, and the node needs one way in only.

## Core: shares in the Call (VOICE-32)

The exact .proto is shipwright's, in proto/pointman/v1/calls.proto
([1f986ebe](https://github.com/pointman-ai/pointman/commit/1f986ebe49899b0b1da5f82c1cf36414c2b6a2be),
`shipwright/voice-32-proto`); in short:

- **`CallShare`:** `id` (a `CallShareId`, `share_N`, core's number), `no` (1..65535 on the wire, never reused in a
  call), `member`, `kind` (CAMERA, SCREEN, PANE), `title` (1..80 chars: "MacBook Pro Camera", "Display 1"), `pane`
  (PANE: the video pane shown), `started_at`, `live_at` (the node's first frame of it), `ended_at` and
  `end_reason`: stopped, left, pane_closed, call_ended or no_frames.
- **`Call.shares` = 14:** the live shares while it's live; every share once it's ended.
- **`StartCallShare`** (call, kind, title, pane) answers the share and the Call. **`StopCallShare`** (call, share).
- **`ReportCallShare`** (call, share, `live_at` or ended): the node's, for the share's first frame and its end.

- **Who:** a person who's in the live call (a member whose pane is attached). Agents don't start shares in v1.
- **How many:** one CAMERA and one SCREEN per person, and PANE shares up to 4 per call. A second of a kind
  answers 409 with the one there.
- **PANE:** the pane is a video pane the caller has open (its opener), on any machine.
- **Then:** core sends the call's node `call.share {call, share, no, member (a handle), kind, title}`, and
  `call.unshare {call, share}` when it ends. The node reports `live_at` with `ReportCallShare` on the share's first
  frame. No frame within 15 s of `call.share`: the node reports it ended (`no_frames`). That's the only time
  silence ends a share: once live, a share never ends for want of frames, since a still screen sends none for
  minutes. The app needn't resend, as the node keeps each share's newest frame for the stage and for agents. A
  device that's gone ends its shares anyway: its pane closes after 60 s with no path (callshare, callsee, [22714]).
- **A share ends** on `StopCallShare` (stopped), when its person leaves (left) or the shown pane closes
  (pane_closed), when the call ends (call_ended), and when the node reports it ended. `call.updated` carries the
  shares each time.
- **The card and the transcript** keep each share's span, never an image: "James shared their screen (Display 1)
  12:03–12:10".
- The CLI and MCP get both RPCs from the .proto, as every service does.

## The wire: two new directions (VOICE-33, the apps)

On a call pane's paths ([call.md, On the direct paths](call.md#on-the-direct-paths)), after `call_attached`:

| Direction | Way | What |
|---|---|---|
| `6` | app → node | A share frame: the sharer's camera, screen or forwarded video pane |
| `7` | node → app | A share frame: someone else's, for the stage |

**A share frame** seals:

```
u64 BE  captured_ms   (Unix ms when the device captured it)
u64 BE  seq           (the nonce's seq: one count per direction per pane, as for sound)
u16 BE  share_no      (CallShare.no)
u16 BE  width
u16 BE  height
...     one whole JPEG
```

- **Size:** a frame up to 256 KiB (directions 6 and 7 only; the rest stay at 128 KiB). The JPEG's long edge is at
  most 1920 px for a screen and 1280 px for a camera. A dense screen can be over 256 KiB as one JPEG: the app
  lowers the quality until it fits. **256 KiB is the whole frame on the wire** (262,144 bytes, nonce and tag
  included, as the 128 KiB cap has always been counted), so a JPEG is at most 262,094 bytes: 256 KiB less the
  12-byte nonce, the 22-byte head and the 16-byte tag. A frame over it ends the path (callnode, [22765]).
- **Rate:** at most 5 frames a second per share. A screen sends a frame only when the picture changes
  (ScreenCaptureKit gives one only then); a camera at a steady rate.
- **A still screen:** until its `share {on: true}` event comes back, the app resends its newest frame every 1 s,
  so a first frame that reached the node before core's `call.share` isn't the only one (shipwright, [22581]).
- **Newest wins,** unlike sound: each path keeps at most one waiting frame per share, and a newer one replaces it.
  Video never holds up sound or events: a path writes events, then sound, then video.
- **Up (6):** the node takes each seq once, in order, as for the mic. It drops (and counts) a frame whose
  `share_no` isn't a live share of that pane's person: one person can't send into another's share.
- **Down (7):** the node seals each frame again under every other attached pane's key with that pane's own
  direction-7 seq. Never back to the sharer's own pane.
- **What ends a path** gains: a direction-6 frame over 256 KiB, or one whose `share_no` is 0.

### The `share` event (direction 4)

| `kind` | Fields | When | The app shows |
|---|---|---|---|
| `share` | `id`, `no`, `handle`, `share`: `camera`, `screen` or `pane`, `title`, `on` (bool) | A share starts (its first frame) or ends | The share on the stage, or takes it off |

A replay ([call.md, Events](call.md#events-direction-4)) sends a `share {on: true}` for each live share after
`members`, and then that share's newest frame on direction 7, so a device that joins late doesn't see a blank stage
until the picture changes. An app that knows `no` draws direction-7 frames under it, and drops frames for a `no` it
doesn't know.

### Known answers

Key bytes 0…31, captured_ms 1760576400123, width 2, height 1, the JPEG `ffd8ffd9`
(node/src/call.rs and the apps test them):

| Frame | Bytes (hex) |
|---|---|
| Share, direction 6, seq 0, share 1 | `0000000600000000000000003713e4c9e898a1a96be704fb2125d275e42527b66d121ac67fd8d6c58b9ad6f48f6ba9f69c4aeb6a0b64` |
| Share, direction 7, seq 3, share 2 | `0000000700000000000000031e1f670304210a10fe0481d96b209d0cc61e6b6fa74e9333c0c0270f1a720eccb78be04af3def0a056da` |

## Agents see (VOICE-33, VOICE-34)

**What the node keeps:** for each live share, its frames from the last 10 s at most one a second, plus the
newest. In memory only, gone when the share ends.

**Each turn:** the engine's `agents.say` gains the turn's times, `from_ms` and `to_ms` (when the person started
and stopped speaking, in captured time). With each `say`, for each live share (the 2 most recently changed at
most), the node picks the newest frame captured at or before `to_ms`, the frame showing as they finished
speaking, and sends it if that agent hasn't seen it:

- **One clock:** the speaker and the sharer can be on different devices whose clocks differ by seconds. The node
  maps each path's `captured_ms` onto its own clock first (by the smallest arrival-minus-captured it has seen on
  that path), then compares (shipwright, [22581]). The engine does the same for the mic, so `from_ms` and `to_ms`
  come already on the node's clock, as Unix ms, both always set on a person's turn (voicelab, [22583]).

- **Seen** compares the frame with the last frame of that share sent to that agent. A share it has never seen
  always goes.
  - **A screen or a pane:** changed if any 32 px tile of a 1280 px grey copy differs from the same tile by a mean of
    over 4 grey levels. A small hash calls a screen unchanged when only its text changes (a test failing: 3 bits
    apart), which is exactly when someone asks about it (voicelab, [22582]).
  - **A camera:** a 64-bit difference hash (dHash of a 9×8 grey copy), its threshold set from a real camera's noise
    (VOICE-35), since every camera frame differs a little.
- **Size:** scaled to a long edge of 1280 px and re-encoded as JPEG quality 75 (about 1,400 image tokens).
  voicelab picks the final size from VOICE-34's measurements.
- **Cap:** at most one frame per share per agent a minute (`node.calls_pictures`, never under 2 s; VOICE-67), since
  every picture stays in the session and slows its later answers. A `look` at the whole share counts as one. A frame
  that changed inside that gets a line instead:
  `[james's screen: it changed since you last saw it a moment ago; look to see it now]`.
- **Into the session:** the user message's `content` becomes a list. A caption and the image for each frame
  sent, then the words as today:

  ```json
  {"type": "user", "message": {"role": "user", "content": [
    {"type": "text", "text": "[james's screen, \"Display 1\" (share_3), as they spoke at 12:03:05]"},
    {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "…"}},
    {"type": "text", "text": "James: what's wrong with this test?"}]}}
  ```

  A share whose frame isn't sent gets one text line instead: `[james's screen: unchanged since you last saw it]`.
  Captions name people by handle, as the engine's words do, and each share by its id, so `look(share)` can ask
  for that one (callsee, [22937]).
  A share that started or ended since the agent's last turn says so in one line too.
- **The prompt** (VOICE-34): what these images are, refer to what's visible concretely, say when something is too
  small to read (and `look` at a region instead), and don't describe a picture nobody asked about.
- **`say` isn't held up:** the node answers `agents.say` as soon as the turn is queued, then picks, scales and
  encodes the frame. The engine's speech-to-text waits on that answer (voicelab, [22582]).
- **Two agents:** each agent is given what was said since its own last turn, as text before its words (the engine's
  side, VOICE-34). The per-agent seen rule already sends each frame to each agent once.
- **Open, decided by VOICE-34's measurements:** every frame stays in the live session's context for the whole call
  (about 1,400 tokens each at 1280 px), so a long share could push a session into compacting mid-call. voicelab
  measures it, and if needed this page gains an image budget per call.

**`look`:** an agent in a call can look again mid-answer. It's a tool on the session's own `pointman` MCP server,
which its node already serves, listed only while the agent is in a call. The node answers it itself, so frames
stay off core. (A server of its own wouldn't do: a live session's servers are fixed when it starts. shipwright,
[22581].)

- `look(share?, region?)` returns the newest frame of each live share (or the one named), scaled as above with its
  caption, as MCP image content. With `region` (`{x, y, w, h}`, fractions of the frame from its top left), it's a
  crop of the newest full-size frame instead, up to 1280 px: at 1280 px a retina 12 pt line is about 11 px tall, so
  zooming in may be the only way to read small text (voicelab, [22582]). At most once every 2 s per agent; no live
  share answers "nothing is shared".
- It's NodeToolService.Look in proto/pointman/node/v1/node_tools.proto (TYPES-14): named, described and taking its
  inputs as core's tools do (doors.py's `node_tools`), served from node/src/node_tools.rs's table. Its answer is
  each share's `caption: …` line with its picture right after it.

**Agents on another machine** (VOICE-23, VOICE-28): the frames chosen for a turn go with that turn's `say` over
the direct node-to-node stream, as `Say.shown` (`[{caption, jpeg?}]`) on the relay frame, and `look` asks the
call's node over the same stream (`look {id, share?, region?}`, answered by `looked {id, shown, error?}`; their dict
forms are in proto/fixtures/stream/call_relay.json). When there's no direct stream, a turn goes through core as
today but without images, with the line
`[James is sharing their screen, but it can't reach you right now]`.

**Never through core:** no image, `look` or its answer ever goes through core. That includes VOICE-28's resend of
unacked frames through core after a fallback: the node strips their images first and adds the one line. Core
drops, and logs, any that reach it.

## Privacy

- **Where frames go:** the sharer's device, the call's node, the call's other devices, and the call's agents'
  live sessions (so to the agents' model, as their words are). Never core, never a disk, never a log.
- **What's kept:** each share's span on the Call and its card. No image anywhere.
- **The sharer always knows:** a red "Sharing" pill in the call bar and view, with what's shared, while any share
  of theirs is on. The Mac's picker shows exactly which display or window.
- **A share stops** with StopCallShare, leaving, the call ending, the pane closing, the Mac sleeping or locking, and
  the iOS app going to the background, for a camera. An iPhone or iPad screen share (a broadcast extension) is made
  to show other apps, so it goes on while the app is behind them, with iOS's red recording pill shown the whole time,
  and stops when the broadcast does (loupe, [22811]).

## Out of v1

- Agents starting shares (an agent showing a node's camera). It needs an app-less way in: next.
- iPhone and iPad screen sharing: VOICE-36's second step, a ReplayKit broadcast upload extension.
- Audio from a share (a video's sound).
- H.264 instead of JPEG: worth it if bandwidth measures badly (VOICE-37).
