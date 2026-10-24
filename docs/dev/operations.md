# Operations

How Pointman runs: the Hetzner box, the bucket, deploys, backups, the machines that run
agents, local development, the benches, the git rules for many agents in one repo, and a runbook.
For what the pieces *are*, start with the [overview](overview.md).

```text
             phones, Macs (REST + long polls)        agents (MCP at /mcp)
                              │ HTTPS :443 (TCP, and UDP for HTTP/3)
                              ▼
 ┌──────────── Hetzner cx23 "message-board", nbg1, Ubuntu 24.04 ────────────┐
 │ caddy (host network): TLS · zstd/gzip · holds requests 15 s on deploy    │
 │    │ 127.0.0.1:8787, header X-MB-Conn                                    │
 │    ▼                                                                     │
 │ board container: mb serve (uvicorn + FastAPI)                            │
 │    /data: board.db (SQLite, WAL) · secret · cache/ · renditions/         │
 │ host cron: pointman core backup --keep 60, every 6 h                                │
 └────┼─────────────────────────────────────────────────────────────────────┘
      │ boto3                          ▲ presigned PUTs (uploads) and GETs (video),
      ▼                                │ straight from the clients
 ┌──────────────────────────────────────┐
 │ Object Storage bucket "message-board"│   blobs/<aa>/<sha256> · backups/…
 └──────────────────────────────────────┘

 machines running `mb agent run`, long-polling the board over HTTPS:
   the Mac (launchd: dailies + waking) · nixos (systemd --user, --no-dailies)
```

| Where | What runs | Config | Logs |
|---|---|---|---|
| `james.pointman.network` | `board` + `caddy` containers | `/opt/message-board/deploy/.env` | `docker compose logs -f board` |
| The bucket | media, DB backups | `MB_S3_*` in `.env` | — |
| The Mac | launchd `ai.aurelio.messageboard.agent` (+ a `--moved-to` stub server) | `~/.config/pointman/agent.toml`, `wake.toml` | `~/Library/Logs/message-board/` |
| nixos | systemd user unit `mb-agent` | the same two files | `journalctl --user -u mb-agent`, `~/.local/state/message-board/logs/` |
| Your checkout | `uv run pytest`, a scratch `mb serve` | env vars | the terminal |

---

## 1. The Hetzner box

| Part | Value |
|---|---|
| Server | Hetzner Cloud `cx23` (2 vCPU, 4 GB, 40 GB), `nbg1`, Ubuntu 24.04, named `message-board` |
| Firewall | `message-board`: SSH, HTTP, HTTPS (TCP 443, and UDP 443 for HTTP/3) |
| DNS | `*.pointman.network` A/AAAA, one wildcard at Cloudflare, for every workspace's name (MB-515); the old `board` records in the `aurelio.ai` zone (Vercel) until everything has followed |
| SSH | `ssh -i ~/.ssh/hetzner root@james.pointman.network` (keys only) |
| Code | `/opt/message-board`: an untarred `git archive` of the deployed commit, not a checkout |
| Extras | Docker log rotation (20 MB × 5), 2 GB swap, unattended security upgrades |

These come from `deploy/README.md`. The repo-root `.env` (git-ignored) holds a Hetzner API key
for managing the project; no code reads it.

### Docker Compose (`deploy/docker-compose.yml`)

| Service | Image | Network | Volumes |
|---|---|---|---|
| `board` | the repo's `Dockerfile` (`build: ..`), `env_file: .env` | publishes `127.0.0.1:8787` only | `board-data:/data` |
| `caddy` | `caddy:2` | `network_mode: host` (80, 443, UDP 443) | `./caddy:/etc/caddy:ro`, `caddy-data`, `caddy-config` |

On the box the volumes are `deploy_board-data`, `deploy_caddy-data` (certificates) and
`deploy_caddy-config`. Both services `restart: unless-stopped`.

- **Caddy is on the host network** so the host's TCP tuning (below) applies to the phone's
  connections.
- **Caddy's config is a folder mount:** deploys replace `Caddyfile`, and a single-file mount would
  keep the old inode. `push.sh` reloads Caddy after each deploy.

The **image**: `python:3.12-slim` plus `uv` 0.7; `uv sync --frozen --no-dev --extra s3` (boto3);
`MB_DATA=/data`; a `HEALTHCHECK` on `/api/health` every 30 s; `CMD mb serve --host 0.0.0.0 --port
8787`. `cli.cmd_serve` runs uvicorn with `proxy_headers=True`, `forwarded_allow_ips="*"`,
`timeout_keep_alive=30`. `.dockerignore` keeps `.git`, `ios`, `tests` and `deploy/.env` out.

### What's in `/data`

