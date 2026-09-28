# dailies

Review the channel's work in progress from an iPhone: videos, concept art, 3D
models, audio passes, Claude's HTML review pages and the current DaVinci
Resolve cut. The Mac publishes to a review server, and the phone reads from
that server, so you can still review when the Mac is asleep or offline.

```
 Mac                                   review server                  iPhone
┌──────────────────────────┐  upload  ┌──────────────────────┐  HTTPS  ┌────────────────┐
│ dailies agent            │ ───────▶ │ dailies serve        │ ◀────── │ Dailies app    │
│  watches ~/Documents/    │          │  SQLite + blobs      │         │  feed, viewers,│
│  youtube, makes proxies, │ ◀─────── │  (disk or S3)        │ ──────▶ │  notes, Mac tab│
│  Resolve, Blender        │ requests │  signed media URLs   │         │                │
└──────────────────────────┘  + notes └──────────────────────┘         └────────────────┘
```

Right now the server runs on the Mac (the local phase). Moving it to Hetzner
is a config change; see [deploy/README.md](deploy/README.md).

## What gets published

The agent watches `~/Documents/youtube`. When a file is new or has changed,
it waits for the size and modified time to hold still for 20 seconds, so it
doesn't pick up an OBS recording or render that's still being written. Then it
publishes the file as a new **version** of that asset:

| Kind | What the phone gets |
|---|---|
| Video (`mp4 mov mkv …`) | An HEVC proxy made with VideoToolbox (1080p, 4 Mbps; `*/raw/*` footage gets 720p at 2.5 Mbps), plus a poster and a thumbnail. Files that are already light (such as the OBS recording) are only remuxed so they stream. |
| Image (`png jpg psd heic ai svg …`) | The original if it's already small, otherwise a flattened copy up to 4096 px. PSD, HEIC and AI files go through `sips` or Quick Look. |
| Audio (`wav mp3 flac …`) | AAC, plus a waveform. |
| 3D (`blend glb fbx obj usd*`) | Headless Blender renders a preview and exports a **USDZ**, which the phone can rotate in 3D or show in AR. |
| Review pages (`html`) | The page bundled with every local file it loads (the A/B WAVs, JSON, images). Large WAVs become AAC and paths outside the page's folder are rewritten, so the page works unchanged in the app. Files a page owns aren't published separately. |
| PDF | The original, plus a thumbnail of page one. |

**Numbered image sequences** (`Set-0001.png`, `Set-0002.png`, …: render
passes, simulations) become one video asset, `Set-####.png`, published once
the render has stopped writing frames. Frames published on their own before
the sequence formed are removed again.

**Bursts:** when many files land in one folder (a batch of debug images, an
asset catalog), the feed shows them as a single stack card that opens that
folder.

Files that were already there before the first run aren't published
automatically. Publish them with `dailies push`, or from the app: Mac tab >
Files on the Mac. Identical content is never stored twice.

Rules live in `~/.config/dailies/agent.toml`: which kinds to publish, what to
ignore, and proxy sizes per path pattern.

## Notes and Resolve

- Notes are pinned to a **timecode** for video and audio, and to a **point** for
  images. They sync back to the Mac as `<project>/review-notes.md`, so a
  Claude session working on that video can read them.
- **Mac tab > Render a preview** asks the agent to render the current Resolve
  timeline (or one you pick) to a 720p H.265 file. It's published with the
  timeline's layout (tracks, clips, markers), which the app draws under the
  player. Notes on a render become **markers on that Resolve timeline**:
  purple while open, green once resolved.
- **Automatic previews:** when the open timeline has changed since the last
  render, and neither the timeline nor the Mac's keyboard and mouse have been
  touched for 15 minutes, the agent renders a preview on its own. So when you
  step away, the latest cut shows up on the phone. Set
  `auto_render_idle_minutes = 0` in `agent.toml` to only render when asked.
- **Grab the current frame** publishes the frame under Resolve's playhead.
- The render saves your project's render settings to a temporary preset first
  and restores them afterwards. Resolve is busy while it renders.
- Resolve needs Preferences > System > General > External scripting using: Local.

Requests from the phone queue on the server. If the Mac is asleep, they run
when it comes back.

## Setup (local phase)

```bash
cd ~/Documents/dailies && uv sync
uv run dailies setup-local                                   # tokens + ~/.config/dailies/agent.toml
uv tool install --python 3.12 --with boto3 ~/Documents/dailies   # a copy outside ~/Documents
~/.local/bin/dailies launchd install                         # server + agent now and at login
~/.local/bin/dailies pair                                    # QR code for the phone
```

