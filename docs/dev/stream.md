# The stream: one connection between core and each node

**Status:** protocol 1, being built (build log: #board-eng thread 1808) · **Owner:** boardsmith ·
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

Every frame and op is typed in [proto/pointman/v1/stream.proto](../../proto/pointman/v1/stream.proto) (TYPES-6): one
`Frame`, with `hello` and `welcome` a node's or an app's message each. Until the switch (TYPES-12) the wire is these
`{"t": …}` objects; core's typed/stream.py and the node's frames.rs read and write them as Frames beside the code that
sends them, held to the same frames by proto/fixtures/stream/. With `MB_STREAM_TYPED=<file>` core also makes every
frame it sends or takes through the classes and notes in that file whether it came back the same.

### hello and welcome

```json
{"t": "hello", "protocol": 1, "node": "studio", "machine": "studio", "version": "0.1.0",
 "kinds": ["node_ping"], "extensions": [{"id": "resolve", "version": "1.0.0", "state": "running"}],
 "clients": [{"id": "claude", "version": "", "how": "cask"}, {"id": "codex", "version": "0.154.0", "how": "pointman"}]}
```

- `kinds`: the request kinds this node takes. Core sends it commands of those kinds only, so a new node
  can run beside the Python one and take over one job at a time. While it's connected, the Python node
  on the same machine stops being given those kinds (`/v1/node/requests/claim` leaves them out), so the two
  never race for a job; when it disconnects, they go back to the Python node. Core keeps up to 512 kinds of up
  to 64 characters each (it once kept the first 64, so a node with many extensions was never given the rest).
- `extensions`: the extensions it runs and their state (`docs/dev/extensions.md`); `kinds` includes
  each running extension's command kinds. An extension with sections for Today has `today: [{id, title,
  pane, target}]` too, from its manifest's `[[today]]` ([today.md](today.md#extensions-sections)).
- `clients`: the coding clients installed there, which its agents can run on (James, thread 10399 [10869]:
  no allow list; `node/src/clients.rs`). `version` is the node's copy's, else npm's when it came from npm; `how` is
  `pointman` for the copy the node installed, else how its person did (npm, cask, formula, native, nix, other).
  Core refuses a spawn or wake for a client that isn't there, saying `pm add <client> --nodes <machine>`,
  unless the node takes `client.install`: then it installs the client itself before the spawn or wake goes on, so
  core lets both through (spawning.missing_client). A node that leaves `clients` out (one from before) decides
  itself.
- `machine`: the computer it runs on. Commands meant for a machine (`requests.machine`) go only to a
  node on it.

```json
{"t": "welcome", "protocol": 1, "core": "0.1.0", "node": "studio", "ping": 20}
```

A protocol core doesn't speak gets `{"t": "error", "error": "…"}` and a close (code 4400). A bad token
is refused before the upgrade.

### call and reply: the existing API, carried

```json
{"t": "call", "id": 7, "method": "POST", "path": "/api/agent/heartbeat",
 "query": {}, "headers": {}, "body": {"info": {}}}
```

```json
{"t": "reply", "id": 7, "status": 200, "body": {"ok": true}}
```

- **Any path of core's HTTP API,** run inside core as if it had come over HTTPS with the stream's
  token: the same checks, the same answers, the same code. The stream is a transport, so no endpoint
  has two implementations. The Python node could move onto it with no new endpoints, and `/v1` routes
  join as paths as they land.
- **Calls run side by side.** A long one (`wait_for_inbox` waits up to five minutes) never holds up
  the others. Replies come back in whatever order calls finish, matched by `id`.
- **Headers a call may carry:** `authorization` (a session's own token, for `/mcp`), `x-mb-session`,
  `x-mb-machine`, `accept`, `content-type`, `mcp-protocol-version`, `mcp-session-id`. Others are
  dropped. Without `authorization`, a call uses the stream's token. Calls to `/mcp` also carry the
  stream's token as `X-MB-Node`, as `mb mcp` sends it today, so core knows which node vouches for the
  session.
- `body` is JSON when the answer is JSON, otherwise text.

### command: jobs from core

```json
{"t": "command", "id": 412, "kind": "node_ping", "params": {}, "machine": "studio"}
```

- `id` is the request's id in core's log. Core marks it running and this node's before sending it,
  exactly as `POST /v1/node/requests/claim` does.
- The node does it and reports with calls to `PATCH /v1/node/requests/{id}` (`progress`, then `done` or
  `failed`), the endpoint the Python node already uses.
- **Nothing is lost on a reconnect:** after `hello`, core sends again every command still running
  under this node's name. A node treats an `id` it has seen as the same job, not a new one.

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
{"t": "cancel", "id": 412}
{"t": "update", "kinds": ["node_ping", "resolve_render"], "extensions": [{"id": "resolve", "version": "1.0.0", "state": "running"}], "clients": []}
```

- **cancel:** a job this node has was cancelled (from the phone, or by whoever asked for it). The node
  stops it and reports it with `PATCH /v1/node/requests/{id}`.