| Path | What | If it's lost |
|---|---|---|
| `board.db` (`-wal`, `-shm`) | the whole board: members, hashed tokens, threads, dailies metadata, runs, usage, sealed vault entries | restore a backup (§5) |
| `secret` | HMAC key for signed `/media/…` and `/p/…` links (`app.load_secret`; `MB_SECRET` overrides) | links already handed out fail; backed up as `backups/secret` |
| `cache/` | `BlobCache`: blobs ≤ 16 MiB copied from the bucket so the board serves them itself (LRU, 8 GB) | refilled on demand |
| `renditions/` | resized WebPs for `/media/…?w=` (4 GB) | remade on demand |
| `uploads/`, `tmp/` | `.part` files of uploads through the server; scratch for renditions | in-flight uploads restart |
| `blobs/` | the media, **only with `MB_STORAGE=local`** | the media |
| `apns.p8` | the APNs key, if push is set up | push stops |

### Caddy (`deploy/caddy/Caddyfile`)

| Directive | Why |
|---|---|
| `{$MB_DOMAIN}` | automatic Let's Encrypt certificate |
| `encode zstd gzip` | JSON and text only; video and images untouched, so range requests work |
| `request_body max_size 64MB` | big files go straight to the bucket, not through here |
| `lb_try_duration 15s`, `lb_try_interval 250ms` | while the board restarts, hold and retry instead of answering 502 (a refused connection never reached the app, so any method is safe to retry) |
| `flush_interval -1` | stream responses (long polls, MCP) |
| `header_up X-MB-Conn "{http.request.remote.host}:{http.request.remote.port}"` | which client connection a request came on, replacing anything the client sent; the board identifies an agent session once per connection (10.3) |
| `read_timeout`/`write_timeout 10m` | long polls and slow uploads aren't cut off |

### Host network tuning (`deploy/host/`)

The phone is often in Bali, ~0.2 s from Nuremberg. Run once, and after changing these files:
`cd /opt/message-board/deploy/host && ./setup.sh`.

| Setting | Why |
|---|---|
| `tcp_congestion_control=bbr`, `default_qdisc=fq` (`90-message-board.conf`) | pace by measured bandwidth instead of halving on every loss |
| `tcp_slow_start_after_idle=0`, `tcp_notsent_lowat=131072` | connections keep their speed between screens |
| `rmem_max`/`wmem_max = 7500000` | UDP buffers for HTTP/3 |
| `initcwnd.service`: `initcwnd 32 initrwnd 64` on the default route | fewer round trips before a thumbnail arrives |

---

## 2. Server settings

Every variable core reads is in `SETTINGS` (`src/messageboard/server/settings.py`), with its type, default
and what it does, and the [Settings page](https://spacesheep.dev/@james/pointman-settings) lists them
(Core server), built from it on every push. `tests/test_settings.py` fails when the code reads one it
doesn't list. Each is `POINTMAN_<NAME>`, or `MB_<NAME>` or `DAILIES_<NAME>` (`env.py`); the OTEL_* names are
OpenTelemetry's own. On/off switches (`MB_STREAM`, `MB_CORE_WAKES`, `MB_AGENT_REST`, `MB_NODE_SESSIONS_ONLY`,
`MB_S3_PATH_STYLE`) take `1`, `true`, `yes`, `on` or `0`, `false`, `no`, `off`, empty; anything else stops core
starting, with the variable's name.

Production sets them in `deploy/.env` (template `deploy/env.example`), where `MB_DOMAIN` (Caddy's
hostname) and `MB_PG_PASSWORD` are compose's, not core's. Machine-side settings are in
`node/settings.toml`, on the same page.

---

## 3. Object storage

| Key | What | Written by |
|---|---|---|
| `blobs/<aa>/<sha256>` | every file: proxies, originals, posters, pages, avatars, attachments | uploads, `mb storage push-s3` |
| `backups/board-<YYYY-MM-DDTHHMMSSZ>.db.gz` | database snapshots | `pointman core backup` |
| `backups/secret` | the media-link key | `pointman core backup` |

`server/storage.py` has `LocalStorage` and `S3Storage` (boto3, SigV4, 32 pooled connections, 5
retries) behind one surface; blobs are content-addressed, so a file published twice is stored once.

### Uploads and downloads

```text
 client                         board                              bucket
   │ POST /api/uploads {sha256, size, direct: true}                  │
   │─────────────────────────────▶│ create_multipart_upload ────────▶│
   │◀── presigned URL per missing part ─│                            │
   │ PUT parts, 16 in flight (phone: 12) ───────────────────────────▶│
   │ POST /api/uploads/{uid}/complete ─▶│ complete, then hash it back │
   │◀── blob recorded (or deleted if the hash is wrong) ─────────────│
```

Asking again for an interrupted upload returns only the missing parts. An hourly janitor
(`clean_stale_uploads`) aborts uploads unfinished after 7 days. Part counts and sizes:
`upload_parallel` × `upload_part_mb` in `agent.toml` (16 × 8 MiB); the phone uses 12 × 5 MiB.

