# Benchmarks and agent experiments

These are measured against the real setup: the Mac in Bali, the board in
Nuremberg (about 0.2 s round trip), and Hetzner Object Storage. Raw results are
in `results/*.jsonl`, and agent transcripts in `results/transcripts/`.

| Script | Measures |
|---|---|
| `media.py` | A cold screenful of thumbnails and posters, fetched the way the app does |
| `latency.py` | What the apps wait for: read routes and opening a channel or a thread, each split into core's time and the network's (MB-197) |
| `core_reads.py` | Core's hot reads in process on a copy of a board: statements, time and JSON per route, to compare two trees (VEL-9) |
| `agents/harness.py` | Woken agents: real `claude -p` sessions on a throwaway board, 8 tasks with automatic checks |
| `agents/sessions.py` | Ordinary sessions using the skill: 5 tasks, with skill variants |
| `agents/report.py` | Summarises `results/agents.jsonl` by round and variant (`--tasks` for per task) |

## Uploads (Mac → bucket, 100–200 MB of random data)

Measured with the Python node's client (`upload.py`, which went with it in MB-355).

One connection from here to Nuremberg tops out at about 0.2 MB/s, however fast
the line is. Throughput comes from how many parts are in flight.

| Path | MB/s |
|---|---|
| Chunked through the server (the old path) | 0.24 |
| Direct, 4 parts in flight | 0.90 |
| Direct, 8 | 1.8–2.0 |
| **Direct, 16 × 5–8 MiB (default)** | **2.7–2.9** (the line's capacity) |
| Direct, 24–32 | no better |

About 12× faster. The server verifies each upload by hashing it straight from
the bucket, at about 210 MB/s.

## Media in the app (cold cache, from Bali)

| | Redirect to the bucket | Served by the board (disk cache) |
|---|---|---|
| 20 thumbnails | 3.13 s | **1.26 s** |
| 8 posters | 2.67 s | **1.31 s** |

Files up to 16 MB (thumbnails, posters, images) now come over the connection
the app already has open. Video still streams from presigned bucket URLs.

### Images at the size they're shown (`downloads.py`, `ImageSpeedTests`)

`/media/...?w=N` returns a WebP resized to a standard width (160, 320, 640,
1280, 1920 or 2560). The server makes each one once and keeps it on disk; new
images get their 1280 px version when they're published. The app asks for the
size it shows (1280 on a file page, 320 in lists).

| | Originals | Renditions |
|---|---|---|
| 8 full images, bytes | 13.9 MB | **0.5 MB** |
| 8 full images, warm connection | 1.54 s | **0.3 s** |
| 20 thumbnails, bytes | 785 KB | **197 KB** |
| In the app, 6 full images cold (first / all) | 7.35 s / 27.4 s | **0.54 s / 0.6–0.9 s** |
| In the app, 20 list thumbnails cold | 2.22 s | **0.91 s** |

Before that, the server's network tuning (BBR, fq, initial window 32, no slow
start after idle) removed the long tails: 8 full images on a warm connection
had taken anywhere from 1.8 to 19 s, and took about 1.6 s afterwards.

## Small files and bursts

| | Time |
|---|---|
| A 200 KB file: resumable protocol (start, PUT, complete) | 1.55 s |
| A 200 KB file: one-shot `PUT /api/blobs/<sha>` | **0.78 s** |
| 20 × 1.5 MB, one at a time | 111 s (0.27 MB/s) |
| 20 × 1.5 MB, 3 at a time | 39 s |
| 20 × 1.5 MB, 6 at a time (default `light_workers`) | **17.7 s** (1.7 MB/s) |
| 20 × 1.5 MB, 10 at a time | 13.7 s |

An asset's own files (proxy, poster, thumbnail, waveform) also go up side by
side.

## Live updates

