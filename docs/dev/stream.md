# The stream: one connection between core and each node

**Status:** protocol 2 (stream.proto's frames, TYPES-12), being built (build log: #board-eng thread 1808) · **Owner:** boardsmith ·
**PRD:** step 4, "One stream"

Today a node (the Mac's background program, nixos's) talks to core over about seven protocols:
long polls for wakes, requests, lookups and channels, and a POST for each heartbeat, session list and
usage report. Each is its own HTTPS request, and from Bali to Nuremberg every one pays the round trip
again (a tool call measured 214 ms end to end). The stream replaces all of them with **one WebSocket
per node, opened once and kept open.** Everything a node says to core, and everything core asks of
it, rides on it.

## Connecting

- `GET /v1/stream`, upgraded to a WebSocket, with `Authorization: Bearer <token>`. A **node's** token
  opens it (kind `node`; today that's the machine's token, the one the Python node uses), and so does
  an **app's** (kind `app`, signed in as a person; see [Apps on the stream](#apps-on-the-stream)). An
  agent's own token is refused before the upgrade: its node carries its calls.
- Core only offers the stream when it runs with `MB_STREAM=1`. Without it the route doesn't exist,
  so nothing changes for anyone until it's switched on.
- Text frames only, one JSON object per frame. Every object has `t`, its type.

## Messages

| `t` | Direction | What it is |
|---|---|---|
| `hello` | node → core | First frame. Who it is and what it will do. |
| `welcome` | core → node | The answer to `hello`: accepted, with core's version. |
| `call` | node → core | One request to core's HTTP API, run inside core. |
| `reply` | core → node | The answer to a `call`, by its `id`. |
| `command` | core → node | A job from core's request log, now this node's. |
| `cancel` | core → node | Someone cancelled one of this node's jobs: stop it. |
| `update` | node → core | What it takes changed (an extension started or stopped). |
| `error` | core → node | Why core is about to close the stream. |
| `event` | core → app | Something happened in its person's workspaces (apps only). |
| `gap` | core → app | Too far behind to replay: reload, then follow from its cursor (apps only). |
| `term` | app ↔ node, through core | A terminal's encrypted bytes, relayed by id ([below](#terminals-on-the-stream)). |
| `term_ctl` | app ↔ node, through core | A terminal's control: resize, keys, close, reattach (an app's); opened, closed, direct, driver, resumed, resume (a node's); away (core's). |
| `pane` | node ↔ app, through core | A pane's content and inputs: set, edit (or a node before TYPES-9's patch), refused, file (the node's); input (an app's) ([panes.md](panes.md#frames)). |
| `pane_ctl` | node ↔ app, through core | A pane's control: opened, title, closed, direct, controlled, resume (a node's); context, resend, get (an app's); close (either's); control (core's). |
| `panes_held` | app → core | The panes it shows now, once per connection: core closes the others its token opened. |
| `config` | core → node | A person's settings changed (their new `version`): the node reads them again and writes its files. |
| `themes` | core → node | The same for their themes. |
| `notes` | core → node | Notes on files in its workspaces were added, changed, resolved or deleted: the node tells its running extensions (`notes.changed`), which read them again. A note marked synced isn't a change (VEL-9). |
| `syncs` | core → node | The syncs were added, changed, paused or removed (`syncs.changed`). A sync backfilled or published into isn't a change. |
| `draft` | node → core → app | A post an agent is writing, before it's a post ([below](#drafts)). |
| `drafts_held` | app → core | The channels and threads it shows now, whose drafts it wants. |
| `job_ended` | core → node | A job an agent on the node's machine asked for, which ran on another machine, is done, failed or cancelled: its id, kind, state, message and result, as GetJob says them. The node's tool call waiting on it answers at once (EXT-238, [extensions.md](extensions.md)). Sent once, only to a node whose token is bound to the machine it names (as a terminal's jobs are), only for jobs GetJob shows and that ended while the stream was open; a result over 512 KiB isn't sent. The node asks GetJob for one it didn't hear of. |

Every frame on the stream is a `Frame` of [proto/pointman/v1/stream.proto](../../proto/pointman/v1/stream.proto), in
protobuf's standard JSON (protocol 2, TYPES-12): its one key is its kind (`nodeHello`, `termCtl`), an op is its own
key inside (`{"termCtl": {"id": …, "resize": {…}}}`), ids are messages (`{"value": "term_7"}`), 64-bit numbers are
text, durations `"20s"`. `hello` and `welcome` are a node's or an app's message each. A reader skips a kind, an op or a
field it doesn't know, and drops a frame whose values aren't their fields' types: core refuses a string where a message
goes and true for a float too, which protobuf's Python parser would read as an empty message and 1 (typed/stream.py's
`_shaped`). Nothing null or empty is sent: a field left out is its default. proto/fixtures/stream/ holds each kind; core's tests and the node's read them. Inside core and
the node the relays still check a frame as a dict of its fields (typed/stream.py, frames.rs), made from and into the
Frame at the edge.

### hello and welcome

```json
{"nodeHello": {"protocol": 2, "node": "studio", "machine": {"value": "studio"}, "version": "0.1.0",
 "offer": {"kinds": ["node_ping"], "extensions": [{"id": {"value": "resolve"}, "version": "1.0.0", "state": "running"}],
 "harnesses": [{"id": "claude", "how": "cask"}, {"id": "codex", "version": "0.154.0", "how": "pointman"}]}}}
```

- `kinds`: the request kinds this node takes. Core sends it commands of those kinds only, so a new node
  can run beside the Python one and take over one job at a time. While it's connected, the Python node
  on the same machine stops being given those kinds (`/v1/node/requests/claim` leaves them out), so the two
  never race for a job; when it disconnects, they go back to the Python node. Core keeps up to 512 kinds of up
  to 64 characters each (it once kept the first 64, so a node with many extensions was never given the rest).
- `extensions`: the extensions it runs and their state (`docs/dev/extensions.md`); `kinds` includes
  each running extension's command kinds. An extension with sections for Today has `today: [{id, title,
  pane, target}]` too, from its manifest's `[[today]]` ([today.md](today.md#extensions-sections)).
- `harnesses`: the coding harnesses installed there, which its agents can run on (James, thread 10399 [10869]:
  no allow list; `node/src/harnesses.rs`). `version` is the node's copy's, else npm's when it came from npm; `how` is
  `pointman` for the copy the node installed, else how its person did (npm, cask, formula, native, nix, other).
  Core refuses a spawn or wake for a harness that isn't there, saying `pm add <harness> --nodes <machine>`,
  unless the node takes `harness.install`: then it installs the harness itself before the spawn or wake goes on, so
  core lets both through (spawning.missing_harness). Every protocol-2 node says its harnesses: one that leaves them
  out has none. Only with no node of the machine on the stream does the node that takes the job decide.
- `machine`: the computer it runs on. Commands meant for a machine (`requests.machine`) go only to a
  node on it.
- `runSteps`: the workflow run steps (`workflow.run` jobs) it holds now, taken and not yet reported (FLOW-37). A node
  keeps the jobs it has taken only in memory, and a script mustn't run twice, so core never sends a run step again:
  this node's other running ones are failed as `its node restarted; not run again`, and the ones it names go on.

```json
{"nodeWelcome": {"protocol": 2, "core": "0.1.0", "node": "studio", "ping": "20s", "paneResume": "60s", "termResume": "60s"}}
```

A protocol core doesn't speak gets an `error` frame and a close (code 4400). A hello in protocol 1's `{"t": "hello",
…}` (a build from before the switch) gets the one frame core still writes in that shape, `{"t": "error", "error":
"…update…"}`, so it says why, then the close. A bad token is refused before the upgrade.

### call and reply: the existing API, carried

```json
{"call": {"id": "7", "method": "POST", "path": "/api/agent/heartbeat", "body": "{\"info\": {}}"}}
```

```json
{"reply": {"id": "7", "status": 200, "body": "{\"ok\":true}"}}
```

A call's and a reply's `body` is JSON text: the other API's own, carried byte for byte and never re-encoded (an
answer that isn't JSON is a JSON string of its text). Its numbers are still checked, as the frame's are.

- **Any path of core's HTTP API,** run inside core as if it had come over HTTPS with the stream's
  token: the same checks, the same answers, the same code. The stream is a transport, so no endpoint
  has two implementations. The Python node could move onto it with no new endpoints, and `/v1` routes
  join as paths as they land.
- **Calls run side by side.** A long one (`take_inbox` with `wait`, up to 55 s) never holds up
  the others. Replies come back in whatever order calls finish, matched by `id`.
- **Headers a call may carry:** `authorization` (a session's own token, for `/mcp`), `x-mb-session`,
  `x-mb-machine`, `accept`, `content-type`, `mcp-protocol-version`, `mcp-session-id`. Others are
  dropped. Without `authorization`, a call uses the stream's token. Calls to `/mcp` also carry the
  stream's token as `X-MB-Node`, as `mb mcp` sends it today, so core knows which node vouches for the
  session.
- `body` is JSON when the answer is JSON, otherwise text.

### command: jobs from core

```json
{"command": {"id": {"value": "job_412"}, "kind": "node_ping", "params": {"nodePing": {}}, "machine": {"value": "studio"},
 "createdAt": "2026-10-03T15:06:40.250Z", "createdBy": {"handle": "james"}}}