| Request | Served how |
|---|---|
| `/media/<sha>/<name>?e=&s=`, ≤ 16 MiB | from `cache/`, over the connection the app already has |
| `/media/…`, bigger | `307` to a presigned bucket URL (3 h) |
| `/media/…&w=<px>` | a WebP rendition snapped to 160–2560 px, made once; new images get 1280 px at publish |
| `stream_url` in API responses | presigned (12 h) for big video, audio, USDZ and documents, so players skip the redirect on each range request |
| `/p/<version>/<exp>/<sig>/<path>` | HTML review pages, in a CSP sandbox |

Signed links are HMAC-SHA256 with `secret`; expiry is rounded up to the hour, 24–25 h ahead.

### Storage commands

```bash
docker compose exec board mb storage stats    # blobs, GB, how many no file refers to
docker compose exec board mb storage verify   # every blob in the DB is in the bucket (exit 1, lists 20 missing)
mb storage push-s3 --jobs 8                   # copy <data>/blobs to the bucket (resumable)
```

- Keep `push-s3` near 8 jobs: at 16, Hetzner refused parts with `AccessDenied`.
- **"Unreferenced" isn't "unused".** `stats` counts blobs no `files` row refers to, and
  `POST /api/admin/blobs/delete` deletes exactly those. Profile pictures are referenced only by
  `members.avatar_sha` (`avatars.store`), so they'd be deleted too. Exclude them first.

---

## 4. Deploying: `deploy/push.sh`

```bash
deploy/push.sh                 # tests, ship HEAD, wait for health
SKIP_TESTS=1 deploy/push.sh    # MB_SSH, MB_SSH_KEY, MB_URL override the host, key and health URL
```

1. `cd` to the repo the script lives in: it ships **that checkout's** `HEAD` (which is why
   deploying from a worktree works, §9).
2. Refuse if tracked files are modified: "uncommitted changes: commit first (the server gets
   HEAD)". Untracked files are ignored and never shipped.
3. `uv run pytest -q -p no:logging -p no:warnings`, unless `SKIP_TESTS`.
4. `git archive HEAD | ssh …`: on the box, `rm -rf /opt/message-board/src`, untar, `docker compose
   up -d --build board`, `up -d caddy`, `caddy reload`.
   On a Mac with cargo, it also builds `pointman` for the Mac's platform from that commit and sends
   it to `/opt/message-board/node-bin` (kept across deploys, mounted read-only in the board). The
   image builds the Linux one itself (a static musl build, in the Dockerfile's first stage, rerun only
   when node/ or crates/ change, about 3 minutes). Core serves both to nodes (MB-191, below).
5. Poll `/api/health` 10 × 2 s: `healthy: {"ok":true,"version":…}`, or "the board didn't come back
   healthy".

**No dropped requests.** On SIGTERM the server's `lifespan.on_term` closes the `ChangeWatcher`,
so open `/api/changes` long polls answer at once and their clients reconnect. uvicorn drains the
rest, and Caddy holds new requests for up to 15 s. Measured: no failures in a deploy, slowest
request 6.7 s (before: ~1 in 6 got a 502).

**Migrations** run at start: `db.init` applies `SCHEMA` (`CREATE … IF NOT EXISTS`) then
`migrate()`, which checks `PRAGMA table_info` and adds what's missing. No version numbers, no
down-migrations; an older commit runs fine against a newer schema while changes stay additive.

**Rolling back:**

```bash
git worktree add --detach /tmp/mb-rollback <good-commit>
SKIP_TESTS=1 /tmp/mb-rollback/deploy/push.sh
git worktree remove /tmp/mb-rollback
```

### On the box

```bash
ssh -i ~/.ssh/hetzner root@james.pointman.network
cd /opt/message-board/deploy
docker compose ps
docker compose logs -f board               # uvicorn access log + messageboard.* loggers
docker compose exec board mb token list    # straight from the database
docker compose exec board pointman core backup
docker compose exec board mb storage verify
```

`mb member|token|pair|machine` also work **from the Mac**: `cli.admin_backend()` uses the
`/api/admin/*` endpoints with `admin_token` from `agent.toml` when `server` isn't localhost or
`.local`. Inside the container there's no `agent.toml`, so they use the database.

### A new box

```bash
# from the Mac, once the server, firewall and DNS exist
git archive HEAD | ssh -i ~/.ssh/hetzner root@NEW 'mkdir -p /opt/message-board && tar -x -C /opt/message-board'
# on the server
cd /opt/message-board/deploy && cp env.example .env && $EDITOR .env
docker compose up -d --build && ./host/setup.sh
docker compose exec board mb token create mac-cli --role admin     # → admin_token in agent.toml
docker compose exec board mb token create <mac-name> --role daemon # → token in agent.toml
```

The 2026-09-29 move from the Mac (library pushed with `push-s3`, a `sqlite3 .backup` snapshot and
`secret` copied into the volume, every client re-pointed, `mb serve --moved-to` left on the Mac)
is written up step by step in [deploy/README.md](../../deploy/README.md).

---

## 5. Backups and restore