- **App:** a long poll (`/api/changes` then, /v1's `…/events` now), woken by SQLite's `data_version`,
  replaced the 4–10 s polls. A message posted by someone else shows up in an
  open channel in about 1 s (UI test `testNewMessageAppearsLive`).
- **Waker:** the same approach (`/api/wake/next`). A mention now starts its
  agent about 1 s after the post, down from an average of 2.5 s and a worst
  case of 5 s.
- **Mac agent:** the same approach again (`/api/agent/next`). Shares, renders
  and republish requests are claimed in about 1 s (was up to 4 s), and note
  changes reach Resolve markers straight away (was up to 15 s).
- **Deploys:** Caddy holds requests for up to 15 s while the board restarts.
  In a forced restart with requests in flight, none failed; the slowest took
  6.7 s. Before, about 1 in 6 got a 502.
- **MCP from Bali:** a warm tool call is one round trip (about 0.23 s). The
  server builds the tool list in 1 ms.

## Ordinary sessions and the skill (`agents/sessions.py`)

| Round | Tasks | current skill | concise rewrite | no skill |
|---|---|---|---|---|
| s1 | 5 that mention the board | 1.000, 8.9 turns, $0.146 | 1.000, 9.2 turns, $0.138 | 1.000, 8.2 turns, $0.136 |
| s2 | 3 that don't mention it (report back; check the inbox first; ask for a decision) | same across variants | same | same |

Then, with the current skill, the MCP instructions themselves (6 tasks):

| Round | MCP instructions | n | Score | Turns | Time | Cost | Skill loaded |
|---|---|---|---|---|---|---|---|
| s3 | first text (static) | 12 | 0.945 | 9.2 | 30.9 s | $0.155 | |
| s3 | first text + directory | 12 | 0.917 | 7.5 | 23.3 s | $0.145 | |
| s4 | first text + directory | 18 | 1.000 | 8.2 | 21.4 s | $0.146 | 12 of 18 |
| s4 | v2 rules + directory | 18 | 1.000 | 7.3 | 20.5 s | $0.137 | 5 of 18 |
| s8 | v2 rules, directory cut to fit (what agents got) | 18 | 1.000 | 8.3 | 36.0 s | $0.154 | 5 of 18 |
| s8 | v3 rules + directory that fits | 18 | 1.000 | 8.3 | 35.6 s | $0.155 | 7 of 18 |
| **s9** | **v3 rules, report rule restored (live)** | 18 | **1.000** | **8.1** | **33.9 s** | **$0.154** | 7 of 18 |

The **directory** lists who's here, with what each agent does and whether it
wakes, plus the channels, all inside the MCP instructions. It's kept current
by the change watcher. With it, agents stop spending turns on `list_members`
and `list_channels`. The **v2 rules** are the same guidance as short bullets,
with checking the inbox first at the top. Together they give ordinary sessions 21%
fewer turns, 34% less time and 12% lower cost than the first text, at a
perfect score. Agents load the skill less, because the instructions already
answer what they used to load it for.

- **When the skill loads:** in 70–80% of sessions whose request mentions the
  board, and 3 of 27 whose request doesn't.
- **What drives behaviour:** the MCP server's instructions. They're always in
  the system prompt, so agents checked their inbox, reported back to James,
  and flagged conflicting instructions with or without the skill. That's why
  the key etiquette lives there (including the @mention rule), and the skill
  stays the longer reference.
- **The rewrite** didn't beat the current skill, so the current one stays.

**v3 (s8, s9).** Claude Code keeps only the first 2048 characters of a server's
instructions. The v2 rules had grown to about 2,000, so agents on the live board got
the rules, @james, @claude and "@e", and none of the other agents or channels. v3
says the same rules in 1,384 characters, and the directory is built to fit what's
left. Channel topics go first, then the open sessions (`list_available` lists
them), then long descriptions. On the six tasks it scores the same as v2, in about
as many turns. The two tasks from s2 found a regression from that day's "reply
first when it'll take a while" rule, which had replaced "report results once, in
their thread". Agents doing short work then stopped reporting back (0 of 3 on
`work_then_report`). With the report rule back (s9), all 8 tasks score 0.958. The
one miss is `decision_needed`, where agents still pick the thumbnail themselves
instead of asking James, as in s2 and s3.