```

`params` is the kind's own message in jobs.proto's JobParams (an extension's command's, its fields as they are).

- `id` is the request's id in core's log. Core marks it running and this node's before sending it,
  exactly as `POST /v1/node/requests/claim` does.
- The node does it and reports with calls to `PATCH /v1/node/requests/{id}` (`progress`, then `done` or
  `failed`), the endpoint the Python node already uses. A report that lands after the end changes nothing
  (server.md), so a late progress can't leave the job running to be sent again at the next reconnect.
- **Nothing is lost on a reconnect:** after `hello`, core sends again every command still running
  under this node's name. A node treats an `id` it has seen as the same job, not a new one. A run step
  (`workflow.run`) is the exception: never sent twice, failed unless the hello's `runSteps` names it.

## Limits that keep core safe

- **A frame is at most 1 MiB.** Big files go straight to the bucket on presigned URLs, never here.
  Core closes the whole stream on an oversized frame (1009), failing every call on it, so a node
  refuses an oversized call itself (413) rather than send it.
- **An answer over 8 MiB** comes back as status 413, to be fetched over HTTPS instead.
- **Every number in a frame is finite and within ±2^53** (`numbers.py`; thread 7376), as the apps
  can decode it. A frame with NaN, Infinity or 1e20 anywhere in it is dropped: a call is answered 400
  with where it is, and a node is sent an `error` saying so (it logs it and goes on). An app is told
  nothing, since its terminals end on an `error`. A hello with one is no hello (4400).
- **At most 512 calls in flight on one stream;** more get 429. This guards core against a runaway
  node; it isn't a limit on agents' work (a session makes one call at a time).
- **A node must say hello within 10 s** of connecting.
- **Each session keeps its own identity.** Core caches who a session is per client connection, and
  every session on a node shares this one, so core keys each call by the session (`X-MB-Session`, else
  the call's own token), never by the stream alone.

### cancel and update

```json
{"cancel": {"id": {"value": "job_412"}}}
{"update": {"offer": {"kinds": ["node_ping", "resolve_render"], "extensions": [{"id": {"value": "resolve"}, "version": "1.0.0", "state": "running"}]}}}
```

- **cancel:** a job this node has was cancelled (from the phone, or by whoever asked for it). The node
  stops it and reports it with `PATCH /v1/node/requests/{id}`.
- **update:** what the node takes changed without reconnecting, e.g. an extension started, stopped or
  failed, or a harness was installed or removed (the node looks every 10 s, and right after `pm add`). The node
  sends all three: an update is the whole offer (stream.proto's UpdateFrame), so a list it leaves out is empty.
  Core starts sending the new kinds' jobs at once.

## Liveness

Core pings every 20 s and drops a node that hasn't answered 20 s later. The Rust core, which serves every stream,
counts any frame from a node past its hello as an answer, not only its pong (MB-1140: on a lossy link the pong
waits behind what the node is sending). Python's core, serving only while Rust is down, counts pongs alone
(uvicorn's WebSocket pings, set by `stream.keepalive()` rather than left to uvicorn's defaults). A node pings every
20 s too, and treats the stream as dead after 60 s with nothing at all from core (its pong or any frame); after a
network change, after 15 s with nothing. Any frame counts, so a slow link that's still delivering stays up: on a
phone's hotspot answers stall 30 s and more behind lost packets, then arrive (MB-1140). A write may take 15 s, plus a second
per 16 KiB (a 128 kbit/s link), before the stream is dead. We set our own timeout rather than trusting the network's,
as the iroh spike showed (thread 1613: a dead peer took 30 s to notice with defaults). A node reconnects with a
growing, jittered delay, so a core restart isn't met by every node at the same instant.

**Dialing** (stream.rs `REDIAL_AFTER`): a dial not through in 4 s gets another beside it, up to 3 at once, each with
its whole 15 s; the first through says the only hello, so core never hears two. A lossy link's lost packet costs one
dial seconds of TCP retries, while a slow but working link still gets through. **A network change** (the machine's
addresses: Wi-Fi, a VPN up or down, read every 2 s) ends the wait before a reconnect, dials again at once while
dialing, and pings an open stream to check it, rather than dropping it.

**A Mac that sleeps** (MB-577; thread 1018 [17257]: James's MacBook Air took spawn 9261 at 08:22 and ran it at
08:53, once it woke):

- **Core** drops its stream within 40 s, as for any node that stops answering. The node is offline then
  (`ListNodes` leaves it out, the apps hear `node.updated`), no new job is claimed for it, and the jobs it had
  stay `running`, claimed by it, and are sent to it again when it reconnects (`push_commands`).
- **The node** measures silence on a clock that goes on while the machine sleeps (CLOCK_MONOTONIC on a Mac,
  CLOCK_BOOTTIME on Linux), not only tokio's, which stops with a Mac. So the first ping after it wakes finds a
  stream silent through the sleep dead, and reconnects at once, rather than after another 60 s of awake time,
  which a Mac in short dark wakes may never add up.
- **A Mac that should not sleep** (a lane for agents' jobs) sets `node.keep_awake.mode always`
  ([config.md](config.md#this-machines-node-settings-nodetoml)): its node holds a power assertion against idle
  sleep while it runs (`working` holds only while there's work, and a while after).

## Sessions reach core through the node: the local socket

The node listens on a Unix socket only its user can open (`~/.local/state/message-board/node.sock`,
mode 0600). A session's MCP server (`mb mcp`, or the node's own `mcp` relay) writes each request
there as one JSON line, and gets one line back:

```json
{"id": 1, "headers": {"authorization": "Bearer …", "x-mb-session": "…"}, "body": {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {}}}
{"id": 1, "status": 200, "body": {"jsonrpc": "2.0", "id": 3, "result": {}}}
```

The node sends it on as a `call` to `/mcp`. So a tool call costs one round trip on a connection that's
already open, never a new TLS handshake. When the node can't get an answer from core it replies itself,
with `error` and status 503 (stream down), 502 (core failed), 504 (timed out) or 413 (too big).

**A drop doesn't lose a call that's safe to make twice.** When the stream drops before the answer, the node sends
these again once it's back (up to 2 more times), and the session gets that answer:

- MCP's `initialize` and `tools/list`, and tools that only read (`get_*`, `list_*`, `search_*`, `recall_*`), but not
  `take_inbox`, since taking marks what it gave.
- Writes core makes once per `request_id`: `create_post`, `create_channel`, `create_job`, `create_file`,
  `create_file_version` and `start_workflow`. A call without its own `request_id` gets one from the node (`node-` and
  128 random bits) before it first goes, so core answers the resend with the first call's answer, never a second
  write. Core checks the key again under its writer lock, so a resend that races a first call still running waits
  for it.

Any other call fails on a drop as before (502: it may or may not have been done).

**Tool calls go first.** `/mcp` calls have their own lane on the connection, written before frames already waiting in
the other one (run events, otlp, the journal): a big frame queued first doesn't hold back an agent's answer.

Calls answer as if they came to the address the node connected to (core sets `X-Forwarded-Host` and
`-Proto` from the stream's own request), so links in tool text say `delta.pointman.network`.

The Rust node: `node/` (`pointman-node run`, `pointman-node mcp`, `pointman-node update`, `pointman-node bench`); see its
README for the measurements.

## Apps on the stream

An app (iPhone, iPad, the Mac app, a signed-in `mb`) opens the same stream with its own token, so it
has one connection for everything: its calls, and what happens, pushed.

```json
{"appHello": {"protocol": 2, "app": "iPhone", "version": "2.0", "after": {"value": "evt_90210"}}}
{"appWelcome": {"protocol": 2, "core": "0.1.0", "app": "iPhone", "cursor": {"value": "evt_90233"}, "ping": "20s", "keepsShells": true}}
{"event": {"event": {"id": {"value": "evt_90211"}, "time": "…", "workspace": {"value": "ws_1"}, "channel": {"value": "ch_5"}, "thread": {"value": "thr_868"}, "postCreated": {"post": {…}}}, "linked": {…}}}
{"gap": {"cursor": {"value": "evt_90233"}}}
```

- **Events:** from `after` (the last cursor it applied), then live, for every workspace its person is
  in, as that person may see them: a DM's only to its members, a `thread.read` only to its reader
  (so their other apps clear the badge). The same events as `GET /v1/workspaces/{ws}/events`, which
  is the way to follow without the stream (a long poll), and documented in `docs/dev/core.md`.
  Without `after`, events start from now: `welcome.cursor` is where it starts, so an app loads what
  it shows, then applies what comes.
- **keeps_shells:** this core keeps a shell open while no app looks, for its app to reattach
  ([terminals.md](terminals.md#coming-back-to-a-shell-james-thread-6653-7831)). Without it, an app takes a
  terminal it left for over 25 s as closed.
- **gap:** its cursor is older than the log keeps (a week) or more than 5,000 events behind. It
  reloads what it shows, then follows from the gap's cursor. Nothing is replayed in bulk.
- **Calls** run with the app's own token, so the same checks apply as over HTTPS. At most 64 in
  flight on an app's stream. A call to `/mcp` never carries `X-MB-Node`: an app vouches for no one.
- **No commands:** an app takes no jobs, whatever `kinds` it sends, and isn't a node: `ListNodes`,
  `/v1/…/nodes` and the claim rules count only nodes. Core keeps apps on the stream in
  `streams.apps`, for presence when `/v1` shows it.

## Terminals on the stream

A terminal from the apps (an agent's session, or a shell; [terminals.md](terminals.md)) is opened over
HTTPS (`POST /v1/workspaces/{ws}/terminals`), and its node is sent `terminal.open` as a command. Then
its bytes go on the stream, both ways, as frames core relays without opening:

```json
{"term": {"id": {"value": "term_7"}, "seq": "0", "data": "<base64 of ChaCha20-Poly1305 ciphertext and tag>"}}
{"termCtl": {"id": {"value": "term_7"}, "resize": {"cols": 100, "rows": 30}}}
```

- **Relayed by id:** from the app that opened the terminal (its token's streams) to the node that was
  sent its `terminal.open`, and from that node back to that app. A frame for an id its sender doesn't
  hold is dropped, as is one that isn't well formed or an op from the wrong side (`resize`, `keys` and
  `reattach` are an app's, `opened`, `resumed` and `closed` a node's, `close` either's). An app that
  sends one for a terminal core doesn't hold for it (closed, unknown, or another app's) hears
  `closed {reason: "gone"}`, so it never types into nothing.
- **Only a node bound to the machine:** a terminal's jobs go to a node whose token is bound to the
  request's machine (strictly, whatever `MB_NODE_BINDING` says) and is in the request's workspace.
- **Never opened, kept or logged:** core passes on only the fields above. The key was sealed to the
  machine in the app, so core couldn't open them if it tried. A frame is still at most 1 MiB.
- **Closed by core** when the node's stream drops and the node doesn't claim it back
  (`closed {reason: "node gone"}` to the apps). An agent's session also closes after 15 idle minutes
  (`close {reason: "idle"}` to both), 30 s after the opening app has left (`close {reason: "app gone"}`
  to the node), and 8 hours after it opened (`close {reason: "too long"}`). A shell stays until it's
  closed. On a reconnect, core never sends a node `terminal.open` again.

## Drafts

An agent's words as it writes them (MB-1206). A `draft` frame isn't a post: core relays it from memory (`drafts.py`) and
saves nothing, so it wakes nobody, counts as nothing and is in no event. On by default. A machine whose
`node.live_posts` is false sends none, and an app whose `app.posts.live` is false never sends `drafts_held`, so gets none.

```json
{"draft": {"run": {"id": "run_8"}, "call": "toolu_01", "inThread": {"id": "post_7"}, "words": {"parts": [{"text": "**Done.** The"}]}}}
{"draftsHeld": {"channels": [{"id": "ch_649"}], "threads": [{"id": "post_7"}]}}
{"draft": {"run": {"id": "run_8"}, "call": "toolu_01", "channel": {"id": "ch_649"}, "end": {"post": {"id": "post_9"}}}}
```

- **A draft is one `create_post` call,** by its id. `words` is the whole of it so far, in blocks: text as it is, any
  other block by its kind only. The newest frame stands for those before it, so a lost or skipped one costs nothing.
- **From a node, only Claude Code's runs,** and only `create_post`'s own blocks, never another tool's input. The node
  hides secrets with the run's `Masker` over the whole text and holds back an ending that could be the start of one. It
  sends nothing until it knows where the post goes, and never a DM given as `@handle`.
- **Core checks it all:** the node's token is bound to the run's machine, the run is going, and its agent may post
  there. `in_thread` becomes the thread's first post. A viewer's access is read again at each send.
- **The swap is by id.** `end {post}` goes to an app before that post's event: core notes which call made a post in the
  post's own transaction, and the same loop that sends the event sends the end first. The app keeps the draft's row until it has the post.
- **It ends** at the node's `end` (the call was refused, or the run stopped), 30 s with no frame (the node repeats its
  last every 10 s while the call is open), or when the node's stream drops.
- **Real traffic goes first:** a node and core each keep only the newest unsent frame of a draft, and long drafts are
  sent less often. A draft over 32 KiB stops growing.

## Which nodes are on it

`ListNodes` (any member) lists every node core knows: those on the stream now (`via: "stream"`,
with the kinds each takes) and those that report over HTTPS (`via: "http"`, today's Python node, from
its heartbeats; `kinds: null` means it takes everything a stream node doesn't). The apps show these on
each machine's page.

```json
{"node": "studio-rs", "machine": "studio", "version": "0.1.0", "via": "stream", "protocol": 2,
 "kinds": ["node_ping"], "online": true, "since": 1791040000.0, "last_seen": 1791040123.0}