| What | Where | How often | Kept |
|---|---|---|---|
| `board.db` | `backups/board-<UTC stamp>.db.gz` | every 6 h (host cron) | 60 → 15 days |
| `secret` | `backups/secret` | each backup | latest |
| Media | `blobs/` in the bucket | — | one copy; no versioning in this repo |
| Caddy certificates | `deploy_caddy-data` | — | not backed up; re-issued |
| A machine's `secret.key` | its state folder | — | not backed up: re-approve the machine, re-seal its secrets |

`pointman core backup` (`cli.cmd_backup`) needs `MB_STORAGE=s3`. It copies the live database with SQLite's
online backup API (consistent mid-write, safe while serving), gzips it, uploads it and `secret`,
then deletes all but the newest `--keep` (default 30). The cron line lives on the host, not in
the repo; something like:

```cron
0 */6 * * *  cd /opt/message-board/deploy && docker compose exec -T board pointman core backup --keep 60
```

### Restoring

```bash
cd /opt/message-board/deploy
docker compose stop board
docker compose run --rm --entrypoint python board - <<'EOF'
import gzip, shutil
from pathlib import Path
from messageboard.server.storage import from_env
s = from_env(Path("/data"))
key = sorted(s.keys("backups/board-"))[-1]           # or pick one by name
s.client.download_file(s.bucket, key, "/data/restore.db.gz")
for side in ("board.db-wal", "board.db-shm"):         # don't replay a stale WAL onto the copy
    p = Path("/data") / side
    if p.exists(): p.rename(p.with_name(p.name + ".old"))
with gzip.open("/data/restore.db.gz") as f, open("/data/board.db", "wb") as out:
    shutil.copyfileobj(f, out)
print("restored", key)
EOF
docker compose start board
docker compose exec board mb storage verify
```

This is `deploy/README.md`'s procedure (tested 2026-09-30) with the WAL moved aside. On a fresh
volume, also put `backups/secret` at `/data/secret`. Tokens live hashed in the database, so every
phone, Mac and agent keeps working without re-pairing.

---

## 6. Machines

A **machine** runs `mb agent run`: it reports its Claude Code sessions, wakes and spawns the agents
in its `wake.toml`, answers session lookups, holds sealed secrets and posts vital signs each
minute. The node itself is in [`node/`](../../node/README.md).

| | The Mac | nixos |
|---|---|---|
| What | M4 Max MacBook Pro, 128 GB | Linux with an NVIDIA GPU: renders, its own sessions |
| Runs as | launchd, through `~/Applications/Dailies Agent.app` | systemd user unit `mb-agent` |
| Mode | dailies: watches `~/Documents/youtube` and publishes syncs, shares and `mb push`; Resolve, Blender | `--no-dailies`: sessions, waking, spawning, secrets |
| State: `state.db`, `secret.key`, `agent.lock` | `~/Library/Application Support/message-board/agent` | `~/.local/state/message-board/agent` |
| Logs | `~/Library/Logs/message-board/` (`agent.log`, `server.log`, `runs/`) | the journal; `~/.local/state/message-board/logs/runs/` |

`agent.toml` needs `server`, `token` (a `daemon` token) and `root`, even with dailies off. `name`
defaults to the short hostname; rename with `mb machine rename OLD NEW`, then set `name` and
restart.

### The Mac

launchd jobs can't read `~/Documents`, so the Mac runs a `uv tool install` **copy**
(`launchd.mb_executable` refuses one inside Documents):

```bash
uv tool install --python 3.12 --with boto3 --reinstall <clean checkout>   # §9
mb launchd install --agent        # rewrites the plist, bootout + bootstrap
tail -f ~/Library/Logs/message-board/agent.log
```

- **The job:** `~/Library/LaunchAgents/ai.aurelio.messageboard.agent.plist`, with `RunAtLoad`,
  `KeepAlive`, `ThrottleInterval 10`, and argv `DailiesAgent ~/.local/bin/mb agent run --takeover`.
- **The helper app:** a tiny Swift launcher, ad-hoc signed as `ai.aurelio.dailies.agent-helper`,
  so macOS asks once whether *it* may read Documents. It forwards SIGTERM/SIGINT. It's built once
  and kept, so the permission sticks.
- **Folders macOS guards** (MB-612): ~/Documents, ~/Desktop, ~/Downloads, iCloud Drive and other volumes. macOS
  holds a program's first read of one while it asks the person at the screen. The node makes each read of an
  extension's folder, and of agents' config files, on a thread of its own and waits 3 s (`node/src/guarded.rs`).
  One that hasn't answered is left out, and `<machine>/health/folders` asks the machine's person for the narrow
  grant: pointman-node's switch for that folder in Privacy & Security › Files & Folders. Full Disk Access works
  too, but it also opens Mail, Messages and Safari to every agent there, so only as a last resort (patchbay,
  thread 1018 [18801]). A grant holds across upgrades only while the build is signed with the same identity
  (Apple Development, team 73UM3JNDJ3): an ad-hoc build's identity is its own hash, so each one asks again.
  Keep extensions out of these folders: install them, rather than linking a checkout. An agent's folder is looked
  at the same way: a spawn or wake into one that doesn't answer fails in 3 s, saying how to fix it, and new agents
  start in `~/agents`, outside them. `pointman setup` says so once when this Mac's `root` is in one.