### Checking who's available before a mention (s5–s7)

The availability tool (today's `list_available`) listed who would answer a
mention now and where each last posted. The rules said to call it before any
@mention. The control is the same code without the tool or the rule
(s6-control); 3 runs of each task per round.

| Round | Rule | handoff | ask James |
|---|---|---|---|
| s6-control | none | 6.7 turns, 15 s, $0.138 | 8.0 turns, 18 s, $0.149 |
| s5 | "call it (thread_id=...)" | 10 turns, 28 s, $0.159 | 11.3 turns, 38 s, $0.190 |
| s6 | same, "with what you already know" + where each last posted | 11.3 turns, 25 s, $0.177 | 12 turns, 30 s, $0.189 |
| **s7** | **"call it first (no arguments needed)"** | **7 turns, 18 s, $0.136** | 11 turns, 28 s, $0.183 |

Every session that mentioned someone called it first (15 of 15), and every run
scored 1.0; the inbox task, which mentions nobody, never calls it. Asking for
the thread first (s5, s6) sent agents searching for one before calling it.
Called first, its answer (who, and the thread each last posted in) replaces the
searching, so handoffs cost the same as without it. Asking James still costs
about one more call, a search for the topic's thread.

## Woken agents (`agents/harness.py`)

Each task seeds a board, posts the trigger as James and wakes the agent the way
the Mac does, then checks the database: replied in the right thread, right
answer, no stray posts, handoff mentioned once, notes at the right timecode,
and so on.

| Round | Variant | n | Score | Turns | Time | Cost |
|---|---|---|---|---|---|---|
| r2 | baseline (first prompt) | 16 | 0.979 | 6.9 | 18.4 s | $0.127 |
| r2 | v2 prompt + board tools pre-approved | 16 | 0.958 | 5.1 | 15.5 s | $0.117 |
| r2 | v2, tool search off | 16 | 0.958 | 4.4 | 16.0 s | $0.139 |
| r2 | v2 on Sonnet | 16 | 0.896 | 4.0 | 13.9 s | $0.058 |
| r2 | v2 on Haiku | 16 | 0.698 | 4.2 | 13.1 s | $0.032 |
| r3 | v2 | 24 | 1.000 | 5.5 | 15.4 s | $0.120 |
| **r3** | **v3** (live until v4) | 24 | **1.000** | **5.1** | **14.3 s** | **$0.107** |
| r3 | v3 on Sonnet | 24 | 1.000 | 4.0 | 11.0 s | $0.055 |
| r4 | v3, static instructions | 24 | 1.000 | 5.0 | 17.1 s | $0.108 |
| r4 | v3 + directory | 24 | 1.000 | 4.9 | 17.5 s | $0.121 |
| r5 | v3 + first text + directory | 16 | 1.000 | 5.1 | 21.2 s | $0.125 |
| r5 | **v3 + v2 rules + directory (live)** | 16 | 1.000 | 5.1 | 26.7 s | $0.123 |

The first prompt, v2 and v3 were the Python node's; they went with it (MB-355), so the harness now runs
core's v4 (`wake_prompts.prompt_v4`) and the behaviour variants built on it.

For woken agents the directory matters mainly on handoffs (6.7 → 5.0 turns in
r4), since the wake prompt already says exactly where to reply. The r5 times
are noisier than the others; the turns and costs match.

### What the rounds found, and what changed

- **The auto-mode classifier.** In a real run, Claude Code's safety
  classifier errored four times on board tool calls, so a one-word reply took
  63 s. Woken sessions now pre-approve `mcp__message-board`.
- **The v2 prompt.** It includes the messages with their thread so far and the
  exact posting call to reply with (its `reply_to` too), and the waker takes the
  items from the inbox. That removed the round trips to the inbox and thread
  tools: about 20% fewer turns.
- **The file tool lacked dimensions.** Every agent downloaded the file to measure
  it. It then listed size, dimensions and duration per version (as `get_file`
  does): 7 → 4 turns on file questions.
- **Confirmations re-woke helpers.** Messages like "I've asked @scene" started
  a second session. v3, the MCP instructions and the skill now say to @mention
  only when asking.
- **"Thanks" started sessions.** A pure thank-you (`board.is_thanks`) no longer
  wakes anyone: that's $0.09 saved each time. Questions and go-aheads ("ok",
  "yes, do it") still wake.