**Why the extra copy:** macOS won't let background (launchd) jobs read
`~/Documents`. So the server runs from the `uv tool` copy, and keeps its data
in `~/Library/Application Support/dailies`. The agent does have to read
`~/Documents/youtube`, so launchd starts it through a small signed helper app,
`~/Applications/Dailies Agent.app`. macOS asks once whether "Dailies Agent"
may access your Documents folder. If `~/Library/Logs/dailies/agent.log` shows
`Operation not permitted`, add that app under **System Settings > Privacy &
Security > Full Disk Access** and run `dailies launchd install --agent` again.

After changing the code, update the copy: `uv tool install --reinstall ~/Documents/dailies`,
then `dailies launchd install`.

With the server on the Mac:
- The phone has to be on the same Wi-Fi. It uses `http://<mac>.local:8787`.
- The Mac mustn't sleep. `serve --keep-awake` holds `caffeinate -s`, which keeps
  it awake while it's on power, but closing the lid still sends it to sleep
  unless an external display is connected.

Moving the server to Hetzner removes both limits.

**Web viewer:** the server also serves a browser version at its root
(`http://<mac>.local:8787/`). Paste the token, or open
`http://<mac>.local:8787/#pair=<token>`. It has the feed, projects, the viewers
with notes and pins, Resolve actions and the Mac file browser. It's useful on
a laptop, or when the free-provisioning app has expired.

### Everyday commands

```bash
dailies status                                   # server, agent, queue, Resolve
dailies push scene/concept/set-v3.png -m "Is the window light too blue?"
dailies push understanding-jev/raw/C0002.MP4     # old footage on demand
dailies agent run -v                             # the agent in the foreground, for debugging
dailies token list | dailies token revoke iphone
dailies storage stats
dailies agent retry                              # retry files that failed to publish
```

`-m/--caption` is shown with the item in the app. It's a good way for a
Claude session to ask for a specific kind of feedback. Pass `--by claude` to
label it.

## The iPhone app

`ios/` is a SwiftUI app (iOS 18+) generated with XcodeGen:

```bash
cd ios && xcodegen
open Dailies.xcodeproj           # select your iPhone, Run
```

It's set to team `73UM3JNDJ3` (your Apple Development certificate). With a free
Apple ID the install lasts 7 days; after that, Run again from Xcode. A paid
developer account gives you a year, TestFlight, and push notifications.

**Tabs:**
- **Feed**: everything new, newest first, grouped by day, with a filter by kind.
- **Projects**: one per folder under `youtube/`, with search across every file.
- **Notes**: open and resolved notes across all projects, each showing whether
  it has reached the Mac (a Resolve marker or `review-notes.md`).
- **Mac**: online status, what it's processing, Resolve status and actions,
  requests, and a browser for every file on the Mac.

**Viewers:**
- Video uses AVPlayer, with picture-in-picture and a timeline strip for
  Resolve cuts.
- Audio has a waveform scrubber.
- Images zoom, take pin notes, and have a compare slider between versions.
- 3D models can be rotated with SceneKit or shown in AR Quick Look.
- Review pages open in a web view; PDFs and Markdown have their own viewers.
- You can save any file for offline viewing.

**Notifications:** without APNs, the app checks the feed during background
refresh and posts a local notification for new items. For instant push, see
the APNs settings in `deploy/env.example`. They need a paid account and the
Push Notifications capability added in Xcode.

Simulator and debug builds accept `-DailiesServer URL -DailiesToken TOKEN`
(plus `-DailiesTab mac` or `-DailiesAsset 12`) as launch arguments. The UI tests in
`ios/DailiesUITests` use them.

## Development

```bash
uv run pytest            # server, agent (with real ffmpeg), S3 via moto
```

- `src/dailies/server/`: FastAPI app, SQLite schema, storage backends, APNs.
- `src/dailies/agent/`: the watcher daemon, media/page/Blender builders, the
  Resolve bridge, and the upload client.
- `ios/`: the app.
- `deploy/`: Docker Compose + Caddy for Hetzner.

### API in one breath

Bearer-token JSON under `/api`: `feed`, `projects`, `assets[/id]`, `notes`,
`requests` (phone to Mac), `status`, `files` (the Mac's file index).

The agent also uses `uploads` (chunked and resumable, verified by sha256),
`publish`, `agent/heartbeat` and `agent/index`.

Media is served from `/media/<sha>/<name>?e=&s=` and pages from
`/p/<version>/<e>/<s>/<path>`. Both are HMAC-signed links valid for about a
day, so players and web views don't need headers. With S3 storage, media
redirects to a presigned bucket URL.