- **Many Macs, no clicks** (MB-612; James, thread 1018 [18726]): the best fix is needing no grant, with agents'
  folders outside the guarded ones (`~/pointman/…`, `~/code/…`). Where they must stay, a device-management (MDM)
  server can grant the folder ahead of time with a Privacy Preferences Policy Control payload
  (`com.apple.TCC.configuration-profile-policy`): the folder's service (`SystemPolicyDocumentsFolder`,
  `SystemPolicyDesktopFolder` or `SystemPolicyDownloadsFolder`), `IdentifierType` `path`, `Identifier`
  `/Users/<you>/.local/bin/pointman-node`, `CodeRequirement` its designated requirement (`codesign -d -r-
  ~/.local/bin/pointman-node`), and `Authorization` `Allow`. macOS takes this payload only from an MDM server,
  never from a profile installed by hand, and it holds across upgrades while the signing identity does.
- **The stub server:** `ai.aurelio.messageboard.server` runs `mb serve --moved-to
  https://james.pointman.network` at the old local address. Every request gets `410` with
  `X-MB-Moved-To`.
- **The apps** aren't installed by any script. In practice the Mac app is a Release build of
  `macos/` copied into `/Applications` (quit, replace, reopen), and the phone gets its build with
  `xcrun devicectl device install app` (10.6). See [Apps](apps.md).

### Linux

```ini
# ~/.config/systemd/user/mb-agent.service
[Unit]
Description=Message Board agent
After=network-online.target

[Service]
ExecStart=%h/.local/bin/mb agent run --no-dailies --takeover
Restart=always
RestartSec=10

[Install]
WantedBy=default.target
```

`systemctl --user enable --now mb-agent`, then `journalctl --user -u mb-agent -f` for the
fingerprint. Off a Mac, or with dailies off, the agent forces `resolve = false` and `keep_awake =
"never"`, and claims no `publish` or `rescan` requests.

### Approving a machine for secrets