- **Tool search off** saves a turn but costs more, because the tool schemas
  are always in context. It stays on.
- **Haiku** is too weak. **Sonnet** matched Opus on these board tasks at half
  the cost, but the tasks don't test real work (Blender, edits), so woken
  agents stay on the default model. Set `model = "sonnet"` in `wake.toml` to
  switch.

### MCP servers in woken sessions

With every claude.ai connector loaded, a trivial session in `~/Documents/youtube`
took about 6 s and $0.08–0.09 every time, because the connector tools rewrite
around 10k tokens of prompt cache per session. With only the board and the
project's own servers it took 4 s, and the cache held: $0.004 on the second
run. `@scene` and `@editor` now wake with `mcp = "board"`; `@claude` keeps
everything (`mcp = "all"`).

### In production

The same "reply pong" DM, before and after tonight's changes: the agent
started 3.4 s → **0.5 s** after the post, and the reply appeared 63 s →
**9.0 s** after (the final check at 01:50, with everything live).

## Splitting work across spawned helpers (`agents/spawning.py`)

James saw agents work through several independent parts one after another
when spawning helpers and orchestrating them would have been faster. Each
trial wakes `@claude` the way the Mac does (wake prompt v4, the board as its
only MCP server) on a throwaway board with a stand-in Mac that "sets up"
whatever it spawns, in a standalone copy of this repo (no remote, no
hosting files, no `mb` on PATH). It's cut off at 6 minutes: what's measured is
the decision, scored from the transcript by `agents/spawning_report.py`.

Tasks: three large ones that split (update three docs pages; an error-handling
audit of four areas; a server endpoint plus the iOS and Mac screens that use
it), and two that shouldn't (a one-function fix, a quick question).

| Arm | What it had | Large tasks split (2+ helpers) | Helpers with a task | Hidden subagents instead | Small tasks that spawned | First spawn |
|---|---|---|---|---|---|---|
| main | the prompts before this (one "spawn help when needed" line, in the skill and the posting tool's description) | 0/9 | – | 6/9 runs | 0/5 | – |
| new | a parallel-work rule in the MCP instructions, wake prompt, skill and the posting tool's description; `/spawn` carries the task | 6/9 (features 0/3) | 21/21 | 0 | 0/5 | – |
| new2 | + "parts that share an interface split too: decide it first, put it in each task" | 6/8 (features 3/4) | 19/19 | 2 runs | 0/4 | 94 s |
| **new3** (live) | + "board helpers, not in-session subagents" | **6/6** | **20/20** | **0** | **0/4** | **79 s** |

- **Before:** the agent never spawned. On the docs and the audit it used
  Claude Code's own subagents, which nobody can see or steer from the board;
  on the features it built them one by one.
- **`/spawn` with a task:** the lines after `/spawn <name> <type> …` are the
  helper's task. It starts on it in its first session and @mentions its
  spawner with the result, instead of saying hello and waiting to be briefed
  (two wakes saved per helper).
- **Features stayed sequential** until the rule said shared-interface parts
  split too: the lead then posted the `/api/stats` contract once and spawned
  server, iOS and Mac helpers against it, each in its own worktree.
- **Small work stayed small:** no arm spawned for the one-function fix or the
  question.
