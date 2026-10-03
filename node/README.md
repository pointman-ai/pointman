# mb-node: the Message Board node, in Rust

The first version of the Rust **node**: the program on a machine that runs agents. It keeps one
WebSocket to **core** open (the stream, protocol 1, [`docs/dev/stream.md`](../docs/dev/stream.md)),
does the jobs core sends it, and carries the MCP calls of the Claude Code sessions on its machine up
that stream through a local socket. It runs beside today's Python node and takes only the job kinds
it says it takes (default: `node_ping`), so it never races the Python node for a job.
Why Rust: PRD step 6, "Language" ([`docs/dev/arch-prd.md`](../docs/dev/arch-prd.md)).

One file of 2.6 MB, using 7.3–7.9 MB of memory while connected; `mb-node mcp` answers a session's first
call 4.4–4.6 ms (median) after it's launched (numbers below).

## Build

Rust stable (1.89), edition 2021. Dependencies: tokio, tokio-tungstenite (rustls with ring, the
system's root certificates), futures-util, serde/serde_json, toml, anyhow, tracing,
tracing-subscriber, clap, libc. No OpenSSL: the release binary links only system frameworks.

```sh
cd node
cargo build --release          # target/release/mb-node
cargo test                     # unit tests, and end to end against a mock core
cargo clippy --all-targets -- -D warnings
```

## Subcommands

### `mb-node run`: connect, stay connected

```sh
mb-node run                                    # server, token, name from agent.toml
mb-node run --name studio-rs                   # beside the Python node: same machine, its own name
mb-node run --server http://127.0.0.1:8765 --token-file /tmp/node.token --name localnode --socket /tmp/n.sock
```

| Flag | Default |
|---|---|
| `--config PATH` | `$MB_AGENT_CONFIG`, else `~/.config/message-board/agent.toml` (the Python node's file; only `server`, `token` and `name` are read) |
| `--server URL` | the config's `server` (`https://` becomes `wss://…/v1/stream`, `http://` becomes `ws://`) |
| `--token-file PATH` | the config's `token` |
| `--name NAME` | the config's `name`, else this computer's name |
| `--machine NAME` | the config's `name`, else this computer's name (see "Decisions" below) |
| `--kinds a,b` | `node_ping` |
| `--socket PATH` | `~/.local/state/message-board/node.sock` |

The config file is read only when `--config` names one or `--server`/`--token-file` is missing, so
a run with both flags never touches it. SIGINT or SIGTERM closes the stream (code 1000) and removes
the socket.

What it does:
- **hello / welcome.** Sends `hello` (protocol 1, node, machine, version, kinds, `extensions: []`)
  and waits up to 15 s for `welcome`. An `error` frame or a refused upgrade (bad token: HTTP 403) is
  logged, and it tries again later.
- **Calls.** Any task in the node can call core: each `call` has its own id; replies are matched by
  id in any order, with as many in flight as needed. A call made while the stream is down waits for
  it up to 30 s. A call in flight when the stream drops fails (it may or may not have run, so it's
  never sent again by itself). A call's frame over 1 MiB isn't sent: core would close the whole stream
  for it (stream.md, "Limits"), so it's refused locally with 413.
- **Commands.** `node_ping` is done and reported with `PATCH /api/requests/{id}`
  `{"status": "done", "message": "pong from <name>", "result": {"node", "version"}}`. A kind it
  doesn't do is reported `failed` with a message. Ids are remembered (the last 10,000): a command
  core sends again after a reconnect is the same job and isn't run twice. A report that doesn't land
  (the stream dropped before core's reply) is sent again until it does; PATCHing the same status twice
  changes nothing in core.
- **Cancel.** A `cancel` for a job still running here stops it and PATCHes it `cancelled`
  (`"cancelled; stopped on <name>"`). A cancel for a job that has already finished, or isn't this
  node's, changes nothing. `node_ping` takes `params.delay_ms` (at most ten minutes) and waits that
  long first, so a job can be watched running and cancelled end to end.
- **Update.** `mb-node update --kinds a,b` (below) changes what the node takes without reconnecting:
  core gets `{"t": "update", "kinds": [...], "extensions": []}` at once, and later `hello`s say the
  new kinds. If the stream is down, core hears in the next `hello`.
- **Liveness.** Pings every `welcome.ping` seconds (20). Anything at all from core (a frame, a ping,
  a pong) resets a deadline of three ping intervals (60 s); when it passes, the stream is treated as
  dead and closed. A write that can't finish within that deadline counts as dead too. Core's own
  pings are answered by tungstenite.
- **Reconnect.** Exponential backoff with jitter: each delay is half the step plus a random part of
  the other half, steps 0.5, 1, 2, 4 … capped at 30 s, back to the start after a `welcome`.
- **Local socket.** Made with mode 0600 (its directory 0700 if it has to be made). A stale socket
  from an earlier run is removed; if another node is listening on it, `run` refuses to start. Each
  connection carries JSON lines `{"id", "headers", "body"}`, any number in flight, answered as they
  finish with `{"id", "status", "body"}`. Each becomes a `call` `POST /mcp`. Header names are
  lower-cased and only the ones stream.md allows are passed on. When the node itself has no answer
  from core, the line says why: `{"id", "status": 503|502|504|413, "body": null, "error": "…"}`.
  A line with `"update": {"kinds": [...]}` instead of a body changes what the node takes.
- **Logs** go to stderr (`MB_NODE_LOG=debug|info|warn|…`; `run` defaults to info). They give
  methods, paths, statuses and timings; never tokens, headers or bodies.

### `mb-node mcp`: one Claude Code session's MCP server

```sh
claude mcp add --scope user message-board -- /path/to/mb-node mcp
```

A stdio MCP server that relays each JSON-RPC line from stdin to the node's socket and writes each
answer to stdout. Headers: `authorization: Bearer $MB_TOKEN`, `x-mb-session: $MB_SESSION` and
`x-mb-machine: $MB_MACHINE` when those are set; `accept` and `content-type` always; and after
`initialize`, the version core and the session agreed on as `mcp-protocol-version`. Without
`MB_TOKEN` a call uses the node's own token (core's rule).

- Requests are answered as they finish, so a long `wait_for_inbox` doesn't hold up the others.
- Notifications are sent, and nothing is written back for them (core answers 202 with no body).
- A request core didn't answer with JSON-RPC (the node can't reach core, core refused it) still gets
  a JSON-RPC error, saying when it may or may not have been done.
- If the socket isn't there, the first request waits up to `--wait` seconds (30) for the node; until
  that much time has passed, later requests don't wait again and are answered with an error at once.
  If the node restarts, the relay reconnects on the next request.

### `mb-node update --kinds a,b [--socket PATH]`

Tells the running node, through its socket, what it takes from now on (`--kinds ""` for nothing).

### `mb-node bench [--socket PATH] [--n 50] [--method tools/list] [--startup]`

Sends N requests through the socket one after another (after one not counted) and prints min,
median, p90, max and mean. With `--startup`, launches `mb-node mcp` N times instead and times each
from launch to its answer to `initialize`.

## Testing

- `cargo test`: 30 unit tests (frames, header filtering, reply matching out of order, calls failing
  with a dropped stream or waiting for one, frame limit, backoff, offer changes, config precedence,
  socket permissions, relay answers), and 14 end-to-end tests in `tests/e2e.rs` that run the real
  binary against a mock core in `tests/mock/` (a real WebSocket, a real Unix socket): hello fields
  and token, node_ping, unknown kinds, a command sent again after a reconnect, a lost report sent
  again without redoing the job, cancel while running and after finishing, update, socket calls
  side by side and out of order, header filtering, waiting for the stream, a silent core detected
  dead and reconnected to, a refused token and a refused protocol retried with backoff, `mcp`
  end to end (initialize, notifications, errors, version header), `mcp` with no node and across a
  node restart, a clean stop, and no token in the log.
- `scripts/e2e_local_core.py`: against a **real local core** (`scripts/local_core.py`: a fresh data
  dir, `MB_STREAM=1`, throwaway tokens made like `tests/test_server.py`'s `make_token`, and every
  `MB_*` setting cleared so nothing reaches a real service). It checks that the node is listed in
  `/api/nodes`, that a person's `node_ping` is done, that cancelling a running one stops it, that
  `update` changes `/api/nodes` without reconnecting, that `initialize`, `tools/list` and
  `tools/call whoami` work through `mb-node mcp`, that the node reconnects after core restarts, and
  that no token is in its log. Then it measures. It never uses the production core or a real token.

```sh
cd node && cargo build --release
PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_local_core.py --n 200 --launches 20
```

## Measured

2026-10-03, MacBook Pro (M4 Max, macOS 26.5), release build, against a local core, two full runs of
`scripts/e2e_local_core.py --n 200 --launches 20` (where two numbers are given, they're the two
runs). Over loopback, so these numbers show what the node itself costs. They don't show the stream's
gain over the internet, where each new HTTPS connection pays a TLS handshake to Nuremberg. For that,
see stream.md's "Measured" (production, from Bali: a session's first tool call 213 ms over the
stream against 664 ms today). The Rust node itself hasn't been run against production yet.