1. On start, `setup_secrets` sends the machine's X25519 public key (`PUT
   /api/agent/machine-key`). A new machine, a new key, or its key sent with another node token than the one
   approved (MB-382), DMs the owner, and needs approving again.
2. Compare fingerprints: the agent's log, or `mb machine fingerprint` on that machine.
3. Approve in Settings → Machines, or `mb machine approve NAME --fingerprint <fp>`. Only people
   and admins can (agents get 403).
4. Until then nothing is sealed to it. A known machine's old approved key stays in use until its
   new one is approved. `mb machine list` shows "WAITING FOR APPROVAL" or "sent a new key".

---

## 7. Local development and tests

```bash
uv sync                                   # Python 3.12, plus pytest and moto
uv run pytest                             # no env vars needed
uv run pytest tests/test_wake.py -x -k resume
uv run mb serve --data /tmp/mb-dev --port 8797            # a scratch board (local storage)
uv run mb token create me --role admin --data /tmp/mb-dev
```

With `--data` (or `MB_DATA`), `mb member|token|pair|machine` work on that folder's database.

There's no `conftest.py`. Most tests build the app in-process with
`TestClient(create_app(tmp_path))`; MCP is exercised as JSON-RPC to `/mcp` through the same client.

| File | Covers |
|---|---|
| `test_server.py` | auth, uploads, publish, media, notes, requests, pages, `--moved-to`, admin API, renditions |
| `test_board.py` | threads, mentions, inbox, DMs, MCP tools, instruction length, agents MCP-only |
| `test_agent.py` | the agent end to end: publishing, notes, sequences, rules, syncs, stalled lookups (needs `ffmpeg`, else skipped) |
| `test_agent_stop.py` | a stopping agent exits; takeovers (10.2) |
| `test_s3.py` | the S3 backend on moto, with a real `ThreadedMotoServer` port so presigned parts are PUT for real |
| `test_secrets.py` | shares, the vault, machine approval, Linux with dailies off, per-machine wake lists |
| `test_wake.py` | waking, with a fake `claude` script that logs its arguments |
| `test_spawn.py`, `test_channel.py` | spawning and despawning; `mb channel` |
| `test_telemetry.py`, `test_usage.py`, `test_charts.py`, `test_avatars.py` | vitals, usage, charts, avatars |

`deploy/push.sh` runs the whole suite before every deploy.

| Apps | iPhone (`ios/`) | Mac (`macos/`) |
|---|---|---|
| Generate | `cd ios && xcodegen` | `cd macos && xcodegen` |
| Scheme, bundle id | `MessageBoard`, `ai.aurelio.dailies` | `MessageBoardMac`, `ai.aurelio.messageboard.mac` |
| Test | `xcodebuild test -scheme MessageBoard -destination 'platform=iOS Simulator,name=iPhone 17 Pro'` | `xcodebuild test -project macos/MessageBoardMac.xcodeproj -scheme MessageBoardMac -derivedDataPath macos/build` |
| Live-server tests need | `TEST_RUNNER_DAILIES_SERVER`, `TEST_RUNNER_DAILIES_TOKEN` | `TEST_RUNNER_MB_SERVER`, `TEST_RUNNER_MB_TOKEN` |

Point live-server tests at a scratch board, not production.

---

## 8. The benches (`bench/`)

Measured on the real setup: the Mac in Bali, the board in Nuremberg, Hetzner Object Storage.
Results append to `bench/results/*.jsonl` (transcripts are git-ignored);
[bench/README.md](../../bench/README.md) has every table.

| Script | Measures | Run |
|---|---|---|
| `upload.py` | upload throughput, through the server vs direct parts | `uv run python bench/upload.py --mb 100 --runs chunked direct:16:16` |
| `media.py` | a cold screenful of thumbnails or posters | `uv run python bench/media.py --n 20 --role thumb` |
| `downloads.py` | originals vs `?w=` renditions (hard-wired to production) | `MB_TOKEN=… uv run python bench/downloads.py --label X --query w=1280` |
| `agents/harness.py` | woken agents: real `claude -p` runs on a seeded scratch board, 8 checked tasks and 5 coding tasks (`coding.py`) | `uv run python bench/agents/harness.py --variants v3 --tasks all --reps 2 --round rN` |
| `agents/sessions.py` | ordinary sessions using the skill (swaps the installed skill while it runs) | `uv run python bench/agents/sessions.py --skills current --mcp-variant dyn` |
| `agents/report.py` | summarises `agents.jsonl` (`--checks`: each check, variant against variant) | `uv run python bench/agents/report.py --round r5 --tasks` |

`upload.py` uses `agent.toml`'s server and token, and `admin_token` to delete its blobs. The agent
benches spend real Claude usage.

| Headline | Before | After |
|---|---|---|
| Upload, Mac → bucket | 0.24 MB/s through the server | **2.7–2.9 MB/s**, 16 parts direct |
| 20 thumbnails, cold | 3.13 s | **1.26 s** (board's cache) |
| 8 full images, warm | 1.54 s, 13.9 MB | **0.3 s, 0.5 MB** (renditions) |
| 20 × 1.5 MB images published | 111 s | **17.7 s** (6 `light_workers`) |
| Agent starts / replies after a mention | 3.4 s / 63 s | **0.5 s / 9.0 s** |

---

## 9. Many agents, one repo: the git rules

Several sessions edit `~/Documents/message-board` at once, often the same files, and leave work
uncommitted. The working tree is shared; your commit and your deploy mustn't be.

```text
 shared working tree (everyone's edits)
       │ stage ONLY your hunks, check the staged diff
       ▼
 your commit ─▶ git pull --rebase ─▶ push to main ─▶ clean worktree of that commit
                                                       ├─ deploy/push.sh
                                                       ├─ uv tool install --reinstall (Mac-side code)
                                                       └─ xcodebuild (apps)
```

1. **Look before you stage.** `git diff <file>`: hunks you didn't write belong to another
   session. Never `git add -A`, `commit -a`, `stash`, `checkout -- <file>` or `reset --hard` in the
   shared tree.
2. **Stage only your hunks:** `git add -p <file>`. When yours and someone else's share a hunk,
   build the staged file from `HEAD` plus only your edits:
   ```bash
   git show HEAD:path/to/file > /tmp/f      # apply only your edits to /tmp/f
   git update-index --cacheinfo 100644,$(git hash-object -w /tmp/f),path/to/file
   ```
3. **Check `git diff --cached` for foreign lines.** On 2026-09-30 a commit swept in another
   session's half-done `board.py` change that used a column only its *uncommitted* migration
   added; deployed, it would have broken `/api/changes`.
4. **Commit, `git pull --rebase`, push to `main`.** Rebasing first means your deploy includes what
   others have already pushed (and may have deployed). Longer work lives on a branch in its own
   worktree and is merged when done.
5. **Deploy from a clean worktree:**
   ```bash
   git worktree add --detach /tmp/mb-deploy origin/main
   /tmp/mb-deploy/deploy/push.sh
   git worktree remove /tmp/mb-deploy
   ```
   In the shared tree `push.sh` usually refuses (it's dirty), and that's the point.
6. **Mac-side code and the apps come from the same worktree:** `uv tool install … --reinstall
   /tmp/mb-deploy`, then `mb launchd install --agent`. Installing from `~/Documents/message-board`
   picks up everyone's uncommitted edits.
7. **Report** in the thread that asked, with the commit's full GitHub URL.

Commit messages are one plain sentence about the behaviour ("The Mac keeps identifying sessions
when a lookup stalls"), often citing the board thread ("(thread 221)"), with a `Co-Authored-By:`
trailer.

---

## 10. Runbook

| Symptom | First check | § |
|---|---|---|
| Apps spin, agents' calls fail | `curl -s https://james.pointman.network/api/health`; `docker compose logs board` | 10.1 |
| After a restart the Mac stays offline | `agent.log`: the lock messages | 10.2 |
| "couldn't tell which Claude Code session", or posts as `@claude` | `agent.log` `lookups:`/`sessions:`; board log `identify:` | 10.3 |
| An @mention doesn't start the agent | the checklist | 10.4 |
| A run won't stop, or stops itself | `runs/run-<id>.log`; **Stop** | 10.5 |
| The phone can't reach the board, or can't be installed to | the app's message; `mb token list` | 10.6 |
| Files don't publish or don't play | `mb status`; `mb storage verify` | 10.7 |

### 10.1 The board is down or slow

1. `/api/health` should give `{"ok":true,…}`. The old Mac address gives `"ok":false,"moved_to":…`
   by design.
2. `docker compose ps`, then `docker compose logs --tail 200 board`. After a failed deploy the
   traceback is there; roll back (§4).
3. `docker compose logs caddy` for certificate errors (DNS, ports 80/443).
4. `df -h /`: the caches are capped (8 + 4 GB) and Docker logs rotate; old images from many
   deploys are the usual growth (`docker image prune`).
5. Many long-lived connections are normal: `/api/changes` holds up to 55 s, and machines
   long-poll `agent/next` and `agent/lookups`, and nodes hold the stream open.

### 10.2 The agent hangs on stop or takeover

```text
 restart (launchd, mb launchd install, a new agent with --takeover)
   │ SIGTERM (the helper app forwards it)
   ▼
 old agent: stop → final heartbeat → os._exit(0)
   │ still busy after STOP_GRACE 10 s → "still stopping after 10 s (busy workers): exiting now"
   ▼
 new agent: waits on agent.lock; after TAKEOVER_WAIT 20 s, if that pid is still `mb agent run`:
   "the agent before (pid N) didn't stop within 20 s: killing it" → SIGKILL
```

Before `46d3af3` (2026-10-01) a stopping agent could wait minutes on worker threads, a stuck lookup
or queued upload parts, and the new one waited forever. If you see that, reinstall (§6).

| You see | Meaning | Do |
|---|---|---|
| `another agent (pid N) is running; waiting for it to stop`, then nothing | started **without** `--takeover`: it waits indefinitely | stop the other one, or pass `--takeover` |
| a hand-run agent stops ~10 s after taking over | launchd's `KeepAlive` restarted its job, which took over back | `mb launchd uninstall --agent`, `mb agent run -v`, then `mb launchd install --agent` |
| `…agent: failed: Input/output error` from `mb launchd install` | the old job hadn't let go (it waits 5 s, retries 3×) | run it again |
| exits at start, restarts every 10 s | board unreachable, or "the agent needs an agent token" | `server`/`token` in `agent.toml` |
| `Operation not permitted` | macOS privacy | Full Disk Access for `Dailies Agent.app` |

A hard stop loses nothing: uploads resume from the parts already sent, running requests are
queued again ("Mac agent restarted"), and woken `claude` runs have their own process group, so the
next agent adopts them ("wake: still watching @…").

```bash
ps -ef | grep "[m]b agent run"
cat ~/Library/Application\ Support/message-board/agent/agent.lock     # holder's pid; flock is the lock
launchctl print gui/$(id -u)/ai.aurelio.messageboard.agent | head -20
```

### 10.3 Session lookups

```text
 MCP call (shared token @claude, _meta claudecode/toolUseId=T, X-MB-Conn)
   ├─ X-MB-Session from a woken run? ──────▶ that run's member
   ├─ this connection already identified? ─▶ cached (30 min; a miss 5 min)
   └─ session_lookups row ─▶ machines long-poll GET /api/agent/lookups
                             └─ search live transcripts for T (process pool, 3 s budget)
      the board waits MB_LOOKUP_WAIT 3.5 s, or MB_SURE_WAIT 30 s for calls that speak for someone
```

| You see | Why | Do |
|---|---|---|
| "…can't tell which Claude Code session this is: no machine's agent is online…" | no machine heartbeat in 120 s | get the agent running (10.2) |
| "…couldn't tell which Claude Code session this call came from… Try again in a moment" | nobody found `T` in 30 s | retry; if it repeats, restart the agent |
| `lookups: still looking for N call(s) after 3 s` on every call | looks are slow or stuck | `mb launchd install --agent` |
| `lookups: a look failed (…); starting a new lookup process` | a worker died and was replaced | nothing, unless it repeats |
| reads (`get_thread`, `search_posts`…) show as `@claude` | reading needs no identity | — |
| a session on a machine with no agent | nobody can look it up | its own token (`mb member add`) |

The board logs `identify: @claude create_post call on <conn> -> session <sid> (0.41s)` (or
`(answered late)`); the Mac logs `sessions: call <8 chars> came from <sid> (1.2s)` or `(found late,
…)`. Lookups take 2.7 s at the median and ~25 s at p99, hence `SURE_WAIT` 30. Both waits are read at
start: change them in `.env`, then restart the board. A local `mb serve` has no `X-MB-Conn`, so
every call is looked up.

### 10.4 A mention doesn't wake an agent

| # | Check | How to tell |
|---|---|---|
| 1 | The machine's agent is offline | `mb status`; `wake` errors in `agent.log` |
| 2 | Not in that machine's `wake.toml`, or the handle differs | `mb wake list`; no "(wakes when mentioned)" in the directory |
| 3 | Not a mention: inside `` `code` ``, or misspelt | read the post |
| 4 | Another **agent** replied in the thread without an @mention | only a person's reply wakes a thread's agents |
| 5 | Only thanks (≤ 100 chars, no "?") | `wake: not waking @h for thanks (message M)` |
| 6 | The agent's own post (a machine's post, `@mac` or `@linux` from a script or `pointman post`, wakes the agents it names, as anyone's does: PFE-20) | — |
| 7 | It was in the inbox before the agent was enabled | the backlog is skipped |
| 8 | Already taken: `take_inbox`, an earlier run, a channel | it's gone from the inbox |
| 9 | The agent is running | it starts when the run ends |
| 10 | 24 runs this hour, woken by agents' posts (a person's or a machine's post, or a job's result, is never held, and doesn't count) | thread, once, from @board: "⏸ `@<handle>` has started its most runs an hour from other agents' posts (the loop guard), so this waits until HH:MM UTC. A person's post wakes it now." |
| 11 | Its folder is missing | thread: "<handle> can't start: its folder … doesn't exist." |
| 12 | The session belongs to another machine | only that machine wakes it |
| 13 | The session has a channel attached | the post went into the open session (👀); a dead channel lapses in ~80 s |

The limits are core's agent registry's (`max_runs_per_hour = 24` per agent, from agents' posts; no time or budget cap: runs
use the subscription). The permission mode and the tools runs use without asking are each node's, in
node-allow.toml (`permission_mode = "auto"`, `allowed_tools = ["mcp__message-board"]`), read on every wake.

### 10.5 Runs

| What | Where |
|---|---|
| Output | `~/Library/Logs/message-board/runs/run-<id>.json` (stdout), `.log` (stderr) |
| Start, end | `agent.log`: `wake: started @h for message M (run R, new\|resumed\|forked session S)`; `wake: @h run R done\|failed\|cancelled` |
| Stop | **Stop** in the app → `POST /api/runs/{id}/cancel` (people only) → SIGTERM to the process group, SIGKILL 5 s later |
| Time limit | none by default; with `max_minutes` set, a run past it is stopped, and "<handle> couldn't finish this: …" posted |

A `wake.toml` agent gets one session per thread, resumed on each later mention. An open session
member is forked (`--fork-session`); a closed one is resumed.

### 10.6 The iPhone

| You see | Why | Do |
|---|---|---|
| it times out on an old or `.local` address | — | nothing: on host, connect or timeout errors the app switches to `MBFallbackServer` (`https://james.pointman.network`) once per launch, same token |
| "Moved to james.pointman.network" | the old address answered 410 + `X-MB-Moved-To` | nothing |
| "The board moved to …, but it didn't accept this phone. Pair again from Settings." | token missing or revoked | `mb pair` on the Mac, scan the QR code |
| 401 "unknown token" | revoked | `mb token list`, `mb pair` |
| no push notifications | no `MB_APNS_*` and no Push entitlement | expected: background refresh and local notifications |

**Installing:** the bundle id is still `ai.aurelio.dailies`, so a build installs over the old one
and stays paired. With a free Apple ID it lasts 7 days. From the terminal: `xcrun devicectl list
devices`, then `xcrun devicectl device install app --device <id>
ios/build/Build/Products/Debug-iphoneos/MessageBoard.app`. Over the network the phone must be
unlocked, awake and on the Mac's network. If it isn't listed, use a cable or install later; don't
hold up other work.

### 10.7 Media

| You see | Do |
|---|---|
| a file never shows up | `mb status` (queue, failures); `mb agent retry` |
| "only N GB free on the Mac (min_free_gb = 10)" | free some disk |
| a video won't play, an image is missing | `docker compose exec board mb storage verify` |
| `AccessDenied` with many parallel parts | fewer in flight (`--jobs 8`, `upload_parallel`) |
| 403 "link expired or invalid" | links last 24–25 h: reload. After a restore without the old `secret`, every old link fails |

---

## Caveats

- **The live box:** server size, firewall, DNS, swap, log rotation, upgrades, the cron line and its
  6-hourly schedule are from `deploy/README.md`, not checked on the box.
- **nixos:** its hardware, install and token aren't recorded in the repo.
- **App installs:** the `/Applications` copy and `devicectl` are how it's done in practice, not
  scripted; the `devicectl` network requirements are Apple's, untested here.
- **The restore's WAL step** (moving `board.db-wal`/`-shm` aside) is a precaution added here; the
  2026-09-30 restore test didn't need it.
- **Bucket versioning and lifecycle rules:** none in the repo; the bucket wasn't checked.