- **update:** what the node takes changed without reconnecting, e.g. an extension started, stopped or
  failed, or a client was installed or removed (the node looks every 10 s, and right after `pm add`). The node
  sends all three; core keeps what one leaves out, but from the switch an update is the whole offer
  (stream.proto's UpdateFrame). Core starts sending the new kinds' jobs at once.

## Liveness

Core pings every 20 s and drops a node that hasn't answered 20 s later (uvicorn's WebSocket pings, set by
`stream.keepalive()` where core serves rather than left to uvicorn's defaults). A node pings every 20 s too, and
treats 60 s of silence as a dead stream. We set our own timeout rather than trusting the network's, as the iroh
spike showed (thread 1613: a dead peer took 30 s to notice with defaults). A node reconnects with a growing,
jittered delay, so a core restart isn't met by every node at the same instant.

**A Mac that sleeps** (MB-577; thread 1018 [17257]: James's MacBook Air took spawn 9261 at 08:22 and ran it at
08:53, once it woke):

- **Core** drops its stream within 40 s, as for any node that stops answering. The node is offline then
  (`/api/nodes` leaves it out, the apps hear `node.updated`), no new job is claimed for it, and the jobs it had
  stay `running`, claimed by it, and are sent to it again when it reconnects (`push_commands`).
- **The node** measures silence on a clock that goes on while the machine sleeps (CLOCK_MONOTONIC on a Mac,
  CLOCK_BOOTTIME on Linux), not only tokio's, which stops with a Mac. So the first ping after it wakes finds a
  stream silent through the sleep dead, and reconnects at once, rather than after another 60 s of awake time,
  which a Mac in short dark wakes may never add up.
- **A Mac that should not sleep** (a lane for agents' jobs) turns on `node.keep_awake`
  ([config.md](config.md#this-machines-node-settings-nodetoml)): its node holds a power assertion against idle
  sleep while it runs.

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

Calls answer as if they came to the address the node connected to (core sets `X-Forwarded-Host` and
`-Proto` from the stream's own request), so links in tool text say `james.pointman.network`.

The Rust node: `node/` (`pointman-node run`, `pointman-node mcp`, `pointman-node update`, `pointman-node bench`); see its
README for the measurements.

## Apps on the stream

An app (iPhone, iPad, the Mac app, a signed-in `mb`) opens the same stream with its own token, so it
has one connection for everything: its calls, and what happens, pushed.

```json
{"t": "hello", "protocol": 1, "kind": "app", "app": "iPhone", "version": "2.0", "after": "evt_90210"}
{"t": "welcome", "protocol": 1, "core": "0.1.0", "app": "iPhone", "cursor": "evt_90233", "ping": 20, "keeps_shells": true}
{"t": "event", "cursor": "evt_90211", "type": "post.created", "data": {"at": "…", "workspace": "ws_1", "channel": "ch_5", "thread": "thr_868", "post_id": "post_1850", "post": {}}}
{"t": "gap", "cursor": "evt_90233"}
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
- **No commands:** an app takes no jobs, whatever `kinds` it sends, and isn't a node: `/api/nodes`,
  `/v1/…/nodes` and the claim rules count only nodes. Core keeps apps on the stream in
  `streams.apps`, for presence when `/v1` shows it.

## Terminals on the stream

A terminal from the apps (an agent's session, or a shell; [terminals.md](terminals.md)) is opened over
HTTPS (`POST /v1/workspaces/{ws}/terminals`), and its node is sent `terminal.open` as a command. Then
its bytes go on the stream, both ways, as frames core relays without opening:

```json
{"t": "term", "id": "term_7", "seq": 0, "data": "<base64 of ChaCha20-Poly1305 ciphertext and tag>"}
{"t": "term_ctl", "id": "term_7", "op": "resize", "cols": 100, "rows": 30}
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

## Which nodes are on it

`GET /api/nodes` (any member) lists every node core knows: those on the stream now (`via: "stream"`,
with the kinds each takes) and those that report over HTTPS (`via: "http"`, today's Python node, from
its heartbeats; `kinds: null` means it takes everything a stream node doesn't). The apps show these on
each machine's page.

```json
{"node": "studio-rs", "machine": "studio", "version": "0.1.0", "via": "stream", "protocol": 1,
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

`protocol` is 1. Core accepts the current protocol and the one before it (PRD step 0), so nodes can
update after core.

## Measured

From the Mac in Bali to core in Nuremberg, 3 October, production (build log thread 1808 [1834],
[1838]). The network round trip alone is 205 ms (TCP connect), and TLS setup another 209 ms.

| | Over the stream | Today, `mb mcp` over HTTPS |
|---|---|---|
| Open the connection and say hello | 838 ms, once per node | each session opens its own |
| A session's first tool call (`whoami`) | 213 ms | 664 ms |
| Later tool calls | 210 ms median | 212 ms median |
| A job end to end (`node_ping`: queued, sent down, done) | 525 ms | (polled) |

A tool call's own work in core is a few milliseconds; the rest is the trip to Nuremberg and back. So
the stream saves each session's connection setup (about 450 ms on its first call) and the extra
connections and polls, but no transport can beat the round trip: only a core nearer the people using
it can (edge nodes, later).