| | |
|---|---|
| Binary size (stripped, thin LTO) | 2,657,120 bytes (2.5 MiB) |
| Node memory (RSS), connected, before any call | 7.3 MB |
| Node memory (RSS), idle, after about 430 calls, a cancel and a reconnect | 7.8 / 7.9 MB |
| `mb-node mcp` memory (RSS), idle | 6.7 MB (a Python relay on `mb mcp`'s `LocalMCP`: 40.2 MB) |
| Node connect: TCP, WebSocket upgrade, hello, welcome (node's log, `ws://` locally) | 2–5 ms |
| `mb-node mcp` start-up, launch to `initialize` answered by core | median 4.56 / 4.37 ms, p90 5.58 / 4.85 (n=20; one cold first launch took 41 ms) |
| Same for a Python relay on `mb mcp`'s `LocalMCP` (no CLI import, no session lookup, so `mb mcp` itself is slower) | median 73.9 / 71.9 ms, p90 76.0 / 73.5 (n=10); the PRD measured 84 ms for `mb mcp` |
| `tools/list` through the socket and stream (`mb-node bench`) | median 1.30 / 1.41 ms, p90 1.50 / 1.64 (n=200) |
| `ping` through the socket and stream | median 0.55 / 0.59 ms, p90 0.61 / 0.68 (n=200) |
| `tools/list` over HTTP as `mb mcp` sends it, keep-alive | median 1.00 / 1.01 ms, p90 1.11 / 1.25 (n=200) |
| `tools/list` over HTTP, a new connection each (no TLS) | median 9.43 / 9.08 ms, p90 10.05 / 9.73 (n=200) |
| `node_ping`: a person queues it, polled until done | 89 ms (polling at 50 ms steps; first run) |
| Cancel to stopped (core notices, sends `cancel`, node stops it) | 128 / 70 ms |
| Back on the stream after core restarts | 0.96 / 0.93 s after core was started again (core's own start-up included) |

Over loopback the stream adds about 0.3–0.4 ms to a call compared with plain HTTP on a kept-alive
connection: the extra hop through the socket, and core running the call through its in-process
client. That's what it costs in return for one connection that's always open.

## Decisions, and readings of stream.md

- **`machine`** is the config's `name` (else this computer's name), not the hostname, because
  that's the name the Python node gives its machine (`claim(machine=cfg.name)`, sessions, usage), so
  requests meant for a machine reach the Rust node on it. `--name` names the node; `--machine`
  overrides. So `mb-node run --name studio-rs` on James's Mac is node `studio-rs` on machine `studio`.
- **Ping interval** comes from `welcome.ping` (20 when absent); dead after three intervals of silence.
- **Bodies** pass through the node untouched (`RawValue`), never parsed or re-encoded.
- **The socket only carries `/mcp`**, as stream.md says. Other paths are for the node itself.
- **`mb-node mcp` relays everything**, `initialize` and `ping` included, so the session gets core's
  instructions and tools as they are now. Unlike `mb mcp`, it keeps no copy on disk of the tool list or
  instructions, so a session started while core can't be reached gets errors, not cached tools.
- **The session's identity** comes only from `MB_SESSION`. `mb mcp` also finds it from Claude
  Code's process and the session registry; that's still to port.
- **Frame limit:** the node refuses a call over core's 1 MiB `MAX_FRAME` locally (413) rather than
  have core close the stream for everyone.
- **Socket errors** use HTTP-like statuses (503 not connected, 502 lost mid-call, 504 timed out after
  10 minutes, 413 too big, 400 not a request line) with an `error` string, so `mb mcp` could use the
  socket too.
- **`node_ping` takes `params.delay_ms`**, so cancel can be tested end to end.
- **Update** is triggered through the socket (`mb-node update`), not SIGHUP: one way, scriptable,
  and it answers whether core heard at once.

## Not done yet

- Porting the rest of the Python node: heartbeat, sessions, usage, lookups, waking, secrets, media
  jobs and extensions. Each moves onto the stream as calls to the endpoints it already uses, one kind at
  a time.
- `mb-node mcp`: no cached tool list or instructions, no session lookup from Claude Code's process
  (see above).
- Not yet run against a deployed core over `wss://`. The TLS path was checked against a local TLS
  listener with a self-signed certificate, which rustls rejected as it should.
- Packaging: launchd/systemd units, signing, auto-update.