```

`node_ping` is a request kind for testing the path end to end: a member queues one (`POST
/api/requests`), a node that takes it answers with its name and version. `params.delay_ms` (up to 10
minutes) makes it wait first, so cancelling can be tested end to end.

## Under load

A local core (one process, SQLite, this Mac) with N simulated nodes on the stream, each with its own
node token and machine (`scripts/load_stream.py`, 4 October):

| Nodes | Connect all | Core's memory | Idle CPU | Calls, 20 nodes at once (p50 / p99) | Same over HTTP keep-alive | A job to a node (p50 / p99) | CPU while 10 posts a second arrive |
|---|---|---|---|---|---|---|---|
| 1 | 0.01 s | 100 MB | 0.1% | 1.7 / 4.3 ms (one node) | 1.7 / 11.4 ms | 49 / 103 ms | 12.8% |
| 50 | 0.2 s | 113 MB | 0.2% | 30.5 / 88.7 ms | | 4.7 / 82 ms | 6.4% |
| 200 | 1.0 s | 126 MB | 0.1% | 31.0 / 66.7 ms | | 14.6 / 139 ms | 12.0% |
| 500 | 2.9 s | 155 MB | 0.3% | 31.3 / 70.1 ms | 31.9 / 157 ms | 22.2 / 86 ms | 10.4% |

- **A connected node costs about 0.1 MB and nothing at rest.** Idle CPU stays near zero whatever the
  count, since nodes wait for the job list to change rather than for any change.
- **The stream adds nothing to a call:** with 20 nodes calling at once, the median is core's own
  (about 31 ms either way) and the stream's p99 is better than HTTP's. The limit there is core's work
  per call (synchronous endpoints over SQLite), which the move to Postgres addresses, not the stream.
- **Every job reached a node,** within about 0.1 s at p99 (the change watcher looks every 0.1 s).
- **Posts don't cost more with more nodes:** the CPU while posts arrive is the posts' own work.

## Versions

`protocol` is 2: stream.proto's frames (TYPES-12). The switch is one release for every program, so core takes 2
only; a hello in protocol 1's shape is told to update. From here core accepts the current protocol and the one before
it (PRD step 0), so nodes can update after core.

## Measured

From the Mac in Bali to core in Nuremberg, 3 October, production (build log thread 1808 [1834],
[1838]). The network round trip alone is 205 ms (TCP connect), and TLS setup another 209 ms.

| | Over the stream | Today, `mb mcp` over HTTPS |
|---|---|---|
| Open the connection and say hello | 838 ms, once per node | each session opens its own |
| A session's first tool call (who it is) | 213 ms | 664 ms |
| Later tool calls | 210 ms median | 212 ms median |
| A job end to end (`node_ping`: queued, sent down, done) | 525 ms | (polled) |

A tool call's own work in core is a few milliseconds; the rest is the trip to Nuremberg and back. So
the stream saves each session's connection setup (about 450 ms on its first call) and the extra
connections and polls, but no transport can beat the round trip: only a core nearer the people using
it can (edge nodes, later).
